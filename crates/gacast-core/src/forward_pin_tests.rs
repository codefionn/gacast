//! Forwarding a message to another room, pinning and unpinning, and jumping to a pinned
//! message that is not loaded.

use crate::{
    Account, AccountId, Change, Command, Core, Event, EventId, ForwardState, ListDiff, Membership,
    Message, MessageTrust, PinnedMessage, Protection, RoomId, RoomSummary, SendState, TimelineBody,
    TimelineId, TimelineItem, UserId,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn tid(s: &str) -> TimelineId {
    TimelineId::new(s)
}

fn eid(s: &str) -> EventId {
    EventId::new(format!("${s}:x")).unwrap()
}

fn item(id: &str, remote: bool, body: TimelineBody) -> TimelineItem {
    TimelineItem {
        id: tid(id),
        send_state: SendState::Sent,
        own: false,
        trust: MessageTrust::Encrypted,
        event_id: remote.then(|| eid(id)),
        sender: UserId::new("@b:x").unwrap(),
        sender_name: None,
        can_edit: false,
        read_by: Vec::new(),
        mentions: Box::default(),
        mentioned: Box::default(),
        mentions_me: false,
        thread: None,
        body,
        timestamp_ms: 1,
        reactions: Vec::new(),
        reply_to: None,
        edited: false,
        sender_avatar: None,
    }
}

fn summary(id: &str, membership: Membership, can_pin: bool) -> RoomSummary {
    RoomSummary {
        id: rid(id),
        name: id.into(),
        is_dm: false,
        unread: 0,
        highlight: 0,
        parent_spaces: vec![],
        encrypted: true,
        membership,
        dm_peer: None,
        can_join_call: true,
        marked_unread: false,
        alias: None,
        can_notify_room: false,
        can_pin,
        can_redact: false,
        is_call: false,
        preview: None,
        avatar: None,
    }
}

/// Signed in with `!r:x` open: a message from the server, one still on its way and a notice.
/// `!to:x` is joined, `!inv:x` an invite. The user may pin in `!r:x` when `can_pin`.
fn open_room(can_pin: bool) -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        summary("!r:x", Membership::Joined, can_pin),
        summary("!to:x", Membership::Joined, false),
        summary(
            "!inv:x",
            Membership::Invited {
                inviter: "b".into(),
            },
            false,
        ),
    ])));
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::Reset(vec![
            item("sent", true, TimelineBody::Text("hello".into())),
            item("local", false, TimelineBody::Text("wait".into())),
            item(
                "notice",
                true,
                TimelineBody::Notice(Message::new("timeline.notice.pinned")),
            ),
        ]),
    });
    c
}

fn forward(to: &str) -> Command {
    Command::ForwardMessage {
        room: rid("!r:x"),
        item: tid("sent"),
        to: rid(to),
    }
}

#[test]
fn forward_opens_only_for_a_sent_message_with_words_or_a_file() {
    let mut c = open_room(true);
    for id in ["local", "notice"] {
        c.dispatch(Command::OpenForward {
            room: rid("!r:x"),
            item: tid(id),
        });
        assert!(c.state().forward.is_none(), "{id}");
    }
    let to_adapter = c.dispatch(Command::OpenForward {
        room: rid("!r:x"),
        item: tid("sent"),
    });
    assert!(to_adapter.is_none(), "the dialog is the UI's");
    let f = c.state().forward.clone().unwrap();
    assert_eq!(f.state, ForwardState::Picking);
    c.dispatch(Command::CloseForward);
    assert!(c.state().forward.is_none());
}

#[test]
fn forward_goes_to_a_joined_room_and_closes_when_it_is_sent() {
    let mut c = open_room(true);
    // Without the dialog nothing goes.
    assert!(c.dispatch(forward("!to:x")).is_none());
    c.dispatch(Command::OpenForward {
        room: rid("!r:x"),
        item: tid("sent"),
    });
    // An invite and an unknown room are not targets.
    assert!(c.dispatch(forward("!inv:x")).is_none());
    assert!(c.dispatch(forward("!nope:x")).is_none());
    assert_eq!(c.dispatch(forward("!to:x")), Some(forward("!to:x")));
    assert_eq!(
        c.state().forward.as_ref().unwrap().state,
        ForwardState::Sending(rid("!to:x"))
    );
    // One at a time.
    assert!(c.dispatch(forward("!to:x")).is_none());
    let done = |result| Event::Forwarded {
        room: rid("!r:x"),
        item: tid("sent"),
        to: rid("!to:x"),
        result,
    };
    let changes = c.apply(done(Err(Message::new("err.external"))));
    assert_eq!(changes, [Change::Forward]);
    assert!(matches!(
        c.state().forward.as_ref().unwrap().state,
        ForwardState::Failed(_)
    ));
    // After a failure the user can pick again.
    assert!(c.dispatch(forward("!to:x")).is_some());
    c.apply(done(Ok(())));
    assert!(c.state().forward.is_none());
}

#[test]
fn a_late_forward_answer_after_a_room_switch_is_dropped() {
    let mut c = open_room(true);
    c.dispatch(Command::OpenForward {
        room: rid("!r:x"),
        item: tid("sent"),
    });
    c.dispatch(forward("!to:x"));
    c.dispatch(Command::SelectRoom(rid("!to:x")));
    assert!(c.state().forward.is_none());
    let changes = c.apply(Event::Forwarded {
        room: rid("!r:x"),
        item: tid("sent"),
        to: rid("!to:x"),
        result: Ok(()),
    });
    assert!(changes.is_empty());
}

fn pinned(id: &str) -> PinnedMessage {
    PinnedMessage {
        event: eid(id),
        sender: Some("Bob".into()),
        sender_id: None,
        timestamp_ms: None,
        body: Some(TimelineBody::Text(id.into())),
        thread_root: None,
    }
}

#[test]
fn pins_of_the_open_room_are_kept_newest_first_and_others_dropped() {
    let mut c = open_room(true);
    let changes = c.apply(Event::PinsChanged {
        room: rid("!other:x"),
        pins: vec![pinned("x")],
    });
    assert!(changes.is_empty());
    assert!(c.state().pins.is_none());
    let changes = c.apply(Event::PinsChanged {
        room: rid("!r:x"),
        pins: vec![pinned("new"), pinned("old")],
    });
    assert_eq!(changes, [Change::Pins]);
    let pins = c.state().pins.clone().unwrap();
    assert_eq!(pins.list, [pinned("new"), pinned("old")]);
    assert!(c.state().is_pinned(&eid("old")));
    c.dispatch(Command::SelectRoom(rid("!to:x")));
    assert!(c.state().pins.is_none(), "pins belong to their room");
}

#[test]
fn pin_and_unpin_go_out_only_where_power_levels_allow() {
    let pin = |id: &str| Command::PinMessage {
        room: rid("!r:x"),
        event: eid(id),
    };
    let unpin = |id: &str| Command::UnpinMessage {
        room: rid("!r:x"),
        event: eid(id),
    };
    let mut denied = open_room(false);
    assert!(denied.dispatch(pin("sent")).is_none());

    let mut c = open_room(true);
    assert_eq!(c.dispatch(pin("sent")), Some(pin("sent")));
    // Not pinned, so there is nothing to unpin.
    assert!(c.dispatch(unpin("sent")).is_none());
    c.apply(Event::PinsChanged {
        room: rid("!r:x"),
        pins: vec![pinned("sent")],
    });
    assert!(c.dispatch(pin("sent")).is_none(), "already pinned");
    assert_eq!(c.dispatch(unpin("sent")), Some(unpin("sent")));
    // Another room than the open one is not touched.
    assert!(
        c.dispatch(Command::PinMessage {
            room: rid("!to:x"),
            event: eid("sent"),
        })
        .is_none()
    );
}

#[test]
fn a_failed_pin_shows_on_the_bar_until_the_next_try() {
    let mut c = open_room(true);
    let changes = c.apply(Event::PinFailed {
        room: rid("!r:x"),
        error: Message::new("err.external"),
    });
    assert_eq!(changes, [Change::Pins]);
    assert!(c.state().pins.as_ref().unwrap().error.is_some());
    // The list arriving keeps the error.
    c.apply(Event::PinsChanged {
        room: rid("!r:x"),
        pins: vec![],
    });
    assert!(c.state().pins.as_ref().unwrap().error.is_some());
    c.dispatch(Command::PinMessage {
        room: rid("!r:x"),
        event: eid("sent"),
    });
    assert!(c.state().pins.as_ref().unwrap().error.is_none());
}

#[test]
fn a_jump_to_a_loaded_message_stays_in_the_ui() {
    let mut c = open_room(true);
    let to_adapter = c.dispatch(Command::JumpToEvent {
        room: rid("!r:x"),
        event: eid("sent"),
    });
    assert!(to_adapter.is_none());
    assert!(c.state().jump.is_none());
}

#[test]
fn a_jump_to_an_older_message_waits_until_it_is_loaded() {
    let mut c = open_room(true);
    let jump = Command::JumpToEvent {
        room: rid("!r:x"),
        event: eid("old"),
    };
    assert_eq!(c.dispatch(jump.clone()), Some(jump.clone()));
    assert!(c.dispatch(jump).is_none(), "one load at a time");
    // The adapter says it is loaded before the item reaches core: nothing yet.
    let changes = c.apply(Event::JumpLoaded {
        room: rid("!r:x"),
        event: eid("old"),
        result: Ok(()),
    });
    assert!(changes.is_empty());
    let changes = c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::Insert {
            index: 0,
            value: item("old", true, TimelineBody::Text("long ago".into())),
        },
    });
    assert!(changes.contains(&Change::JumpTo(eid("old"))), "{changes:?}");
    assert!(c.state().jump.is_none());
}

#[test]
fn a_failed_jump_keeps_its_error_and_may_be_tried_again() {
    let mut c = open_room(true);
    let jump = Command::JumpToEvent {
        room: rid("!r:x"),
        event: eid("gone"),
    };
    c.dispatch(jump.clone());
    let changes = c.apply(Event::JumpLoaded {
        room: rid("!r:x"),
        event: eid("gone"),
        result: Err(Message::new("err.message_not_found")),
    });
    assert_eq!(changes, [Change::Jump]);
    let failed = c.state().jump.clone().unwrap();
    assert_eq!(failed.event, eid("gone"));
    assert_eq!(failed.error, Some(Message::new("err.message_not_found")));
    // The pin bar's own error is for pin and unpin.
    assert!(c.state().pins.as_ref().is_none_or(|p| p.error.is_none()));
    // The message showing up later does not scroll to it.
    let changes = c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::Insert {
            index: 0,
            value: item("gone", true, TimelineBody::Text("late".into())),
        },
    });
    assert!(
        !changes.contains(&Change::JumpTo(eid("gone"))),
        "{changes:?}"
    );
    // A loaded message ends the failed jump without asking the adapter.
    assert!(c.dispatch(jump).is_none());
    assert!(c.state().jump.is_none());
    // A failed jump to a message still not loaded asks again.
    let again = Command::JumpToEvent {
        room: rid("!r:x"),
        event: eid("older"),
    };
    c.dispatch(again.clone());
    c.apply(Event::JumpLoaded {
        room: rid("!r:x"),
        event: eid("older"),
        result: Err(Message::new("err.message_not_found")),
    });
    assert_eq!(c.dispatch(again.clone()), Some(again));
    assert!(c.state().jump.as_ref().unwrap().error.is_none());
}

#[test]
fn the_answer_to_a_replaced_jump_is_dropped() {
    let mut c = open_room(true);
    for event in ["first", "second"] {
        c.dispatch(Command::JumpToEvent {
            room: rid("!r:x"),
            event: eid(event),
        });
    }
    let changes = c.apply(Event::JumpLoaded {
        room: rid("!r:x"),
        event: eid("first"),
        result: Err(Message::new("err.message_not_found")),
    });
    assert!(changes.is_empty());
    assert_eq!(c.state().jump.as_ref().unwrap().event, eid("second"));
    assert!(c.state().jump.as_ref().unwrap().error.is_none());
}

#[test]
fn a_pinned_thread_reply_jumps_to_its_root() {
    let reply = PinnedMessage {
        thread_root: Some(eid("root")),
        ..pinned("reply")
    };
    assert_eq!(reply.jump_target(), &eid("root"));
    assert_eq!(pinned("plain").jump_target(), &eid("plain"));
}

#[test]
fn signing_out_closes_the_forward_dialog_and_drops_pins_and_jump() {
    let mut c = open_room(true);
    c.dispatch(Command::OpenForward {
        room: rid("!r:x"),
        item: tid("sent"),
    });
    assert!(c.state().forward.is_some());
    c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
    assert!(c.state().forward.is_none());
    assert!(c.state().pins.is_none());
    assert!(c.state().jump.is_none());
}
