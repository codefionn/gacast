use zeroize::Zeroizing;

use crate::{
    Account, AccountId, Change, Command, Core, DeactivateStep, EmailStep, Event, Medium, Message,
    PendingOp, Protection, SignIn, ThreePid,
};

fn signed_in(sign_in: SignIn) -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in,
    }));
    c
}

fn deactivate(password: &str, erase: bool) -> Command {
    Command::DeactivateAccount {
        password: Zeroizing::new(password.to_owned()),
        erase,
    }
}

fn finished(op: PendingOp, error: Option<&'static str>) -> Event {
    Event::OpFinished {
        op,
        error: error.map(Message::new),
    }
}

fn loaded(c: &Core, list: Vec<ThreePid>) -> Event {
    Event::ThreePidsLoaded {
        account: c.state.active_account.clone().expect("signed in"),
        list,
    }
}

fn email(a: &str) -> ThreePid {
    ThreePid {
        medium: Medium::Email,
        address: a.to_owned(),
    }
}

#[test]
fn a_password_account_deactivates_with_its_password() {
    let mut c = signed_in(SignIn::Password);
    assert_eq!(c.dispatch(deactivate("", true)), None);
    assert_eq!(c.dispatch(Command::ManageDeactivate), None);
    assert_eq!(
        c.dispatch(deactivate("pw", true)),
        Some(deactivate("pw", true))
    );
    assert!(c.state.pending.contains(&PendingOp::DeactivateAccount));
    // A second submit waits for the first.
    assert_eq!(c.dispatch(deactivate("pw", false)), None);
    c.apply(finished(
        PendingOp::DeactivateAccount,
        Some("err.wrong_password"),
    ));
    assert!(c.state.errors.contains_key(&PendingOp::DeactivateAccount));
    // Trying again clears the error.
    assert!(c.dispatch(deactivate("pw", false)).is_some());
    assert!(!c.state.errors.contains_key(&PendingOp::DeactivateAccount));
    c.apply(finished(PendingOp::DeactivateAccount, None));
    c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
    assert!(c.state.accounts.is_empty());
}

#[test]
fn an_oauth_account_opens_the_deactivation_page() {
    let mut c = signed_in(SignIn::OAuth);
    assert_eq!(c.dispatch(deactivate("pw", false)), None);
    assert_eq!(
        c.dispatch(Command::ManageDeactivate),
        Some(Command::ManageDeactivate)
    );
    let url = "https://auth/account?action=org.matrix.account_deactivate".to_owned();
    let ch = c.apply(Event::AccountPageUrl {
        op: PendingOp::DeactivateAccount,
        url: url.clone(),
    });
    assert!(ch.contains(&Change::Deactivate));
    c.apply(finished(PendingOp::DeactivateAccount, None));
    assert_eq!(c.state.deactivate, DeactivateStep::Managed { url });
    // A page for an op nobody waits for shows nothing.
    let mut c = signed_in(SignIn::OAuth);
    c.apply(Event::AccountPageUrl {
        op: PendingOp::DeactivateAccount,
        url: "https://x".into(),
    });
    assert_eq!(c.state.deactivate, DeactivateStep::Idle);
}

#[test]
fn threepids_load_and_remove() {
    let mut c = signed_in(SignIn::Password);
    assert_eq!(c.dispatch(Command::ManageThreePids), None);
    assert!(c.dispatch(Command::LoadThreePids).is_some());
    assert_eq!(c.state.threepids.list, None);
    let phone = ThreePid {
        medium: Medium::Phone,
        address: "491234".into(),
    };
    let list = vec![phone.clone(), email("b@x"), email("a@x")];
    let ch = c.apply(loaded(&c, list));
    assert!(ch.contains(&Change::ThreePids));
    c.apply(finished(PendingOp::LoadThreePids, None));
    // Emails first, sorted.
    assert_eq!(
        c.state.threepids.list,
        Some(vec![email("a@x"), email("b@x"), phone])
    );
    // Only a listed one can be removed.
    assert_eq!(c.dispatch(Command::RemoveThreePid(email("z@x"))), None);
    assert!(c.dispatch(Command::RemoveThreePid(email("a@x"))).is_some());
    assert_eq!(c.dispatch(Command::RemoveThreePid(email("b@x"))), None);
    c.apply(finished(PendingOp::RemoveThreePid, None));
    assert!(c.state.pending.is_empty());
    // Signing out forgets them.
    c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
    assert_eq!(c.state.threepids.list, None);
}

#[test]
fn an_oauth_account_manages_threepids_at_the_server() {
    let mut c = signed_in(SignIn::OAuth);
    assert_eq!(c.dispatch(Command::LoadThreePids), None);
    assert_eq!(
        c.dispatch(Command::RequestEmailToken {
            email: "a@x".into()
        }),
        None
    );
    assert!(c.dispatch(Command::ManageThreePids).is_some());
    c.apply(Event::AccountPageUrl {
        op: PendingOp::LoadThreePids,
        url: "https://auth/account".into(),
    });
    assert_eq!(
        c.state.threepids.managed.as_deref(),
        Some("https://auth/account")
    );
}

#[test]
fn adding_an_email_goes_through_the_link() {
    let mut c = signed_in(SignIn::Password);
    let pw = || Command::AddEmail {
        password: Zeroizing::new("pw".into()),
    };
    // No link yet, nothing to add.
    assert_eq!(c.dispatch(pw()), None);
    assert_eq!(
        c.dispatch(Command::RequestEmailToken {
            email: "nope".into()
        }),
        None
    );
    assert_eq!(
        c.dispatch(Command::RequestEmailToken {
            email: " a@x ".into()
        }),
        Some(Command::RequestEmailToken {
            email: "a@x".into()
        })
    );
    c.apply(Event::EmailTokenSent {
        email: "a@x".into(),
    });
    c.apply(finished(PendingOp::AddEmail, None));
    assert_eq!(
        c.state.threepids.email,
        EmailStep::Sent {
            email: "a@x".into()
        }
    );
    // A wrong password keeps the link step.
    assert!(c.dispatch(pw()).is_some());
    assert_eq!(
        c.state.threepids.email,
        EmailStep::Adding {
            email: "a@x".into()
        }
    );
    c.apply(finished(PendingOp::AddEmail, Some("err.wrong_password")));
    assert_eq!(
        c.state.threepids.email,
        EmailStep::Sent {
            email: "a@x".into()
        }
    );
    assert!(c.dispatch(pw()).is_some());
    c.apply(loaded(&c, vec![email("a@x")]));
    c.apply(finished(PendingOp::AddEmail, None));
    assert_eq!(c.state.threepids.email, EmailStep::Idle);
    assert_eq!(c.state.threepids.list, Some(vec![email("a@x")]));
    // Cancel goes back from the link step.
    c.dispatch(Command::RequestEmailToken {
        email: "b@x".into(),
    });
    c.apply(Event::EmailTokenSent {
        email: "b@x".into(),
    });
    c.apply(finished(PendingOp::AddEmail, None));
    assert_eq!(
        c.dispatch(Command::CancelAddEmail),
        Some(Command::CancelAddEmail)
    );
    assert_eq!(c.state.threepids.email, EmailStep::Idle);
}

#[test]
fn the_dialog_opens_and_closes() {
    let mut c = Core::new();
    assert_eq!(c.dispatch(Command::AskDeactivate), None);
    assert_eq!(c.state.deactivate, DeactivateStep::Idle);
    let mut c = signed_in(SignIn::Password);
    c.dispatch(Command::AskDeactivate);
    assert_eq!(c.state.deactivate, DeactivateStep::Asking);
    c.dispatch(Command::CloseDeactivate);
    assert_eq!(c.state.deactivate, DeactivateStep::Idle);
}

#[test]
fn opening_the_profile_loads_threepids_once() {
    let mut c = signed_in(SignIn::Password);
    c.dispatch(Command::OpenProfile);
    assert_eq!(c.take_forwards(), vec![Command::LoadThreePids]);
    c.dispatch(Command::OpenProfile);
    assert!(c.take_forwards().is_empty());
    let mut c = signed_in(SignIn::OAuth);
    c.dispatch(Command::OpenProfile);
    assert!(c.take_forwards().is_empty());
}

#[test]
fn a_late_list_of_another_account_is_dropped() {
    let mut c = signed_in(SignIn::Password);
    let late = loaded(&c, vec![email("a@x")]);
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@b:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: SignIn::Password,
    }));
    c.dispatch(Command::SwitchAccount(AccountId::new("@a:x").unwrap()));
    assert!(c.dispatch(Command::LoadThreePids).is_some());
    c.dispatch(Command::SwitchAccount(AccountId::new("@b:x").unwrap()));
    // @a's list arrives after the switch to @b.
    assert!(!c.apply(late).contains(&Change::ThreePids));
    assert_eq!(c.state.threepids.list, None);
}
