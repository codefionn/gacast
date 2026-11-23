//! The welcome pane: what shows while no room is open.

mod common;

use common::{serial, settle, start};
use gacast_ui::fixtures;
use schnellui::a11y::Role;
use schnellui::scene::Rect;
use schnellui::testing::Simulator;

/// The welcome lines the pane draws: the heading and the muted status texts under it.
fn welcome_lines(sim: &Simulator) -> Vec<(String, Rect)> {
    const LINES: [&str; 5] = [
        "Welcome to gacast",
        "No chat open",
        "Select a room",
        "Select a chat",
        "Nothing here yet",
    ];
    let scene = sim.app().scene();
    let mut out = Vec::new();
    for id in scene.preorder() {
        let Some(a) = scene.a11y(id) else {
            continue;
        };
        let text = a.value.clone().or(a.name.clone()).unwrap_or_default();
        if LINES.iter().any(|line| text.contains(line)) {
            out.push((text, scene.layout(id).unwrap().rect));
        }
    }
    out
}

/// The welcome text is one centered block inside the pane. It never reaches over the
/// room list beside it, whatever the window size: the bounded column fits the pane.
#[test]
fn the_welcome_text_stays_inside_the_pane() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    for (width, height) in [(828.0, 1024.0), (1100.0, 700.0), (640.0, 700.0)] {
        sim.resize(width, height);
        settle(&ui, &mut sim);
        let list = sim.find(Role::ScrollView, Some("Rooms")).unwrap();
        let list = sim.app().scene().layout(list).unwrap().rect;
        let lines = welcome_lines(&sim);
        assert!(!lines.is_empty(), "{width}: the welcome pane is up");
        for (text, r) in &lines {
            assert!(
                r.x >= list.x + list.width - 0.5,
                "{width}: {text:?} {r:?} reaches over the list {list:?}"
            );
            assert!(
                r.x + r.width <= width + 0.5,
                "{width}: {text:?} {r:?} runs past the window"
            );
        }
        // The heading sits centered over the muted lines, not apart from them. With chats in
        // the list it is the quiet one.
        let heading = lines
            .iter()
            .find(|(text, _)| text.contains("No chat open"))
            .expect("the heading is up");
        let body = lines
            .iter()
            .find(|(text, _)| !text.contains("No chat open"))
            .expect("the line under the heading is up");
        let centers = (heading.1.x + heading.1.width / 2.0) - (body.1.x + body.1.width / 2.0);
        assert!(centers.abs() < 1.0, "{width}: {heading:?} and {body:?}");
    }
}

/// With nothing to pick, the three ways to get a room are buttons of one width: the filled
/// one and two outlined ones under it.
#[test]
fn the_three_actions_have_one_width() {
    let _guard = serial();
    let (_ui, sim, _sink) = start(fixtures::signed_in_empty());
    let width = |name: &str| {
        let id = sim.find(Role::Button, Some(name)).expect(name);
        sim.app().scene().layout(id).unwrap().rect.width
    };
    let primary = width("Browse public rooms");
    assert!((width("Join or create a space") - primary).abs() < 1.0);
    assert!((width("Start a direct message") - primary).abs() < 1.0);
}

/// With chats in the list the pane does not welcome the user again: it asks for a pick and
/// offers one way to a new chat.
#[test]
fn a_list_with_chats_gets_the_quiet_pane() {
    let _guard = serial();
    let (_ui, sim, _sink) = start(fixtures::signed_in_with_spaces());
    assert!(!common::mentions(&sim, "Welcome to gacast"));
    assert!(common::mentions(&sim, "No chat open"));
    assert!(
        sim.find(Role::Button, Some("Start a direct message"))
            .is_ok()
    );
    assert!(
        sim.find(Role::Button, Some("Join or create a space"))
            .is_err()
    );
}
