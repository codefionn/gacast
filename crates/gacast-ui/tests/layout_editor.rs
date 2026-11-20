//! The layout editor: Customize opens it on a copy, the preview follows every edit, Cancel asks
//! when something changed, Save writes the layout, and the page works by pointer and keyboard.
//! Export and import go to the app as commands and come back as events.

mod common;

use common::{click, flatten, open_tab, serial, settle, start};
use gacast_core::{Command, Event, Message};
use gacast_ui::layouts::{self, Group};
use gacast_ui::{LayoutChoice, SettingsTab, Ui, fixtures};
use schnellui::a11y::Role;
use schnellui::scene::Rect;
use schnellui::testing::Simulator;
use schnellui::{Shortcut, UiKey};

fn editor() -> (Ui, Simulator, gacast_ui::RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::General);
    click(&ui, &mut sim, Role::Button, "Customize");
    (ui, sim, sink)
}

/// Cancel in the bar under the page. The preview shows a dialog with a Cancel of its own,
/// which comes first in the tree, so the name alone does not find the bar's button.
fn cancel(ui: &Ui, sim: &mut Simulator) {
    ui.editor_cancel();
    settle(ui, sim);
}

fn rect(sim: &Simulator, role: Role, name: &str) -> Rect {
    let id = sim
        .find(role, Some(name))
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    sim.app().scene().layout(id).expect("layout").rect
}

fn names(sim: &Simulator, role: &str) -> Vec<String> {
    flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.role == role)
        .filter_map(|n| n.name.clone())
        .collect()
}

#[test]
fn customize_opens_the_editor_on_a_copy_that_is_not_in_the_list_yet() {
    let _guard = serial();
    let (ui, sim, sink) = editor();
    assert!(ui.editing());
    assert!(names(&sim, "button").contains(&"Undo".to_owned()));
    assert!(names(&sim, "button").contains(&"Reset to Light".to_owned()));
    assert_eq!(
        ui.editor_draft().map(|d| d.name),
        Some("Light (custom)".to_owned())
    );
    assert!(ui.custom_layouts().is_empty());
    assert!(sink.commands().is_empty());
}

#[test]
fn the_preview_follows_edits_and_the_window_stays_as_it_is() {
    let _guard = serial();
    let (ui, mut sim, _sink) = editor();
    let before = rect(&sim, Role::Button, "Join");
    let rail_before = rect(&sim, Role::Button, "Direct messages");
    let theme_before = sim.app().active_theme();
    ui.editor_set_type_scale(2.0);
    ui.editor_set_number(Group::Size, "field", 60.0);
    settle(&ui, &mut sim);
    let after = rect(&sim, Role::Button, "Join");
    assert!(after.width > before.width, "{before:?} {after:?}");
    // The layout in use is not the one edited: the window is untouched.
    assert_eq!(rect(&sim, Role::Button, "Direct messages"), rail_before);
    assert_eq!(sim.app().active_theme(), theme_before);
    // The value beside the slider says the number.
    assert_eq!(ui.editor_draft().map(|d| d.layout.text.body), Some(28.0));
}

#[test]
fn cancel_asks_only_when_something_changed() {
    let _guard = serial();
    let (ui, mut sim, _sink) = editor();
    cancel(&ui, &mut sim);
    assert!(!ui.editing(), "nothing changed, so nothing is asked");

    click(&ui, &mut sim, Role::Button, "Customize");
    ui.editor_set_color("accent", layouts::parse_hex("#0b7a75").unwrap());
    settle(&ui, &mut sim);
    cancel(&ui, &mut sim);
    assert!(ui.editing());
    assert!(names(&sim, "button").contains(&"Keep editing".to_owned()));
    click(&ui, &mut sim, Role::Button, "Keep editing");
    assert!(ui.editing());
    assert!(!names(&sim, "button").contains(&"Keep editing".to_owned()));
    click(&ui, &mut sim, Role::Button, "Go back");
    click(&ui, &mut sim, Role::Button, "Discard changes");
    assert!(!ui.editing());
    assert!(ui.custom_layouts().is_empty());
    assert!(names(&sim, "button").contains(&"Customize".to_owned()));
}

#[test]
fn save_writes_the_layout_selects_it_and_tells_the_app() {
    let _guard = serial();
    let (ui, mut sim, sink) = editor();
    common::type_into(&ui, &mut sim, "Layout name", "Teal");
    click(&ui, &mut sim, Role::Button, "Use #1a7f4b for Accent");
    click(&ui, &mut sim, Role::Button, "Save");
    assert!(!ui.editing());
    let list = ui.custom_layouts();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "Teal");
    assert_eq!(ui.layout_choice(), LayoutChoice::Custom(list[0].id.clone()));
    assert_eq!(
        sink.commands(),
        vec![
            Command::SetLayouts(layouts::list_to_json(&list)),
            Command::SetLayout(format!("custom:{}", list[0].id)),
        ]
    );
    // The window runs under the saved colors, and the list has the radio.
    assert_eq!(sim.app().active_theme(), list[0].layout.theme(false));
    assert!(names(&sim, "radio").contains(&"Teal".to_owned()));
    assert!(names(&sim, "button").contains(&"Edit Teal".to_owned()));
}

#[test]
fn editing_the_layout_in_use_changes_the_whole_window() {
    let _guard = serial();
    let (ui, mut sim, _sink) = editor();
    click(&ui, &mut sim, Role::Button, "Save");
    click(&ui, &mut sim, Role::Button, "Edit Light (custom)");
    assert!(ui.editing());
    let teal = layouts::parse_hex("#0b7a75").unwrap();
    ui.editor_set_color("accent", teal);
    settle(&ui, &mut sim);
    assert_eq!(sim.app().active_theme().accent, teal);
    // Cancel gives the saved colors back.
    cancel(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Discard changes");
    assert_ne!(sim.app().active_theme().accent, teal);
}

#[test]
fn undo_and_redo_by_button_and_by_shortcut() {
    let _guard = serial();
    let (ui, mut sim, _sink) = editor();
    let start_draft = ui.editor_draft().unwrap();
    ui.editor_set_color("accent", layouts::parse_hex("#0b7a75").unwrap());
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Undo");
    assert_eq!(ui.editor_draft().unwrap(), start_draft);
    click(&ui, &mut sim, Role::Button, "Redo");
    assert_ne!(ui.editor_draft().unwrap(), start_draft);
    assert!(
        sim.app_mut()
            .dispatch_shortcut(Shortcut::new('z', true, false, false))
    );
    settle(&ui, &mut sim);
    assert_eq!(ui.editor_draft().unwrap(), start_draft);
    assert!(
        sim.app_mut()
            .dispatch_shortcut(Shortcut::new('z', true, true, false))
    );
    settle(&ui, &mut sim);
    assert_ne!(ui.editor_draft().unwrap(), start_draft);
    // Reset puts the source back, and one undo brings the edit back.
    click(&ui, &mut sim, Role::Button, "Reset to Light");
    assert_eq!(ui.editor_draft().unwrap().layout, start_draft.layout);
    click(&ui, &mut sim, Role::Button, "Undo");
    assert_ne!(ui.editor_draft().unwrap().layout, start_draft.layout);
}

/// The Drop changes question covers the page, so Ctrl+Z does not change the draft under it.
#[test]
fn undo_shortcuts_leave_the_draft_alone_while_a_question_is_open() {
    let _guard = serial();
    let (ui, mut sim, _sink) = editor();
    let start_draft = ui.editor_draft().unwrap();
    ui.editor_set_color("accent", layouts::parse_hex("#0b7a75").unwrap());
    settle(&ui, &mut sim);
    let edited = ui.editor_draft().unwrap();
    cancel(&ui, &mut sim);
    assert!(names(&sim, "button").contains(&"Keep editing".to_owned()));
    assert!(!ui.editor_page_showing());
    assert!(
        !sim.app_mut()
            .dispatch_shortcut(Shortcut::new('z', true, false, false))
    );
    settle(&ui, &mut sim);
    assert_eq!(ui.editor_draft().unwrap(), edited);
    // With the question answered, the shortcut works again.
    click(&ui, &mut sim, Role::Button, "Keep editing");
    assert!(
        sim.app_mut()
            .dispatch_shortcut(Shortcut::new('z', true, false, false))
    );
    settle(&ui, &mut sim);
    assert_eq!(ui.editor_draft().unwrap(), start_draft);
}

#[test]
fn the_hex_field_and_the_keyboard_set_values() {
    let _guard = serial();
    let (ui, mut sim, _sink) = editor();
    common::type_into(&ui, &mut sim, "Accent hex", "#112233");
    assert_eq!(
        ui.editor_draft().map(|d| layouts::hex(
            layouts::color_token("accent")
                .map(|t| (t.get)(&d.layout))
                .unwrap()
        )),
        Some("#112233".to_owned())
    );
    // A half-typed color changes nothing.
    common::type_into(&ui, &mut sim, "Text hex", "#12");
    let text = ui
        .editor_draft()
        .map(|d| layouts::color_token("text").map(|t| (t.get)(&d.layout)));
    assert_ne!(text, Some(layouts::parse_hex("#112200")));

    // A slider moves with the arrow keys and stays inside its range.
    let (min, max) = layouts::range(Group::Space, "l").unwrap();
    sim.focus(Role::Slider, Some("Large gap"))
        .expect("focus the slider");
    let start_value = ui.editor_draft().unwrap().layout.space.l;
    sim.key(schnellui::UiKey::Right {
        shift: false,
        ctrl: false,
    });
    settle(&ui, &mut sim);
    let moved = ui.editor_draft().unwrap().layout.space.l;
    assert!(
        moved > start_value && moved <= max && moved >= min,
        "{start_value} -> {moved}"
    );
}

/// Tab walks the page in reading order: the header buttons, the presets, each color row (its
/// button, then its hex field), and on to the sliders, which the arrow keys then move.
#[test]
fn tab_walks_the_editor_in_reading_order_and_reaches_the_sliders() {
    let _guard = serial();
    let (ui, mut sim, _sink) = editor();
    // Two edits and one undo, so Undo and Redo are both live.
    ui.editor_set_color("accent", layouts::parse_hex("#0b7a75").unwrap());
    ui.editor_set_color("positive", layouts::parse_hex("#146c43").unwrap());
    settle(&ui, &mut sim);
    ui.editor_undo();
    settle(&ui, &mut sim);
    sim.focus(Role::Button, Some("Go back"))
        .expect("the first control");
    let mut stops: Vec<(String, String)> = vec![("button".into(), "Go back".into())];
    let mut slider = None;
    for _ in 0..300 {
        sim.key(UiKey::Tab { shift: false });
        settle(&ui, &mut sim);
        let node = sim.focused().expect("something has the keyboard");
        let at = (node.role.clone(), node.name.clone().unwrap_or_default());
        if at.0 == "slider" {
            slider = Some(at.1.clone());
            stops.push(at);
            break;
        }
        stops.push(at);
    }
    let names: Vec<&str> = stops.iter().map(|(_, n)| n.as_str()).collect();
    assert_eq!(
        &names[..8],
        [
            "Go back",
            "Settings",
            "General",
            "Close settings",
            "Layout name",
            "Undo",
            "Redo",
            "Reset to Light"
        ],
        "{names:?}"
    );
    let at = |name: &str| {
        names
            .iter()
            .position(|n| *n == name)
            .unwrap_or_else(|| panic!("{name} is not a tab stop: {names:?}"))
    };
    assert!(at("Reset to Light") < at("Page") && at("Page") < at("Page hex"));
    // Cancel and Save stand in the bar under the page, after everything that scrolls: the
    // walk ends at the first slider and does not meet them.
    assert!(!names.contains(&"Cancel") && !names.contains(&"Save"));
    assert!(at("Page hex") < at("Surface") && at("Surface") < at("Surface hex"));
    assert!(
        names.iter().any(|n| n.starts_with("Use #")),
        "the presets are tab stops"
    );
    // The first slider takes the arrow keys.
    let slider = slider.expect("Tab reaches a slider");
    let before = sim.focused().and_then(|n| n.value);
    sim.key(UiKey::Right {
        shift: false,
        ctrl: false,
    });
    settle(&ui, &mut sim);
    let node = sim.focused().expect("the slider keeps the keyboard");
    assert_eq!(node.name.as_deref(), Some(slider.as_str()));
    assert_ne!(node.value, before);
}

#[test]
fn text_under_the_hard_floor_cannot_be_saved_and_a_warning_shows_under_four_and_a_half() {
    let _guard = serial();
    let (ui, mut sim, _sink) = editor();
    ui.editor_set_color("text_muted", layouts::parse_hex("#5f6480").unwrap());
    settle(&ui, &mut sim);
    assert!(ui.editor_can_save());
    assert!(common::mentions(&sim, "Hard to read."));
    assert!(!common::mentions(&sim, "Cannot be saved."));
    ui.editor_set_color("text", layouts::parse_hex("#fefefe").unwrap());
    settle(&ui, &mut sim);
    assert!(!ui.editor_can_save());
    assert!(common::mentions(&sim, "Cannot be saved."));
}

/// German writes the ratio with a comma, the same as the "4,5:1" of the text around it, and
/// names the ground without putting it in a case that does not fit.
#[test]
fn the_german_contrast_line_uses_a_comma_and_a_ground_in_the_nominative() {
    let _guard = serial();
    let (ui, mut sim, _sink) = editor();
    ui.set_language(gacast_ui::Language::De, None);
    ui.editor_set_color("text_muted", layouts::parse_hex("#5f6480").unwrap());
    settle(&ui, &mut sim);
    // About 3,5 on the selection, its worst ground: under the warning floor, over the hard one.
    assert!(
        common::mentions(&sim, "Kontrast 3,") || common::mentions(&sim, "Kontrast 4,"),
        "a ratio with a comma"
    );
    assert!(!common::mentions(&sim, "Kontrast 3.") && !common::mentions(&sim, "Kontrast 4."));
    assert!(common::mentions(&sim, "Schwer lesbar."));
    assert!(!common::mentions(&sim, "auf Gedämpfte"));
}

#[test]
fn delete_asks_and_removes_the_layout() {
    let _guard = serial();
    let (ui, mut sim, sink) = editor();
    click(&ui, &mut sim, Role::Button, "Save");
    sink.clear();
    click(&ui, &mut sim, Role::Button, "Delete Light (custom)");
    assert_eq!(ui.custom_layouts().len(), 1, "asked first");
    click(&ui, &mut sim, Role::Button, "Keep");
    assert_eq!(ui.custom_layouts().len(), 1);
    click(&ui, &mut sim, Role::Button, "Delete Light (custom)");
    click(&ui, &mut sim, Role::Button, "Delete");
    assert!(ui.custom_layouts().is_empty());
    // The layout in use was deleted: back to following the system.
    assert_eq!(
        ui.layout_choice(),
        LayoutChoice::Builtin(gacast_ui::LayoutId::System)
    );
    assert!(
        sink.commands()
            .contains(&Command::SetLayout("system".to_owned()))
    );
}

#[test]
fn export_sends_the_file_and_the_card_shows_where_it_went() {
    let _guard = serial();
    let (ui, mut sim, sink) = editor();
    click(&ui, &mut sim, Role::Button, "Save");
    sink.clear();
    click(&ui, &mut sim, Role::Button, "Export Light (custom)");
    let commands = sink.commands();
    let [Command::ExportLayout { name, json }] = commands.as_slice() else {
        panic!("{commands:?}");
    };
    assert_eq!(name, "Light _custom_");
    assert!(layouts::from_json(json).is_ok());
    ui.apply_event(Event::LayoutExported(Ok(
        "/home/alice/Downloads/x.gacast-layout.json".into(),
    )));
    settle(&ui, &mut sim);
    assert!(common::mentions(
        &sim,
        "/home/alice/Downloads/x.gacast-layout.json"
    ));
    click(&ui, &mut sim, Role::Button, "Copy path");
    assert!(common::mentions(&sim, "Copied."));
    ui.apply_event(Event::LayoutExported(Err(Message::new(
        "app.export_too_many",
    )
    .with("dir", "/d"))));
    settle(&ui, &mut sim);
    assert!(common::mentions(&sim, "Too many files"));
}

#[test]
fn import_validates_the_whole_file_first_and_a_refusal_changes_nothing() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::General);
    click(&ui, &mut sim, Role::Button, "Import layout");
    assert!(matches!(
        sink.commands().as_slice(),
        [Command::ImportLayout { .. }]
    ));
    sink.clear();

    let (layout, dark) = layouts::copy_of(gacast_ui::LayoutId::Night, false);
    let custom = layouts::CustomLayout {
        id: layouts::new_id(),
        name: "Night".into(),
        dark,
        layout,
    };
    let good = layouts::to_json(&custom);
    for (what, text, words) in [
        (
            "version",
            good.replace("\"gacast_layout\": 1", "\"gacast_layout\": 2"),
            "newer version of gacast (version 2)",
        ),
        ("not json", "{".to_owned(), "not valid JSON"),
        (
            "range",
            good.replace("\"xl\": 24.0", "\"xl\": 400.0"),
            "must be between",
        ),
        (
            "token",
            good.replace("\"accent\"", "\"accentt\""),
            "no value for colors.accent",
        ),
    ] {
        ui.apply_event(Event::LayoutFilePicked(Ok(text)));
        settle(&ui, &mut sim);
        assert!(common::mentions(&sim, words), "{what}");
        assert!(ui.custom_layouts().is_empty(), "{what}");
        assert!(sink.commands().is_empty(), "{what}");
    }
    // A text color on its ground at 1.8 to 1 is named with its ratio.
    let pale = good.replace(
        &layouts::hex(
            layouts::color_token("text")
                .map(|t| (t.get)(&custom.layout))
                .unwrap(),
        ),
        "#2a2218",
    );
    ui.apply_event(Event::LayoutFilePicked(Ok(pale)));
    settle(&ui, &mut sim);
    assert!(common::mentions(&sim, "unreadable"));
    assert!(ui.custom_layouts().is_empty());

    // A good file becomes a layout, and the name clash gets a number.
    ui.apply_event(Event::LayoutFilePicked(Ok(good.clone())));
    settle(&ui, &mut sim);
    ui.apply_event(Event::LayoutFilePicked(Ok(good)));
    settle(&ui, &mut sim);
    let names_now: Vec<_> = ui.custom_layouts().into_iter().map(|c| c.name).collect();
    assert_eq!(names_now, ["Night (2)", "Night (3)"]);
    assert!(matches!(
        sink.commands().last(),
        Some(Command::SetLayouts(_))
    ));
    // Importing does not switch layouts.
    assert_eq!(
        ui.layout_choice(),
        LayoutChoice::Builtin(gacast_ui::LayoutId::System)
    );
}

#[test]
fn a_file_that_could_not_be_read_says_why() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::General);
    ui.apply_event(Event::LayoutFilePicked(Err(Message::new(
        "app.layout_too_big",
    )
    .with("path", "/tmp/a.json"))));
    settle(&ui, &mut sim);
    assert!(common::mentions(&sim, "too large"));
}

#[test]
fn sliders_of_the_layout_in_use_change_the_whole_window() {
    let _guard = serial();
    let (ui, mut sim, _sink) = editor();
    click(&ui, &mut sim, Role::Button, "Save");
    click(&ui, &mut sim, Role::Button, "Edit Light (custom)");
    assert!(ui.editing());
    let save_before = rect(&sim, Role::Button, "Save");
    let shape_before = sim.app().active_theme().shape;
    ui.editor_set_number(Group::Radius, "roundness", 4.0);
    ui.editor_set_type_scale(2.0);
    ui.editor_set_number(Group::Size, "field", 60.0);
    // A drag in progress: the slider is not replaced, so the window has not followed yet.
    settle(&ui, &mut sim);
    assert_eq!(sim.app().active_theme().shape, shape_before);
    assert_eq!(rect(&sim, Role::Button, "Save"), save_before);
    // Once the slider has rested, the next frame (which the app's ticker asks for while
    // slider_edit_pending holds) brings the whole window along, with no input.
    assert!(ui.slider_edit_pending());
    std::thread::sleep(std::time::Duration::from_millis(450));
    settle(&ui, &mut sim);
    assert!(!ui.slider_edit_pending());
    assert_ne!(sim.app().active_theme().shape, shape_before);
    assert_ne!(rect(&sim, Role::Button, "Save"), save_before);
    // Cancel gives the saved layout back to the whole window.
    cancel(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Discard changes");
    settle(&ui, &mut sim);
    assert_eq!(sim.app().active_theme().shape, shape_before);
}

#[test]
fn ctrl_z_is_left_to_the_text_field_while_the_editor_is_closed() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    assert!(!ui.editing());
    sim.focus(Role::MultilineTextInput, Some("Message"))
        .expect("composer");
    sim.type_text("hello");
    assert!(
        !sim.app_mut()
            .dispatch_shortcut(Shortcut::new('z', true, false, false))
    );
    // The chord then reaches the field as its own undo.
    sim.key(schnellui::UiKey::Undo);
    let value = flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "multiline_text_input" && n.name.as_deref() == Some("Message"))
        .and_then(|n| n.value.clone())
        .unwrap_or_default();
    assert_eq!(value, "");
    assert!(
        !sim.app_mut()
            .dispatch_shortcut(Shortcut::new('z', true, true, false))
    );
}

#[test]
fn ctrl_z_is_left_to_the_text_field_after_leaving_the_open_editor() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::General);
    click(&ui, &mut sim, Role::Button, "Customize");
    assert!(ui.editing());
    assert!(ui.editor_page_showing());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    assert!(ui.editing());
    assert!(!ui.editor_page_showing());
    sim.focus(Role::MultilineTextInput, Some("Message"))
        .expect("composer");
    sim.type_text("hello");
    assert!(
        !sim.app_mut()
            .dispatch_shortcut(Shortcut::new('z', true, false, false))
    );
    sim.key(schnellui::UiKey::Undo);
    let value = flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "multiline_text_input" && n.name.as_deref() == Some("Message"))
        .and_then(|n| n.value.clone())
        .unwrap_or_default();
    assert_eq!(value, "");
}

#[test]
fn a_slider_drag_of_the_layout_in_use_never_replaces_the_slider() {
    let _guard = serial();
    let (ui, mut sim, _sink) = editor();
    click(&ui, &mut sim, Role::Button, "Save");
    click(&ui, &mut sim, Role::Button, "Edit Light (custom)");
    let slider = sim.find(Role::Slider, Some("Large gap")).expect("a slider");
    for step in [30.0, 40.0, 50.0, 60.0] {
        ui.editor_set_number(Group::Size, "field", step);
        settle(&ui, &mut sim);
        assert_eq!(
            sim.find(Role::Slider, Some("Large gap")).ok(),
            Some(slider),
            "the slider keeps its widget at {step}"
        );
    }
    assert_eq!(ui.editor_draft().map(|d| d.layout.size.field), Some(60.0));
}

/// The Type scale sets the per-size fields. When the edited layout is not in use, nothing else
/// rebuilds the page, so their thumbs must follow once the scale slider has rested.
#[test]
fn the_per_size_fields_follow_the_type_scale_of_a_layout_not_in_use() {
    let _guard = serial();
    let (ui, mut sim, _sink) = editor();
    let value = |sim: &Simulator| {
        let tree = sim.tree();
        flatten(&tree)
            .into_iter()
            .find(|n| n.role == "text_input" && n.name.as_deref() == Some("Display"))
            .and_then(|n| n.value.clone())
            .expect("the Display field")
    };
    assert!(!ui.slider_edit_pending());
    let before = value(&sim);
    let scale = sim.find(Role::Slider, Some("Text scale")).expect("scale");
    ui.editor_set_type_scale(1.5);
    settle(&ui, &mut sim);
    // The scale slider is not replaced while it moves.
    assert_eq!(sim.find(Role::Slider, Some("Text scale")).ok(), Some(scale));
    assert!(ui.slider_edit_pending());
    std::thread::sleep(std::time::Duration::from_millis(450));
    settle(&ui, &mut sim);
    assert!(!ui.slider_edit_pending());
    assert_ne!(value(&sim), before);
}

/// The per-size values are number fields: they take the comma, clamp into the range and keep
/// the keyboard while the user types.
#[test]
fn a_per_size_value_is_a_number_field_that_clamps() {
    let _guard = serial();
    let (ui, mut sim, _sink) = editor();
    let find = |sim: &Simulator| {
        let tree = sim.tree();
        flatten(&tree)
            .into_iter()
            .find(|n| n.role == "text_input" && n.name.as_deref() == Some("Display"))
            .expect("the Display field")
            .value
            .clone()
    };
    assert!(find(&sim).is_some());
    let (_, max) = layouts::range(Group::Type, "display").expect("range");
    common::type_into(&ui, &mut sim, "Display", "9999");
    let shown = ui.editor_draft().expect("draft");
    let got = layouts::number(&shown.layout, Group::Type, "display");
    assert_eq!(got, Some(max));
    assert_eq!(layouts::parse_number("1,5"), Some(1.5));
    assert_eq!(layouts::parse_number("x"), None);
}

/// A refused number reads with the comma in German, and the readout of a slider does too.
#[test]
fn numbers_in_the_editor_and_in_a_refusal_take_the_comma_in_german() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::General);
    ui.set_language(gacast_ui::Language::De, None);
    settle(&ui, &mut sim);
    assert_eq!(ui.number(0.9), "0,9");
    assert_eq!(ui.number(14.0), "14");
    let (layout, dark) = layouts::copy_of(gacast_ui::LayoutId::Light, false);
    let custom = layouts::CustomLayout {
        id: layouts::new_id(),
        name: "Hell".into(),
        dark,
        layout,
    };
    let good = layouts::to_json(&custom);
    assert!(good.contains("\"density\": 1.0"), "{good}");
    let bad = good.replace("\"density\": 1.0", "\"density\": 3.0");
    ui.apply_event(Event::LayoutFilePicked(Ok(bad)));
    settle(&ui, &mut sim);
    assert!(common::mentions(&sim, "0,5"));
    assert!(common::mentions(&sim, "1,5"));
    assert!(!common::mentions(&sim, "0.5"));
}
