//! Settings navigation: Back and Forward step through the tabs and pages that were opened, and
//! the breadcrumb above the page names where the user is and leads back up.

mod common;

use common::{button_names, click, flatten, open_tab, serial, settle, start};
use gacast_ui::names::extensions as ext;
use gacast_ui::names::settings::{BACK, CLOSE, FORWARD, ROOT};
use gacast_ui::{
    Crumb, NavPlace, RoomListContext, SettingsPlace, SettingsTab, Ui, fixtures, names,
};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;
use schnellui::{Navigation, Shortcut, UiKey};

fn disabled(sim: &Simulator, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "button" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no button {name}"))
        .state
        .iter()
        .any(|s| s == "disabled")
}

/// The labels of the breadcrumb, with whether each is a button.
fn crumbs(ui: &Ui) -> Vec<(String, bool)> {
    ui.settings_crumbs()
        .into_iter()
        .map(|c: Crumb| (c.label, c.target.is_some()))
        .collect()
}

fn selected_tab(sim: &Simulator) -> String {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "tab" && n.state.iter().any(|s| s == "selected"))
        .and_then(|n| n.name.clone())
        .expect("a selected tab")
}

fn has_label(sim: &Simulator, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .any(|n| n.role == "label" && n.name.as_deref() == Some(name))
}

#[test]
fn settings_opened_from_dms_can_step_back_to_dms_and_has_no_forward() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    assert!(!ui.can_back());
    assert!(!ui.can_forward());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    assert!(!disabled(&sim, BACK));
    assert!(disabled(&sim, FORWARD));
    assert!(ui.can_back());
    assert!(!ui.can_forward());
    assert_eq!(
        crumbs(&ui),
        [("Settings".to_owned(), true), ("Account".to_owned(), false)]
    );
    // The last crumb is the page's title, and the page has no second one: Account is named
    // once more than a tab that does not show.
    let labels = |name: &str| {
        flatten(&sim.tree())
            .into_iter()
            .filter(|n| n.role == "label" && n.name.as_deref() == Some(name))
            .count()
    };
    assert_eq!(labels("Account"), labels("Licenses") + 1);
}

#[test]
fn back_and_forward_step_through_the_tabs_that_were_opened() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    click(&ui, &mut sim, Role::Tab, "Security");
    click(&ui, &mut sim, Role::Tab, "Licenses");
    assert!(!disabled(&sim, BACK));
    assert!(disabled(&sim, FORWARD));

    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(ui.settings_tab(), SettingsTab::Security);
    assert_eq!(selected_tab(&sim), "Security");
    assert!(has_label(&sim, "Security"));
    assert!(!disabled(&sim, FORWARD));

    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(ui.settings_tab(), SettingsTab::Account);
    assert!(
        !disabled(&sim, BACK),
        "Direct messages lies before Settings"
    );

    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(ui.nav_place(), NavPlace::Dms);
    assert!(
        disabled(&sim, BACK),
        "the first place has nothing before it"
    );

    click(&ui, &mut sim, Role::Button, FORWARD);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Settings(SettingsPlace::Tab(SettingsTab::Account))
    );
    click(&ui, &mut sim, Role::Button, FORWARD);
    click(&ui, &mut sim, Role::Button, FORWARD);
    assert_eq!(ui.settings_tab(), SettingsTab::Licenses);
    assert_eq!(selected_tab(&sim), "Licenses");
    assert!(disabled(&sim, FORWARD));
}

#[test]
fn the_mouse_back_and_forward_buttons_step_like_the_arrows() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    // At the start of history the buttons have nowhere to go.
    assert!(!sim.app_mut().dispatch_navigation(Navigation::Back));

    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    click(&ui, &mut sim, Role::Tab, "Security");
    assert!(!sim.app_mut().dispatch_navigation(Navigation::Forward));
    assert!(sim.app_mut().dispatch_navigation(Navigation::Back));
    settle(&ui, &mut sim);
    assert_eq!(ui.settings_tab(), SettingsTab::Account);
    assert_eq!(selected_tab(&sim), "Account");
    assert!(sim.app_mut().dispatch_navigation(Navigation::Back));
    settle(&ui, &mut sim);
    assert_eq!(ui.nav_place(), NavPlace::Dms);
    assert!(
        !sim.app_mut().dispatch_navigation(Navigation::Back),
        "the first place has nothing before it"
    );

    assert!(sim.app_mut().dispatch_navigation(Navigation::Forward));
    settle(&ui, &mut sim);
    assert_eq!(ui.settings_tab(), SettingsTab::Account);
    assert!(sim.app_mut().dispatch_navigation(Navigation::Forward));
    settle(&ui, &mut sim);
    assert_eq!(ui.settings_tab(), SettingsTab::Security);
    assert_eq!(selected_tab(&sim), "Security");
}

#[test]
fn a_new_tab_after_going_back_drops_the_way_forward() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    click(&ui, &mut sim, Role::Tab, "Security");
    click(&ui, &mut sim, Role::Tab, "Licenses");
    click(&ui, &mut sim, Role::Button, BACK);
    assert!(ui.can_settings_forward());

    click(&ui, &mut sim, Role::Tab, "General");
    assert!(!ui.can_settings_forward());
    assert!(disabled(&sim, FORWARD));
    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(ui.settings_tab(), SettingsTab::Security);
    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(ui.settings_tab(), SettingsTab::Account);
}

#[test]
fn selecting_the_tab_that_shows_is_no_step() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    click(&ui, &mut sim, Role::Tab, "Account");
    // Clicking the already-selected tab adds no duplicate step: one Back leaves Settings.
    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(ui.nav_place(), NavPlace::Dms);
    assert!(!ui.can_back());
}

#[test]
fn the_settings_crumb_leads_to_the_first_tab_and_stays_a_link_there() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    click(&ui, &mut sim, Role::Tab, "Security");
    click(&ui, &mut sim, Role::Button, ROOT);
    assert_eq!(ui.settings_tab(), SettingsTab::General);
    assert_eq!(selected_tab(&sim), "General");
    assert_eq!(
        crumbs(&ui),
        [("Settings".to_owned(), true), ("General".to_owned(), false)]
    );
    assert!(button_names(&sim).iter().any(|n| n == ROOT));
    // The crumb was a step.
    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(ui.settings_tab(), SettingsTab::Security);
}

#[test]
fn an_extension_panel_has_three_crumbs_and_each_leads_up() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_counter());
    open_tab(&ui, &mut sim, SettingsTab::Extensions);
    click(&ui, &mut sim, Role::Button, &ext::open_panel("Counter"));
    assert_eq!(
        ui.settings_place(),
        SettingsPlace::Panel(fixtures::COUNTER_ID.into())
    );
    assert_eq!(
        crumbs(&ui),
        [
            ("Settings".to_owned(), true),
            ("Extensions".to_owned(), true),
            ("Counter".to_owned(), false)
        ]
    );
    assert!(!button_names(&sim).iter().any(|n| n == "Back to Settings"));

    // The tab's crumb returns to the tab.
    click(&ui, &mut sim, Role::Button, ext::TITLE);
    assert!(!ui.extension_panel_is_open());
    assert_eq!(selected_tab(&sim), "Extensions");

    // Back opens the panel again, and Forward leaves it the way the crumb did.
    click(&ui, &mut sim, Role::Button, BACK);
    assert!(ui.extension_panel_is_open());
    assert!(common::mentions(&sim, "Count: 2"));
    click(&ui, &mut sim, Role::Button, FORWARD);
    assert!(!ui.extension_panel_is_open());

    // The Settings crumb of the panel leads to the first tab.
    click(&ui, &mut sim, Role::Button, BACK);
    click(&ui, &mut sim, Role::Button, ROOT);
    assert!(!ui.extension_panel_is_open());
    assert_eq!(ui.settings_tab(), SettingsTab::General);
}

#[test]
fn back_from_a_panel_returns_to_the_tab_and_forward_reopens_it() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_counter());
    open_tab(&ui, &mut sim, SettingsTab::Extensions);
    click(&ui, &mut sim, Role::Button, &ext::open_panel("Counter"));
    click(&ui, &mut sim, Role::Button, BACK);
    assert!(!ui.extension_panel_is_open());
    assert_eq!(ui.settings_tab(), SettingsTab::Extensions);
    click(&ui, &mut sim, Role::Button, FORWARD);
    assert!(ui.extension_panel_is_open());
    assert!(disabled(&sim, FORWARD));
}

#[test]
fn a_panel_that_is_gone_is_skipped() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_counter());
    open_tab(&ui, &mut sim, SettingsTab::Extensions);
    click(&ui, &mut sim, Role::Button, &ext::open_panel("Counter"));
    click(&ui, &mut sim, Role::Button, BACK);
    ui.apply_event(gacast_core::Event::PanelChanged {
        id: fixtures::COUNTER_ID.into(),
        panel: None,
    });
    settle(&ui, &mut sim);
    ui.settings_forward();
    settle(&ui, &mut sim);
    assert!(!ui.extension_panel_is_open());
    assert!(!ui.can_settings_forward());
    assert!(disabled(&sim, FORWARD), "the bar follows");
}

#[test]
fn leaving_settings_keeps_the_unified_history() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    click(&ui, &mut sim, Role::Tab, "Security");
    click(&ui, &mut sim, Role::Button, names::sidebar::EXPLORE);
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    assert_eq!(ui.settings_tab(), SettingsTab::Security, "the tab is kept");
    assert!(!disabled(&sim, BACK));
    assert!(disabled(&sim, FORWARD));
    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(ui.nav_place(), NavPlace::Explore);
    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Settings(SettingsPlace::Tab(SettingsTab::Security))
    );
}

#[test]
fn the_layout_editor_is_a_crumb_and_back_leaves_it() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::General);
    click(&ui, &mut sim, Role::Button, "Customize");
    assert!(ui.editing());
    assert_eq!(
        crumbs(&ui),
        [
            ("Settings".to_owned(), true),
            ("General".to_owned(), true),
            ("Edit layout".to_owned(), false)
        ]
    );
    assert!(has_label(&sim, "Edit layout"));
    click(&ui, &mut sim, Role::Button, BACK);
    assert!(!ui.editing());
    assert_eq!(ui.settings_tab(), SettingsTab::General);
    assert!(button_names(&sim).iter().any(|n| n == "Customize"));

    // The General crumb leaves it too.
    click(&ui, &mut sim, Role::Button, "Customize");
    click(&ui, &mut sim, Role::Button, "General");
    assert!(!ui.editing());
}

#[test]
fn the_keyboard_stays_on_back_and_moves_to_forward_at_the_first_place() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    click(&ui, &mut sim, Role::Tab, "Security");
    click(&ui, &mut sim, Role::Tab, "Licenses");
    sim.focus(Role::Button, Some(BACK)).expect("Back");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(ui.settings_tab(), SettingsTab::Security);
    assert_eq!(sim.focused().and_then(|n| n.name).as_deref(), Some(BACK));
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(ui.settings_tab(), SettingsTab::Account);
    assert_eq!(sim.focused().and_then(|n| n.name).as_deref(), Some(BACK));
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(ui.nav_place(), NavPlace::Dms);
    // Back is disabled now, so the keyboard goes to the button that undoes the step.
    assert_eq!(sim.focused().and_then(|n| n.name).as_deref(), Some(FORWARD));
}

#[test]
fn a_link_to_another_tab_from_inside_settings_is_a_step() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    ui.open_settings(SettingsTab::Audio);
    settle(&ui, &mut sim);
    assert_eq!(ui.settings_tab(), SettingsTab::Audio);
    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(ui.settings_tab(), SettingsTab::Account);
}

/// Close, at the right end of the breadcrumb bar, leaves Settings for what showed before.
#[test]
fn close_goes_back_to_what_showed_before_settings() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    ui.dispatch(gacast_core::Command::SelectHomeserver);
    settle(&ui, &mut sim);
    let before = ui.with_state(|s| s.selection.clone());
    assert_eq!(before, gacast_core::Selection::Homeserver);
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    click(&ui, &mut sim, Role::Tab, "Security");
    assert_eq!(
        ui.with_state(|s| s.selection.clone()),
        gacast_core::Selection::Profile
    );
    click(&ui, &mut sim, Role::Button, CLOSE);
    assert_eq!(ui.with_state(|s| s.selection.clone()), before);
    assert!(!button_names(&sim).iter().any(|n| n == CLOSE));
    // Re-opening Settings still allows stepping back to the homeserver.
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    assert!(!disabled(&sim, BACK));
}

/// Escape leaves Settings like Close, and with nothing remembered the direct messages show.
#[test]
fn escape_leaves_settings() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    let before = ui.with_state(|s| s.selection.clone());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    sim.key(UiKey::Escape);
    settle(&ui, &mut sim);
    assert_eq!(ui.with_state(|s| s.selection.clone()), before);
    // Outside Settings the key leaves the selection alone.
    sim.key(UiKey::Escape);
    settle(&ui, &mut sim);
    assert_eq!(ui.with_state(|s| s.selection.clone()), before);
}

/// The tab list stays beside an extension's panel, with Extensions selected, and a tab picked
/// there leaves the panel for that tab's page.
#[test]
fn the_tab_list_stays_beside_a_panel_and_a_tab_leaves_it() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_counter());
    open_tab(&ui, &mut sim, SettingsTab::Extensions);
    click(&ui, &mut sim, Role::Button, &ext::open_panel("Counter"));
    assert!(ui.extension_panel_is_open());
    assert_eq!(selected_tab(&sim), "Extensions");
    click(&ui, &mut sim, Role::Tab, "Security");
    assert!(!ui.extension_panel_is_open());
    assert_eq!(ui.settings_tab(), SettingsTab::Security);
    assert_eq!(selected_tab(&sim), "Security");
}

/// The library list of Licenses: every group is closed until its row is clicked, and the
/// filter over the list shows the groups and libraries whose name matches, open.
#[test]
fn the_library_list_opens_a_group_on_a_click_and_the_filter_shows_what_matches() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    click(&ui, &mut sim, Role::Tab, "Licenses");
    let groups = gacast_ui::licenses::groups();
    let (first, last) = (&groups[0], groups.last().expect("a group"));
    let member = first.members[0].member_name();
    let other = last.members[0].member_name();
    assert!(!common::mentions(&sim, &member), "the groups start closed");

    // A click opens the group and leaves the keyboard on its row. A second click closes it.
    click(&ui, &mut sim, Role::Button, &first.license);
    assert!(common::mentions(&sim, &member));
    assert!(!common::mentions(&sim, &other));
    assert_eq!(
        sim.focused().and_then(|n| n.name),
        Some(first.license.clone())
    );
    click(&ui, &mut sim, Role::Button, &first.license);
    assert!(!common::mentions(&sim, &member));

    // The filter finds a library by a part of its name, whatever the case, and shows only
    // the groups that hold a match.
    let typed = last.members[0].name.to_uppercase();
    sim.focus(Role::TextInput, Some(names::licenses::FILTER))
        .expect("the filter field");
    common::type_into(&ui, &mut sim, names::licenses::FILTER, &typed);
    assert!(common::mentions(&sim, &other));
    assert_eq!(
        sim.focused().and_then(|n| n.name).as_deref(),
        Some(names::licenses::FILTER),
        "typing leaves the keyboard in the field"
    );
    common::type_into(
        &ui,
        &mut sim,
        names::licenses::FILTER,
        "no such library, surely",
    );
    assert!(common::mentions(&sim, names::licenses::NO_MATCH));
    assert!(!common::mentions(&sim, &other));

    // A license's name matches too, and shows all of its libraries.
    common::type_into(&ui, &mut sim, names::licenses::FILTER, &first.license);
    assert!(common::mentions(&sim, &member));
}

#[test]
fn the_echo_setup_is_a_page_under_audio_and_calls() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_echo_profile());
    open_tab(&ui, &mut sim, SettingsTab::Audio);
    let audio = ui.tab_label(SettingsTab::Audio);
    click(&ui, &mut sim, Role::Button, names::echo::OPEN);
    assert_eq!(ui.settings_place(), SettingsPlace::EchoSetup);
    assert_eq!(
        crumbs(&ui),
        [
            ("Settings".to_owned(), true),
            (audio.clone(), true),
            ("Echo setup".to_owned(), false),
        ]
    );
    // The tab stays selected: the page is part of it.
    assert_eq!(selected_tab(&sim), audio);
    assert!(button_names(&sim).iter().any(|n| n == names::echo::START));
    assert!(button_names(&sim).iter().any(|n| n == names::echo::REMOVE));

    // The profiles of other setups are listed too, and each one goes on its own.
    let built_in = names::echo::remove_other("Built-in Microphone", "Built-in Speakers");
    let headset = names::echo::remove_other("USB Headset", "USB Headset");
    assert!(button_names(&sim).contains(&built_in));
    assert!(button_names(&sim).contains(&headset));
    // The first click arms the bin, the second removes.
    click(&ui, &mut sim, Role::Button, &headset);
    assert!(
        !sink
            .commands()
            .iter()
            .any(|c| matches!(c, gacast_core::Command::RemoveEchoProfile { .. })),
        "one click does not remove yet"
    );
    click(&ui, &mut sim, Role::Button, &headset);
    assert!(
        sink.commands()
            .contains(&gacast_core::Command::RemoveEchoProfile {
                input: "USB Headset".to_owned(),
                output: "USB Headset".to_owned(),
            })
    );
    assert!(!button_names(&sim).contains(&headset));
    assert!(button_names(&sim).contains(&built_in));

    // Back leads to the tab's own page, Forward back down.
    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(ui.settings_place(), SettingsPlace::Tab(SettingsTab::Audio));
    assert!(button_names(&sim).iter().any(|n| n == names::echo::OPEN));
    click(&ui, &mut sim, Role::Button, FORWARD);
    assert_eq!(ui.settings_place(), SettingsPlace::EchoSetup);

    // The tab's crumb leads up, the way Back does.
    click(&ui, &mut sim, Role::Button, &audio);
    assert_eq!(ui.settings_place(), SettingsPlace::Tab(SettingsTab::Audio));
    assert_eq!(crumbs(&ui), [("Settings".to_owned(), true), (audio, false)]);

    // Start runs the setup for the devices in use, by name.
    click(&ui, &mut sim, Role::Button, names::echo::OPEN);
    click(&ui, &mut sim, Role::Button, names::echo::START);
    assert!(
        sink.commands()
            .contains(&gacast_core::Command::RunEchoSetup {
                input: "USB Headset".to_owned(),
                output: "Built-in Speakers".to_owned(),
                open_input: Some("USB Headset".to_owned()),
                open_output: None,
            })
    );
    assert!(button_names(&sim).iter().any(|n| n == names::echo::CANCEL));

    // Another tab leaves the page; coming back shows the tab, not the page under it.
    click(&ui, &mut sim, Role::Tab, "Security");
    click(&ui, &mut sim, Role::Tab, &ui.tab_label(SettingsTab::Audio));
    assert_eq!(ui.settings_place(), SettingsPlace::Tab(SettingsTab::Audio));
}

#[test]
fn back_and_forward_navigate_across_dms_space_rooms_home_explore_and_settings() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    let bob = fixtures::room_id("dm-bob");
    let rust = fixtures::room_id("rust");
    let help = fixtures::room_id("help");

    // Start on Direct messages, open DM with Bob.
    assert_eq!(ui.nav_place(), NavPlace::Dms);
    click(&ui, &mut sim, Role::Button, "Bob");
    assert_eq!(
        ui.nav_place(),
        NavPlace::Room {
            id: bob.clone(),
            context: RoomListContext::Dms,
        }
    );
    assert!(!disabled(&sim, BACK));
    assert!(disabled(&sim, FORWARD));

    // Switch to Rust Lang space, open #help.
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    assert_eq!(ui.nav_place(), NavPlace::Space(rust.clone()));
    click(&ui, &mut sim, Role::Button, "help");
    assert_eq!(
        ui.nav_place(),
        NavPlace::Room {
            id: help.clone(),
            context: RoomListContext::Space(rust.clone()),
        }
    );

    // Open Home, then Explore, then Settings > Security.
    click(&ui, &mut sim, Role::Button, &fixtures::homeserver_button());
    assert_eq!(ui.nav_place(), NavPlace::Home);
    click(&ui, &mut sim, Role::Button, names::sidebar::EXPLORE);
    assert_eq!(ui.nav_place(), NavPlace::Explore);
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    click(&ui, &mut sim, Role::Tab, "Security");
    assert_eq!(
        ui.nav_place(),
        NavPlace::Settings(SettingsPlace::Tab(SettingsTab::Security))
    );

    // Step all the way back using the header Back button.
    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Settings(SettingsPlace::Tab(SettingsTab::Account))
    );
    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(ui.nav_place(), NavPlace::Explore);
    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(ui.nav_place(), NavPlace::Home);
    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Room {
            id: help.clone(),
            context: RoomListContext::Space(rust.clone()),
        }
    );
    // Rust Lang's room list is restored beside #help.
    assert!(sim.find(Role::Button, Some("general")).is_ok());

    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(ui.nav_place(), NavPlace::Space(rust.clone()));
    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Room {
            id: bob.clone(),
            context: RoomListContext::Dms,
        }
    );
    // The DM list is restored beside Bob.
    assert!(sim.find(Role::Button, Some("Carol")).is_ok());

    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(ui.nav_place(), NavPlace::Dms);
    assert!(disabled(&sim, BACK));
    assert!(!disabled(&sim, FORWARD));

    // Step forward again across rooms and back into Settings.
    click(&ui, &mut sim, Role::Button, FORWARD);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Room {
            id: bob,
            context: RoomListContext::Dms,
        }
    );
    click(&ui, &mut sim, Role::Button, FORWARD);
    assert_eq!(ui.nav_place(), NavPlace::Space(rust.clone()));
    click(&ui, &mut sim, Role::Button, FORWARD);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Room {
            id: help,
            context: RoomListContext::Space(rust),
        }
    );
    click(&ui, &mut sim, Role::Button, FORWARD);
    assert_eq!(ui.nav_place(), NavPlace::Home);
    click(&ui, &mut sim, Role::Button, FORWARD);
    assert_eq!(ui.nav_place(), NavPlace::Explore);
    click(&ui, &mut sim, Role::Button, FORWARD);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Settings(SettingsPlace::Tab(SettingsTab::Account))
    );
    click(&ui, &mut sim, Role::Button, FORWARD);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Settings(SettingsPlace::Tab(SettingsTab::Security))
    );
    assert!(disabled(&sim, FORWARD));
}

#[test]
fn mouse_buttons_and_shortcuts_navigate_between_rooms_and_settings() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    let bob = fixtures::room_id("dm-bob");
    let carol = fixtures::room_id("dm-carol");

    click(&ui, &mut sim, Role::Button, "Bob");
    click(&ui, &mut sim, Role::Button, "Carol");
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Settings(SettingsPlace::Tab(SettingsTab::Account))
    );

    // Mouse Back steps from Settings -> Carol -> Bob.
    assert!(sim.app_mut().dispatch_navigation(Navigation::Back));
    settle(&ui, &mut sim);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Room {
            id: carol.clone(),
            context: RoomListContext::Dms,
        }
    );
    assert!(sim.app_mut().dispatch_shortcut(Shortcut::command('[')));
    settle(&ui, &mut sim);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Room {
            id: bob,
            context: RoomListContext::Dms,
        }
    );

    // Shortcut and mouse Forward step back to Carol and Settings.
    assert!(sim.app_mut().dispatch_shortcut(Shortcut::command(']')));
    settle(&ui, &mut sim);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Room {
            id: carol,
            context: RoomListContext::Dms,
        }
    );
    assert!(sim.app_mut().dispatch_navigation(Navigation::Forward));
    settle(&ui, &mut sim);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Settings(SettingsPlace::Tab(SettingsTab::Account))
    );
    assert!(!sim.app_mut().dispatch_shortcut(Shortcut::command(']')));
}

#[test]
fn a_room_that_was_left_is_skipped_on_back_and_forward() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    let bob = fixtures::room_id("dm-bob");
    let carol = fixtures::room_id("dm-carol");

    click(&ui, &mut sim, Role::Button, "Bob");
    click(&ui, &mut sim, Role::Button, "Carol");
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);

    // Carol's room disappears from the room list.
    let carol_idx = ui
        .with_state(|s| s.rooms.iter().position(|r| r.id == carol))
        .expect("carol index");
    ui.apply_event(gacast_core::Event::RoomsChanged(
        gacast_core::ListDiff::Remove { index: carol_idx },
    ));
    settle(&ui, &mut sim);

    // Stepping back skips Carol and lands directly on Bob.
    click(&ui, &mut sim, Role::Button, BACK);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Room {
            id: bob,
            context: RoomListContext::Dms,
        }
    );
    // Stepping forward skips Carol and returns to Settings.
    click(&ui, &mut sim, Role::Button, FORWARD);
    assert_eq!(
        ui.nav_place(),
        NavPlace::Settings(SettingsPlace::Tab(SettingsTab::Account))
    );
}

#[test]
fn switching_account_resets_navigation_history() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_two_accounts());
    click(&ui, &mut sim, Role::Button, &fixtures::homeserver_button());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    assert!(ui.can_back());

    click(&ui, &mut sim, Role::Button, &fixtures::homeserver_button());
    click(&ui, &mut sim, Role::Button, "@carol:other.test");
    assert!(!ui.can_back());
    assert!(!ui.can_forward());
}
