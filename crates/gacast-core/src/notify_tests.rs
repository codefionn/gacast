//! The OS notification decision and the two switches of the Notifications card.

use crate::{
    Account, AccountId, Change, Command, Core, Event, EventId, ListDiff, Membership, Message,
    NotifyCandidate, NotifySettings, Protection, RoomId, RoomSummary, UserId, notification_for,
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

fn from(sender: &str, room: &str) -> NotifyCandidate {
    NotifyCandidate {
        room: rid(room),
        event_id: EventId::new("$e").unwrap(),
        sender: UserId::new(sender).unwrap(),
        sender_name: Some("Bob".into()),
        body: Some("hello".into()),
        notify: true,
        sender_ignored: false,
    }
}

#[test]
fn a_dm_shows_sender_and_text() {
    let c = core();
    let n = notification_for(&c.state, &from("@bob:x", "!dm:x"), true).unwrap();
    assert_eq!(n.room, rid("!dm:x"));
    assert_eq!(n.title, Message::new("notify.title").with("sender", "Bob"));
    assert_eq!(n.body.as_deref(), Some("hello"));
}

#[test]
fn a_group_room_names_the_room_too() {
    let c = core();
    let n = notification_for(&c.state, &from("@bob:x", "!team:x"), true).unwrap();
    assert_eq!(
        n.title,
        Message::new("notify.title_room")
            .with("sender", "Bob")
            .with("room", "Team")
    );
}

#[test]
fn a_sender_without_a_name_shows_the_user_id() {
    let c = core();
    let mut cand = from("@bob:x", "!dm:x");
    cand.sender_name = None;
    let n = notification_for(&c.state, &cand, true).unwrap();
    assert_eq!(
        n.title,
        Message::new("notify.title").with("sender", "@bob:x")
    );
}

#[test]
fn push_rules_without_notify_show_nothing() {
    let c = core();
    let mut cand = from("@bob:x", "!dm:x");
    cand.notify = false;
    assert_eq!(notification_for(&c.state, &cand, true), None);
}

#[test]
fn own_messages_show_nothing() {
    let c = core();
    assert_eq!(
        notification_for(&c.state, &from("@me:x", "!dm:x"), false),
        None
    );
}

#[test]
fn ignored_senders_show_nothing() {
    let c = core();
    let mut cand = from("@bob:x", "!dm:x");
    cand.sender_ignored = true;
    assert_eq!(notification_for(&c.state, &cand, false), None);
}

#[test]
fn the_open_room_in_a_focused_window_shows_nothing() {
    let mut c = core();
    c.dispatch(Command::SelectRoom(rid("!dm:x")));
    assert_eq!(
        notification_for(&c.state, &from("@bob:x", "!dm:x"), true),
        None
    );
    // Another room still notifies.
    assert!(notification_for(&c.state, &from("@bob:x", "!team:x"), true).is_some());
    // The window in the background: the open room notifies too.
    assert!(notification_for(&c.state, &from("@bob:x", "!dm:x"), false).is_some());
}

#[test]
fn notifications_off_show_nothing() {
    let mut c = core();
    assert_eq!(
        c.dispatch(Command::SetNotifications(false)),
        Some(Command::SetNotifications(false))
    );
    assert_eq!(c.dispatch(Command::SetNotifications(false)), None);
    assert_eq!(
        notification_for(&c.state, &from("@bob:x", "!dm:x"), false),
        None
    );
}

#[test]
fn content_off_keeps_the_sender_and_drops_the_text() {
    let mut c = core();
    assert!(c.dispatch(Command::SetNotificationContent(false)).is_some());
    assert_eq!(c.dispatch(Command::SetNotificationContent(false)), None);
    let n = notification_for(&c.state, &from("@bob:x", "!team:x"), false).unwrap();
    assert_eq!(
        n.title,
        Message::new("notify.title_room")
            .with("sender", "Bob")
            .with("room", "Team")
    );
    assert_eq!(n.body, None);
}

#[test]
fn locked_shows_neither_sender_nor_text() {
    let mut c = core();
    c.apply(Event::LockSettings(crate::LockSettings {
        enabled: true,
        idle_minutes: 15,
        method: None,
        has_passphrase: true,
    }));
    c.apply(Event::Locked);
    assert!(c.state.lock.locked);
    let n = notification_for(&c.state, &from("@bob:x", "!dm:x"), false).unwrap();
    assert_eq!(n.title, Message::new("notify.locked"));
    assert_eq!(n.body, None);
    assert_eq!(n.room, rid("!dm:x"));
}

#[test]
fn a_message_without_text_shows_no_body() {
    let c = core();
    let mut cand = from("@bob:x", "!dm:x");
    cand.body = None;
    let n = notification_for(&c.state, &cand, false).unwrap();
    assert_eq!(n.body, None);
}

#[test]
fn both_switches_start_on_and_load_from_the_account() {
    let mut c = core();
    assert_eq!(c.state.notifications, NotifySettings::default());
    assert!(c.state.notifications.enabled && c.state.notifications.show_content);
    let off = NotifySettings {
        enabled: false,
        show_content: false,
        calls: false,
    };
    assert_eq!(
        c.apply(Event::NotificationSettingsLoaded(off)),
        vec![Change::Notifications]
    );
    assert_eq!(c.apply(Event::NotificationSettingsLoaded(off)), vec![]);
    assert_eq!(c.state.notifications, off);
}

#[test]
fn a_candidate_changes_no_state() {
    let mut c = core();
    assert_eq!(
        c.apply(Event::NotifyCandidate(from("@bob:x", "!dm:x"))),
        vec![]
    );
}
