//! The Storage card of App lock: the app-wide storage passphrase, shown only when no secret
//! store is in use.

mod common;

use common::{click, flatten, mentions, open_tab, serial, settle, start, type_into};
use gacast_core::{Command, Core, Event, Message};
use gacast_ui::{RecordingSink, SettingsTab, Ui, fixtures, names};
use schnellui::UiKey;
use schnellui::a11y::Role;
use schnellui::testing::Simulator;
use zeroize::Zeroizing;

use names::storage;

/// Enter in the field `name`: the form says what is missing even while its button waits.
fn enter_in(ui: &Ui, sim: &mut Simulator, name: &str) {
    sim.click(Role::PasswordInput, Some(name)).unwrap();
    sim.key(UiKey::Enter);
    settle(ui, sim);
}

fn disabled(sim: &Simulator, name: &str) -> bool {
    sim.has_state(Role::Button, Some(name), "disabled")
}

fn pass(s: &str) -> Zeroizing<String> {
    Zeroizing::new(s.to_owned())
}

fn open_card(core: Core) -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(core);
    open_tab(&ui, &mut sim, SettingsTab::Lock);
    (ui, sim, sink)
}

fn has(sim: &Simulator, role: &str, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .any(|n| n.role == role && n.name.as_deref() == Some(name))
}

#[test]
fn with_a_secret_store_there_is_no_storage_card() {
    let _guard = serial();
    let (_ui, sim, _sink) = open_card(fixtures::signed_in_with_sessions());
    assert!(!mentions(&sim, storage::CARD));
    assert!(!has(&sim, "button", storage::SET));
}

#[test]
fn after_skip_the_card_says_so_and_offers_set() {
    let _guard = serial();
    let (_ui, sim, _sink) = open_card(fixtures::signed_in_with_storage(false));
    assert!(mentions(&sim, "No storage passphrase is set."));
    assert!(mentions(
        &sim,
        "Anyone who can read this computer's files can read your messages."
    ));
    assert!(has(&sim, "button", storage::SET));
    assert!(!has(&sim, "button", storage::CHANGE));
    assert!(!has(&sim, "button", storage::REMOVE));
    assert!(!has(&sim, "password_input", storage::CURRENT));
}

#[test]
fn setting_a_passphrase_checks_the_two_fields_and_sends_it() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_card(fixtures::signed_in_with_storage(false));
    assert!(disabled(&sim, storage::SET));
    enter_in(&ui, &mut sim, storage::NEW);
    assert!(mentions(&sim, "Enter a passphrase."));
    type_into(&ui, &mut sim, storage::NEW, "short");
    type_into(&ui, &mut sim, storage::CONFIRM, "short");
    click(&ui, &mut sim, Role::Button, storage::SET);
    assert!(mentions(&sim, "Use at least 8 characters."));
    type_into(&ui, &mut sim, storage::NEW, "a long phrase");
    type_into(&ui, &mut sim, storage::CONFIRM, "another phrase");
    click(&ui, &mut sim, Role::Button, storage::SET);
    assert!(mentions(&sim, "The passphrases do not match."));
    assert!(sink.commands().is_empty());
    type_into(&ui, &mut sim, storage::CONFIRM, "a long phrase");
    click(&ui, &mut sim, Role::Button, storage::SET);
    assert_eq!(
        sink.commands(),
        vec![Command::SetStoragePassphrase(pass("a long phrase"))]
    );
}

#[test]
fn a_set_passphrase_is_changed_with_the_current_one() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_card(fixtures::signed_in_with_storage(true));
    assert!(mentions(&sim, "A storage passphrase is set."));
    assert!(!has(&sim, "button", storage::SET));
    type_into(&ui, &mut sim, storage::NEW, "fresh passphrase");
    type_into(&ui, &mut sim, storage::CONFIRM, "fresh passphrase");
    assert!(disabled(&sim, storage::CHANGE));
    enter_in(&ui, &mut sim, storage::CONFIRM);
    assert!(mentions(&sim, "Enter the current storage passphrase."));
    assert!(sink.commands().is_empty());
    type_into(&ui, &mut sim, storage::CURRENT, "old passphrase");
    click(&ui, &mut sim, Role::Button, storage::CHANGE);
    assert_eq!(
        sink.commands(),
        vec![Command::ChangeStoragePassphrase {
            current: pass("old passphrase"),
            new: pass("fresh passphrase"),
        }]
    );
}

#[test]
fn remove_asks_for_the_current_passphrase_and_confirms_before_it_sends() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_card(fixtures::signed_in_with_storage(true));
    // Remove waits for the current passphrase, as Change does.
    assert!(disabled(&sim, storage::REMOVE));
    type_into(&ui, &mut sim, storage::CURRENT, "old passphrase");
    assert!(!disabled(&sim, storage::REMOVE));
    click(&ui, &mut sim, Role::Button, storage::REMOVE);
    assert!(mentions(&sim, "Click Remove again to confirm."));
    assert!(sink.commands().is_empty());
    click(&ui, &mut sim, Role::Button, storage::REMOVE);
    assert_eq!(
        sink.commands(),
        vec![Command::RemoveStoragePassphrase {
            current: pass("old passphrase"),
        }]
    );
}

#[test]
fn editing_the_current_passphrase_takes_back_the_confirmation_and_its_line() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_card(fixtures::signed_in_with_storage(true));
    type_into(&ui, &mut sim, storage::CURRENT, "old passphrase");
    click(&ui, &mut sim, Role::Button, storage::REMOVE);
    assert!(mentions(&sim, "Click Remove again to confirm."));
    type_into(&ui, &mut sim, storage::CURRENT, "old passphrase 2");
    assert!(!mentions(&sim, "Click Remove again to confirm."));
    // The next click asks again instead of sending.
    click(&ui, &mut sim, Role::Button, storage::REMOVE);
    assert!(mentions(&sim, "Click Remove again to confirm."));
    assert!(sink.commands().is_empty());
}

#[test]
fn a_refused_change_shows_why_and_a_report_clears_it() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_card(fixtures::signed_in_with_storage(true));
    ui.apply_event(Event::StorageFailed(Message::new("storage.wrong_current")));
    settle(&ui, &mut sim);
    assert!(mentions(
        &sim,
        "That is not the current storage passphrase."
    ));
    ui.apply_event(fixtures::storage_settings(false));
    settle(&ui, &mut sim);
    assert!(!mentions(
        &sim,
        "That is not the current storage passphrase."
    ));
    assert!(has(&sim, "button", storage::SET));
}

#[test]
fn keyboard_walks_the_card_and_enter_submits() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_card(fixtures::signed_in_with_storage(true));
    type_into(&ui, &mut sim, storage::CURRENT, "old passphrase");
    type_into(&ui, &mut sim, storage::NEW, "fresh passphrase");
    type_into(&ui, &mut sim, storage::CONFIRM, "fresh passphrase");
    // Enter in a field submits the change.
    sim.focus(Role::PasswordInput, Some(storage::CONFIRM))
        .expect("focus");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands(),
        vec![Command::ChangeStoragePassphrase {
            current: pass("old passphrase"),
            new: pass("fresh passphrase"),
        }]
    );
    sink.clear();
    // The change emptied the fields. Type them again: Change waits for every one.
    type_into(&ui, &mut sim, storage::CURRENT, "old passphrase");
    type_into(&ui, &mut sim, storage::NEW, "fresh passphrase");
    type_into(&ui, &mut sim, storage::CONFIRM, "fresh passphrase");
    // Tab order after the confirm field: the show box under it, Change, then Remove.
    sim.focus(Role::PasswordInput, Some(storage::CONFIRM))
        .expect("focus");
    sim.key(UiKey::Tab { shift: false });
    assert_eq!(
        sim.focused().expect("focus moved").name.as_deref(),
        Some("Show passphrase")
    );
    sim.key(UiKey::Tab { shift: false });
    assert_eq!(
        sim.focused().expect("focus moved").name.as_deref(),
        Some(storage::CHANGE)
    );
    sim.key(UiKey::Tab { shift: false });
    assert_eq!(
        sim.focused().expect("focus moved").name.as_deref(),
        Some(storage::REMOVE)
    );
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Click Remove again to confirm."));
    assert!(sink.commands().is_empty());
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands(),
        vec![Command::RemoveStoragePassphrase {
            current: pass("old passphrase"),
        }]
    );
}
