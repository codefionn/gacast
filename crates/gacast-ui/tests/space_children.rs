//! Adding rooms to a space and removing them in the UI: the header button and the row menu
//! show only with the power to change the space, ticks and the confirm send one command.

mod common;

use common::{button_names, click, flatten, serial, settle, start};
use gacast_core::{Command, Event, ListDiff, Space};
use gacast_ui::fixtures;
use gacast_ui::names::space_children as names;
use schnellui::a11y::Role;
use schnellui::accesskit_action::Action;
use schnellui::testing::Simulator;

fn menu_items(sim: &Simulator) -> Vec<String> {
    flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.role == "menu_item")
        .filter_map(|n| n.name.clone())
        .collect()
}

fn open_menu(ui: &gacast_ui::Ui, sim: &mut Simulator, row: &str) {
    sim.action(Action::ShowContextMenu, Role::Button, Some(row), None)
        .unwrap();
    settle(ui, sim);
}

#[test]
fn without_power_neither_action_shows() {
    let _guard = serial();
    let mut core = fixtures::signed_in_with_homeserver_rooms();
    core.apply(Event::SpacesChanged(ListDiff::Reset(
        fixtures::spaces()
            .into_iter()
            .map(|s| Space {
                can_add_children: false,
                can_invite: false,
                ..s
            })
            .collect(),
    )));
    let (ui, mut sim, _) = start(core);
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    assert!(!button_names(&sim).iter().any(|n| n == names::ADD_EXISTING));
    open_menu(&ui, &mut sim, "general");
    assert!(!menu_items(&sim).iter().any(|n| n == names::REMOVE));
}

#[test]
fn ticked_rooms_go_out_in_one_command() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_homeserver_rooms());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, names::ADD_EXISTING);
    click(&ui, &mut sim, Role::CheckBox, "Lobby");
    click(&ui, &mut sim, Role::CheckBox, "off-topic");
    click(&ui, &mut sim, Role::CheckBox, "off-topic");
    sink.clear();
    click(&ui, &mut sim, Role::Button, names::ADD);
    assert_eq!(
        sink.commands(),
        vec![Command::AddToSpace {
            space: fixtures::room_id("rust"),
            rooms: vec![fixtures::room_id("lobby")],
        }]
    );
}

#[test]
fn the_row_menu_removes_a_room_after_the_confirm() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    open_menu(&ui, &mut sim, "general");
    click(&ui, &mut sim, Role::MenuItem, names::REMOVE);
    sink.clear();
    click(&ui, &mut sim, Role::Button, names::REMOVE);
    assert_eq!(
        sink.commands(),
        vec![Command::RemoveFromSpace {
            space: fixtures::room_id("rust"),
            room: fixtures::room_id("general"),
        }]
    );
}
