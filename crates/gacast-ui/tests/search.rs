//! The search in a room: the header button opens the panel, Search sends the term, the hits
//! show, More messages asks for the next page, and a click on a hit jumps to the message.

mod common;

use common::{click, flatten, mentions, serial, settle, start, type_into};
use gacast_core::{Command, Event, ListDiff, PendingOp, RoomHeader, SidePanel};
use gacast_ui::{RecordingSink, Ui, fixtures, names};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

/// The general room of Rust Lang is open with the conversation loaded.
fn open(room: &str, encrypted: bool) -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, room);
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id(room),
        diff: ListDiff::Reset(fixtures::conversation()),
    });
    ui.apply_event(Event::RoomHeaderChanged {
        room: fixtures::room_id(room),
        header: RoomHeader {
            name: room.to_owned(),
            topic: None,
            encrypted,
            members: 5,
        },
    });
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

/// The name of the hit row of `sender`: their name and the time.
fn hit_name(sim: &Simulator, sender: &str) -> Option<String> {
    let start = format!("{sender}, ");
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "button" && n.name.as_deref().is_some_and(|x| x.starts_with(&start)))
        .and_then(|n| n.name.clone())
}

fn click_hit(ui: &Ui, sim: &mut Simulator, sender: &str) {
    let name = hit_name(sim, sender).unwrap_or_else(|| panic!("no hit of {sender}"));
    click(ui, sim, Role::Button, &name);
}

fn answer(ui: &Ui, sim: &mut Simulator, from: Option<&str>, next: Option<&str>, local: bool) {
    let room = if local { "help" } else { "general" };
    ui.apply_event(Event::RoomSearchResults {
        room: fixtures::room_id(room),
        term: "sync".into(),
        from: from.map(str::to_owned),
        local,
        hits: fixtures::search_hits(),
        next_batch: next.map(str::to_owned),
    });
    ui.apply_event(Event::OpFinished {
        op: PendingOp::SearchRoom,
        error: None,
    });
    settle(ui, sim);
}

#[test]
fn search_sends_the_term_shows_the_hits_and_pages() {
    let _guard = serial();
    let (ui, mut sim, sink) = open("general", false);
    click(&ui, &mut sim, Role::Button, names::search::BUTTON);
    assert_eq!(
        ui.with_state(|s| s.side_panel.clone()),
        Some(SidePanel::Search)
    );
    assert!(mentions(&sim, "press Enter"));

    // Typing alone asks nobody.
    let before = sink.commands().len();
    type_into(&ui, &mut sim, names::search::INPUT, " sync ");
    assert_eq!(sink.commands().len(), before);

    click(&ui, &mut sim, Role::Button, names::search::GO);
    let room = fixtures::room_id("general");
    assert_eq!(
        sink.commands().last(),
        Some(&Command::SearchRoom {
            room: room.clone(),
            term: "sync".into(),
            from: None,
        })
    );
    assert!(mentions(&sim, "Searching for \"sync\"…"));
    assert!(sim.has_state(Role::Button, Some(names::search::GO), "disabled"));
    assert!(!mentions(
        &sim,
        "only finds messages this device has loaded"
    ));

    answer(&ui, &mut sim, None, Some("page-2"), false);
    // With a next page on the server the count says these are the first results.
    assert!(mentions(&sim, "2 messages so far"));
    assert!(hit_name(&sim, "Carol").is_some());
    assert!(hit_name(&sim, "Dave").is_some());

    click(&ui, &mut sim, Role::Button, names::search::MORE);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::SearchRoom {
            room,
            term: "sync".into(),
            from: Some("page-2".into()),
        })
    );
}

#[test]
fn a_hit_jumps_to_its_message_and_loads_it_when_needed() {
    let _guard = serial();
    let (ui, mut sim, sink) = open("general", false);
    click(&ui, &mut sim, Role::Button, names::search::BUTTON);
    type_into(&ui, &mut sim, names::search::INPUT, "sync");
    click(&ui, &mut sim, Role::Button, names::search::GO);
    answer(&ui, &mut sim, None, None, false);

    // Carol's message is loaded: the timeline scrolls there and the adapter is not asked.
    let before = sink.commands().len();
    click_hit(&ui, &mut sim, "Carol");
    assert_eq!(sink.commands().len(), before);

    // Dave's is older than what is loaded: the adapter loads it, and the panel says so.
    click_hit(&ui, &mut sim, "Dave");
    let older = fixtures::search_hit_older();
    assert_eq!(
        sink.commands().last(),
        Some(&Command::JumpToEvent {
            room: fixtures::room_id("general"),
            event: older.event_id.clone(),
        })
    );
    assert!(mentions(&sim, "Loading message"));
    // It arrives at the top of the timeline; the scroll follows it.
    let mut items = fixtures::conversation();
    let mut dave = fixtures::message("dave", "Dave", &older.body, 0);
    dave.event_id = Some(older.event_id.clone());
    dave.timestamp_ms = older.timestamp_ms;
    items.insert(0, dave);
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("general"),
        diff: ListDiff::Reset(items),
    });
    ui.apply_event(Event::JumpLoaded {
        room: fixtures::room_id("general"),
        event: older.event_id.clone(),
        result: Ok(()),
    });
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, "Loading message"));
    assert!(ui.message_loaded(&older.event_id));
}

#[test]
fn an_encrypted_room_says_the_search_is_local() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open("help", true);
    click(&ui, &mut sim, Role::Button, names::search::BUTTON);
    assert!(mentions(
        &sim,
        "This room is encrypted. Search only finds messages loaded on this device."
    ));
    type_into(&ui, &mut sim, names::search::INPUT, "sync");
    click(&ui, &mut sim, Role::Button, names::search::GO);
    answer(&ui, &mut sim, None, None, true);
    assert!(mentions(&sim, "2 messages"));
    assert!(sim.find(Role::Button, Some(names::search::MORE)).is_err());
}

#[test]
fn the_header_button_closes_the_panel_and_another_room_drops_it() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open("general", false);
    click(&ui, &mut sim, Role::Button, names::search::BUTTON);
    click(&ui, &mut sim, Role::Button, names::search::BUTTON);
    assert_eq!(ui.with_state(|s| s.side_panel.clone()), None);
    click(&ui, &mut sim, Role::Button, names::search::BUTTON);
    // Wide enough for the list beside the room and the panel: under that the list steps
    // aside for them.
    sim.resize(1280.0, 700.0);
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "help");
    assert_eq!(ui.with_state(|s| s.side_panel.clone()), None);
    assert_eq!(ui.with_state(|s| s.room_search.clone()), None);
}
