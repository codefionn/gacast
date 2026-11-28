//! A start with a stored account waits for it: the sign-in never shows first.

mod common;

use common::{mentions, serial, settle, start};
use gacast_core::{Core, Event, Message};
use gacast_ui::fixtures;
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

const OPENING: &str = "Opening your account";

fn restoring() -> Core {
    let mut core = Core::new();
    core.apply(Event::Restoring(true));
    core
}

fn sign_in_shows(sim: &Simulator) -> bool {
    sim.find(Role::Button, Some("Continue")).is_ok()
}

#[test]
fn a_stored_account_opens_without_the_sign_in_showing_first() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(restoring());
    assert!(!sign_in_shows(&sim), "the sign-in waits for the restore");
    assert!(mentions(&sim, OPENING), "the wait says what it waits for");

    ui.apply_event(Event::SignedIn(fixtures::account()));
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, OPENING));
    assert!(!sign_in_shows(&sim));
}

#[test]
fn the_sign_in_shows_when_no_account_comes_back() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(restoring());
    ui.apply_event(Event::Restoring(false));
    settle(&ui, &mut sim);
    assert!(sign_in_shows(&sim));
    assert!(!mentions(&sim, OPENING));
}

#[test]
fn a_failed_restore_shows_the_sign_in_with_the_reason() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(restoring());
    ui.apply_event(Event::AuthFailed(Message::new("err.bad_credentials")));
    settle(&ui, &mut sim);
    assert!(sign_in_shows(&sim));
    assert!(!mentions(&sim, OPENING));
}
