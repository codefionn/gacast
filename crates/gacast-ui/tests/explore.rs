//! Explore: the search of the public room directory.

mod common;

use common::{click, flatten, mentions, serial, settle, start, type_into};
use gacast_core::{Command, Event, PendingOp, PublicRoom};
use gacast_ui::{RecordingSink, Ui, fixtures, names};
use schnellui::UiKey;
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

/// Explore is open and the whole directory has come in.
fn open() -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::EXPLORE);
    ui.apply_event(Event::PublicRooms(fixtures::public_rooms()));
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

fn field_value(sim: &Simulator, name: &str) -> String {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "text_input" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no field {name:?}"))
        .value
        .clone()
        .unwrap_or_default()
}

fn search(term: &str, server: Option<&str>) -> Command {
    Command::SearchExplore {
        term: term.to_owned(),
        server: server.map(str::to_owned),
    }
}

/// The directory answers the search for `term` with `rooms`.
fn answer(ui: &Ui, sim: &mut Simulator, term: &str, server: Option<&str>, rooms: Vec<PublicRoom>) {
    ui.apply_event(Event::ExploreResults {
        term: term.to_owned(),
        server: server.map(str::to_owned),
        rooms,
    });
    ui.apply_event(Event::OpFinished {
        op: PendingOp::SearchExplore,
        error: None,
    });
    settle(ui, sim);
}

fn rust_only() -> Vec<PublicRoom> {
    fixtures::public_rooms()
        .into_iter()
        .filter(|room| room.is_space)
        .collect()
}

#[test]
fn search_sends_the_term_shows_pending_and_lists_the_answer() {
    let _guard = serial();
    let (ui, mut sim, sink) = open();
    assert!(sim.find(Role::Button, Some(names::explore::CLEAR)).is_err());

    // Typing alone asks nobody.
    type_into(&ui, &mut sim, names::explore::SEARCH, " rust ");
    assert_eq!(sink.commands(), vec![Command::OpenExplore]);

    click(&ui, &mut sim, Role::Button, names::explore::GO);
    assert_eq!(sink.commands().last(), Some(&search("rust", None)));
    assert!(mentions(&sim, "Searching for rust…"));
    assert!(sim.has_state(Role::Button, Some(names::explore::GO), "disabled"));
    // The term stays in the field, as core has it.
    assert_eq!(field_value(&sim, names::explore::SEARCH), "rust");

    answer(&ui, &mut sim, "rust", None, rust_only());
    assert!(mentions(&sim, "1 public room"));
    assert!(sim.find(Role::Button, Some("Join Rust Community")).is_ok());
    assert!(sim.find(Role::Button, Some("Join Matrix HQ")).is_err());
    assert!(!sim.has_state(Role::Button, Some(names::explore::GO), "disabled"));
    assert_eq!(field_value(&sim, names::explore::SEARCH), "rust");
    assert!(sim.find(Role::Button, Some(names::explore::CLEAR)).is_ok());
}

#[test]
fn enter_in_the_field_searches_and_the_server_field_names_another_directory() {
    let _guard = serial();
    let (ui, mut sim, sink) = open();
    type_into(&ui, &mut sim, names::explore::SEARCH, "matrix");
    type_into(&ui, &mut sim, names::explore::SERVER, "conduit.test");
    sim.focus(Role::TextInput, Some(names::explore::SEARCH))
        .expect("focus the search field");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands().last(),
        Some(&search("matrix", Some("conduit.test")))
    );
    assert_eq!(field_value(&sim, names::explore::SERVER), "conduit.test");

    // Enter in the Server field searches too.
    answer(&ui, &mut sim, "matrix", Some("conduit.test"), Vec::new());
    let sent = sink.commands().len();
    sim.focus(Role::TextInput, Some(names::explore::SERVER))
        .expect("focus the server field");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(sink.commands().len(), sent + 1);
}

#[test]
fn an_empty_answer_names_the_term_and_clear_loads_the_directory_again() {
    let _guard = serial();
    let (ui, mut sim, sink) = open();
    type_into(&ui, &mut sim, names::explore::SEARCH, "pottery");
    click(&ui, &mut sim, Role::Button, names::explore::GO);
    answer(&ui, &mut sim, "pottery", None, Vec::new());
    assert!(mentions(&sim, "No public rooms match \"pottery\""));
    assert!(sim.find(Role::Button, Some("Join Rust Community")).is_err());

    click(&ui, &mut sim, Role::Button, names::explore::CLEAR);
    assert_eq!(sink.commands().last(), Some(&search("", None)));
    assert_eq!(field_value(&sim, names::explore::SEARCH), "");
    assert!(mentions(&sim, "Loading public rooms…"));
    assert!(sim.find(Role::Button, Some(names::explore::CLEAR)).is_err());

    answer(&ui, &mut sim, "", None, fixtures::public_rooms());
    assert!(mentions(&sim, "4 public rooms"));
    assert!(sim.find(Role::Button, Some("Join Matrix HQ")).is_ok());
}

#[test]
fn a_failed_search_shows_its_error_over_an_empty_list() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open();
    type_into(&ui, &mut sim, names::explore::SEARCH, "rust");
    click(&ui, &mut sim, Role::Button, names::explore::GO);
    ui.apply_event(Event::ExploreResults {
        term: "rust".to_owned(),
        server: None,
        rooms: Vec::new(),
    });
    ui.apply_event(Event::OpFinished {
        op: PendingOp::SearchExplore,
        error: Some(common::raw("the directory is closed")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "the directory is closed"));
    assert!(!sim.has_state(Role::Button, Some(names::explore::GO), "disabled"));
}
