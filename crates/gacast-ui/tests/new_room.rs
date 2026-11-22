//! The New room dialog: type, name, topic, access, address, space, founders and the switches,
//! by pointer and by keyboard, and what core says about a form that cannot be sent.

mod common;

use common::{click, flatten, mentions, serial, settle, start, type_into};
use gacast_core::{Access, Command, Event, NewRoom, PendingOp, RoomKind};
use gacast_ui::{RecordingSink, Ui, fixtures};
use schnellui::UiKey;
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

fn open_in_space() -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "New room");
    (ui, sim, sink)
}

fn checked(sim: &Simulator, role: &str, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == role && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no {role} named {name:?}"))
        .state
        .iter()
        .any(|s| s == "checked")
}

fn exists(sim: &Simulator, role: Role, name: &str) -> bool {
    sim.find(role, Some(name)).is_ok()
}

#[test]
fn opening_the_dialog_asks_the_server_for_its_room_versions_again() {
    let _guard = serial();
    let count = |sink: &RecordingSink| {
        sink.commands()
            .iter()
            .filter(|c| **c == Command::AskRoomOffers)
            .count()
    };
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    assert_eq!(count(&sink), 0);
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "New room");
    assert_eq!(count(&sink), 1, "New room asks");
    // The Add dialog's Create a space opens the same form.
    ui.close_new_room();
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Add");
    click(&ui, &mut sim, Role::Button, "Create space");
    assert_eq!(count(&sink), 2, "Create space asks");
}

#[test]
fn a_room_in_a_space_starts_as_space_members_and_encrypted() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_in_space();
    assert!(checked(&sim, "radio", "Room"));
    assert!(checked(&sim, "radio", "Space members"));
    assert!(!exists(&sim, Role::TextInput, "Address"));
    type_into(&ui, &mut sim, "Room name", "release-notes");
    click(&ui, &mut sim, Role::Button, "Create");
    assert_eq!(
        common::sent(&sink).last(),
        Some(&Command::CreateRoom(NewRoom::room(
            "release-notes",
            Some(fixtures::room_id("rust"))
        )))
    );
}

#[test]
fn outside_a_space_there_is_no_space_members_and_private_is_the_default() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Add");
    click(&ui, &mut sim, Role::Button, "Create space");
    // Opened as New space, the dialog has no Type choice: its title says what it makes.
    assert!(!exists(&sim, Role::Radio, "Space"));
    assert!(!exists(&sim, Role::Radio, "Room"));
    assert!(common::mentions(&sim, "New space"));
    assert!(checked(&sim, "radio", "Private"));
    assert!(!exists(&sim, Role::Radio, "Space members"));
    assert!(exists(&sim, Role::TextInput, "Space name"));
    type_into(&ui, &mut sim, "Space name", "Hikers");
    let topic = sim
        .find(Role::MultilineTextInput, Some("Topic"))
        .expect("topic field");
    sim.app_mut().set_text_value(topic, "Weekend trips");
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Create");
    let mut want = NewRoom::space("Hikers");
    want.topic = Some("Weekend trips".to_owned());
    assert_eq!(common::sent(&sink), vec![Command::CreateRoom(want)]);
}

#[test]
fn public_asks_for_an_address_and_turns_encryption_off() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_in_space();
    type_into(&ui, &mut sim, "Room name", "Open house");
    click(&ui, &mut sim, Role::Radio, "Public");
    assert!(exists(&sim, Role::TextInput, "Address"));
    assert!(mentions(&sim, ":synapse.test"));
    // The name survived the rebuild.
    assert!(mentions(&sim, "Open house"));
    // No address: core says so next to the field and sends nothing.
    click(&ui, &mut sim, Role::Button, "Create");
    assert!(common::sent(&sink).is_empty());
    assert!(mentions(&sim, "A public room needs an address"));
    type_into(&ui, &mut sim, "Address", "Not Valid");
    click(&ui, &mut sim, Role::Button, "Create");
    assert!(common::sent(&sink).is_empty());
    assert!(mentions(&sim, "Use lowercase letters"));
    type_into(&ui, &mut sim, "Address", "open-house");
    click(&ui, &mut sim, Role::Button, "Create");
    let mut want =
        NewRoom::room("Open house", Some(fixtures::room_id("rust"))).with_access(Access::Public);
    want.alias = Some("open-house".to_owned());
    assert!(!want.encrypted);
    assert_eq!(common::sent(&sink), vec![Command::CreateRoom(want)]);
}

#[test]
fn the_space_dropdown_moves_the_room_and_none_drops_space_members() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_in_space();
    type_into(&ui, &mut sim, "Room name", "loose");
    click(&ui, &mut sim, Role::ComboBox, "In space");
    click(&ui, &mut sim, Role::ListBoxOption, "None");
    // Space members needs a parent, so the access falls back to Private.
    assert!(checked(&sim, "radio", "Private"));
    assert!(!exists(&sim, Role::Radio, "Space members"));
    click(&ui, &mut sim, Role::Button, "Create");
    assert_eq!(
        common::sent(&sink),
        vec![Command::CreateRoom(NewRoom::room("loose", None))]
    );
}

#[test]
fn advanced_options_founders_and_switches() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_in_space();
    assert!(!exists(&sim, Role::Switch, "End-to-end encryption"));
    type_into(&ui, &mut sim, "Room name", "council");
    click(&ui, &mut sim, Role::Button, "Advanced options");
    assert!(mentions(&sim, "@alice:synapse.test (you)"));
    assert!(mentions(
        &sim,
        "Founders have full control of the room. This cannot be changed later."
    ));
    assert!(mentions(&sim, "This cannot be changed later."));

    // Bad ids, yourself and repeats are refused next to the field.
    type_into(&ui, &mut sim, "Founder user ID", "bob");
    click(&ui, &mut sim, Role::Button, "Add founder");
    assert!(mentions(&sim, "A user ID looks like @name:server."));
    type_into(&ui, &mut sim, "Founder user ID", "@alice:synapse.test");
    click(&ui, &mut sim, Role::Button, "Add founder");
    assert!(mentions(&sim, "You are always a founder."));
    type_into(&ui, &mut sim, "Founder user ID", "@bob:synapse.test");
    click(&ui, &mut sim, Role::Button, "Add founder");
    type_into(&ui, &mut sim, "Founder user ID", "@carol:synapse.test");
    click(&ui, &mut sim, Role::Button, "Add founder");
    type_into(&ui, &mut sim, "Founder user ID", "@carol:synapse.test");
    click(&ui, &mut sim, Role::Button, "Add founder");
    assert!(mentions(&sim, "@carol:synapse.test is already a founder."));
    click(&ui, &mut sim, Role::Button, "Remove @carol:synapse.test");
    assert!(!exists(&sim, Role::Button, "Remove @carol:synapse.test"));

    assert!(checked(&sim, "switch", "End-to-end encryption"));
    assert!(checked(
        &sim,
        "switch",
        "Allow people on other servers to join"
    ));
    click(&ui, &mut sim, Role::Switch, "End-to-end encryption");
    click(
        &ui,
        &mut sim,
        Role::Switch,
        "Allow people on other servers to join",
    );
    assert!(!checked(&sim, "switch", "End-to-end encryption"));
    assert!(!checked(
        &sim,
        "switch",
        "Allow people on other servers to join"
    ));

    click(&ui, &mut sim, Role::Button, "Create");
    let mut want = NewRoom::room("council", Some(fixtures::room_id("rust")));
    want.founders = vec![gacast_core::UserId::new("@bob:synapse.test").unwrap()];
    want.encrypted = false;
    want.federate = false;
    assert_eq!(common::sent(&sink), vec![Command::CreateRoom(want)]);
}

#[test]
fn a_space_has_no_encryption_switch() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_in_space();
    click(&ui, &mut sim, Role::Button, "Advanced options");
    assert!(exists(&sim, Role::Switch, "End-to-end encryption"));
    click(&ui, &mut sim, Role::Radio, "Space");
    assert!(!exists(&sim, Role::Switch, "End-to-end encryption"));
    assert!(exists(
        &sim,
        Role::Switch,
        "Allow people on other servers to join"
    ));
    click(&ui, &mut sim, Role::Radio, "Room");
    // The choice made before is back: encrypted by default.
    assert!(checked(&sim, "switch", "End-to-end encryption"));
}

#[test]
fn the_encryption_choice_survives_a_round_trip_through_space() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_in_space();
    click(&ui, &mut sim, Role::Button, "Advanced options");
    // Off and on again: the user made a choice, and it is on.
    click(&ui, &mut sim, Role::Switch, "End-to-end encryption");
    click(&ui, &mut sim, Role::Switch, "End-to-end encryption");
    assert!(checked(&sim, "switch", "End-to-end encryption"));
    click(&ui, &mut sim, Role::Radio, "Space");
    click(&ui, &mut sim, Role::Radio, "Room");
    assert!(checked(&sim, "switch", "End-to-end encryption"));
    // A space is never encrypted, whatever the switch held.
    click(&ui, &mut sim, Role::Radio, "Space");
    type_into(&ui, &mut sim, "Space name", "Hikers");
    click(&ui, &mut sim, Role::Button, "Create");
    let mut want = NewRoom::space("Hikers");
    want.parent = Some(fixtures::room_id("rust"));
    want.access = Access::SpaceMembers;
    assert!(!want.encrypted);
    assert_eq!(common::sent(&sink), vec![Command::CreateRoom(want)]);
    click(&ui, &mut sim, Role::Button, "Cancel");
}

#[test]
fn a_space_the_user_may_not_add_to_is_not_offered_or_defaulted() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    let mut locked = fixtures::spaces()[0].clone();
    assert_eq!(locked.id, fixtures::room_id("rust"));
    locked.can_add_children = false;
    ui.apply_event(Event::SpacesChanged(gacast_core::ListDiff::Set {
        index: 0,
        value: locked,
    }));
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "New room");
    // The open space is not the default, so the room starts private at the top level.
    assert!(checked(&sim, "radio", "Private"));
    assert!(!exists(&sim, Role::Radio, "Space members"));
    click(&ui, &mut sim, Role::ComboBox, "In space");
    assert!(exists(&sim, Role::ListBoxOption, "None"));
    assert!(exists(&sim, Role::ListBoxOption, "Book Club"));
    assert!(!exists(&sim, Role::ListBoxOption, "Rust Lang"));
    click(&ui, &mut sim, Role::ListBoxOption, "Book Club");
    type_into(&ui, &mut sim, "Room name", "r");
    click(&ui, &mut sim, Role::Button, "Create");
    let Some(Command::CreateRoom(new)) = common::sent(&sink).last().cloned() else {
        panic!("no CreateRoom");
    };
    assert_eq!(new.parent, Some(fixtures::room_id("books")));
}

#[test]
fn ask_to_join_is_offered_only_where_the_server_has_it() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    ui.apply_event(Event::KnockOffered(false));
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "New room");
    assert!(!exists(&sim, Role::Radio, "Ask to join"));
    for name in ["Private", "Space members", "Public"] {
        assert!(exists(&sim, Role::Radio, name));
    }
    // The server answers late: the radio appears in the open dialog.
    ui.apply_event(Event::KnockOffered(true));
    settle(&ui, &mut sim);
    assert!(exists(&sim, Role::Radio, "Ask to join"));
}

#[test]
fn a_choice_the_user_made_beats_the_default() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_in_space();
    click(&ui, &mut sim, Role::Button, "Advanced options");
    click(&ui, &mut sim, Role::Switch, "End-to-end encryption");
    click(&ui, &mut sim, Role::Radio, "Public");
    click(&ui, &mut sim, Role::Radio, "Private");
    // The user turned it off themselves, so Private does not turn it back on.
    assert!(!checked(&sim, "switch", "End-to-end encryption"));
}

#[test]
fn a_failed_create_stays_open_and_a_finished_one_closes() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_in_space();
    type_into(&ui, &mut sim, "Room name", "r");
    click(&ui, &mut sim, Role::Button, "Create");
    assert!(mentions(&sim, "Creating room…"));
    ui.apply_event(Event::OpFinished {
        op: PendingOp::CreateRoom,
        error: Some("err.room_in_use".into()),
    });
    settle(&ui, &mut sim);
    assert!(exists(&sim, Role::Dialog, "New room"));
    assert!(mentions(&sim, "That address is already taken"));
    click(&ui, &mut sim, Role::Button, "Create");
    ui.apply_event(Event::OpFinished {
        op: PendingOp::CreateRoom,
        error: None,
    });
    settle(&ui, &mut sim);
    assert!(!exists(&sim, Role::Dialog, "New room"));
}

/// A taken address is the Address field's problem: it shows under the field, inside the form,
/// and not at the foot of the dialog.
#[test]
fn a_taken_address_shows_under_the_address_field() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_in_space();
    type_into(&ui, &mut sim, "Room name", "Open house");
    click(&ui, &mut sim, Role::Radio, "Public");
    type_into(&ui, &mut sim, "Address", "open-house");
    click(&ui, &mut sim, Role::Button, "Create");
    ui.apply_event(Event::OpFinished {
        op: PendingOp::CreateRoom,
        error: Some("err.room_in_use".into()),
    });
    settle(&ui, &mut sim);
    assert!(exists(&sim, Role::Dialog, "New room"));
    // The tree is in document order: the line sits between the field and what follows it in
    // the form, not after the form at the foot of the dialog.
    let tree = sim.tree();
    let nodes = flatten(&tree);
    let at = |matches: &dyn Fn(&schnellui::a11y::A11yNodeDump) -> bool| {
        nodes.iter().position(|n| matches(n)).expect("in the tree")
    };
    let field = at(&|n| n.role == "text_input" && n.name.as_deref() == Some("Address"));
    let line = at(&|n| n.value.as_deref() == Some("That address is already taken."));
    let next = at(&|n| n.role == "button" && n.name.as_deref() == Some("Advanced options"));
    assert!(field < line && line < next, "{field} {line} {next}");
}

/// A newer local problem of the form wins over an older taken-address answer of the server.
#[test]
fn a_new_local_problem_replaces_a_taken_address_line() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_in_space();
    type_into(&ui, &mut sim, "Room name", "Open house");
    click(&ui, &mut sim, Role::Radio, "Public");
    type_into(&ui, &mut sim, "Address", "open-house");
    click(&ui, &mut sim, Role::Button, "Create");
    ui.apply_event(Event::OpFinished {
        op: PendingOp::CreateRoom,
        error: Some("err.room_in_use".into()),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "That address is already taken"));
    type_into(&ui, &mut sim, "Room name", "");
    click(&ui, &mut sim, Role::Button, "Create");
    assert!(!mentions(&sim, "That address is already taken"));
}

#[test]
fn opening_the_dialog_again_starts_clean() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_in_space();
    type_into(&ui, &mut sim, "Room name", "x");
    click(&ui, &mut sim, Role::Radio, "Public");
    click(&ui, &mut sim, Role::Button, "Create");
    assert!(mentions(&sim, "A public room needs an address"));
    click(&ui, &mut sim, Role::Button, "Cancel");
    click(&ui, &mut sim, Role::Button, "New room");
    assert!(checked(&sim, "radio", "Space members"));
    assert!(!mentions(&sim, "A public room needs an address"));
    assert!(!mentions(&sim, "\"x\""));
}

/// The kinds a form can build, so a new one needs a test here.
#[test]
fn every_kind_and_access_has_a_radio() {
    let _guard = serial();
    let (_ui, sim, _sink) = open_in_space();
    for kind in [RoomKind::Room, RoomKind::Space] {
        let name = match kind {
            RoomKind::Room => "Room",
            RoomKind::Space => "Space",
        };
        assert!(exists(&sim, Role::Radio, name));
    }
    for name in ["Private", "Space members", "Ask to join", "Public"] {
        assert!(exists(&sim, Role::Radio, name));
    }
}

fn focus_name(sim: &Simulator) -> Option<String> {
    sim.focused().and_then(|n| n.name)
}

#[test]
fn keyboard_walks_the_form_and_space_picks() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_in_space();
    type_into(&ui, &mut sim, "Room name", "kbd");
    // Arrows move between the access radios without picking, Space picks.
    sim.focus(Role::Radio, Some("Space members"))
        .expect("focus");
    sim.key(UiKey::Down { shift: false });
    assert_eq!(focus_name(&sim).as_deref(), Some("Ask to join"));
    assert!(checked(&sim, "radio", "Space members"));
    sim.key(UiKey::Space { shift: false });
    settle(&ui, &mut sim);
    assert!(checked(&sim, "radio", "Ask to join"));
    // The keyboard stays on the radio after the rebuild.
    assert_eq!(focus_name(&sim).as_deref(), Some("Ask to join"));

    // Tab reaches the dropdown and the Advanced button, Enter opens the section.
    sim.focus(Role::Button, Some("Advanced options"))
        .expect("focus");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert!(exists(&sim, Role::Switch, "End-to-end encryption"));
    assert_eq!(focus_name(&sim).as_deref(), Some("Advanced options"));
    // Space flips a switch and the keyboard stays on it.
    sim.focus(Role::Switch, Some("End-to-end encryption"))
        .expect("focus");
    sim.key(UiKey::Space { shift: false });
    settle(&ui, &mut sim);
    assert!(!checked(&sim, "switch", "End-to-end encryption"));
    assert_eq!(focus_name(&sim).as_deref(), Some("End-to-end encryption"));

    // Create by keyboard.
    sim.focus(Role::Button, Some("Create")).expect("focus");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    let mut want = NewRoom::room("kbd", Some(fixtures::room_id("rust"))).with_access(Access::Knock);
    want.encrypted = false;
    assert_eq!(common::sent(&sink), vec![Command::CreateRoom(want)]);
}

#[test]
fn tab_order_follows_the_form() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_in_space();
    // Open the advanced options by keyboard, so the walk can go on past them.
    sim.focus(Role::Button, Some("Advanced options"))
        .expect("focus");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    sim.focus(Role::Radio, Some("Room")).expect("focus");
    let mut seen = vec![focus_name(&sim).unwrap()];
    for _ in 0..14 {
        sim.key(UiKey::Tab { shift: false });
        seen.push(focus_name(&sim).unwrap_or_default());
    }
    let at = |name: &str| seen.iter().position(|n| n == name);
    let order = [
        "Room",
        "Room name",
        "Topic",
        "In space",
        "Space members",
        "Advanced options",
        "Founder user ID",
        "End-to-end encryption",
        "Allow people on other servers to join",
        "Create",
    ];
    let positions: Vec<_> = order.iter().map(|n| at(n)).collect();
    assert!(positions.iter().all(Option::is_some), "{seen:?}");
    let mut sorted = positions.clone();
    sorted.sort();
    assert_eq!(positions, sorted, "{seen:?}");
}

fn key(ui: &Ui, sim: &mut Simulator, key: UiKey) {
    sim.key(key);
    settle(ui, sim);
}

fn tab(ui: &Ui, sim: &mut Simulator) {
    key(ui, sim, UiKey::Tab { shift: false });
}

/// Every control of the form by keyboard: type, name, access, address, space, the advanced
/// options with founders, both switches and Create.
#[test]
fn keyboard_reaches_every_control_of_the_form() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_in_space();

    // Type: arrows move without picking, Space picks. Space, then Room again.
    sim.focus(Role::Radio, Some("Room")).expect("focus");
    key(&ui, &mut sim, UiKey::Down { shift: false });
    assert_eq!(focus_name(&sim).as_deref(), Some("Space"));
    assert!(checked(&sim, "radio", "Room"));
    key(&ui, &mut sim, UiKey::Space { shift: false });
    assert!(checked(&sim, "radio", "Space"));
    assert!(exists(&sim, Role::TextInput, "Space name"));
    assert_eq!(focus_name(&sim).as_deref(), Some("Space"));
    key(&ui, &mut sim, UiKey::Up { shift: false });
    key(&ui, &mut sim, UiKey::Space { shift: false });
    assert!(checked(&sim, "radio", "Room"));
    assert_eq!(focus_name(&sim).as_deref(), Some("Room"));

    // Tab reaches the name, Shift+Tab goes back, and typing keeps the focus.
    tab(&ui, &mut sim);
    assert_eq!(focus_name(&sim).as_deref(), Some("Room name"));
    sim.type_text("kbd");
    settle(&ui, &mut sim);
    assert_eq!(focus_name(&sim).as_deref(), Some("Room name"));
    key(&ui, &mut sim, UiKey::Tab { shift: true });
    assert_eq!(focus_name(&sim).as_deref(), Some("Room"));
    tab(&ui, &mut sim);
    tab(&ui, &mut sim);
    assert_eq!(focus_name(&sim).as_deref(), Some("Topic"));
    // The space comes right after the topic, before who can join.
    tab(&ui, &mut sim);
    assert_eq!(focus_name(&sim).as_deref(), Some("In space"));

    // Access: Down twice from Space members reaches Public, Space picks it.
    sim.focus(Role::Radio, Some("Space members"))
        .expect("focus");
    key(&ui, &mut sim, UiKey::Down { shift: false });
    key(&ui, &mut sim, UiKey::Down { shift: false });
    assert_eq!(focus_name(&sim).as_deref(), Some("Public"));
    key(&ui, &mut sim, UiKey::Space { shift: false });
    assert!(checked(&sim, "radio", "Public"));
    assert_eq!(focus_name(&sim).as_deref(), Some("Public"));
    // The address field appears and takes typed text.
    tab(&ui, &mut sim);
    assert_eq!(focus_name(&sim).as_deref(), Some("Address"));
    sim.type_text("kbd-room");
    settle(&ui, &mut sim);
    assert_eq!(focus_name(&sim).as_deref(), Some("Address"));
    assert!(mentions(&sim, "kbd-room"));

    // In space: Enter opens the list, Down moves, Enter picks None.
    sim.focus(Role::ComboBox, Some("In space")).expect("focus");
    key(&ui, &mut sim, UiKey::Enter);
    assert!(exists(&sim, Role::ListBoxOption, "None"));
    // The list starts on Rust Lang, the open space. Down, then Up twice, lands on None.
    key(&ui, &mut sim, UiKey::Down { shift: false });
    key(&ui, &mut sim, UiKey::Up { shift: false });
    key(&ui, &mut sim, UiKey::Up { shift: false });
    key(&ui, &mut sim, UiKey::Enter);
    assert!(!exists(&sim, Role::ListBoxOption, "None"));
    assert_eq!(focus_name(&sim).as_deref(), Some("In space"));

    // Advanced options opens with Enter and keeps the focus. Tab gets there past the access
    // choice and the address.
    tab(&ui, &mut sim);
    assert_eq!(focus_name(&sim).as_deref(), Some("Public"));
    tab(&ui, &mut sim);
    assert_eq!(focus_name(&sim).as_deref(), Some("Address"));
    tab(&ui, &mut sim);
    assert_eq!(focus_name(&sim).as_deref(), Some("Advanced options"));
    key(&ui, &mut sim, UiKey::Enter);
    assert!(exists(&sim, Role::TextInput, "Founder user ID"));
    assert_eq!(focus_name(&sim).as_deref(), Some("Advanced options"));

    // Founders: type an id, Add founder with Enter, again for a second one, remove it.
    tab(&ui, &mut sim);
    assert_eq!(focus_name(&sim).as_deref(), Some("Founder user ID"));
    sim.type_text("@bob:synapse.test");
    settle(&ui, &mut sim);
    tab(&ui, &mut sim);
    assert_eq!(focus_name(&sim).as_deref(), Some("Add founder"));
    key(&ui, &mut sim, UiKey::Enter);
    assert!(exists(&sim, Role::Button, "Remove @bob:synapse.test"));
    assert_eq!(focus_name(&sim).as_deref(), Some("Founder user ID"));
    sim.type_text("@carol:synapse.test");
    settle(&ui, &mut sim);
    sim.focus(Role::Button, Some("Add founder")).expect("focus");
    key(&ui, &mut sim, UiKey::Enter);
    sim.focus(Role::Button, Some("Remove @carol:synapse.test"))
        .expect("focus");
    key(&ui, &mut sim, UiKey::Enter);
    assert!(!exists(&sim, Role::Button, "Remove @carol:synapse.test"));
    assert!(exists(&sim, Role::Button, "Remove @bob:synapse.test"));

    // Federation: Space flips it and the focus stays.
    let federation = "Allow people on other servers to join";
    sim.focus(Role::Switch, Some(federation)).expect("focus");
    assert!(checked(&sim, "switch", federation));
    key(&ui, &mut sim, UiKey::Space { shift: false });
    assert!(!checked(&sim, "switch", federation));
    assert_eq!(focus_name(&sim).as_deref(), Some(federation));

    // Create by keyboard.
    sim.focus(Role::Button, Some("Create")).expect("focus");
    key(&ui, &mut sim, UiKey::Enter);
    let mut want = NewRoom::room("kbd", None).with_access(Access::Public);
    want.alias = Some("kbd-room".to_owned());
    want.founders = vec![gacast_core::UserId::new("@bob:synapse.test").unwrap()];
    want.federate = false;
    assert_eq!(common::sent(&sink), vec![Command::CreateRoom(want)]);
}

/// The outline buttons of the New room dialog have the size of the ones in the New message
/// dialog: nothing in the form above them changes the text size. Checked in English and in
/// German, where the label is longer. The scene has no bounds for the label alone, so the
/// button, which wraps it with the same padding, stands for it.
#[test]
fn the_close_button_has_the_same_size_in_both_dialogs() {
    use gacast_ui::Language;
    let _guard = serial();
    for (language, close, direct, new_message, new_room) in [
        (
            Language::En,
            "Cancel",
            "Direct messages",
            "New message",
            "New room",
        ),
        (
            Language::De,
            "Abbrechen",
            "Direktnachrichten",
            "Neue Nachricht",
            "Neuer Raum",
        ),
    ] {
        let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
        ui.choose_language(language);
        settle(&ui, &mut sim);
        let bounds = |sim: &Simulator| {
            let button = sim.find(Role::Button, Some(close)).expect("close");
            sim.app().scene().composited_rect(button)
        };
        click(&ui, &mut sim, Role::Button, "Rust Lang");
        click(&ui, &mut sim, Role::Button, new_room);
        let room = bounds(&sim);
        click(&ui, &mut sim, Role::Button, close);
        click(&ui, &mut sim, Role::Button, direct);
        click(&ui, &mut sim, Role::Button, new_message);
        let dm = bounds(&sim);
        assert_eq!(
            (room.width, room.height),
            (dm.width, dm.height),
            "{language:?}"
        );
    }
}

#[test]
fn space_members_is_offered_only_where_the_server_has_restricted_rooms() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    ui.apply_event(Event::RestrictedOffered(false));
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "New room");
    assert!(!exists(&sim, Role::Radio, "Space members"));
    for name in ["Private", "Public"] {
        assert!(exists(&sim, Role::Radio, name));
    }
    // Private stands in for the default, and Create sends it.
    assert!(checked(&sim, "radio", "Private"));
    type_into(&ui, &mut sim, "Room name", "notes");
    click(&ui, &mut sim, Role::Button, "Create");
    match common::sent(&sink).last() {
        Some(Command::CreateRoom(new)) => assert_eq!(new.access, Access::Private),
        other => panic!("{other:?}"),
    }
    // The server answers late: the radio appears in the open dialog.
    ui.apply_event(Event::RestrictedOffered(true));
    settle(&ui, &mut sim);
    assert!(exists(&sim, Role::Radio, "Space members"));
}
