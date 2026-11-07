//! Browse rooms: the list of a space's children.

mod common;

use common::{click, serial, settle, start};
use gacast_core::{Event, SpaceChild};
use gacast_ui::{fixtures, names};
use schnellui::a11y::Role;
use schnellui::scene::Point;
use schnellui::testing::Simulator;

fn children(from: usize, count: usize) -> Vec<SpaceChild> {
    (from..from + count)
        .map(|i| SpaceChild {
            id: fixtures::room_id(&format!("child{i}")),
            name: Some(format!("Child {i}")),
            alias: None,
            topic: Some("A topic.".to_owned()),
            members: 3,
            is_space: false,
            suggested: false,
            joined: false,
            via: vec!["synapse.test".to_owned()],
        })
        .collect()
}

fn page(
    ui: &gacast_ui::Ui,
    sim: &mut Simulator,
    from: Option<&str>,
    rooms: Vec<SpaceChild>,
    next: Option<&str>,
) {
    ui.apply_event(Event::HierarchyPage {
        space: fixtures::room_id("rust"),
        from: from.map(str::to_owned),
        rooms,
        next: next.map(str::to_owned),
        links: std::collections::BTreeMap::new(),
        error: None,
    });
    settle(ui, sim);
}

#[test]
fn a_new_page_keeps_the_scroll_position() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, names::hierarchy::BROWSE);
    page(&ui, &mut sim, None, children(0, 40), Some("p2"));
    let list = sim
        .find(Role::ScrollView, Some(names::hierarchy::LIST))
        .expect("the rows scroll");
    let r = sim.app().scene().layout(list).expect("laid out").rect;
    sim.wheel(
        Point {
            x: r.x + r.width / 2.0,
            y: r.y + r.height / 2.0,
        },
        300.0,
    );
    settle(&ui, &mut sim);
    let before = sim.app().scene().scroll_offset(list).y;
    assert!(before > 0.0, "the list scrolled");

    click(&ui, &mut sim, Role::Button, names::hierarchy::MORE);
    page(&ui, &mut sim, Some("p2"), children(40, 20), None);
    let list = sim
        .find(Role::ScrollView, Some(names::hierarchy::LIST))
        .expect("the rows, after the page");
    assert_eq!(sim.app().scene().scroll_offset(list).y, before);
}

#[test]
fn try_again_asks_for_the_failed_first_page() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, names::hierarchy::BROWSE);
    ui.apply_event(Event::HierarchyPage {
        space: fixtures::room_id("rust"),
        from: None,
        rooms: Vec::new(),
        next: None,
        links: std::collections::BTreeMap::new(),
        error: Some(gacast_core::Message::new("err.bad_credentials")),
    });
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, names::hierarchy::RETRY);
    assert_eq!(
        sink.commands().last(),
        Some(&gacast_core::Command::HierarchyPage {
            space: fixtures::room_id("rust"),
            from: None,
        })
    );
    assert!(ui.with_state(|s| s.hierarchy.pending()));
}
