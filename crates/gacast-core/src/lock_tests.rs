use crate::Message;
use zeroize::Zeroizing;

use crate::{Change, Command, Core, Event, LockSettings};

fn settings(enabled: bool, method: Option<&'static str>, has_passphrase: bool) -> Event {
    Event::LockSettings(LockSettings {
        enabled,
        idle_minutes: 15,
        method: method.map(Message::new),
        has_passphrase,
    })
}

fn pass(s: &str) -> Zeroizing<String> {
    Zeroizing::new(s.to_owned())
}

/// A core with the lock on, a platform method and a passphrase.
fn armed() -> Core {
    let mut c = Core::new();
    c.apply(settings(true, Some("lock.method.fingerprint"), true));
    c
}

fn locked() -> Core {
    let mut c = armed();
    c.apply(Event::Locked);
    c
}

#[test]
fn the_lock_starts_off_with_fifteen_minutes() {
    let c = Core::new();
    assert!(!c.state.lock.enabled && !c.state.lock.locked);
    assert_eq!(c.state.lock.idle_minutes, 15);
}

#[test]
fn settings_event_updates_state_once() {
    let mut c = Core::new();
    assert_eq!(
        c.apply(settings(true, Some("lock.method.hello"), false)),
        vec![Change::Lock]
    );
    assert!(c.state.lock.enabled);
    assert_eq!(c.state.lock.method, Some(Message::new("lock.method.hello")));
    assert!(!c.state.lock.has_passphrase);
    assert!(
        c.apply(settings(true, Some("lock.method.hello"), false))
            .is_empty()
    );
}

#[test]
fn lock_needs_the_lock_to_be_on() {
    let mut c = Core::new();
    assert_eq!(c.dispatch(Command::Lock), None);
    assert!(!c.state.lock.locked);
    let mut c = armed();
    assert_eq!(c.dispatch(Command::Lock), Some(Command::Lock));
    assert!(c.state.lock.locked);
    // Already locked: nothing more to do.
    assert_eq!(c.dispatch(Command::Lock), None);
}

#[test]
fn lock_refuses_when_nothing_could_unlock() {
    // The lock was turned on with a fingerprint reader that has since gone, and no lock
    // passphrase is set: Ctrl+L must not put up a screen with no way out.
    let mut c = Core::new();
    c.apply(settings(true, None, false));
    assert!(c.state.lock.enabled);
    assert_eq!(c.dispatch(Command::Lock), None);
    assert!(!c.state.lock.locked);
}

#[test]
fn locked_and_unlocked_events_flip_the_screen() {
    let mut c = armed();
    assert_eq!(c.apply(Event::Locked), vec![Change::Lock]);
    assert!(c.state.lock.locked);
    assert!(c.apply(Event::Locked).is_empty());
    c.apply(Event::UnlockFailed("lock.mismatch".into()));
    assert_eq!(c.apply(Event::Unlocked), vec![Change::Lock]);
    assert!(!c.state.lock.locked && !c.state.lock.checking);
    assert_eq!(c.state.lock.error, None, "a success clears the old reason");
}

#[test]
fn unlock_starts_the_check_and_forwards() {
    let mut c = locked();
    assert_eq!(c.dispatch(Command::Unlock), Some(Command::Unlock));
    assert!(c.state.lock.checking);
    // One check at a time.
    assert_eq!(c.dispatch(Command::Unlock), None);
}

#[test]
fn unlock_without_a_screen_or_a_method_does_nothing() {
    let mut c = armed();
    assert_eq!(c.dispatch(Command::Unlock), None, "not locked");
    assert!(!c.state.lock.checking);
    let mut c = Core::new();
    c.apply(settings(true, None, true));
    c.apply(Event::Locked);
    assert_eq!(c.dispatch(Command::Unlock), None, "no platform method");
    assert!(!c.state.lock.checking);
}

#[test]
fn a_failure_names_the_reason_and_ends_the_check() {
    let mut c = locked();
    c.dispatch(Command::Unlock);
    let ch = c.apply(Event::UnlockFailed("lock.mismatch".into()));
    assert_eq!(ch, vec![Change::Lock]);
    assert!(!c.state.lock.checking);
    assert_eq!(
        c.state.lock.error.as_ref(),
        Some(&Message::new("lock.mismatch"))
    );
    assert!(c.state.lock.locked);
    // A new try clears the line.
    c.dispatch(Command::Unlock);
    assert_eq!(c.state.lock.error, None);
}

#[test]
fn passphrase_unlock_needs_a_passphrase_and_text() {
    let mut c = locked();
    assert_eq!(
        c.dispatch(Command::UnlockWithPassphrase(pass("open sesame"))),
        Some(Command::UnlockWithPassphrase(pass("open sesame")))
    );
    assert!(c.state.lock.checking);
    assert_eq!(
        c.dispatch(Command::UnlockWithPassphrase(pass("again"))),
        None,
        "one check at a time"
    );
    let mut c = locked();
    assert_eq!(c.dispatch(Command::UnlockWithPassphrase(pass(""))), None);
    let mut c = Core::new();
    c.apply(settings(true, Some("lock.method.fingerprint"), false));
    c.apply(Event::Locked);
    assert_eq!(
        c.dispatch(Command::UnlockWithPassphrase(pass("guess"))),
        None,
        "no passphrase is set"
    );
}

#[test]
fn set_lock_updates_state_and_forwards() {
    let mut c = Core::new();
    c.apply(settings(false, Some("lock.method.fingerprint"), false));
    let on = Command::SetLock {
        enabled: true,
        idle_minutes: 5,
    };
    assert_eq!(c.dispatch(on.clone()), Some(on));
    assert!(c.state.lock.enabled);
    assert_eq!(c.state.lock.idle_minutes, 5);
    // Same again changes nothing.
    assert_eq!(
        c.dispatch(Command::SetLock {
            enabled: true,
            idle_minutes: 5
        }),
        None
    );
}

#[test]
fn set_lock_refuses_what_cannot_work() {
    // On with no way to unlock.
    let mut c = Core::new();
    assert_eq!(
        c.dispatch(Command::SetLock {
            enabled: true,
            idle_minutes: 15
        }),
        None
    );
    assert!(!c.state.lock.enabled);
    // An idle time that is not a choice.
    let mut c = armed();
    assert_eq!(
        c.dispatch(Command::SetLock {
            enabled: true,
            idle_minutes: 7
        }),
        None
    );
    assert_eq!(c.state.lock.idle_minutes, 15);
    // Off while locked.
    let mut c = locked();
    assert_eq!(
        c.dispatch(Command::SetLock {
            enabled: false,
            idle_minutes: 15
        }),
        None
    );
    assert!(c.state.lock.enabled);
}

#[test]
fn a_passphrase_alone_is_enough_to_turn_the_lock_on() {
    let mut c = Core::new();
    c.apply(settings(false, None, true));
    assert!(
        c.dispatch(Command::SetLock {
            enabled: true,
            idle_minutes: 0
        })
        .is_some()
    );
    assert_eq!(c.state.lock.idle_minutes, 0);
}

#[test]
fn set_passphrase_forwards_and_leaves_the_state_to_the_app() {
    let mut c = Core::new();
    c.apply(settings(false, None, false));
    let set = Command::SetLockPassphrase(Some(pass("a long phrase")));
    assert_eq!(c.dispatch(set.clone()), Some(set));
    assert!(!c.state.lock.has_passphrase, "the app reports the hash");
    assert_eq!(c.dispatch(Command::SetLockPassphrase(Some(pass("")))), None);
    c.apply(settings(false, None, true));
    assert_eq!(
        c.dispatch(Command::SetLockPassphrase(None)),
        Some(Command::SetLockPassphrase(None))
    );
}

#[test]
fn removing_the_only_way_to_unlock_is_refused() {
    let mut c = Core::new();
    c.apply(settings(true, None, true));
    assert_eq!(c.dispatch(Command::SetLockPassphrase(None)), None);
    // With a platform method the passphrase may go.
    let mut c = armed();
    assert!(c.dispatch(Command::SetLockPassphrase(None)).is_some());
    // Nothing to remove.
    let mut c = Core::new();
    assert_eq!(c.dispatch(Command::SetLockPassphrase(None)), None);
}

#[test]
fn nothing_changes_the_passphrase_while_locked() {
    let mut c = locked();
    assert_eq!(
        c.dispatch(Command::SetLockPassphrase(Some(pass("new phrase here")))),
        None
    );
    assert_eq!(c.dispatch(Command::SetLockPassphrase(None)), None);
}

#[test]
fn the_lock_survives_sign_out_and_switching() {
    let mut c = armed();
    c.apply(Event::Locked);
    c.apply(Event::AuthFailed("x".into()));
    assert!(c.state.lock.locked && c.state.lock.enabled);
}

#[test]
fn idle_choices_are_messages_with_a_count() {
    let words: Vec<Message> = crate::IDLE_CHOICES
        .iter()
        .map(|&m| crate::idle_message(m))
        .collect();
    assert_eq!(
        words,
        [
            Message::new("lock.idle_never"),
            Message::new("lock.idle_minutes").with("count", 1u32),
            Message::new("lock.idle_minutes").with("count", 5u32),
            Message::new("lock.idle_minutes").with("count", 15u32),
            Message::new("lock.idle_hours").with("count", 1u32),
        ]
    );
}
