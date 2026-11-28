//! Ignoring a person in the UI: Ignore in the person panel asks first and then sends the
//! change; the Ignored users card of Settings lists who is ignored and unignores through the
//! same question.

mod common;

use common::{click, mentions, serial, settle, start};
use gacast_core::{Command, Event, ListDiff, Message};
use gacast_ui::{RecordingSink, Ui, fixtures, names};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

fn open_help() -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(fixtures::messages()),
    });
    settle(&ui, &mut sim);
    sink.clear();
    (ui, sim, sink)
}

/// Ignore Bob from the menu at the end of the person panel's Message line.
fn choose_ignore(ui: &Ui, sim: &mut Simulator) {
    click(ui, sim, Role::Button, &names::people::more("Bob"));
    click(ui, sim, Role::MenuItem, &names::ignore::ignore("Bob"));
}

fn dialog(sim: &Simulator, title: &str) -> bool {
    sim.find(Role::Dialog, Some(title)).is_ok()
}

#[test]
fn ignore_in_the_person_panel_asks_then_sends() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help();
    let bob = fixtures::user_id("bob");
    click(&ui, &mut sim, Role::Button, &names::people::show("Bob"));
    sink.clear();
    choose_ignore(&ui, &mut sim);
    // The question goes nowhere: core holds it.
    assert!(sink.commands().is_empty());
    assert!(ui.with_state(|s| {
        s.ignore_dialog
            .as_ref()
            .is_some_and(|d| d.user == bob && d.ignore)
    }));
    assert!(dialog(&sim, &names::ignore::ask_ignore("Bob")));
    assert!(mentions(
        &sim,
        "You will no longer see messages or invites from Bob"
    ));
    // Cancel closes it with nothing sent.
    click(&ui, &mut sim, Role::Button, "Cancel");
    assert!(!dialog(&sim, &names::ignore::ask_ignore("Bob")));
    assert!(ui.with_state(|s| s.ignore_dialog.is_none()));

    choose_ignore(&ui, &mut sim);
    sink.clear();
    click(&ui, &mut sim, Role::Button, names::ignore::CONFIRM_IGNORE);
    assert_eq!(
        sink.commands(),
        vec![Command::SetIgnored {
            user: bob.clone(),
            ignore: true
        }]
    );
    assert!(mentions(&sim, "Sending to the server…"));
    ui.apply_event(Event::IgnoreSet {
        user: bob.clone(),
        ignore: true,
        result: Ok(()),
    });
    settle(&ui, &mut sim);
    assert!(!dialog(&sim, &names::ignore::ask_ignore("Bob")));
    // The panel now says so and offers the way back.
    assert!(mentions(&sim, names::ignore::IGNORED_NOTE));
    assert!(
        sim.find(Role::Button, Some(&names::ignore::unignore("Bob")))
            .is_ok()
    );
}

#[test]
fn a_refused_ignore_stays_in_the_dialog_with_the_reason() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help();
    click(&ui, &mut sim, Role::Button, &names::people::show("Bob"));
    choose_ignore(&ui, &mut sim);
    ui.confirm_ignore();
    ui.apply_event(Event::IgnoreSet {
        user: fixtures::user_id("bob"),
        ignore: true,
        result: Err(Message::with_error("err.external", "M_LIMIT_EXCEEDED")),
    });
    settle(&ui, &mut sim);
    assert!(dialog(&sim, &names::ignore::ask_ignore("Bob")));
    assert!(mentions(&sim, "Too many requests"));
}

#[test]
fn the_settings_list_follows_the_account_and_unignores_through_the_dialog() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    assert!(mentions(&sim, names::ignore::IGNORED_LIST));
    assert!(mentions(&sim, names::ignore::NO_IGNORED));

    let bob = fixtures::user_id("bob");
    ui.apply_event(Event::IgnoredUsersChanged(vec![bob.clone()]));
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, names::ignore::NO_IGNORED));
    assert!(mentions(&sim, bob.as_str()));

    let unignore = names::ignore::unignore(bob.as_str());
    sink.clear();
    click(&ui, &mut sim, Role::Button, &unignore);
    // The question goes nowhere: core holds it.
    assert!(sink.commands().is_empty());
    assert!(ui.with_state(|s| {
        s.ignore_dialog
            .as_ref()
            .is_some_and(|d| d.user == bob && !d.ignore)
    }));
    sink.clear();
    click(&ui, &mut sim, Role::Button, names::ignore::CONFIRM_UNIGNORE);
    assert_eq!(
        sink.commands(),
        vec![Command::SetIgnored {
            user: bob.clone(),
            ignore: false
        }]
    );
    ui.apply_event(Event::IgnoreSet {
        user: bob,
        ignore: false,
        result: Ok(()),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, names::ignore::NO_IGNORED));
}
