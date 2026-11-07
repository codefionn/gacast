//! Read state in the UI: the "Send read receipts" switch, the row menu's "Mark as unread"
//! and the "New messages" line at the fully-read marker.

mod common;

use common::{click, flatten, mentions, serial, settle, start};
use gacast_core::{Command, Event, ListDiff};
use gacast_ui::fixtures;
use gacast_ui::names::{composer, profile, rooms, sidebar};
use schnellui::a11y::Role;
use schnellui::accesskit_action::Action;
use schnellui::testing::Simulator;

fn switch_on(sim: &Simulator, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "switch" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no switch {name:?}"))
        .state
        .iter()
        .any(|s| s == "checked")
}

#[test]
fn the_read_receipts_switch_sends_the_setting() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, sidebar::PROFILE);
    assert!(
        switch_on(&sim, profile::SEND_READ_RECEIPTS),
        "on by default"
    );
    sink.clear();
    click(&ui, &mut sim, Role::Switch, profile::SEND_READ_RECEIPTS);
    assert_eq!(sink.commands(), vec![Command::SetSendReadReceipts(false)]);
    assert!(!switch_on(&sim, profile::SEND_READ_RECEIPTS));
}

#[test]
fn the_row_menu_marks_a_room_unread() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    sink.clear();
    sim.action(Action::ShowContextMenu, Role::Button, Some("general"), None)
        .unwrap();
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::MenuItem, rooms::MARK_UNREAD);
    assert_eq!(
        sink.commands(),
        vec![Command::SetMarkedUnread {
            room: fixtures::room_id("general"),
            unread: true
        }]
    );
}

#[test]
fn the_new_messages_line_follows_the_fully_read_marker() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "general");
    let items = fixtures::conversation();
    // Everything read: no line, although the room list counted none either way.
    ui.apply_event(Event::FullyRead {
        room: fixtures::room_id("general"),
        event: items.last().and_then(|i| i.event_id.clone()),
    });
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("general"),
        diff: ListDiff::Reset(items),
    });
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, composer::UNREAD));
}

#[test]
fn a_message_arriving_in_a_read_room_gets_no_line() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "general");
    let items = fixtures::conversation();
    ui.apply_event(Event::FullyRead {
        room: fixtures::room_id("general"),
        event: items.last().and_then(|i| i.event_id.clone()),
    });
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("general"),
        diff: ListDiff::Reset(items),
    });
    settle(&ui, &mut sim);
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("general"),
        diff: ListDiff::PushBack(fixtures::message("bob", "Bob", "live reply", 999)),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "live reply"));
    assert!(!mentions(&sim, composer::UNREAD));
}

/// Opens #general in Rust Lang with a conversation long enough to scroll, read to its end.
fn long_room() -> (gacast_ui::Ui, Simulator, gacast_ui::RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "general");
    let items: Vec<_> = (0..60)
        .map(|n| fixtures::message("bob", "Bob", &format!("line {n}"), n))
        .collect();
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("general"),
        diff: ListDiff::Reset(items),
    });
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

fn push(ui: &gacast_ui::Ui, sim: &mut Simulator, text: &str, minute: u64) {
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("general"),
        diff: ListDiff::PushBack(fixtures::message("bob", "Bob", text, minute)),
    });
    settle(ui, sim);
}

fn marks(sink: &gacast_ui::RecordingSink) -> usize {
    sink.commands()
        .iter()
        .filter(|c| matches!(c, Command::MarkRead { .. }))
        .count()
}

#[test]
fn a_timeline_scrolled_up_is_not_read_until_its_end_shows() {
    let _guard = serial();
    let (ui, mut sim, sink) = long_room();
    for _ in 0..20 {
        let _ = sim.action(Action::ScrollUp, Role::ScrollView, Some("Timeline"), None);
    }
    settle(&ui, &mut sim);
    sink.clear();
    push(&ui, &mut sim, "while away", 100);
    assert_eq!(marks(&sink), 0, "the newest message is out of view");
    for _ in 0..200 {
        if !sim
            .action(Action::ScrollDown, Role::ScrollView, Some("Timeline"), None)
            .unwrap_or(false)
        {
            break;
        }
    }
    settle(&ui, &mut sim);
    assert_eq!(marks(&sink), 1, "back at the end, the room is read");
}

#[test]
fn an_unfocused_window_does_not_read_whatever_has_the_keyboard() {
    use schnellui::{FocusedInputEvent, RawFocusEvent};
    let _guard = serial();
    let (ui, mut sim, sink) = long_room();
    // The room list row has the keyboard, not the composer.
    sim.action(Action::Focus, Role::Button, Some("general"), None)
        .unwrap();
    let _ = sim
        .app_mut()
        .dispatch_focused_input(FocusedInputEvent::Focus(RawFocusEvent::WindowLost));
    sink.clear();
    push(&ui, &mut sim, "while unfocused", 100);
    assert_eq!(marks(&sink), 0);
    let _ = sim
        .app_mut()
        .dispatch_focused_input(FocusedInputEvent::Focus(RawFocusEvent::WindowGained));
    settle(&ui, &mut sim);
    assert_eq!(marks(&sink), 1, "focus back: the room is read");
}
