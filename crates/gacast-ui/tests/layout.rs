//! Layouts: the Appearance list switches the window live, in color and in size, and keeps the
//! keyboard and the scroll position. The choice goes to the app as one command.

mod common;

use common::{button_names, click, flatten, open_tab, serial, settle, start};
use gacast_core::Command;
use gacast_ui::theme::{self, Layout, LayoutId, SizeId};
use gacast_ui::{SettingsTab, fixtures, names};
use schnellui::a11y::Role;
use schnellui::platform::ColorScheme;
use schnellui::scene::Point;

fn checked_radios(sim: &schnellui::testing::Simulator) -> Vec<String> {
    flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.role == "radio" && n.state.iter().any(|s| s == "checked"))
        .filter_map(|n| n.name.clone())
        .collect()
}

/// The scenario builders grew deep view trees, and the test thread's 2 MiB stack is thin for
/// them in a debug build. A test that builds a scenario runs on a thread that has the room.
fn on_big_stack(test: fn()) {
    std::thread::Builder::new()
        .name("layout".to_owned())
        .stack_size(64 * 1024 * 1024)
        .spawn(test)
        .expect("the thread starts")
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

#[test]
fn switching_the_layout_recolors_the_window_and_keeps_the_keyboard() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::General);
    assert_eq!(sim.app().active_theme(), theme::light());
    assert!(checked_radios(&sim).contains(&"Follow the system (Light)".to_owned()));

    sim.focus(Role::Radio, Some("Dark")).expect("focus");
    sink.clear();
    sim.key(schnellui::UiKey::Space { shift: false });
    settle(&ui, &mut sim);
    assert_eq!(sink.commands(), vec![Command::SetLayout("dark".to_owned())]);
    assert_eq!(ui.layout_id(), LayoutId::Dark);
    assert_eq!(sim.app().active_theme(), theme::dark());
    assert_eq!(sim.app().clear_color(), theme::dark().page);
    assert_eq!(
        checked_radios(&sim),
        ["English", "Dark", "Standard", "Last hour"]
    );
    let focused = sim.focused().expect("something has focus");
    assert_eq!(focused.role, "radio", "{focused:?}");
    assert_eq!(focused.name.as_deref(), Some("Dark"));

    // The rail and the tab list were rebuilt too.
    assert!(button_names(&sim).iter().any(|b| b == "Direct messages"));

    // Following the system again hands the choice back to the window's own setting.
    sink.clear();
    click(&ui, &mut sim, Role::Radio, "Follow the system (Light)");
    assert_eq!(
        sink.commands(),
        vec![Command::SetLayout("system".to_owned())]
    );
    assert_eq!(sim.app().active_theme(), theme::light());
    sim.app_mut().apply_color_scheme(ColorScheme::Dark);
    settle(&ui, &mut sim);
    assert_eq!(sim.app().active_theme(), theme::dark());
    // The radio names what the system shows, and a window that follows it keeps up.
    assert!(checked_radios(&sim).contains(&"Follow the system (Dark)".to_owned()));
    // A fixed layout leaves the window alone, and the radio still names what the system shows.
    click(&ui, &mut sim, Role::Radio, "Night");
    assert!(
        sim.find(Role::Radio, Some("Follow the system (Dark)"))
            .is_ok()
    );
    sim.app_mut().apply_color_scheme(ColorScheme::Light);
    settle(&ui, &mut sim);
    assert_eq!(sim.app().active_theme(), theme::night());
    assert!(
        sim.find(Role::Radio, Some("Follow the system (Light)"))
            .is_ok()
    );
    assert!(
        sim.find(Role::Radio, Some("Follow the system (Dark)"))
            .is_err()
    );
}

#[test]
fn choosing_the_layout_in_use_sends_nothing() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::General);
    sink.clear();
    click(&ui, &mut sim, Role::Radio, "Follow the system (Light)");
    assert!(sink.commands().is_empty(), "{:?}", sink.commands());
}

#[test]
fn a_layout_that_only_changes_sizes_rebuilds_the_window_too() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::General);
    let tab_height = |sim: &schnellui::testing::Simulator| {
        let id = sim.find(Role::Tab, Some("Account")).expect("the tab");
        sim.app().scene().layout(id).expect("laid out").rect.height
    };
    let before = tab_height(&sim);
    assert_eq!(before, theme::size::tab());
    sim.focus(Role::Radio, Some("Large")).expect("focus");
    sim.key(schnellui::UiKey::Space { shift: false });
    settle(&ui, &mut sim);
    // Large keeps the colors in use, so the sizes say that the window was rebuilt.
    assert_eq!(
        sim.app().active_theme().page,
        theme::light().page,
        "the colors stay"
    );
    let after = tab_height(&sim);
    assert_eq!(after, Layout::of(LayoutId::Large).size.tab);
    assert!(after > before);
    assert_eq!(sim.focused().and_then(|n| n.name).as_deref(), Some("Large"));
}

#[test]
fn switching_the_layout_keeps_the_scroll_position_of_a_long_page() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_audio());
    open_tab(&ui, &mut sim, SettingsTab::Audio);
    let page = sim
        .find(Role::ScrollView, Some(names::settings::PAGE))
        .expect("the page scrolls");
    sim.wheel(
        Point {
            x: theme::size::sidebar() + theme::size::content() / 2.0,
            y: 350.0,
        },
        240.0,
    );
    settle(&ui, &mut sim);
    let before = sim.app().scene().scroll_offset(page).y;
    assert!(before > 0.0, "the page scrolled");

    ui.choose_layout(LayoutId::Night);
    settle(&ui, &mut sim);
    let page = sim
        .find(Role::ScrollView, Some(names::settings::PAGE))
        .expect("the page, in Night");
    assert_eq!(sim.app().active_theme(), theme::night());
    assert_eq!(sim.app().scene().scroll_offset(page).y, before);
}

/// The theme binding can rebuild the window before `Ui::updates` runs. That rebuild is the one
/// the switch asked for, so a page opened afterwards starts at the top and not where the page
/// was scrolled to before.
#[test]
fn a_page_opened_after_a_layout_switch_starts_at_the_top() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_audio());
    open_tab(&ui, &mut sim, SettingsTab::Audio);
    sim.wheel(
        Point {
            x: theme::size::sidebar() + theme::size::content() / 2.0,
            y: 350.0,
        },
        240.0,
    );
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, names::sidebar::DIRECT_MESSAGES);
    ui.choose_layout(LayoutId::Dark);
    // The frames run the theme binding first; `Ui::updates` finds nothing left to replace.
    sim.frame();
    sim.frame();
    open_tab(&ui, &mut sim, SettingsTab::Audio);
    let page = sim
        .find(Role::ScrollView, Some(names::settings::PAGE))
        .expect("the page");
    assert_eq!(sim.app().active_theme(), theme::dark());
    assert_eq!(sim.app().scene().scroll_offset(page).y, 0.0);
}

/// A plain button grows with the layout: Large makes its label and its height about 1.25 times
/// those in Light, and Compact makes the height smaller.
#[test]
fn a_plain_button_follows_the_layouts_size() {
    let _guard = serial();
    on_big_stack(check_plain_button_size);
}

fn check_plain_button_size() {
    use gacast_ui::Language;
    use gacast_ui::scenario::{Scenario, build_with};
    let height = |layout: LayoutId| {
        let built = build_with(Scenario::HomeNotifications, Language::En, Some(layout))
            .expect("the scenario builds");
        let sim = schnellui::testing::Simulator::new(*built.app);
        let id = sim
            .find(Role::Button, Some("Accept verification"))
            .expect("the Accept button");
        sim.app().scene().layout(id).expect("laid out").rect.height
    };
    let light = height(LayoutId::Light);
    let large = height(LayoutId::Large);
    let compact = height(LayoutId::Compact);
    assert!(
        large / light > 1.15 && large / light < 1.4,
        "{light} -> {large}"
    );
    assert!(compact < light, "{light} -> {compact}");
}

/// The identity banner's heading wraps: in Large and German it is too long for a narrow card, and
/// it used to run out of it.
#[test]
fn the_identity_banner_heading_wraps_inside_the_window_in_large_and_german() {
    let _guard = serial();
    on_big_stack(check_banner_heading_wraps);
}

fn check_banner_heading_wraps() {
    use gacast_ui::Language;
    use gacast_ui::scenario::{Scenario, build_with};
    let mut built = build_with(
        Scenario::RoomIdentityWarning,
        Language::De,
        Some(LayoutId::Large),
    )
    .expect("the scenario builds");
    built.app.resize(760.0, 700.0);
    let ui = built.ui.clone();
    let mut sim = schnellui::testing::Simulator::new(*built.app);
    settle(&ui, &mut sim);
    let id = sim
        .find(Role::Label, Some("Die Identität von Bob hat sich geändert"))
        .expect("the heading");
    let rect = sim.app().scene().composited_rect(id);
    assert!(
        rect.x + rect.width <= 760.0,
        "{rect:?} runs out of the window"
    );
    // Two lines or more: taller than the one line it needs when it fits.
    assert!(
        rect.height > 1.5 * Layout::of(LayoutId::Large).text.body,
        "{rect:?}"
    );
}

/// The platform's first color scheme report arrives while the app mounts. It used to mark the
/// whole window stale, so a fixed layout rebuilt it once more than the system layout does.
#[test]
fn the_first_color_scheme_report_does_not_rebuild_the_window() {
    use gacast_ui::Ui;
    let _guard = serial();
    // How many regions the first update replaces right after the mount, for one layout.
    let pending = |layout: LayoutId| {
        let sink = gacast_ui::RecordingSink::new();
        let ui = Ui::new(fixtures::signed_in_with_spaces(), sink);
        ui.set_language(gacast_ui::Language::En, None);
        ui.set_layout(layout);
        let _app = ui.mount(1100, 700, 1.0);
        match ui.updates() {
            Some(schnellui::WindowUpdate::Subtrees(list)) => list.len(),
            Some(_) => usize::MAX,
            None => 0,
        }
    };
    assert_eq!(pending(LayoutId::Night), pending(LayoutId::System));
    // A later change still reaches the Appearance radio.
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    ui.set_layout(LayoutId::Night);
    settle(&ui, &mut sim);
    open_tab(&ui, &mut sim, SettingsTab::General);
    sim.app_mut().apply_color_scheme(ColorScheme::Dark);
    settle(&ui, &mut sim);
    assert!(
        sim.find(Role::Radio, Some("Follow the system (Dark)"))
            .is_ok()
    );
}

/// A file that cannot be read or does not hold a layout: the Appearance card says why.
#[test]
fn the_appearance_card_shows_why_an_import_failed() {
    use gacast_core::{Event, Message};
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::General);
    ui.apply_event(Event::LayoutFilePicked(Err(Message::with_error(
        "err.external",
        "no such file",
    ))));
    settle(&ui, &mut sim);
    assert!(common::mentions(&sim, "no such file"));
    ui.apply_event(Event::LayoutFilePicked(Ok("not a layout".to_owned())));
    settle(&ui, &mut sim);
    let reason = ui.layout_problem().expect("the file was refused");
    assert!(!reason.is_empty());
    assert!(common::mentions(&sim, &reason));
}

/// The name of the federation switch wraps inside the New room dialog: in Large and German it is
/// too long for one line, and it used to run into the scrollbar.
#[test]
fn the_federation_switch_name_wraps_inside_the_dialog_in_large_and_german() {
    let _guard = serial();
    on_big_stack(check_federation_name_wraps);
}

fn check_federation_name_wraps() {
    use gacast_ui::Language;
    use gacast_ui::scenario::{Scenario, build_with};
    let built = build_with(
        Scenario::NewRoomAdvanced,
        Language::De,
        Some(LayoutId::Large),
    )
    .expect("the scenario builds");
    let ui = built.ui.clone();
    let mut sim = schnellui::testing::Simulator::new(*built.app);
    settle(&ui, &mut sim);
    let name = "Leuten auf anderen Servern den Beitritt erlauben";
    let label = sim.find(Role::Label, Some(name)).expect("the switch name");
    let scene = sim.app().scene();
    let rect = scene.composited_rect(label);
    let dialog = scene.composited_rect(sim.find(Role::Dialog, None).expect("the dialog"));
    // The form's scrollbar stands in the strip at the dialog's right edge: the name ends
    // before it.
    assert!(
        rect.x + rect.width <= dialog.x + dialog.width - theme::size::SCROLLBAR,
        "{rect:?} runs into the edge of {dialog:?}"
    );
    assert!(
        rect.height > 1.5 * Layout::of(LayoutId::Large).text.body,
        "{rect:?} is one line"
    );
}

/// The size and the colors are two choices: Large keeps Dark, and other colors keep Large.
/// Both go to the app in one id, with no size word for Standard.
#[test]
fn the_size_and_the_colors_are_chosen_apart() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::General);
    assert!(checked_radios(&sim).contains(&"Standard".to_owned()));
    click(&ui, &mut sim, Role::Radio, "Dark");
    sink.clear();
    sim.focus(Role::Radio, Some("Large")).expect("focus");
    sim.key(schnellui::UiKey::Space { shift: false });
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands(),
        vec![Command::SetLayout("dark+large".to_owned())]
    );
    assert_eq!(ui.layout_id(), LayoutId::Dark);
    assert_eq!(ui.size(), SizeId::Large);
    assert_eq!(sim.app().active_theme().page, theme::dark().page);
    assert_eq!(ui.layout().text, Layout::of(LayoutId::Large).text);
    let checked = checked_radios(&sim);
    assert!(checked.contains(&"Dark".to_owned()), "{checked:?}");
    assert!(checked.contains(&"Large".to_owned()), "{checked:?}");
    // The keyboard stays on the size just chosen.
    let focused = sim.focused().expect("something has focus");
    assert_eq!(focused.name.as_deref(), Some("Large"));

    sink.clear();
    click(&ui, &mut sim, Role::Radio, "Night");
    assert_eq!(
        sink.commands(),
        vec![Command::SetLayout("night+large".to_owned())]
    );
    assert_eq!(ui.size(), SizeId::Large);
    sink.clear();
    click(&ui, &mut sim, Role::Radio, "Standard");
    assert_eq!(
        sink.commands(),
        vec![Command::SetLayout("night".to_owned())]
    );
    assert_eq!(ui.layout_id(), LayoutId::Night);
    assert_eq!(ui.layout(), Layout::of(LayoutId::Night));
}

/// A stored `large` or `compact` is from before the size was a choice of its own: it opens
/// in the light colors at that size, as it did.
#[test]
fn a_stored_size_from_before_opens_light_at_that_size() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    ui.set_layout_code("compact");
    open_tab(&ui, &mut sim, SettingsTab::General);
    assert_eq!(ui.layout_id(), LayoutId::Light);
    assert_eq!(ui.size(), SizeId::Compact);
    assert_eq!(
        ui.layout(),
        Layout::of(LayoutId::Light).sized(SizeId::Compact)
    );
    let checked = checked_radios(&sim);
    assert!(checked.contains(&"Light".to_owned()), "{checked:?}");
    assert!(checked.contains(&"Compact".to_owned()), "{checked:?}");
    ui.set_layout_code("high-contrast+large");
    assert_eq!(ui.layout_id(), LayoutId::HighContrast);
    assert_eq!(ui.size(), SizeId::Large);
}
