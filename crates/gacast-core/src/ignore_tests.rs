//! Ignored users: the dialog gates, the answer, and the list from the adapter.

use crate::{
    Account, AccountId, Change, Command, Core, DialogState, Event, Message, Protection, UserId,
};

fn uid(s: &str) -> UserId {
    UserId::new(s).unwrap()
}

fn signed_in() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c
}

fn ignore_bob(c: &mut Core) -> Option<Command> {
    c.dispatch(Command::OpenIgnore {
        user: uid("@b:x"),
        ignore: true,
    });
    c.dispatch(Command::SetIgnored {
        user: uid("@b:x"),
        ignore: true,
    })
}

#[test]
fn ignoring_goes_out_only_through_the_open_dialog() {
    let mut c = signed_in();
    let direct = c.dispatch(Command::SetIgnored {
        user: uid("@b:x"),
        ignore: true,
    });
    assert_eq!(direct, None, "no dialog, nothing goes out");
    assert!(ignore_bob(&mut c).is_some());
    assert_eq!(
        c.state().ignore_dialog.as_ref().map(|d| &d.state),
        Some(&DialogState::Sending)
    );
    // A second click while it is on its way sends nothing.
    let again = c.dispatch(Command::SetIgnored {
        user: uid("@b:x"),
        ignore: true,
    });
    assert_eq!(again, None);
}

#[test]
fn the_user_cannot_ignore_themselves() {
    let mut c = signed_in();
    c.dispatch(Command::OpenIgnore {
        user: uid("@a:x"),
        ignore: true,
    });
    assert!(c.state().ignore_dialog.is_none());
}

#[test]
fn the_dialog_only_offers_what_changes_the_list() {
    let mut c = signed_in();
    c.dispatch(Command::OpenIgnore {
        user: uid("@b:x"),
        ignore: false,
    });
    assert!(c.state().ignore_dialog.is_none(), "bob is not ignored");
    c.apply(Event::IgnoredUsersChanged(vec![uid("@b:x")]));
    c.dispatch(Command::OpenIgnore {
        user: uid("@b:x"),
        ignore: true,
    });
    assert!(c.state().ignore_dialog.is_none(), "bob is ignored already");
    c.dispatch(Command::OpenIgnore {
        user: uid("@b:x"),
        ignore: false,
    });
    assert!(c.state().ignore_dialog.as_ref().is_some_and(|d| !d.ignore));
    c.dispatch(Command::CloseIgnore);
    assert!(c.state().ignore_dialog.is_none());
}

#[test]
fn success_closes_the_dialog_and_lists_the_user() {
    let mut c = signed_in();
    ignore_bob(&mut c);
    let changes = c.apply(Event::IgnoreSet {
        user: uid("@b:x"),
        ignore: true,
        result: Ok(()),
    });
    assert!(changes.contains(&Change::IgnoreDialog));
    assert!(changes.contains(&Change::IgnoredUsers));
    assert!(c.state().ignore_dialog.is_none());
    assert_eq!(c.state().ignored_users, vec![uid("@b:x")]);
}

#[test]
fn a_refusal_stays_in_the_dialog() {
    let mut c = signed_in();
    ignore_bob(&mut c);
    c.apply(Event::IgnoreSet {
        user: uid("@b:x"),
        ignore: true,
        result: Err(Message::new("err.x")),
    });
    assert!(matches!(
        c.state().ignore_dialog.as_ref().map(|d| &d.state),
        Some(DialogState::Failed(_))
    ));
    assert!(c.state().ignored_users.is_empty());
    // The user may try again.
    assert!(
        c.dispatch(Command::SetIgnored {
            user: uid("@b:x"),
            ignore: true,
        })
        .is_some()
    );
}

#[test]
fn the_list_is_sorted_and_dropped_on_sign_out() {
    let mut c = signed_in();
    let changes = c.apply(Event::IgnoredUsersChanged(vec![
        uid("@z:x"),
        uid("@b:x"),
        uid("@z:x"),
    ]));
    assert_eq!(changes, vec![Change::IgnoredUsers]);
    assert_eq!(c.state().ignored_users, vec![uid("@b:x"), uid("@z:x")]);
    let same = c.apply(Event::IgnoredUsersChanged(vec![uid("@b:x"), uid("@z:x")]));
    assert!(same.is_empty());
    c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
    assert!(c.state().ignored_users.is_empty());
}
