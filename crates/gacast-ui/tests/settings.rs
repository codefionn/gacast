//! Settings: the vertical tab list, its keyboard and pointer, the tab that is remembered, the
//! narrow list, and what lives on which tab.

mod common;

use common::{click, flatten, mentions, open_tab, serial, settle, start};
use gacast_core::{Command, Event};
use gacast_ui::theme::size;
use gacast_ui::{SettingsTab, Ui, fixtures, names};
use schnellui::UiKey;
use schnellui::a11y::Role;
use schnellui::scene::Point;
use schnellui::testing::Simulator;

fn tab_nodes(sim: &Simulator) -> Vec<(String, bool)> {
    flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.role == "tab")
        .map(|n| {
            (
                n.name.clone().unwrap_or_default(),
                n.state.iter().any(|s| s == "selected"),
            )
        })
        .collect()
}

/// The tab that is selected, from the a11y tree.
fn selected(sim: &Simulator) -> String {
    let on: Vec<String> = tab_nodes(sim)
        .into_iter()
        .filter_map(|(name, on)| on.then_some(name))
        .collect();
    assert_eq!(on.len(), 1, "exactly one tab is selected: {on:?}");
    on[0].clone()
}

fn focused_name(sim: &Simulator) -> Option<String> {
    sim.focused().and_then(|n| n.name)
}

fn focused_role(sim: &Simulator) -> Option<String> {
    sim.focused().map(|n| n.role.to_string())
}

fn press(ui: &Ui, sim: &mut Simulator, key: UiKey<'_>) {
    sim.key(key);
    settle(ui, sim);
}

fn down() -> UiKey<'static> {
    UiKey::Down { shift: false }
}
fn up() -> UiKey<'static> {
    UiKey::Up { shift: false }
}
fn home() -> UiKey<'static> {
    UiKey::Home {
        shift: false,
        ctrl: false,
    }
}
fn end() -> UiKey<'static> {
    UiKey::End {
        shift: false,
        ctrl: false,
    }
}
fn space() -> UiKey<'static> {
    UiKey::Space { shift: false }
}

fn labels() -> Vec<&'static str> {
    SettingsTab::ALL.iter().map(|t| t.label()).collect()
}

#[test]
fn profile_opens_settings_with_a_tab_list_in_order_and_account_selected() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    let tree = sim.tree();
    let nodes = flatten(&tree);
    assert!(
        nodes
            .iter()
            .any(|n| n.role == "tab_list" && n.name.as_deref() == Some(names::settings::TABS)),
        "the tab list has the tab list role"
    );
    let names: Vec<String> = tab_nodes(&sim).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, labels());
    assert_eq!(selected(&sim), "Account");
    assert!(mentions(&sim, "Protected by Secret Service"));
}

#[test]
fn a_mouse_click_on_every_tab_switches_the_page() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_audio());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    for tab in SettingsTab::ALL {
        let id = sim.find(Role::Tab, Some(tab.label())).expect("the tab");
        let rect = sim.app().scene().layout(id).expect("laid out").rect;
        let centre = Point {
            x: rect.x + rect.width / 2.0,
            y: rect.y + rect.height / 2.0,
        };
        sim.click_at(centre);
        settle(&ui, &mut sim);
        assert_eq!(selected(&sim), tab.label(), "a click on {}", tab.label());
        assert_eq!(ui.settings_tab(), tab);
        assert!(mentions(&sim, tab.title()));
    }
}

#[test]
fn up_down_home_end_move_between_tabs_and_enter_or_space_activates() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    sim.focus(Role::Tab, Some("Account")).expect("focus");
    assert_eq!(focused_name(&sim).as_deref(), Some("Account"));

    // Arrows move the focus. The page waits for Enter or Space.
    press(&ui, &mut sim, down());
    assert_eq!(focused_name(&sim).as_deref(), Some("Security"));
    assert_eq!(selected(&sim), "Account");
    press(&ui, &mut sim, down());
    assert_eq!(focused_name(&sim).as_deref(), Some("Notifications"));
    press(&ui, &mut sim, up());
    assert_eq!(focused_name(&sim).as_deref(), Some("Security"));
    press(&ui, &mut sim, end());
    assert_eq!(focused_name(&sim).as_deref(), Some("Licenses"));
    press(&ui, &mut sim, home());
    assert_eq!(focused_name(&sim).as_deref(), Some("General"));

    press(&ui, &mut sim, UiKey::Enter);
    assert_eq!(selected(&sim), "General");
    press(&ui, &mut sim, end());
    press(&ui, &mut sim, UiKey::Enter);
    assert_eq!(selected(&sim), "Licenses");
    assert!(mentions(&sim, names::licenses::LIBRARIES));
    // The list kept the keyboard, so the walk goes on from the tab that was chosen.
    assert_eq!(focused_name(&sim).as_deref(), Some("Licenses"));

    press(&ui, &mut sim, up());
    press(&ui, &mut sim, up());
    press(&ui, &mut sim, up());
    press(&ui, &mut sim, up());
    press(&ui, &mut sim, up());
    assert_eq!(focused_name(&sim).as_deref(), Some("Security"));
    press(&ui, &mut sim, space());
    assert_eq!(selected(&sim), "Security");
    assert!(mentions(&sim, names::trust::SESSIONS));
    assert!(!mentions(&sim, names::licenses::LIBRARIES));
}

#[test]
fn tab_moves_from_the_list_into_the_page() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    sim.focus(Role::Tab, Some("Account")).expect("focus");
    // The four tabs share one stop, so one Tab press leaves the list.
    press(&ui, &mut sim, UiKey::Tab { shift: false });
    let focused = sim.focused().expect("something is focused");
    assert_ne!(focused.role, "tab", "{focused:?}");
}

#[test]
fn the_list_stays_put_while_only_the_page_scrolls() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_audio());
    open_tab(&ui, &mut sim, SettingsTab::Audio);
    let tab_y = |sim: &Simulator| {
        let id = sim
            .find(Role::Tab, Some("Audio and calls"))
            .expect("the tab");
        sim.app().scene().layout(id).expect("laid out").rect.y
    };
    let page = sim
        .find(Role::ScrollView, Some(names::settings::PAGE))
        .expect("the page scrolls");
    let before = tab_y(&sim);
    assert_eq!(sim.app().scene().scroll_offset(page).y, 0.0);
    sim.wheel(
        Point {
            x: size::sidebar() + size::content() / 2.0,
            y: 350.0,
        },
        240.0,
    );
    settle(&ui, &mut sim);
    assert!(
        sim.app().scene().scroll_offset(page).y > 0.0,
        "the page scrolled"
    );
    assert_eq!(tab_y(&sim), before, "the tab list did not move");
}

#[test]
fn the_tab_is_remembered_while_the_app_runs_and_account_opens_after_a_restart() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_audio());
    open_tab(&ui, &mut sim, SettingsTab::Audio);
    assert_eq!(selected(&sim), "Audio and calls");
    click(&ui, &mut sim, Role::Button, names::sidebar::DIRECT_MESSAGES);
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    assert_eq!(selected(&sim), "Audio and calls");
    assert!(mentions(&sim, names::calls::SAVE_SERVER));
}

#[test]
fn a_new_ui_opens_on_account() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_audio());
    assert_eq!(ui.settings_tab(), SettingsTab::Account);
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    assert_eq!(selected(&sim), "Account");
}

#[test]
fn the_trust_banner_verify_opens_security_and_other_links_open_their_tab() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_unverified());
    // Start on another tab: the link must change it.
    ui.select_settings_tab(SettingsTab::Extensions);
    click(&ui, &mut sim, Role::Button, names::trust::VERIFY);
    assert!(ui.with_state(|s| s.selection == gacast_core::Selection::Profile));
    assert_eq!(selected(&sim), "Security");
    assert!(mentions(&sim, names::trust::CARD_TITLE));

    // A link while Settings is open moves the list too.
    ui.open_settings(SettingsTab::Audio);
    settle(&ui, &mut sim);
    assert_eq!(selected(&sim), "Audio and calls");
    assert!(mentions(&sim, names::calls::SAVE_SERVER));
    assert!(!mentions(&sim, names::trust::CARD_TITLE));
}

#[test]
fn the_narrow_list_has_icons_only_with_the_labels_as_names() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    let wide = sim
        .app()
        .scene()
        .layout(
            sim.find(Role::TabList, Some(names::settings::TABS))
                .unwrap(),
        )
        .unwrap()
        .rect
        .width;
    assert!(wide >= size::settings_tabs(), "{wide}");
    assert!(mentions(&sim, "Audio and calls"));

    sim.resize(size::NARROW - 80.0, 700.0);
    settle(&ui, &mut sim);
    // Still four tabs, named by their labels, and only the narrow ones are in the tree.
    let names: Vec<String> = tab_nodes(&sim).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, labels());
    let list = sim
        .app()
        .scene()
        .layout(
            sim.find(Role::TabList, Some(names::settings::TABS))
                .unwrap(),
        )
        .unwrap()
        .rect;
    assert!(
        list.width <= gacast_ui::theme::settings_tabs_words() + 1.0,
        "{list:?}"
    );
    // Each icon has its label under it, so no tooltip is needed. The label is the tab's own,
    // wrapped, not a shorter word for it.
    assert!(
        flatten(&sim.tree())
            .into_iter()
            .any(|n| n.role == "label" && n.name.as_deref() == Some("Audio and calls")),
        "the narrow list paints its labels"
    );
    let id = sim.find(Role::Tab, Some("Security")).unwrap();
    let r = sim.app().scene().layout(id).unwrap().rect;
    let tooltips = |sim: &Simulator| {
        sim.app()
            .scene()
            .paint(id)
            .unwrap()
            .primitives
            .iter()
            .filter(|p| {
                matches!(p, schnellui::scene::Primitive::SolidRect { rect, color, .. }
                    if color.a > 0 && rect.x >= r.x + r.width)
            })
            .count()
    };
    sim.app_mut().update_pointer_proximity(Point {
        x: r.x + r.width * 0.5,
        y: r.y + r.height * 0.5,
    });
    sim.app_mut().frame();
    assert_eq!(tooltips(&sim), 0, "a labelled tab shows no tooltip");

    // A click on the icon still switches the page.
    click(&ui, &mut sim, Role::Tab, "Security");
    assert_eq!(selected(&sim), "Security");

    // And back above the breakpoint the labels return.
    sim.resize(size::NARROW, 700.0);
    settle(&ui, &mut sim);
    assert!(
        sim.app()
            .scene()
            .layout(
                sim.find(Role::TabList, Some(names::settings::TABS))
                    .unwrap()
            )
            .unwrap()
            .rect
            .width
            >= size::settings_tabs()
    );
}

#[test]
fn the_narrow_list_has_the_same_keyboard() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    sim.resize(size::NARROW - 80.0, 700.0);
    settle(&ui, &mut sim);
    sim.focus(Role::Tab, Some("Account")).expect("focus");
    assert_eq!(focused_name(&sim).as_deref(), Some("Account"));

    press(&ui, &mut sim, down());
    assert_eq!(focused_name(&sim).as_deref(), Some("Security"));
    assert_eq!(selected(&sim), "Account");
    press(&ui, &mut sim, down());
    assert_eq!(focused_name(&sim).as_deref(), Some("Notifications"));
    press(&ui, &mut sim, up());
    assert_eq!(focused_name(&sim).as_deref(), Some("Security"));
    press(&ui, &mut sim, end());
    assert_eq!(focused_name(&sim).as_deref(), Some("Licenses"));
    press(&ui, &mut sim, home());
    assert_eq!(focused_name(&sim).as_deref(), Some("General"));

    press(&ui, &mut sim, down());
    press(&ui, &mut sim, down());
    press(&ui, &mut sim, UiKey::Enter);
    assert_eq!(selected(&sim), "Security");
    assert_eq!(
        focused_name(&sim).as_deref(),
        Some("Security"),
        "focus kept"
    );
    press(&ui, &mut sim, end());
    press(&ui, &mut sim, space());
    assert_eq!(selected(&sim), "Licenses");
    assert_eq!(
        focused_name(&sim).as_deref(),
        Some("Licenses"),
        "focus kept"
    );

    // One Tab press leaves the list for the page.
    press(&ui, &mut sim, UiKey::Tab { shift: false });
    let focused = sim.focused().expect("something is focused");
    assert_ne!(focused.role, "tab", "{focused:?}");
}

/// Whether a node is named exactly `what`. A settings label, not the rail's "Homeserver ..." button.
fn shows(sim: &Simulator, what: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .any(|n| n.name.as_deref() == Some(what) || n.value.as_deref() == Some(what))
}

/// What the old Profile page showed, and the tab each part belongs to.
fn homes() -> Vec<(&'static str, SettingsTab)> {
    use SettingsTab::{Account, Audio, Changelog, Extensions, Licenses, Security};
    vec![
        (names::profile::NAME_FIELD, Account),
        ("User ID", Account),
        ("Homeserver", Account),
        (names::profile::SYNC, Account),
        (names::profile::STORAGE, Account),
        (names::profile::SIGN_OUT, Account),
        (names::trust::SESSIONS, Security),
        (names::trust::RECOVERY, Security),
        (names::link::TITLE, Security),
        (names::lock::SWITCH, Security),
        (names::lock::LOCK_NOW, Security),
        (names::calls::MICROPHONE, Audio),
        (names::calls::SPEAKERS, Audio),
        (names::calls::NOISE_SUPPRESSION, Audio),
        (names::calls::ECHO_CANCELLATION, Audio),
        (names::calls::GAIN_CONTROL, Audio),
        (names::calls::DENOISE_DEVICE, Audio),
        (names::calls::CAMERA, Audio),
        (names::calls::CALL_SERVER, Audio),
        (names::extensions::INSTALLED, Extensions),
        (names::extensions::ADD, Extensions),
        (names::changelog::CARD, Changelog),
        (names::licenses::CARD, Licenses),
        (names::licenses::MODEL, Licenses),
        (names::licenses::LIBRARIES, Licenses),
    ]
}

#[test]
fn every_setting_is_on_exactly_one_tab() {
    let _guard = serial();
    let mut core = fixtures::signed_in_with_audio();
    core.apply(Event::QrLoginOffered(true));
    core.apply(Event::SyncModeChanged(gacast_core::SyncMode::Sliding));
    let (ui, mut sim, _sink) = start(core);
    for (what, home) in homes() {
        for tab in SettingsTab::ALL {
            open_tab(&ui, &mut sim, tab);
            let shown = shows(&sim, what);
            assert_eq!(
                shown,
                tab == home,
                "{what:?} on the {} tab (it belongs to {})",
                tab.label(),
                home.label()
            );
        }
    }
    // Each page has its own title.
    for tab in SettingsTab::ALL {
        open_tab(&ui, &mut sim, tab);
        assert!(mentions(&sim, tab.title()), "{}", tab.title());
    }
}

#[test]
fn a_rebuilt_audio_page_leaves_the_keyboard_on_the_device_dropdown() {
    use gacast_core::{GpuDevice, GpuKind};
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_audio());
    open_tab(&ui, &mut sim, SettingsTab::Audio);
    sim.focus(Role::ComboBox, Some(names::calls::MICROPHONE))
        .expect("focus");
    // A GPU shows up: the page is rebuilt under the keyboard.
    ui.apply_event(Event::DenoiseDevices(vec![GpuDevice {
        name: "Intel UHD 770".into(),
        kind: GpuKind::Integrated,
    }]));
    settle(&ui, &mut sim);
    assert_eq!(focused_role(&sim).as_deref(), Some("combo_box"));
    assert_eq!(
        focused_name(&sim).as_deref(),
        Some(names::calls::MICROPHONE)
    );
}

#[test]
fn enter_opens_a_device_dropdown_and_the_keyboard_stays_on_it() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_audio());
    open_tab(&ui, &mut sim, SettingsTab::Audio);
    sim.focus(Role::ComboBox, Some(names::calls::MICROPHONE))
        .expect("focus");
    sink.clear();
    press(&ui, &mut sim, UiKey::Enter);
    assert!(sim.find(Role::ListBoxOption, Some("USB Headset")).is_ok());
    assert_eq!(focused_role(&sim).as_deref(), Some("combo_box"));
    // Opening the list picks nothing.
    assert!(sink.commands().is_empty(), "{:?}", sink.commands());
    // Escape closes it and the keyboard is still on the dropdown.
    press(&ui, &mut sim, UiKey::Escape);
    assert!(sim.find(Role::ListBoxOption, Some("USB Headset")).is_err());
    assert_eq!(
        focused_name(&sim).as_deref(),
        Some(names::calls::MICROPHONE)
    );
}

#[test]
fn arrows_walk_the_noise_device_list_without_picking() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_denoise_device());
    open_tab(&ui, &mut sim, SettingsTab::Audio);
    let automatic = names::calls::denoise_choice("Automatic");
    sim.focus(Role::Radio, Some(&automatic)).expect("focus");
    sink.clear();
    press(&ui, &mut sim, down());
    press(&ui, &mut sim, down());
    press(&ui, &mut sim, up());
    assert_eq!(focused_role(&sim), Some("radio".to_owned()));
    assert!(sink.commands().is_empty(), "{:?}", sink.commands());
    let target = focused_name(&sim).expect("a focused radio");
    press(&ui, &mut sim, space());
    let picks = sink.commands();
    assert_eq!(picks.len(), 1, "{picks:?}");
    assert!(
        matches!(picks[0], Command::SetDenoiseDevice(_)),
        "{picks:?}"
    );
    assert_eq!(focused_name(&sim), Some(target));
}

/// A click on the row that is already checked claims nothing: a later, unrelated audio update
/// leaves the keyboard where the user put it.
#[test]
fn a_pick_that_changes_nothing_does_not_pull_focus_back_later() {
    use gacast_core::{GpuDevice, GpuKind};
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_audio());
    open_tab(&ui, &mut sim, SettingsTab::Audio);
    sink.clear();
    click(&ui, &mut sim, Role::ComboBox, names::calls::MICROPHONE);
    click(&ui, &mut sim, Role::ListBoxOption, "USB Headset");
    assert!(sink.commands().is_empty(), "{:?}", sink.commands());
    sim.focus(Role::TextInput, Some(names::calls::CALL_SERVER))
        .expect("focus the call server field");
    ui.apply_event(Event::DenoiseDevices(vec![GpuDevice {
        name: "Intel UHD 770".into(),
        kind: GpuKind::Integrated,
    }]));
    settle(&ui, &mut sim);
    assert_eq!(focused_role(&sim).as_deref(), Some("text_input"));
    assert_eq!(
        focused_name(&sim).as_deref(),
        Some(names::calls::CALL_SERVER)
    );
}

/// The tooltips of the tab list repeat the labels, so the wide list, which paints them, shows
/// none; the narrow list, which paints icons only, shows them (see the narrow test above).
#[test]
fn the_wide_list_shows_no_tooltip_on_hover() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    let id = sim.find(Role::Tab, Some("Security")).unwrap();
    let r = sim.app().scene().layout(id).unwrap().rect;
    let tooltips = |sim: &Simulator| {
        sim.app()
            .scene()
            .paint(id)
            .unwrap()
            .primitives
            .iter()
            .filter(|p| {
                matches!(p, schnellui::scene::Primitive::SolidRect { rect, color, .. }
                    if color.a > 0 && rect.bottom() <= r.y)
            })
            .count()
    };
    let before = tooltips(&sim);
    sim.app_mut().update_pointer_proximity(Point {
        x: r.x + r.width * 0.5,
        y: r.y + r.height * 0.5,
    });
    sim.app_mut().frame();
    assert_eq!(tooltips(&sim), before, "the wide list paints no tooltip");
}

/// An empty optional section takes no room and adds no gap: the sections that show are one
/// gap apart, and the first one starts at the top of the page column.
#[test]
fn empty_sections_on_the_security_page_add_no_gap() {
    use gacast_ui::theme::space;
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_sessions());
    open_tab(&ui, &mut sim, SettingsTab::Security);
    let scene = sim.app().scene();
    let title = |text: &str| {
        scene
            .preorder()
            .find(|&id| {
                scene
                    .a11y(id)
                    .is_some_and(|a| a.name.as_deref() == Some(text))
                    && scene.layout(id).is_some_and(|l| l.rect.height > 0.0)
            })
            .unwrap_or_else(|| panic!("no {text:?}"))
    };
    // The section of `id`: the child of the lowest node that holds both titles.
    let sessions = title(names::trust::SESSIONS);
    let recovery = title(names::trust::RECOVERY);
    let chain = |id| {
        let mut up = vec![id];
        while let Some(p) = scene.node(*up.last().unwrap()).and_then(|n| n.parent) {
            up.push(p);
        }
        up
    };
    let (a, b) = (chain(sessions), chain(recovery));
    let common = a.iter().position(|x| b.contains(x)).unwrap();
    let parent = a[common];
    let top = a[common - 1];
    let bottom = *b
        .iter()
        .find(|x| scene.node(**x).unwrap().parent == Some(parent))
        .unwrap();
    let rect = |id| scene.layout(id).unwrap().rect;
    // The card and the link section are empty here, so one gap lies between the sessions
    // section and the recovery section.
    let gap = rect(bottom).y - (rect(top).y + rect(top).height);
    assert!((gap - space::m()).abs() < 0.5, "gap {gap}");
    // And the empty card above the sessions takes no room: the sessions section is the first
    // thing on the page that shows, and it starts where the page does.
    let siblings = &scene.node(parent).unwrap().children;
    let at = siblings.iter().position(|&c| c == top).unwrap();
    assert!(
        siblings[..at]
            .iter()
            .all(|&c| !scene.is_effectively_visible(c) || rect(c).height <= 0.0),
        "nothing shows above the sessions"
    );
    let above_gap = rect(top).y - rect(parent).y;
    assert!(above_gap.abs() < 0.5, "gap above {above_gap}");
}

#[test]
fn run_setup_again_on_general_opens_the_wizard_and_close_returns() {
    let _serial = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::General);
    click(&ui, &mut sim, Role::Button, names::settings::RUN_SETUP);
    // The wizard is run again: it stores nothing and starts at Language.
    assert!(sink.commands().is_empty(), "{:?}", sink.commands());
    assert!(mentions(&sim, "Step 1 of 4"));
    ui.with_state(|s| {
        let w = s.setup.expect("the wizard shows");
        assert!(w.again);
    });
    click(&ui, &mut sim, Role::Button, "Next");
    assert!(mentions(&sim, "Step 2 of 4"));
    click(&ui, &mut sim, Role::Button, "Close setup");
    assert!(ui.with_state(|s| s.setup.is_none()));
    assert!(mentions(&sim, "General"));
}
