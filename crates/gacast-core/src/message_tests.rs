use crate::{Arg, Message};

#[test]
fn a_message_is_an_id_with_named_arguments() {
    let m = Message::new("lock.wrong_passphrase")
        .with("user", "@a:b")
        .with("count", 3u32);
    assert_eq!(m.id(), "lock.wrong_passphrase");
    assert_eq!(m.text_arg("user"), Some("@a:b"));
    assert_eq!(m.arg("count"), Some(&Arg::Count(3)));
    assert_eq!(m.arg("missing"), None);
    assert!(m.is("lock.wrong_passphrase"));
}

#[test]
fn raw_external_text_is_an_argument_and_never_part_of_the_id() {
    let m = Message::with_error("err.raw_example", "Permission denied (os error 13)");
    assert_eq!(m.id(), "err.raw_example");
    assert_eq!(m.text_arg("error"), Some("Permission denied (os error 13)"));
}

#[test]
fn a_message_can_hold_a_message() {
    let inner = Message::new("lock.method.fingerprint");
    let m = Message::new("lock.mismatch").with("method", inner.clone());
    assert_eq!(m.arg("method"), Some(&Arg::Message(Box::new(inner))));
    assert_eq!(
        m.describe(),
        "lock.mismatch(method=lock.method.fingerprint)"
    );
}

#[test]
fn equal_messages_compare_equal() {
    assert_eq!(
        Message::new("a").with("x", "1"),
        Message::new("a").with("x", "1")
    );
    assert_ne!(
        Message::new("a").with("x", "1"),
        Message::new("a").with("x", "2")
    );
}

use crate::{AuthState, Core, Event, PendingOp, SyncState};

#[test]
fn core_keeps_the_message_it_was_given_and_builds_no_sentence() {
    let mut c = Core::new();
    let why = Message::new("err.bad_credentials");
    c.apply(Event::AuthFailed(why.clone()));
    assert_eq!(
        c.state.auth,
        AuthState::SignedOut {
            pending: false,
            error: Some(why)
        }
    );
}

#[test]
fn an_operation_error_is_held_per_operation_with_its_arguments() {
    let mut c = Core::new();
    let error = Message::new("err.no_identity_user").with("user", "@b:x");
    c.dispatch(crate::Command::CreateDm {
        user: crate::UserId::new("@b:x").unwrap(),
    });
    c.apply(Event::OpFinished {
        op: PendingOp::CreateDm,
        error: Some(error.clone()),
    });
    assert_eq!(c.state.error_of(PendingOp::CreateDm), Some(&error));
    assert_eq!(c.state.error_of(PendingOp::CreateRoom), None);
}

#[test]
fn a_sync_error_keeps_the_raw_text_as_an_argument() {
    let mut c = Core::new();
    let error = Message::with_error("err.external", "connection reset by peer");
    c.apply(Event::SyncStateChanged(SyncState::Error(error.clone())));
    assert_eq!(c.state.sync, SyncState::Error(error));
}

#[test]
fn an_unlock_failure_names_the_method_as_a_message() {
    let mut c = Core::new();
    let why = Message::new("lock.mismatch").with("method", Message::new("lock.method.fingerprint"));
    c.apply(Event::UnlockFailed(why.clone()));
    assert_eq!(c.state.lock.error, Some(why));
}

#[test]
fn a_literal_is_an_id_and_a_count_makes_a_plural() {
    let m: Message = "lock.idle_never".into();
    assert_eq!(m, Message::new("lock.idle_never"));
    let five = crate::idle_message(5);
    assert_eq!(five.arg("count"), Some(&Arg::Count(5)));
    let two_hours = crate::idle_message(120);
    assert!(two_hours.is("lock.idle_hours"));
    assert_eq!(two_hours.arg("count"), Some(&Arg::Count(2)));
}
