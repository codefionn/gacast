//! Changes to a room and its members in the timeline: a quiet line that says what happened,
//! not a card that says the app cannot show it.

mod common;

use common::{button_names, click, mentions, serial, settle, start};
use gacast_core::{Event, ListDiff, Message, RoomHeader, TimelineBody, TimelineItem};
use gacast_ui::{fixtures, names};
use schnellui::testing::Simulator;

fn notice(sender: &str, name: &str, words: Message, minute: u64) -> TimelineItem {
    TimelineItem {
        body: TimelineBody::Notice(words),
        ..fixtures::message(sender, name, "", minute)
    }
}

fn open_room_with(items: Vec<TimelineItem>) -> (gacast_ui::Ui, Simulator) {
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, schnellui::a11y::Role::Button, "Rust Lang");
    click(&ui, &mut sim, schnellui::a11y::Role::Button, "help");
    let room = fixtures::room_id("help");
    ui.apply_event(Event::RoomHeaderChanged {
        room: room.clone(),
        header: RoomHeader {
            name: "help".to_owned(),
            topic: None,
            encrypted: true,
            members: 2,
        },
    });
    ui.apply_event(Event::TimelineChanged {
        room,
        diff: ListDiff::Reset(items),
    });
    settle(&ui, &mut sim);
    (ui, sim)
}

#[test]
fn room_changes_read_as_sentences_and_the_next_message_names_its_sender() {
    let _guard = serial();
    let bob = || "Bob";
    let (_ui, sim) = open_room_with(vec![
        notice(
            "bob",
            bob(),
            Message::new("timeline.notice.created").with("sender", bob()),
            1,
        ),
        notice(
            "bob",
            bob(),
            Message::new("timeline.notice.invited")
                .with("sender", bob())
                .with("target", "Alice"),
            2,
        ),
        fixtures::message("bob", bob(), "Welcome in", 3),
    ]);
    assert!(mentions(&sim, "Bob created the room"));
    assert!(mentions(&sim, "Bob invited Alice"));
    assert!(!mentions(&sim, "Can't show this yet"));
    // The changes are no message: the one after them starts a group with the sender's name.
    assert!(
        button_names(&sim).contains(&names::people::show("Bob")),
        "{:?}",
        button_names(&sim)
    );
}

#[test]
fn a_change_in_the_room_list_is_said_without_a_sender_in_front() {
    let _guard = serial();
    let (ui, _sim, _) = start(fixtures::signed_in_with_spaces());
    let room = gacast_core::RoomSummary {
        preview: fixtures::said(
            "bob",
            "Bob",
            TimelineBody::Notice(Message::new("timeline.notice.joined").with("target", "Bob")),
            1,
        ),
        ..fixtures::room("r", "Room", false, 0, &[])
    };
    assert_eq!(ui.preview_line(&room).as_deref(), Some("Bob joined"));
}

#[test]
fn a_deleted_message_says_it_was_deleted_not_that_its_type_is_unsupported() {
    let _guard = serial();
    let (_ui, sim) = open_room_with(vec![TimelineItem {
        body: TimelineBody::Other(Message::new("timeline.kind.deleted")),
        ..fixtures::message("bob", "Bob", "", 1)
    }]);
    assert!(mentions(&sim, "Message deleted"));
    assert!(!mentions(&sim, "Unsupported message type"));
}
