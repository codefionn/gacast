//! Window sizes: in a wide window the room and Settings keep a column that reads, in the
//! middle of the pane, and in the smallest window nothing runs past its edge.

mod common;

use common::{click, open_tab, serial, settle, start};
use gacast_core::{Event, ListDiff};
use gacast_ui::theme::{self, size};
use gacast_ui::{SettingsTab, fixtures, names};
use schnellui::a11y::Role;
use schnellui::scene::Rect;
use schnellui::testing::Simulator;

fn rect(sim: &Simulator, role: Role, name: &str) -> Rect {
    let id = sim
        .find(role, Some(name))
        .unwrap_or_else(|e| panic!("{role:?} {name:?}: {e}"));
    sim.app().scene().layout(id).expect("laid out").rect
}

fn open_help(width: f32, height: f32) -> (gacast_ui::Ui, Simulator) {
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    sim.resize(width, height);
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(fixtures::reaction_messages()),
    });
    settle(&ui, &mut sim);
    (ui, sim)
}

/// The pane right of the room list, less its padding and the strip of the scrollbar.
fn pane(width: f32) -> (f32, f32) {
    let left = size::sidebar() + size::room_list() + theme::space::l();
    let right = width - theme::space::l() - size::GUTTER;
    (left, right)
}

#[test]
fn a_wide_window_keeps_the_room_in_a_column_in_the_middle() {
    let _guard = serial();
    let width = 1920.0;
    let (_ui, sim) = open_help(width, 1080.0);
    let field = rect(&sim, Role::MultilineTextInput, names::composer::INPUT);
    let (left, right) = pane(width);
    assert!(field.width <= size::reading(), "{field:?}");
    // The column stands in the middle: as much room at both sides of it.
    let column_left = (left + right - size::reading()) / 2.0;
    let column_right = column_left + size::reading();
    assert!(
        field.x >= column_left,
        "{field:?} starts left of {column_left}"
    );
    assert!(
        field.x + field.width <= column_right,
        "{field:?} ends right of {column_right}"
    );
    // The bar over the room ends where the column ends.
    let menu = rect(&sim, Role::Button, "Room options");
    assert!(
        menu.x + menu.width <= column_right + 1.0,
        "{menu:?} ends right of {column_right}"
    );
}

#[test]
fn the_smallest_window_keeps_the_room_inside_it() {
    let _guard = serial();
    let (width, height) = theme::window_min();
    let (_ui, sim) = open_help(width, height);
    let field = rect(&sim, Role::MultilineTextInput, names::composer::INPUT);
    let (left, right) = pane(width);
    assert!(field.x >= left, "{field:?}");
    assert!(field.x + field.width <= right, "{field:?}");
}

#[test]
fn a_wide_window_keeps_settings_in_a_column_in_the_middle() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    let width = 1920.0;
    sim.resize(width, 1080.0);
    settle(&ui, &mut sim);
    open_tab(&ui, &mut sim, SettingsTab::General);
    let close = rect(&sim, Role::Button, names::settings::CLOSE);
    let tabs = rect(&sim, Role::TabList, names::settings::TABS);
    // The page right of the tabs, less the pane's padding and the strips of the scrollbar.
    let left = tabs.x + tabs.width + theme::space::l();
    let right = width - theme::space::l() - size::SCROLLBAR - size::GUTTER;
    let column_right = (left + right + size::reading()) / 2.0;
    assert!(
        (close.x + close.width - column_right).abs() <= 1.0,
        "{close:?} should end at {column_right}"
    );
}
