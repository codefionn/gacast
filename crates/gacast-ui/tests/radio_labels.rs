//! Radio lists: a click on a row's label or detail selects it, and the label is not a tab stop.

mod common;

use common::{open_tab, serial, settle, start};
use gacast_core::Command;
use gacast_ui::{SettingsTab, fixtures, names};
use schnellui::UiKey;
use schnellui::a11y::{ActionFlags, Role};
use schnellui::scene::Point;
use schnellui::testing::Simulator;

/// The centre of the text node that reads `text`, from the scene.
fn centre_of_text(sim: &Simulator, text: &str) -> Point {
    let id = sim
        .app()
        .scene()
        .preorder()
        .find(|&id| {
            sim.app().scene().a11y(id).is_some_and(|a| {
                Role::from_u16(a.role) == Role::Label && a.name.as_deref() == Some(text)
            })
        })
        .unwrap_or_else(|| panic!("no text {text:?}"));
    let r = sim.app().scene().layout(id).unwrap().rect;
    Point {
        x: r.x + r.width / 2.0,
        y: r.y + r.height / 2.0,
    }
}

#[test]
fn a_click_on_a_label_or_a_detail_selects_its_radio() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_denoise_device());
    open_tab(&ui, &mut sim, SettingsTab::Audio);
    // Tall enough that every row is on screen.
    sim.resize(1100.0, 1600.0);
    settle(&ui, &mut sim);

    // A click on the label of the row that is checked sends nothing.
    sink.clear();
    let at = centre_of_text(&sim, "Intel UHD 770");
    sim.click_at(at);
    settle(&ui, &mut sim);
    assert!(sink.commands().is_empty(), "{:?}", sink.commands());

    // The label of a row that is not checked.
    sink.clear();
    let at = centre_of_text(&sim, "CPU");
    assert!(sim.click_at(at), "the label is a pointer target");
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands(),
        vec![Command::SetDenoiseDevice(gacast_core::DenoiseDevice::Cpu)]
    );

    // The detail of a GPU row.
    sink.clear();
    let at = centre_of_text(&sim, "(dedicated GPU)");
    assert!(sim.click_at(at), "the detail is a pointer target");
    settle(&ui, &mut sim);
    let picks = sink.commands();
    assert_eq!(picks.len(), 1, "{picks:?}");
    assert!(
        matches!(&picks[0], Command::SetDenoiseDevice(_)),
        "{picks:?}"
    );
}

#[test]
fn the_labels_are_not_tab_stops() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_audio());
    open_tab(&ui, &mut sim, SettingsTab::Audio);
    // No label can take focus.
    let scene = sim.app().scene();
    for id in scene.preorder() {
        let Some(a) = scene.a11y(id) else { continue };
        if Role::from_u16(a.role) == Role::Label {
            assert!(
                !ActionFlags(a.actions).contains(ActionFlags::FOCUS),
                "label {:?} takes focus",
                a.name
            );
        }
    }
    // One stop per radio group: Tab from a radio leaves the whole list.
    let usb = names::calls::denoise_choice("Automatic");
    let built_in = names::calls::denoise_choice("CPU");
    sim.focus(Role::Radio, Some(&usb)).expect("focus");
    sim.key(UiKey::Tab { shift: false });
    settle(&ui, &mut sim);
    let now = sim.focused().expect("focus moved on");
    assert_ne!(now.name.as_deref(), Some(built_in.as_str()), "{now:?}");
    assert_ne!(now.role, "label", "{now:?}");
}
