use crate::Message;
use zeroize::Zeroizing;

use crate::{
    Account, AccountId, Change, Command, Core, DataExport, Event, PasswordStep, PendingOp,
    Protection, SignIn,
};

fn account(id: &str, sign_in: SignIn) -> Account {
    Account {
        id: AccountId::new(id).unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in,
    }
}

fn signed_in(sign_in: SignIn) -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(account("@a:x", sign_in)));
    c
}

fn change(current: Option<&str>, new: &str) -> Command {
    Command::ChangePassword {
        current: current.map(|c| Zeroizing::new(c.to_owned())),
        new: Zeroizing::new(new.to_owned()),
    }
}

fn finished(op: PendingOp, error: Option<&'static str>) -> Event {
    Event::OpFinished {
        op,
        error: error.map(Message::new),
    }
}

#[test]
fn a_password_account_changes_its_password_with_the_old_one() {
    let mut c = signed_in(SignIn::Password);
    // No old password, an empty one or an empty new one sends nothing.
    assert_eq!(c.dispatch(change(None, "new")), None);
    assert_eq!(c.dispatch(change(Some(""), "new")), None);
    assert_eq!(c.dispatch(change(Some("old"), "")), None);
    assert!(c.state.pending.is_empty());
    assert_eq!(c.dispatch(Command::ManagePassword), None);

    assert!(c.dispatch(change(Some("old"), "new")).is_some());
    assert!(c.state.pending.contains(&PendingOp::ChangePassword));
    // A second submit waits for the first.
    assert_eq!(c.dispatch(change(Some("old"), "newer")), None);

    let ch = c.apply(finished(PendingOp::ChangePassword, None));
    assert!(ch.contains(&Change::Password), "{ch:?}");
    assert_eq!(c.state.password, PasswordStep::Changed);
    assert!(c.state.pending.is_empty());
}

#[test]
fn a_refused_password_change_shows_why_and_the_next_try_clears_it() {
    let mut c = signed_in(SignIn::Password);
    c.dispatch(change(Some("wrong"), "new"));
    c.apply(finished(PendingOp::ChangePassword, Some("Wrong password")));
    assert_eq!(c.state.password, PasswordStep::Idle);
    assert_eq!(
        c.state.error_of(PendingOp::ChangePassword),
        Some(&Message::new("Wrong password"))
    );
    c.dispatch(change(Some("old"), "new"));
    assert_eq!(c.state.error_of(PendingOp::ChangePassword), None);
    c.apply(finished(PendingOp::ChangePassword, None));
    assert_eq!(c.state.password, PasswordStep::Changed);
    // A change after that one starts from nothing again.
    c.dispatch(change(Some("new"), "newest"));
    assert_eq!(c.state.password, PasswordStep::Idle);
}

#[test]
fn an_sso_account_confirms_in_the_browser_and_can_stop_waiting() {
    let mut c = signed_in(SignIn::Sso);
    // It has no old password to give.
    assert_eq!(c.dispatch(change(Some("old"), "new")), None);
    assert!(c.dispatch(change(None, "new")).is_some());
    let url = "http://h/_matrix/client/v3/auth/m.login.sso/fallback/web?session=s";
    let ch = c.apply(Event::PasswordBrowserUrl { url: url.into() });
    assert_eq!(ch, [Change::Password]);
    assert_eq!(c.state.password, PasswordStep::Browser { url: url.into() });
    assert!(c.state.pending.contains(&PendingOp::ChangePassword));
    c.apply(finished(PendingOp::ChangePassword, None));
    assert_eq!(c.state.password, PasswordStep::Changed);

    // Cancelling forgets the page, and a late answer changes nothing.
    c.dispatch(change(None, "new"));
    c.apply(Event::PasswordBrowserUrl { url: url.into() });
    assert_eq!(
        c.dispatch(Command::CancelPasswordChange),
        Some(Command::CancelPasswordChange)
    );
    assert_eq!(c.state.password, PasswordStep::Idle);
    assert!(c.state.pending.is_empty());
    assert_eq!(c.dispatch(Command::CancelPasswordChange), None);
    let ch = c.apply(finished(PendingOp::ChangePassword, Some("gave up")));
    assert!(ch.is_empty(), "{ch:?}");
    assert_eq!(c.state.error_of(PendingOp::ChangePassword), None);
    assert!(
        c.apply(Event::PasswordBrowserUrl { url: url.into() })
            .is_empty()
    );
    assert_eq!(c.state.password, PasswordStep::Idle);
}

#[test]
fn an_oauth_account_is_sent_to_its_authorization_server() {
    let mut c = signed_in(SignIn::OAuth);
    // The homeserver does not own the password.
    assert_eq!(c.dispatch(change(Some("old"), "new")), None);
    assert_eq!(c.dispatch(change(None, "new")), None);
    assert_eq!(
        c.dispatch(Command::ManagePassword),
        Some(Command::ManagePassword)
    );
    c.apply(Event::PasswordBrowserUrl {
        url: "https://auth/account".into(),
    });
    c.apply(finished(PendingOp::ChangePassword, None));
    // gacast cannot know what happened on that page, so it never says "changed".
    assert_eq!(
        c.state.password,
        PasswordStep::Managed {
            url: "https://auth/account".into()
        }
    );
    assert!(c.state.pending.is_empty());
}

#[test]
fn a_download_reports_its_rooms_and_ends_with_the_file() {
    let mut c = Core::new();
    assert_eq!(c.dispatch(Command::ExportData), None, "nobody is signed in");
    let mut c = signed_in(SignIn::Password);
    assert_eq!(c.dispatch(Command::ExportData), Some(Command::ExportData));
    assert_eq!(c.state.export, DataExport::Running { done: 0, total: 0 });
    assert_eq!(c.dispatch(Command::ExportData), None, "one at a time");
    let ch = c.apply(Event::ExportProgress { done: 1, total: 3 });
    assert_eq!(ch, [Change::Export]);
    assert_eq!(c.state.export, DataExport::Running { done: 1, total: 3 });
    c.apply(Event::DataExported {
        path: "/d/export.json".into(),
    });
    c.apply(finished(PendingOp::ExportData, None));
    assert_eq!(
        c.state.export,
        DataExport::Done {
            path: "/d/export.json".into()
        }
    );
    assert!(c.state.pending.is_empty());
    // The next download replaces the last result.
    c.dispatch(Command::ExportData);
    assert_eq!(c.state.export, DataExport::Running { done: 0, total: 0 });
}

#[test]
fn a_failed_or_cancelled_download_leaves_no_result() {
    let mut c = signed_in(SignIn::Password);
    c.dispatch(Command::ExportData);
    c.apply(Event::ExportProgress { done: 2, total: 3 });
    c.apply(finished(PendingOp::ExportData, Some("disk full")));
    assert_eq!(c.state.export, DataExport::Idle);
    assert_eq!(
        c.state.error_of(PendingOp::ExportData),
        Some(&Message::new("disk full"))
    );

    c.dispatch(Command::ExportData);
    assert_eq!(c.state.error_of(PendingOp::ExportData), None);
    assert_eq!(
        c.dispatch(Command::CancelExport),
        Some(Command::CancelExport)
    );
    assert_eq!(c.state.export, DataExport::Idle);
    assert_eq!(c.dispatch(Command::CancelExport), None);
    // What the adapter still sends for the cancelled download is dropped.
    assert!(
        c.apply(Event::ExportProgress { done: 3, total: 3 })
            .is_empty()
    );
    assert!(
        c.apply(Event::DataExported {
            path: "/d/late.json".into()
        })
        .is_empty()
    );
    assert!(c.apply(finished(PendingOp::ExportData, None)).is_empty());
    assert_eq!(c.state.export, DataExport::Idle);
}

#[test]
fn switching_the_account_drops_the_password_change_and_the_download() {
    let mut c = signed_in(SignIn::Sso);
    c.apply(Event::SignedIn(account("@b:x", SignIn::Password)));
    c.dispatch(Command::SwitchAccount(AccountId::new("@a:x").unwrap()));
    c.dispatch(change(None, "new"));
    c.apply(Event::PasswordBrowserUrl { url: "u".into() });
    c.dispatch(Command::ExportData);
    c.dispatch(Command::SwitchAccount(AccountId::new("@b:x").unwrap()));
    assert_eq!(c.state.password, PasswordStep::Idle);
    assert_eq!(c.state.export, DataExport::Idle);
    assert!(c.state.pending.is_empty());
}
