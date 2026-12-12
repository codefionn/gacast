//! When a call rings and shows an OS notification, and which sound a change of the user's call
//! is due.

use crate::{
    Account, AccountId, ActiveCall, CallMember, CallParticipant, CallPhase, CallSound, Command,
    Core, Event, ListDiff, Membership, Message, NotificationMode, NotifySettings, Protection,
    RoomId, RoomSummary, UserId, call_alert_for, call_sound,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn room(id: &str, name: &str, is_dm: bool) -> RoomSummary {
    RoomSummary {
        id: rid(id),
        name: name.into(),
        is_dm,
        unread: 0,
        highlight: 0,
        parent_spaces: vec![],
        encrypted: false,
        membership: Membership::Joined,
        dm_peer: None,
        can_join_call: true,
        marked_unread: false,
        alias: None,
        can_notify_room: false,
        can_pin: false,
        can_redact: false,
        is_call: false,
        preview: None,
        avatar: None,
    }
}

fn member(user: &str, device: &str) -> CallMember {
    CallMember {
        user: UserId::new(user).unwrap(),
        device: device.into(),
        display_name: Some("Bob".into()),
    }
}

/// Signed in as `@me:x` with the DM `!dm:x` and the group `!team:x` joined.
fn core() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@me:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        room("!dm:x", "Bob", true),
        room("!team:x", "Team", false),
    ])));
    c
}

/// Bob starts a call in `room`: the members first, as the adapter sends them.
fn bob_calls(c: &mut Core, room: &str) -> CallMember {
    let bob = member("@bob:x", "BOB");
    c.apply(Event::RoomCallsChanged {
        room: rid(room),
        members: vec![bob.clone()],
    });
    bob
}

#[test]
fn a_call_in_a_dm_rings_and_names_the_caller() {
    let mut c = core();
    let bob = bob_calls(&mut c, "!dm:x");
    let alert = call_alert_for(&c.state, &rid("!dm:x"), &bob, true).unwrap();
    assert_eq!(alert.room, rid("!dm:x"));
    assert_eq!(
        alert.title,
        Some(Message::new("notify.call").with("caller", "Bob"))
    );
}

#[test]
fn a_call_in_a_group_room_names_the_room_too() {
    let mut c = core();
    let bob = bob_calls(&mut c, "!team:x");
    let alert = call_alert_for(&c.state, &rid("!team:x"), &bob, true).unwrap();
    assert_eq!(
        alert.title,
        Some(
            Message::new("notify.call_room")
                .with("caller", "Bob")
                .with("room", "Team")
        )
    );
}

#[test]
fn a_caller_without_a_name_shows_as_their_id() {
    let mut c = core();
    let mut bob = bob_calls(&mut c, "!dm:x");
    bob.display_name = Some("  ".into());
    let alert = call_alert_for(&c.state, &rid("!dm:x"), &bob, true).unwrap();
    assert_eq!(
        alert.title,
        Some(Message::new("notify.call").with("caller", "@bob:x"))
    );
}

#[test]
fn the_users_own_call_does_not_ring() {
    let mut c = core();
    let me = member("@me:x", "ME");
    c.apply(Event::RoomCallsChanged {
        room: rid("!dm:x"),
        members: vec![me.clone()],
    });
    assert_eq!(call_alert_for(&c.state, &rid("!dm:x"), &me, true), None);
}

#[test]
fn a_call_the_user_is_in_does_not_ring() {
    let mut c = core();
    assert!(
        c.dispatch(Command::JoinCall { room: rid("!dm:x") })
            .is_some()
    );
    let bob = bob_calls(&mut c, "!dm:x");
    assert_eq!(call_alert_for(&c.state, &rid("!dm:x"), &bob, true), None);
    // Joined on another device: the members name the user.
    let mut c = core();
    c.apply(Event::RoomCallsChanged {
        room: rid("!team:x"),
        members: vec![member("@bob:x", "BOB"), member("@me:x", "PHONE")],
    });
    let bob = member("@bob:x", "BOB");
    assert_eq!(call_alert_for(&c.state, &rid("!team:x"), &bob, true), None);
}

#[test]
fn a_call_in_another_room_rings_while_the_user_is_in_a_call() {
    let mut c = core();
    c.dispatch(Command::JoinCall {
        room: rid("!team:x"),
    });
    let bob = bob_calls(&mut c, "!dm:x");
    assert!(call_alert_for(&c.state, &rid("!dm:x"), &bob, true).is_some());
}

#[test]
fn a_call_rings_once_until_it_ends() {
    let mut c = core();
    let bob = bob_calls(&mut c, "!dm:x");
    assert!(call_alert_for(&c.state, &rid("!dm:x"), &bob, true).is_some());
    c.apply(Event::CallStarted {
        room: rid("!dm:x"),
        caller: bob.clone(),
    });
    assert_eq!(call_alert_for(&c.state, &rid("!dm:x"), &bob, true), None);
    // The call ends; the next one rings again.
    c.apply(Event::RoomCallsChanged {
        room: rid("!dm:x"),
        members: vec![],
    });
    let bob = bob_calls(&mut c, "!dm:x");
    assert!(call_alert_for(&c.state, &rid("!dm:x"), &bob, true).is_some());
}

#[test]
fn the_switch_turns_ring_and_notification_off() {
    let mut c = core();
    assert!(c.state.notifications.calls, "on by default");
    assert_eq!(
        c.dispatch(Command::SetCallNotifications(false)),
        Some(Command::SetCallNotifications(false))
    );
    assert_eq!(c.dispatch(Command::SetCallNotifications(false)), None);
    let bob = bob_calls(&mut c, "!dm:x");
    assert_eq!(call_alert_for(&c.state, &rid("!dm:x"), &bob, true), None);
}

#[test]
fn the_stored_switch_loads_with_the_others() {
    let mut c = core();
    c.apply(Event::NotificationSettingsLoaded(NotifySettings {
        calls: false,
        ..NotifySettings::default()
    }));
    assert!(!c.state.notifications.calls);
    assert!(c.state.notifications.enabled);
    let bob = bob_calls(&mut c, "!dm:x");
    assert_eq!(call_alert_for(&c.state, &rid("!dm:x"), &bob, true), None);
}

#[test]
fn without_os_notifications_the_call_only_rings() {
    let mut c = core();
    c.dispatch(Command::SetNotifications(false));
    let bob = bob_calls(&mut c, "!dm:x");
    let alert = call_alert_for(&c.state, &rid("!dm:x"), &bob, true).unwrap();
    assert_eq!(alert.title, None);
}

#[test]
fn the_open_room_in_a_focused_window_only_rings() {
    let mut c = core();
    c.dispatch(Command::SelectRoom(rid("!dm:x")));
    let bob = bob_calls(&mut c, "!dm:x");
    assert_eq!(
        call_alert_for(&c.state, &rid("!dm:x"), &bob, true)
            .unwrap()
            .title,
        None
    );
    // In the background the notification shows.
    assert!(
        call_alert_for(&c.state, &rid("!dm:x"), &bob, false)
            .unwrap()
            .title
            .is_some()
    );
}

#[test]
fn the_lock_hides_who_calls() {
    let mut c = core();
    c.state.lock.locked = true;
    let bob = bob_calls(&mut c, "!team:x");
    let alert = call_alert_for(&c.state, &rid("!team:x"), &bob, true).unwrap();
    assert_eq!(alert.title, Some(Message::new("notify.call_locked")));
}

#[test]
fn a_muted_room_stays_silent() {
    let mut c = core();
    c.apply(Event::RoomNotificationModeChanged {
        room: rid("!team:x"),
        mode: Some(NotificationMode::Mute),
    });
    let bob = bob_calls(&mut c, "!team:x");
    assert_eq!(call_alert_for(&c.state, &rid("!team:x"), &bob, true), None);
    // Mentions only still rings: a call is not a message.
    c.apply(Event::RoomNotificationModeChanged {
        room: rid("!team:x"),
        mode: Some(NotificationMode::MentionsAndKeywords),
    });
    assert!(call_alert_for(&c.state, &rid("!team:x"), &bob, true).is_some());
}

#[test]
fn a_room_the_user_has_not_joined_stays_silent() {
    let c = core();
    let bob = member("@bob:x", "BOB");
    assert_eq!(call_alert_for(&c.state, &rid("!other:x"), &bob, true), None);
}

fn person(user: &str, device: &str) -> CallParticipant {
    CallParticipant {
        user: UserId::new(user).unwrap(),
        device: device.into(),
        display_name: None,
        speaking: false,
        muted: false,
        encrypted: true,
        camera: false,
        screen: false,
    }
}

fn call(state: CallPhase, people: &[(&str, &str)]) -> ActiveCall {
    ActiveCall {
        room: rid("!team:x"),
        state,
        muted: false,
        deafened: false,
        camera_on: false,
        screen_sharing: false,
        participants: people.iter().map(|(u, d)| person(u, d)).collect(),
    }
}

#[test]
fn the_first_list_on_joining_makes_no_sound() {
    let before = call(CallPhase::Connected, &[]);
    let after = call(CallPhase::Connected, &[("@me:x", "ME"), ("@bob:x", "BOB")]);
    assert_eq!(call_sound(Some(&before), Some(&after)), None);
    // Nor does anything before the call connected.
    let before = call(CallPhase::Connecting, &[("@me:x", "ME")]);
    let after = call(CallPhase::Connecting, &[("@me:x", "ME"), ("@bob:x", "BOB")]);
    assert_eq!(call_sound(Some(&before), Some(&after)), None);
    assert_eq!(call_sound(None, Some(&after)), None);
}

#[test]
fn someone_joining_or_leaving_the_call_makes_a_sound() {
    let two = call(CallPhase::Connected, &[("@me:x", "ME"), ("@bob:x", "BOB")]);
    let three = call(
        CallPhase::Connected,
        &[("@me:x", "ME"), ("@bob:x", "BOB"), ("@eve:x", "EVE")],
    );
    assert_eq!(call_sound(Some(&two), Some(&three)), Some(CallSound::Join));
    assert_eq!(call_sound(Some(&three), Some(&two)), Some(CallSound::Leave));
    // A second device of someone already there counts too.
    let again = call(
        CallPhase::Connected,
        &[("@me:x", "ME"), ("@bob:x", "BOB"), ("@bob:x", "PHONE")],
    );
    assert_eq!(call_sound(Some(&two), Some(&again)), Some(CallSound::Join));
    // One left and one came at once: the leave wins.
    let swapped = call(CallPhase::Connected, &[("@me:x", "ME"), ("@eve:x", "EVE")]);
    assert_eq!(
        call_sound(Some(&two), Some(&swapped)),
        Some(CallSound::Leave)
    );
    // Who speaks or mutes is no news.
    let mut speaking = two.clone();
    speaking.participants[1].speaking = true;
    assert_eq!(call_sound(Some(&two), Some(&speaking)), None);
}

#[test]
fn a_deafened_user_hears_no_one_come_or_go() {
    let two = call(CallPhase::Connected, &[("@me:x", "ME"), ("@bob:x", "BOB")]);
    let mut one = call(CallPhase::Connected, &[("@me:x", "ME")]);
    one.deafened = true;
    assert_eq!(call_sound(Some(&two), Some(&one)), None);
}

#[test]
fn leaving_a_live_call_makes_the_leave_sound() {
    let live = call(CallPhase::Connected, &[("@me:x", "ME"), ("@bob:x", "BOB")]);
    assert_eq!(call_sound(Some(&live), None), Some(CallSound::Leave));
    // Lost on the way counts as leaving.
    let lost = call(
        CallPhase::Failed(Message::new("call.lost"), crate::CallFailure::Other),
        &[],
    );
    assert_eq!(call_sound(Some(&live), Some(&lost)), Some(CallSound::Leave));
    // Moving to a call elsewhere leaves this one.
    let mut elsewhere = call(CallPhase::Connecting, &[]);
    elsewhere.room = rid("!dm:x");
    assert_eq!(
        call_sound(Some(&live), Some(&elsewhere)),
        Some(CallSound::Leave)
    );
    // A call that never connected leaves without a sound.
    let connecting = call(CallPhase::Connecting, &[]);
    assert_eq!(call_sound(Some(&connecting), None), None);
}
