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
    // So small a window gives the room the list's place.
    let (_, right) = pane(width);
    let left = size::sidebar() + theme::space::l();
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
    // The tabs and the page stand together in the middle of the pane right of the rail: as
    // much room left of the tabs as right of the page's scrollbar strips.
    let group = theme::settings_group();
    let group_left = size::sidebar() + (width - size::sidebar() - group) / 2.0;
    assert!(
        (tabs.x - group_left).abs() <= 1.0,
        "{tabs:?} should start at {group_left}"
    );
    let column_right = group_left + group - size::SCROLLBAR - size::GUTTER;
    assert!(
        (close.x + close.width - column_right).abs() <= 1.0,
        "{close:?} should end at {column_right}"
    );
}

/// A side panel that takes the room list's place leaves a way back to the list in view: the
/// room's header gets the button that shows it, and the button opens the list again.
#[test]
fn a_panel_that_folds_the_list_leaves_the_show_list_button() {
    let _guard = serial();
    let (ui, mut sim) = open_help(1100.0, 700.0);
    assert!(
        sim.find(Role::Button, Some("Show rooms")).is_err(),
        "the list shows beside the room"
    );
    click(&ui, &mut sim, Role::Button, names::search::BUTTON);
    assert!(
        sim.find(Role::Button, Some("Filter rooms")).is_err()
            || sim.find(Role::TextInput, Some("Filter rooms")).is_err(),
        "the search panel takes the list's place at 1100"
    );
    click(&ui, &mut sim, Role::Button, "Show rooms");
    assert!(
        sim.find(Role::TextInput, Some("Filter rooms")).is_ok(),
        "Show rooms brings the list back"
    );
}

/// In a wide window the side panel takes the width the room's column does not need, up to
/// `theme::dock_most`, and the room keeps its whole column.
#[test]
fn a_wide_window_gives_the_side_panel_the_spare_width() {
    let _guard = serial();
    assert_eq!(theme::dock_for(1100.0), size::dock());
    assert_eq!(theme::dock_for(2560.0), theme::dock_most());
    let width = 1600.0;
    let spare = width - size::sidebar() - size::room_list() - theme::room_whole();
    assert!((theme::dock_for(width) - spare).abs() < 0.5);
}
