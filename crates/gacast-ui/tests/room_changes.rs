//! Room changes the app has no words for ("Alice changed the room") stay out of the timeline
//! unless Show other room changes is on.

mod common;

use common::{click, mentions, serial, settle, start};
use gacast_core::{Command, Event, ListDiff, Message, TimelineBody, TimelineItem};
use gacast_ui::fixtures;
use schnellui::a11y::Role;

fn notice(id: &'static str, n: u64) -> TimelineItem {
    TimelineItem {
        body: TimelineBody::Notice(Message::new(id).with("sender", "Bob").with("name", "Help")),
        ..fixtures::message("bob", "Bob", "", n)
    }
}

#[test]
fn other_room_changes_are_hidden_until_turned_on() {
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(vec![
            notice("timeline.notice.room", 1),
            notice("timeline.notice.room_named", 2),
        ]),
    });
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, "Bob changed the room"));
    // Changes the app has words for always show.
    assert!(mentions(&sim, "Bob named the room Help"));

    ui.dispatch(Command::SetRoomChanges(true));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Bob changed the room"));

    // The stored setting of another start turns it off again.
    ui.apply_event(Event::RoomChangesLoaded(false));
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, "Bob changed the room"));
}
