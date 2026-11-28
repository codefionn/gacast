//! The main pane while a server or a space is open and no room is: its spaces and rooms.

mod common;

use common::{click, flatten, serial, settle, start};
use gacast_core::Selection;
use gacast_ui::fixtures;
use schnellui::a11y::Role;
use schnellui::scene::Point;
use schnellui::testing::Simulator;

/// The names of the buttons of the overview page named `page`, in its order.
fn offered(sim: &Simulator, page: &str) -> Vec<String> {
    let tree = sim.tree();
    let Some(pane) = flatten(&tree)
        .into_iter()
        .find(|n| n.role.contains("scroll") && n.name.as_deref() == Some(page))
    else {
        return Vec::new();
    };
    let mut names = Vec::new();
    let mut todo = vec![pane];
    while let Some(node) = todo.pop() {
        if node.role == "button"
            && let Some(name) = &node.name
        {
            names.push(name.clone());
        }
        todo.extend(node.children.iter().rev());
    }
    names
}

/// Clicks the last button named `name`: the one in the main pane, which comes after the list
/// column's.
fn click_last(sim: &mut Simulator, name: &str) {
    let scene = sim.app().scene();
    let rect = scene
        .preorder()
        .filter(|id| {
            scene.a11y(*id).is_some_and(|a| {
                Role::from_u16(a.role) == Role::Button && a.name.as_deref() == Some(name)
            })
        })
        .last()
        .and_then(|id| scene.layout(id))
        .unwrap_or_else(|| panic!("no button {name:?}"))
        .rect;
    assert!(sim.click_at(Point {
        x: rect.x + rect.width / 2.0,
        y: rect.y + rect.height / 2.0,
    }));
}

/// Where the window folds the room list away, the page is the only place with the spaces
/// and rooms, so it lists them.
#[test]
fn an_open_server_offers_its_spaces_and_rooms_in_the_main_pane() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_homeserver_rooms());
    sim.resize(700.0, 700.0);
    settle(&ui, &mut sim);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_rooms_button(),
    );
    assert_eq!(
        offered(&sim, "Rooms of synapse.test"),
        [
            "Rust Lang",
            "Book Club",
            "Matrix HQ",
            "Gardeners",
            "Lobby",
            "off-topic"
        ]
    );

    // A space opens its own page, with its rooms.
    click_last(&mut sim, "Book Club");
    settle(&ui, &mut sim);
    assert_eq!(
        ui.with_state(|s| s.selection.clone()),
        Selection::Space(fixtures::room_id("books"))
    );
    assert_eq!(offered(&sim, "Rooms of Book Club"), ["this-months-book"]);

    // A room opens from the page, and the page gives way to it.
    click_last(&mut sim, "this-months-book");
    settle(&ui, &mut sim);
    assert_eq!(
        ui.with_state(|s| s.selection.clone()),
        Selection::Room(fixtures::room_id("reading"))
    );
    assert!(offered(&sim, "Rooms of Book Club").is_empty());
}

/// With the room list beside it, the page does not list the same rooms again: it says where
/// they are and offers the rooms of the space the user is not in yet.
#[test]
fn beside_the_list_the_page_points_to_it_and_browses_the_space() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    sim.resize(1100.0, 700.0);
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    settle(&ui, &mut sim);
    assert!(common::mentions(
        &sim,
        "The rooms you are in are listed on the left."
    ));
    let offered = offered(&sim, "Rooms of Rust Lang");
    assert!(
        !offered.iter().any(|name| name == "general"),
        "the page lists the rooms again: {offered:?}"
    );
    click(&ui, &mut sim, Role::Button, "Browse rooms in this space");
    settle(&ui, &mut sim);
    assert!(matches!(
        ui.with_state(|s| s.selection.clone()),
        Selection::Browse(_)
    ));
}

/// A homeserver with no space and no room keeps the welcome, which says how to start.
#[test]
fn an_empty_server_keeps_the_welcome() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_empty());
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_rooms_button(),
    );
    assert!(common::mentions(&sim, "Welcome to gacast"));
}
