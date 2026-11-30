//! Languages: the two message files agree, the English names the tests click are what the
//! English file says, the system language is negotiated, and the Language list switches the
//! window live without losing the keyboard or the scroll position.

mod common;

use std::collections::{BTreeSet, HashSet};

use common::{button_names, click, flatten, mentions, open_tab, serial, settle, start};
use gacast_core::Command;
use gacast_ui::i18n::{Language, messages, placeholders};
use gacast_ui::{SettingsTab, fixtures, names};
use schnellui::a11y::Role;
use schnellui::scene::Point;

#[test]
fn both_files_have_the_same_ids_with_the_same_placeholders() {
    let en = messages(Language::En);
    let de = messages(Language::De);
    let only_en: Vec<_> = en.keys().filter(|id| !de.contains_key(*id)).collect();
    let only_de: Vec<_> = de.keys().filter(|id| !en.contains_key(*id)).collect();
    assert!(only_en.is_empty(), "ids only in en.toml: {only_en:?}");
    assert!(only_de.is_empty(), "ids only in de.toml: {only_de:?}");
    for (id, english) in &en {
        assert_eq!(
            placeholders(english),
            placeholders(&de[id]),
            "{id}: the placeholders differ"
        );
        assert!(!de[id].trim().is_empty(), "{id} is empty in de.toml");
        assert!(!english.trim().is_empty(), "{id} is empty in en.toml");
    }
}

#[test]
fn plural_ids_come_in_pairs_and_name_the_count() {
    let en = messages(Language::En);
    let stems: BTreeSet<&str> = en
        .keys()
        .filter_map(|id| {
            id.strip_suffix(".one")
                .or_else(|| id.strip_suffix(".other"))
        })
        .collect();
    assert!(!stems.is_empty());
    for stem in stems {
        for language in [Language::En, Language::De] {
            let table = messages(language);
            let one = table
                .get(&format!("{stem}.one"))
                .unwrap_or_else(|| panic!("{stem}.one is missing"));
            let other = table
                .get(&format!("{stem}.other"))
                .unwrap_or_else(|| panic!("{stem}.other is missing"));
            assert!(
                placeholders(one).contains(&"count".to_owned()),
                "{stem}.one"
            );
            assert!(
                placeholders(other).contains(&"count".to_owned()),
                "{stem}.other"
            );
        }
    }
}

#[test]
fn no_german_text_has_an_em_dash() {
    for (id, text) in messages(Language::De) {
        assert!(!text.contains('\u{2014}'), "{id} has an em dash");
    }
}

/// The reasons of a stopped or an invalid extension follow "Angehalten: " and "Ungültig: ", so
/// each starts lower case like the English ones. An acronym (API) and a file name keep theirs.
#[test]
fn german_extension_reasons_start_lower_case() {
    for (id, text) in messages(Language::De) {
        if !(id.starts_with("ext.stop.") || id.starts_with("ext.invalid.")) {
            continue;
        }
        let first = text.split_whitespace().next().unwrap_or_default();
        let acronym = first.len() > 1 && first.chars().all(|c| c.is_ascii_uppercase());
        let starts_upper = first.chars().next().is_some_and(char::is_uppercase);
        assert!(!starts_upper || acronym, "{id} starts upper case: {text}");
    }
}

#[test]
fn the_english_names_of_the_tests_are_what_en_toml_says() {
    let en = messages(Language::En);
    let pairs: Vec<(&str, &str)> = vec![
        ("rail.direct_messages", names::sidebar::DIRECT_MESSAGES),
        ("rail.explore", names::sidebar::EXPLORE),
        ("rail.add", names::sidebar::ADD),
        ("rail.profile", names::sidebar::PROFILE),
        ("home.page", names::home::PAGE),
        ("home.notifications", names::home::NOTIFICATIONS),
        ("home.nothing_new", names::home::NOTHING_NEW),
        ("home.accounts", names::home::ACCOUNTS),
        ("home.active", names::home::ACTIVE),
        ("home.add_account", names::home::ADD_ACCOUNT),
        ("home.settings", names::home::SETTINGS),
        ("home.sign_out", names::home::SIGN_OUT),
        ("home.join", names::home::JOIN),
        ("home.decline", names::home::DECLINE),
        ("home.accept", names::home::ACCEPT),
        ("home.ok", names::home::OK),
        ("home.verify", names::home::VERIFY),
        ("home.verify_again", names::home::VERIFY_AGAIN),
        ("home.withdraw", names::home::WITHDRAW),
        ("home.set_up_recovery", names::home::SET_UP_RECOVERY),
        ("home.dismiss", names::home::DISMISS),
        ("home.verify_session", names::home::verify_session()),
        ("login.homeserver", names::login::HOMESERVER),
        ("login.username", names::login::USERNAME),
        ("login.password", names::login::PASSWORD),
        ("login.sign_in", names::login::SIGN_IN),
        ("login.create_account", names::login::CREATE_ACCOUNT),
        ("login.continue", names::login::CONTINUE),
        ("login.change_server", names::login::CHANGE_SERVER),
        ("login.device_grant", names::login::DEVICE_GRANT),
        ("login.open_again", names::login::OPEN_AGAIN),
        ("login.cancel", names::login::CANCEL),
        ("login.link", names::login::LINK),
        ("login.checking", names::login::CHECKING),
        ("login.code", names::login::SIGN_IN_CODE),
        ("login.contacting", names::login::CONTACTING),
        ("login.browser_title", names::login::BROWSER_TITLE),
        ("login.device_title", names::login::DEVICE_TITLE),
        ("login.qr", names::login::QR),
        ("login.qr_title", names::login::QR_TITLE),
        ("qr.name", names::login::QR_CODE),
        ("login.qr_hint", names::login::SCAN_HINT),
        ("login.check_code", names::login::CHECK_CODE),
        ("login.back", names::login::BACK),
        ("signup.title", names::login::SIGNUP_TITLE),
        ("signup.submit", names::login::SIGNUP_TITLE),
        ("signup.confirm", names::login::CONFIRM_PASSWORD),
        ("signup.token", names::login::INVITE_CODE),
        ("signup.email", names::login::EMAIL),
        ("signup.accept_terms", names::login::ACCEPT_TERMS),
        ("signup.email_title", names::login::EMAIL_TITLE),
        ("signup.browser_title", names::login::SIGNUP_BROWSER_TITLE),
        ("signup.creating", names::login::CREATING),
        ("settings.tabs", names::settings::TABS),
        ("settings.page", names::settings::PAGE),
        (
            "settings.notifications.show",
            names::settings::NOTIFICATIONS,
        ),
        (
            "settings.notifications.content",
            names::settings::NOTIFICATION_CONTENT,
        ),
        ("account.who", names::profile::WHO),
        ("account.session", names::profile::SESSION),
        ("account.sign_out", names::profile::SIGN_OUT),
        ("account.storage_line", names::profile::STORAGE),
        ("account.sync", names::profile::SYNC),
        ("password.title", names::profile::PASSWORD),
        ("password.current", names::profile::CURRENT_PASSWORD),
        ("password.new", names::profile::NEW_PASSWORD),
        ("password.confirm", names::profile::CONFIRM_PASSWORD),
        ("password.change", names::profile::CHANGE_PASSWORD),
        (
            "password.open_account_page",
            names::profile::OPEN_ACCOUNT_PAGE,
        ),
        ("password.open_again", names::profile::OPEN_AGAIN),
        ("password.stop_waiting", names::profile::STOP_WAITING),
        ("password.changed", names::profile::PASSWORD_CHANGED),
        ("data.title", names::profile::DATA),
        ("data.download", names::profile::DOWNLOAD),
        ("data.download_again", names::profile::DOWNLOAD_AGAIN),
        ("data.cancel", names::profile::CANCEL_DOWNLOAD),
        ("data.warning", names::profile::DATA_WARNING),
        ("changelog.card", names::changelog::CARD),
        ("changelog.section.added", names::changelog::ADDED),
        ("changelog.section.changed", names::changelog::CHANGED),
        ("changelog.section.deprecated", names::changelog::DEPRECATED),
        ("changelog.section.removed", names::changelog::REMOVED),
        ("changelog.section.fixed", names::changelog::FIXED),
        ("changelog.section.security", names::changelog::SECURITY),
        ("licenses.card", names::licenses::CARD),
        ("licenses.app", names::licenses::APP),
        ("licenses.rust", names::licenses::RUST),
        ("licenses.model", names::licenses::MODEL),
        ("licenses.libraries", names::licenses::LIBRARIES),
        ("licenses.filter", names::licenses::FILTER),
        ("licenses.no_match", names::licenses::NO_MATCH),
        ("licenses.group_open", names::licenses::OPEN),
        ("licenses.group_closed", names::licenses::CLOSED),
    ];
    for (id, name) in pairs {
        assert_eq!(en.get(id).map(String::as_str), Some(name), "{id}");
    }
    for tab in SettingsTab::ALL {
        let id = format!(
            "settings.tab.{}",
            tab.label().to_lowercase().split(' ').next().unwrap()
        );
        assert_eq!(en.get(&id).map(String::as_str), Some(tab.label()), "{id}");
    }
    // The names that carry an argument.
    let (ui, _sim, _sink) = start(fixtures::signed_in_with_spaces());
    assert_eq!(
        ui.f("home.accept_invite_named", &[("room", &"r")]),
        names::home::accept_invite("r")
    );
    assert_eq!(
        ui.f("home.decline_invite", &[("room", &"r")]),
        names::home::decline_invite("r")
    );
    assert_eq!(
        ui.f("home.dismiss_named", &[("user", &"u"), ("id", &7)]),
        names::home::dismiss("u", 7)
    );
    assert_eq!(
        ui.f("rail.switch_to", &[("user", &"u"), ("host", &"h")]),
        names::sidebar::other_account("u", "h")
    );
    assert_eq!(
        ui.n("rail.homeserver_unread", 1, &[("host", &"h")]),
        names::sidebar::homeserver("h", 1)
    );
    assert_eq!(
        ui.n("rail.homeserver_unread", 4, &[("host", &"h")]),
        names::sidebar::homeserver("h", 4)
    );
    assert_eq!(
        ui.f("login.continue_with", &[("who", &"w")]),
        names::login::continue_with("w")
    );
}

fn rail_names(sim: &schnellui::testing::Simulator) -> Vec<String> {
    button_names(sim)
}

#[test]
fn the_system_language_is_negotiated_against_en_and_de() {
    let _guard = serial();
    for (system, rail) in [
        (Some("de_DE.UTF-8"), "Direktnachrichten"),
        (Some("de-AT"), "Direktnachrichten"),
        (Some("fr"), "Direct messages"),
        (Some("fr_FR.UTF-8"), "Direct messages"),
        (Some("C"), "Direct messages"),
        (None, "Direct messages"),
    ] {
        let (ui, sim, _sink) = start(fixtures::signed_in_with_spaces());
        ui.set_language(Language::System, system);
        let mut sim = sim;
        settle(&ui, &mut sim);
        assert!(
            rail_names(&sim).iter().any(|n| n == rail),
            "system {system:?} shows {:?}",
            rail_names(&sim)
        );
    }
    // A chosen language ignores the system's.
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    ui.set_language(Language::En, Some("de_DE.UTF-8"));
    settle(&ui, &mut sim);
    assert!(rail_names(&sim).iter().any(|n| n == "Direct messages"));
}

#[test]
fn the_language_list_names_what_the_system_resolves_to() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    ui.set_language(Language::En, Some("de_DE.UTF-8"));
    open_tab(&ui, &mut sim, SettingsTab::General);
    let radios: Vec<String> = flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.role == "radio")
        .filter_map(|n| n.name.clone())
        .collect();
    // The language list comes first, and the Appearance list follows it.
    assert_eq!(radios[..3], ["System (Deutsch)", "English", "Deutsch"]);
    // Five colors and three sizes, Standard first among the sizes. Then the four spans of
    // the Logs card.
    assert_eq!(radios.len(), 3 + 8 + 4);
    assert!(mentions(&sim, "Language"));
}

fn checked_radio(sim: &schnellui::testing::Simulator) -> Vec<String> {
    // The Appearance list has radios too. They are not the language's.
    let layouts: BTreeSet<String> = [Language::En, Language::De]
        .into_iter()
        .flat_map(|language| messages(language).into_iter())
        .filter(|(id, _)| {
            id.starts_with("appearance.layout.") || id.starts_with("appearance.size.")
        })
        .map(|(_, name)| name)
        .collect();
    flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.role == "radio" && n.state.iter().any(|s| s == "checked"))
        .filter_map(|n| n.name.clone())
        .filter(|name| !layouts.contains(name))
        // "Follow the system (Light)" names what the system shows.
        .filter(|name| {
            !name.starts_with("Follow the system (") && !name.starts_with("Dem System folgen (")
        })
        .collect()
}

#[test]
fn general_is_the_first_tab_and_account_still_opens_first() {
    let _guard = serial();
    assert_eq!(SettingsTab::ALL[0], SettingsTab::General);
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    assert_eq!(ui.settings_tab(), SettingsTab::Account);
    click(&ui, &mut sim, Role::Tab, "General");
    assert_eq!(checked_radio(&sim), ["English", "Last hour"]);
}

#[test]
fn switching_the_language_rebuilds_the_window_and_keeps_the_keyboard() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::General);
    // The keyboard is on the radio of English, and Space on Deutsch switches.
    sim.focus(Role::Radio, Some("Deutsch")).expect("focus");
    sink.clear();
    sim.key(schnellui::UiKey::Space { shift: false });
    settle(&ui, &mut sim);
    assert_eq!(sink.commands(), vec![Command::SetLanguage("de".to_owned())]);
    assert_eq!(ui.language(), Language::De);

    // Every region is in German: the rail, the tab list, the page.
    let buttons = button_names(&sim);
    for german in ["Direktnachrichten", "Entdecken", "Hinzufügen", "Profil"] {
        assert!(
            buttons.iter().any(|b| b == german),
            "{german} in {buttons:?}"
        );
    }
    assert!(
        !buttons.iter().any(|b| b == "Direct messages"),
        "{buttons:?}"
    );
    let tabs: Vec<String> = flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.role == "tab")
        .filter_map(|n| n.name.clone())
        .collect();
    assert_eq!(
        tabs,
        [
            "Allgemein",
            "Konto",
            "Sicherheit",
            "App-Sperre",
            "Benachrichtigungen",
            "Audio und Anrufe",
            "Erweiterungen",
            "Änderungsprotokoll",
            "Lizenzen"
        ]
    );
    assert!(mentions(&sim, "Sprache"));
    assert_eq!(checked_radio(&sim), ["Deutsch", "Letzte Stunde"]);

    // The keyboard stays on the radio.
    let focused = sim.focused().expect("something has focus");
    assert_eq!(focused.role, "radio", "{focused:?}");
    assert_eq!(focused.name.as_deref(), Some("Deutsch"));

    // And back, by a click.
    sink.clear();
    click(&ui, &mut sim, Role::Radio, "English");
    assert_eq!(sink.commands(), vec![Command::SetLanguage("en".to_owned())]);
    assert!(button_names(&sim).iter().any(|b| b == "Direct messages"));
    assert_eq!(
        sim.focused().and_then(|n| n.name).as_deref(),
        Some("English")
    );
}

#[test]
fn choosing_the_language_in_use_sends_nothing() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::General);
    sink.clear();
    click(&ui, &mut sim, Role::Radio, "English");
    assert!(sink.commands().is_empty(), "{:?}", sink.commands());
}

#[test]
fn the_home_page_and_the_notices_follow_the_language() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_notices());
    let unread = ui.with_state(|s| s.unread_notices());
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_button_with(unread),
    );
    ui.choose_language(Language::De);
    settle(&ui, &mut sim);
    for german in [
        "Benachrichtigungen",
        "Konten",
        "Konto hinzufügen",
        "Kontoeinstellungen",
    ] {
        assert!(mentions(&sim, german), "{german}");
    }
    assert!(!mentions(&sim, "Notifications"));
}

#[test]
fn switching_the_language_keeps_the_scroll_position_of_a_long_page() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_audio());
    open_tab(&ui, &mut sim, SettingsTab::Audio);
    let page = sim
        .find(Role::ScrollView, Some(names::settings::PAGE))
        .expect("the page scrolls");
    sim.wheel(
        Point {
            x: gacast_ui::theme::size::sidebar() + gacast_ui::theme::size::content() / 2.0,
            y: 350.0,
        },
        240.0,
    );
    settle(&ui, &mut sim);
    let before = sim.app().scene().scroll_offset(page).y;
    assert!(before > 0.0, "the page scrolled");

    ui.choose_language(Language::De);
    settle(&ui, &mut sim);
    let page = sim
        .find(Role::ScrollView, Some("Einstellungen, Details"))
        .expect("the page, in German");
    assert_eq!(sim.app().scene().scroll_offset(page).y, before);
    assert!(mentions(&sim, "Audio und Anrufe"));
}

#[test]
fn choosing_system_that_resolves_to_the_language_in_use_keeps_the_scroll_position() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_audio());
    open_tab(&ui, &mut sim, SettingsTab::Audio);
    let page = sim
        .find(Role::ScrollView, Some(names::settings::PAGE))
        .expect("the page scrolls");
    sim.wheel(
        Point {
            x: gacast_ui::theme::size::sidebar() + gacast_ui::theme::size::content() / 2.0,
            y: 350.0,
        },
        240.0,
    );
    settle(&ui, &mut sim);
    let before = sim.app().scene().scroll_offset(page).y;
    assert!(before > 0.0, "the page scrolled");

    // No system language is known, so System resolves to English, the language in use.
    ui.choose_language(Language::System);
    settle(&ui, &mut sim);
    let page = sim
        .find(Role::ScrollView, Some(names::settings::PAGE))
        .expect("the page, still in English");
    assert_eq!(sim.app().scene().scroll_offset(page).y, before);
}

#[test]
fn another_settings_tab_starts_at_the_top_after_a_language_switch() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_audio());
    open_tab(&ui, &mut sim, SettingsTab::Audio);
    sim.wheel(
        Point {
            x: gacast_ui::theme::size::sidebar() + gacast_ui::theme::size::content() / 2.0,
            y: 350.0,
        },
        240.0,
    );
    settle(&ui, &mut sim);
    // The new tab is built from the top, and the switch must not bring the old offset back.
    open_tab(&ui, &mut sim, SettingsTab::Licenses);
    ui.choose_language(Language::De);
    settle(&ui, &mut sim);
    let page = sim
        .find(Role::ScrollView, Some("Einstellungen, Details"))
        .expect("the page, in German");
    assert_eq!(sim.app().scene().scroll_offset(page).y, 0.0);
}

#[test]
fn a_shown_error_follows_a_switch_to_german() {
    use gacast_core::{Event, Message, SyncState};
    let _guard = serial();
    // The sign-in error.
    let (ui, mut sim, _sink) = start(gacast_core::Core::new());
    common::to_password_form(&ui, &mut sim);
    ui.apply_event(Event::AuthFailed(Message::new("err.bad_credentials")));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Invalid username or password"));
    ui.choose_language(Language::De);
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Benutzername oder Passwort ist falsch"));
    assert!(!mentions(&sim, "Invalid username"));

    // The sync error on the welcome pane.
    let (ui, mut sim, _sink) = start(fixtures::signed_in_empty());
    ui.apply_event(Event::SyncStateChanged(SyncState::Error(Message::new(
        "err.bad_credentials",
    ))));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Sync error: Invalid username or password"));
    ui.choose_language(Language::De);
    settle(&ui, &mut sim);
    assert!(mentions(
        &sim,
        "Synchronisierungsfehler: Benutzername oder Passwort ist falsch"
    ));
    assert!(!mentions(&sim, "Sync error"));
}

#[test]
fn a_hint_found_by_the_form_follows_a_switch_to_german() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(gacast_core::Core::new());
    // An empty address never reaches core: the form says why itself. Continue is off
    // with nothing typed, so Enter in the field asks.
    sim.focus(Role::TextInput, Some("Homeserver"))
        .expect("field");
    sim.key(schnellui::UiKey::Enter);
    settle(&ui, &mut sim);
    let en = ui.t("login.need_server");
    assert!(mentions(&sim, &en), "{en}");
    ui.choose_language(Language::De);
    settle(&ui, &mut sim);
    let de = ui.t("login.need_server");
    assert_ne!(en, de);
    assert!(mentions(&sim, &de), "{de}");
    assert!(!mentions(&sim, &en));
}

#[test]
fn a_stopped_extension_without_a_reason_text_says_why_in_both_languages() {
    use gacast_core::{Event, ExtStatus, Message};
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_counter());
    common::open_tab(&ui, &mut sim, SettingsTab::Extensions);
    ui.apply_event(Event::ExtensionStatus {
        id: fixtures::COUNTER_ID.into(),
        status: ExtStatus::Stopped(Message::new("err.not_signed_in")),
    });
    settle(&ui, &mut sim);
    let en = ui.t("err.not_signed_in");
    assert!(mentions(&sim, &format!("Stopped: {en}")));
    ui.choose_language(Language::De);
    settle(&ui, &mut sim);
    let de = ui.t("err.not_signed_in");
    assert_ne!(en, de);
    assert!(mentions(&sim, &format!("Angehalten: {de}")));
}

#[test]
fn the_english_names_of_the_remaining_views_are_what_en_toml_says() {
    use gacast_core::Capability;
    let en = messages(Language::En);
    let pairs: Vec<(&str, &str)> = vec![
        ("dialog.cancel", names::trust::CANCEL),
        ("dialog.close", names::link::CLOSE),
        ("home.accept", names::invites::ACCEPT),
        ("home.decline", names::invites::DECLINE),
        ("rooms.none_outside", names::rooms::NONE_OUTSIDE_SPACES),
        ("rooms.filter", names::rooms::FILTER),
        ("rooms.filter_clear", names::rooms::CLEAR_FILTER),
        ("rooms.no_match", names::rooms::NO_MATCH),
        ("explore.search", names::explore::SEARCH),
        ("explore.search_go", names::explore::GO),
        ("explore.search_clear", names::explore::CLEAR),
        ("explore.server", names::explore::SERVER),
        ("timeline.input", names::composer::INPUT),
        ("timeline.send", names::composer::SEND),
        ("timeline.retry", names::composer::RETRY),
        ("timeline.encrypted", names::composer::ENCRYPTED),
        ("timeline.not_encrypted", names::composer::NOT_ENCRYPTED),
        ("timeline.sending", names::composer::SENDING),
        ("timeline.failed", names::composer::FAILED),
        ("composer.attach", names::composer::ATTACH),
        ("composer.emoji", names::composer::EMOJI),
        ("composer.save", names::composer::SAVE),
        ("composer.editing", names::composer::EDITING),
        ("composer.cancel_reply", names::composer::CANCEL_REPLY),
        ("composer.cancel_edit", names::composer::CANCEL_EDIT),
        ("picker.title", names::composer::PICKER),
        ("picker.search", names::composer::SEARCH),
        ("picker.none", names::composer::NO_MATCH),
        ("call.join", names::calls::JOIN),
        ("call.mute", names::calls::MUTE),
        ("call.unmute", names::calls::UNMUTE),
        ("call.deafen", names::calls::DEAFEN),
        ("call.undeafen", names::calls::UNDEAFEN),
        ("call.leave", names::calls::LEAVE),
        ("call.bar", names::calls::BAR),
        ("call.participants", names::calls::PARTICIPANTS),
        ("call.volume.mute", names::call_volume::MUTE),
        ("call.volume.reset", names::call_volume::RESET),
        ("call.volume.marker_muted", names::call_volume::MUTED),
        ("call.server", names::calls::CALL_SERVER),
        ("call.open_audio", names::calls::OPEN_AUDIO),
        ("call.microphone", names::calls::MICROPHONE),
        ("call.speakers", names::calls::SPEAKERS),
        ("call.processing", names::calls::PROCESSING),
        ("call.camera", names::calls::CAMERA),
        ("call.save_server", names::calls::SAVE_SERVER),
        ("call.noise", names::calls::NOISE_SUPPRESSION),
        ("call.echo", names::calls::ECHO_CANCELLATION),
        ("call.gain", names::calls::GAIN_CONTROL),
        ("call.gate", names::calls::VOICE_GATE),
        ("call.gate_threshold", names::calls::GATE_THRESHOLD),
        ("call.gate_release", names::calls::GATE_RELEASE),
        ("call.mic_level", names::calls::MIC_LEVEL),
        ("call.speakers_level", names::calls::SPEAKERS_LEVEL),
        ("call.test_mic", names::calls::TEST_MIC),
        ("call.stop_test", names::calls::STOP_TEST),
        ("call.meter_input", names::calls::METER_INPUT),
        ("call.meter_output", names::calls::METER_OUTPUT),
        ("call.gate_meter", names::calls::METER_GATE),
        ("call.backend_unknown", names::calls::BACKEND_UNKNOWN),
        ("call.muted", names::calls::MUTED),
        ("call.speaking", names::calls::SPEAKING),
        ("call.encrypted", names::calls::ENCRYPTED),
        ("call.not_encrypted", names::calls::NOT_ENCRYPTED),
        ("call.denoise_device", names::calls::DENOISE_DEVICE),
        ("call.system_default", names::calls::SYSTEM_DEFAULT),
        ("video.camera_on", names::video::CAMERA_ON),
        ("video.camera_off", names::video::CAMERA_OFF),
        ("video.share", names::video::SHARE),
        ("video.stop_share", names::video::STOP_SHARE),
        ("video.own_camera", names::video::OWN_CAMERA),
        ("video.sharing_now", names::video::SHARING_NOW),
        ("video.picker_title", names::video::PICKER_TITLE),
        ("video.picker_cancel", names::video::PICKER_CANCEL),
        ("video.picker_share", names::video::PICKER_SHARE),
        ("video.preview", names::video::PREVIEW),
        ("video.show_preview", names::video::SHOW_PREVIEW),
        ("video.hide_preview", names::video::HIDE_PREVIEW),
        ("video.scan_view", names::video::SCAN_VIEW),
        ("login.qr_scan_theirs", names::video::SCAN_THEIRS),
        ("login.qr_scan_instead", names::login::SCAN_INSTEAD),
        ("login.qr_stop_scan", names::video::STOP_SCAN),
        ("people.user_panel", names::people::USER_PANEL),
        ("people.member_panel", names::people::MEMBER_PANEL),
        ("people.close_user", names::people::CLOSE_USER),
        ("people.close_members", names::people::CLOSE_MEMBERS),
        ("people.verified_mark", names::people::VERIFIED_MARK),
        ("people.changed_mark", names::people::CHANGED_MARK),
        ("people.devices", names::people::DEVICES),
        ("people.own_sessions", names::people::OWN_SESSIONS),
        ("people.no_own_sessions", names::people::NO_OWN_SESSIONS),
        ("people.message_word", names::people::MESSAGE),
        ("people.no_devices", names::people::NO_DEVICES),
        ("people.loading_members", names::people::LOADING_MEMBERS),
        ("people.filter", names::people::FILTER),
        ("people.no_match", names::people::NO_MATCH),
        ("ext.installed", names::extensions::INSTALLED),
        ("ext.add_title", names::extensions::ADD_TITLE),
        ("ext.path", names::extensions::PATH),
        ("ext.add", names::extensions::ADD),
        ("settings.nav.back", names::settings::BACK),
        ("settings.nav.forward", names::settings::FORWARD),
        ("settings.nav.close", names::settings::CLOSE),
        (
            "settings.updates.check_name",
            names::settings::CHECK_UPDATES,
        ),
        (
            "settings.updates.install_name",
            names::settings::INSTALL_UPDATE,
        ),
        ("settings.updates.page_name", names::settings::RELEASE_PAGE),
        ("settings.updates.auto_check", names::settings::UPDATE_CHECK),
        (
            "settings.updates.auto_install",
            names::settings::UPDATE_AUTO,
        ),
        ("ext.picker_title", names::extensions::PICKER_TITLE),
        ("ext.picker_done", names::extensions::PICKER_DONE),
        ("ext.confirm_title", names::extensions::CONFIRM_TITLE),
        ("ext.allow", names::extensions::ALLOW),
        ("ext.deny", names::extensions::DENY),
        ("ext.no_panel", names::extensions::NO_PANEL),
        ("lock.title", names::lock::TITLE),
        ("lock.unlock", names::lock::UNLOCK),
        ("lock.use_passphrase", names::lock::USE_PASSPHRASE),
        ("lock.passphrase", names::lock::PASSPHRASE),
        ("lock.unlock_passphrase", names::lock::UNLOCK_PASSPHRASE),
        ("lock.checking", names::lock::CHECKING),
        ("lock.in_call", names::lock::IN_CALL),
        ("lock.hang_up", names::lock::HANG_UP),
        ("lock.card", names::lock::CARD),
        ("lock.switch", names::lock::SWITCH),
        ("lock.idle", names::lock::IDLE),
        ("lock.lock_now", names::lock::LOCK_NOW),
        ("lock.new_passphrase", names::lock::NEW_PASSPHRASE),
        ("lock.confirm_passphrase", names::lock::CONFIRM_PASSPHRASE),
        ("lock.set_passphrase", names::lock::SET_PASSPHRASE),
        ("lock.change_passphrase", names::lock::CHANGE_PASSPHRASE),
        ("lock.remove_passphrase", names::lock::REMOVE_PASSPHRASE),
        ("lock.no_passphrase", names::lock::NO_PASSPHRASE),
        ("lock.has_passphrase", names::lock::HAS_PASSPHRASE),
        ("lock.needs_method", names::lock::NEEDS_METHOD),
        ("lock.no_method", names::lock::NO_METHOD),
        ("lock.passphrase_only", names::lock::PASSPHRASE_ONLY),
        ("passphrase.create_title", names::passphrase::CREATE_TITLE),
        ("passphrase.unlock_title", names::passphrase::UNLOCK_TITLE),
        ("passphrase.passphrase", names::passphrase::PASSPHRASE),
        ("passphrase.confirm", names::passphrase::CONFIRM),
        ("passphrase.set", names::passphrase::SET),
        ("passphrase.unlock", names::passphrase::UNLOCK),
        ("passphrase.skip", names::passphrase::SKIP),
        ("storage.card", names::storage::CARD),
        ("storage.current", names::storage::CURRENT),
        ("storage.new", names::storage::NEW),
        ("storage.confirm", names::storage::CONFIRM),
        ("storage.set", names::storage::SET),
        ("storage.change", names::storage::CHANGE),
        ("storage.remove", names::storage::REMOVE),
        ("add.title", names::add::TITLE),
        ("add.create_space", names::add::CREATE_SPACE),
        ("add.address", names::add::ADDRESS),
        ("create.dm.title", names::new_dm::TITLE),
        ("create.dm.dialog_title", names::new_dm::DIALOG),
        ("create.dm.user", names::new_dm::USER),
        ("create.dm.start", names::new_dm::START),
        ("create.room.title", names::new_room::TITLE),
        ("create.room.name", names::new_room::NAME),
        ("create.room.create", names::new_room::CREATE),
        ("create.room.space_name", names::new_room::SPACE_NAME),
        ("create.room.topic", names::new_room::TOPIC),
        ("create.room.access_private", names::new_room::PRIVATE),
        ("create.room.access_space", names::new_room::SPACE_MEMBERS),
        ("create.room.access_knock", names::new_room::KNOCK),
        ("create.room.access_public", names::new_room::PUBLIC),
        ("create.room.address", names::new_room::ADDRESS),
        ("create.room.in_space", names::new_room::IN_SPACE),
        ("create.room.advanced", names::new_room::ADVANCED),
        ("create.room.founder", names::new_room::FOUNDER),
        ("create.room.founder_add", names::new_room::ADD_FOUNDER),
        ("create.room.encryption", names::new_room::ENCRYPTION),
        ("create.room.federation", names::new_room::FEDERATION),
        ("link.title", names::link::TITLE),
        ("link.confirm_title", names::link::CONFIRM_TITLE),
        ("link.open", names::link::OPEN),
        ("link.scan_hint", names::link::SCAN_HINT),
        ("trust.sessions", names::trust::SESSIONS),
        ("trust.this_session", names::trust::THIS_SESSION),
        ("trust.verified", names::trust::VERIFIED),
        ("trust.not_verified", names::trust::NOT_VERIFIED),
        ("trust.verify", names::trust::VERIFY),
        ("trust.card_title", names::trust::CARD_TITLE),
        ("trust.banner", names::trust::BANNER),
        (
            "trust.verify_with_session",
            names::trust::VERIFY_WITH_SESSION,
        ),
        ("trust.recovery_title", names::trust::RECOVERY),
        ("home.set_up_recovery", names::trust::SET_UP_RECOVERY),
        ("trust.enter_key", names::trust::ENTER_KEY),
        ("trust.change_key", names::trust::CHANGE_KEY),
        ("trust.sign_out_title", names::trust::SIGN_OUT_TITLE),
        ("login.password", names::trust::PASSWORD),
        ("trust.sign_out_session", names::trust::SIGN_OUT_SESSION),
        ("trust.key_field", names::trust::KEY_FIELD),
        ("trust.recover", names::trust::RECOVER),
        ("trust.key_title", names::trust::KEY_TITLE),
        ("trust.key_value", names::trust::KEY_VALUE),
        ("trust.review", names::trust::IDENTITY_REVIEW),
        ("trust.copy", names::trust::COPY),
        ("trust.saved", names::trust::SAVED),
        ("trust.verification", names::trust::VERIFICATION),
        ("trust.panel", names::trust::PANEL),
        ("trust.close_panel", names::trust::CLOSE_PANEL),
        ("notice.verify.accept_name", names::trust::ACCEPT),
        ("notice.verify.decline_name", names::trust::DECLINE),
        ("trust.cancel_flow", names::trust::CANCEL_FLOW),
        ("trust.match", names::trust::MATCH),
        ("trust.mismatch", names::trust::MISMATCH),
        ("trust.question", names::trust::QUESTION),
        ("trust.done_button", names::trust::DONE),
        ("trust.close_flow", names::trust::CLOSE_FLOW),
        ("notice.verify.cancelled", names::trust::CANCELLED),
        ("trust.show_qr", names::trust::SHOW_QR),
        ("trust.compare_emoji", names::trust::COMPARE_EMOJI),
        ("trust.scan_this", names::trust::SCAN_THIS),
        ("trust.qr_code", names::trust::QR_CODE),
        ("trust.other_ways", names::trust::OTHER_WAYS),
        ("trust.confirm_scan", names::trust::CONFIRM_SCAN),
        ("trust.deny_scan", names::trust::DENY_SCAN),
    ];
    for (id, name) in pairs {
        assert_eq!(en.get(id).map(String::as_str), Some(name), "{id}");
    }
    let (ui, _sim, _sink) = start(fixtures::signed_in_with_spaces());
    assert_eq!(ui.t("call.join"), names::calls::join(0));
    assert_eq!(
        ui.f("call.join_count", &[("count", &3)]),
        names::calls::join(3)
    );
    assert_eq!(
        ui.f("call.join_in", &[("room", &"Lounge")]),
        names::calls::join_in("Lounge")
    );
    assert_eq!(
        ui.f("call.leave_in", &[("room", &"Lounge")]),
        names::calls::leave_in("Lounge")
    );
    assert_eq!(
        ui.f("call.backend", &[("device", &"the CPU")]),
        names::calls::backend("the CPU")
    );
    assert_eq!(
        ui.f("call.denoise_choice", &[("choice", &"CPU")]),
        names::calls::denoise_choice("CPU")
    );
    assert_eq!(
        ui.f("call.gate_choice", &[("choice", &"Manual")]),
        names::calls::gate_choice("Manual")
    );
    assert_eq!(
        ui.f("video.camera_tile", &[("who", &"Bob")]),
        names::video::camera_tile("Bob")
    );
    assert_eq!(
        ui.f("video.screen_tile", &[("who", &"Bob")]),
        names::video::screen_tile("Bob")
    );
    assert_eq!(
        ui.f("video.share_source", &[("source", &"Screen 1")]),
        names::video::share_source("Screen 1")
    );
    assert_eq!(
        ui.f("video.camera_named", &[("device", &"cam")]),
        names::video::camera("cam")
    );
    assert_eq!(
        ui.f("people.show", &[("name", &"Bob")]),
        names::people::show("Bob")
    );
    assert_eq!(ui.t("people.members"), names::people::members(0));
    assert_eq!(
        ui.f("people.members_count", &[("count", &5)]),
        names::people::members(5)
    );
    assert_eq!(
        ui.f("people.verify", &[("name", &"Bob")]),
        names::people::verify("Bob")
    );
    assert_eq!(
        ui.f("people.message", &[("name", &"Bob")]),
        names::people::message("Bob")
    );
    for (id, build) in [
        ("ext.enable", names::extensions::enable("x")),
        ("ext.remove", names::extensions::remove("x")),
        ("ext.restart", names::extensions::restart("x")),
        ("ext.open_panel", names::extensions::open_panel("x")),
    ] {
        assert_eq!(ui.f(id, &[("name", &"x")]), build, "{id}");
    }
    let capability = Capability::Panel;
    let args: &[(&str, &dyn std::fmt::Display)] =
        &[("capability", &capability.as_str()), ("name", &"x")];
    assert_eq!(
        ui.f("ext.grant", args),
        names::extensions::grant("x", capability)
    );
    assert_eq!(
        ui.f("ext.revoke", args),
        names::extensions::revoke("x", capability)
    );
    assert_eq!(
        ui.f("ext.rooms", args),
        names::extensions::rooms("x", capability)
    );
    assert_eq!(
        ui.f("lock.unlock_with", &[("name", &"Touch ID")]),
        names::lock::method_line(Some("Touch ID"), false)
    );
    for minutes in [0, 1, 5, 15, 60, 120] {
        let words = match minutes {
            0 => ui.t("lock.idle_never"),
            m if m % 60 == 0 => ui.n("lock.idle_hours", u64::from(m / 60), &[]),
            m => ui.n("lock.idle_minutes", u64::from(m), &[]),
        };
        assert_eq!(words, names::lock::idle_label(minutes), "{minutes}");
    }
    assert_eq!(
        ui.f("home.install_update_named", &[("version", &"0.2.0")]),
        names::home::install_update("0.2.0")
    );
    assert_eq!(
        ui.f("home.release_page_named", &[("version", &"0.2.0")]),
        names::home::release_page("0.2.0")
    );
    assert_eq!(
        ui.f(
            "home.dismiss_installed_named",
            &[("version", &"0.2.0"), ("id", &7)]
        ),
        names::home::dismiss_installed("0.2.0", 7)
    );
    assert_eq!(
        ui.n("call.marker", 1, &[]),
        "In a call, 1 person",
        "the row marker"
    );
}

/// Every `.rs` file of the workspace's crates, as (path, source with comment lines removed).
fn workspace_sources(tests_too: bool) -> Vec<(std::path::PathBuf, String)> {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut out = Vec::new();
    let mut stack = vec![crates];
    while let Some(path) = stack.pop() {
        for entry in std::fs::read_dir(&path).expect("readable dir").flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if path.is_dir() {
                let skip = name == "target" || name == "data" || (name == "tests" && !tests_too);
                if !skip {
                    stack.push(path);
                }
            } else if path.extension().is_some_and(|e| e == "rs") {
                let source = std::fs::read_to_string(&path).expect("readable source");
                let code: String = source
                    .lines()
                    .filter(|l| !l.trim_start().starts_with("//"))
                    .collect::<Vec<_>>()
                    .join("\n");
                out.push((path, code));
            }
        }
    }
    out
}

/// The string literals of `source` that are shaped like a message id (lower case words and
/// digits joined by dots, at least two parts).
fn id_literals(source: &str) -> Vec<String> {
    source
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|lit| {
            lit.contains('.')
                && !lit.starts_with('.')
                && !lit.ends_with('.')
                && lit.split('.').all(|p| {
                    !p.is_empty()
                        && p.chars()
                            .all(|c| c.is_ascii_lowercase() || c == '_' || c.is_ascii_digit())
                })
        })
        .map(str::to_owned)
        .collect()
}

#[test]
fn every_id_the_code_names_is_in_both_files() {
    // A missing id reads as the id itself, so code that names an id the files lack shows it on
    // screen. Every literal that looks like an id and starts with a word the catalog uses as
    // its first part must be an id, a plural stem, or the start of built ids, in both files.
    // This covers `.t(`, match arms, `&'static str` ids and `Message::new` alike.
    let en = messages(Language::En);
    let de = messages(Language::De);
    let heads: BTreeSet<&str> = en.keys().filter_map(|id| id.split('.').next()).collect();
    let known = |table: &std::collections::BTreeMap<String, String>, id: &str| {
        table.contains_key(id)
            || table.contains_key(&format!("{id}.one"))
            || table.keys().any(|k| k.starts_with(&format!("{id}.")))
    };
    let mut missing = Vec::new();
    for (path, source) in workspace_sources(false) {
        let name = path.to_string_lossy();
        if name.contains("gacast-store")
            || name.contains("gacast-testbed")
            || name.contains("gacast-e2e")
            || name.ends_with("_tests.rs")
        {
            continue;
        }
        for id in id_literals(&source) {
            // The keys of the setup marker and step in the device settings are not messages.
            if id.ends_with(".test") || id == "setup.done" || id == "setup.step" {
                continue;
            }
            let head = id.split('.').next().unwrap_or_default();
            if heads.contains(head) && (!known(&en, &id) || !known(&de, &id)) {
                missing.push(format!("{}: {id}", path.display()));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "ids missing from a file:\n{}",
        missing.join("\n")
    );
}

#[test]
fn every_id_of_the_files_is_used_somewhere() {
    // An id nothing names is dead text that translators still have to keep. An id counts as
    // used when its literal appears in the code or the tests, as a plural stem, or when the
    // code builds ids from a prefix of it (`format!("emoji.{id}")`, `"settings.tab."`).
    let sources = workspace_sources(true);
    let code: String = sources
        .iter()
        .filter(|(p, _)| !p.ends_with("tests/i18n.rs"))
        .map(|(_, s)| s.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    // One pass over the code instead of a search of all of it per id and per dot, which took
    // minutes. Ids hold no quote and no brace, so a search for `"x"`, `"x{` or `}x"` can
    // only match inside one stretch between two quotes, and these sets answer it alike.
    let pieces: Vec<&str> = code.split('"').collect();
    let last = pieces.len().saturating_sub(1);
    // `"x"`: a piece with a quote on either side.
    let literals: HashSet<&str> = pieces.iter().take(last).skip(1).copied().collect();
    // `"x{`: what a piece after a quote holds up to its first brace.
    let before_brace: HashSet<&str> = pieces
        .iter()
        .skip(1)
        .filter_map(|p| p.find('{').map(|at| &p[..at]))
        .collect();
    // `}x"`: what a piece before a quote holds after its last brace.
    let after_brace: HashSet<&str> = pieces
        .iter()
        .take(last)
        .filter_map(|p| p.rfind('}').map(|at| &p[at + 1..]))
        .collect();
    let mut unused = Vec::new();
    for id in messages(Language::En).keys() {
        let stem = id
            .strip_suffix(".one")
            .or_else(|| id.strip_suffix(".other"))
            .unwrap_or(id);
        let literal = literals.contains(stem);
        // Built ids: a literal prefix then `{`, or `}` then a literal suffix.
        let built = stem.char_indices().any(|(i, c)| {
            let (head, tail) = stem.split_at(i);
            (c == '.' || c == '_')
                && ((!head.is_empty() && before_brace.contains(format!("{head}.").as_str()))
                    || before_brace.contains(&stem[..=i])
                    || after_brace.contains(tail))
        });
        if !literal && !built {
            unused.push(id.clone());
        }
    }
    assert!(unused.is_empty(), "ids nothing uses: {unused:#?}");
}

/// The German SAS emoji names are the Matrix spec's own "de" translations, because the user
/// compares them with what the other device shows. tests/data/sas_emoji_de.txt pins them as
/// `id=name`, so an edit of de.toml cannot drift from the spec.
#[test]
fn german_emoji_names_match_the_matrix_spec() {
    let de = messages(Language::De);
    let pinned = include_str!("data/sas_emoji_de.txt");
    let mut count = 0;
    for line in pinned.lines().filter(|l| !l.is_empty()) {
        let (id, name) = line.split_once('=').expect("id=name line");
        assert_eq!(
            de.get(&format!("emoji.{id}")).map(String::as_str),
            Some(name),
            "emoji.{id}"
        );
        count += 1;
    }
    assert_eq!(count, 64);
}
