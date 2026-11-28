//! Moderation in the UI: roles in the member list, the member menu with Kick, Ban and Unban
//! as the power levels allow, the Banned section, the dialogs with a reason, and the Report
//! dialogs of a message and of the room.

mod common;

use common::{button_names, click, mentions, serial, settle, start, type_into};
use gacast_core::{Command, Event, ListDiff, ModerationAction, ReportTarget, RoomHeader};
use gacast_ui::names::{members, message, moderation, people, room_settings};
use gacast_ui::{RecordingSink, Ui, fixtures};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

fn help() -> gacast_core::RoomId {
    fixtures::room_id("help")
}

/// The help room open with its member list, the user at power level `own`.
fn member_list(own: i64) -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::RoomHeaderChanged {
        room: help(),
        header: RoomHeader {
            name: "help".to_owned(),
            topic: None,
            encrypted: true,
            members: 5,
        },
    });
    ui.apply_event(Event::TimelineChanged {
        room: help(),
        diff: ListDiff::Reset(fixtures::action_messages()),
    });
    ui.apply_event(Event::MembersChanged {
        room: help(),
        members: fixtures::members(),
    });
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, &people::members(5));
    ui.apply_event(Event::ModerationChanged(fixtures::moderation("help", own)));
    settle(&ui, &mut sim);
    sink.clear();
    (ui, sim, sink)
}

fn menus(sim: &Simulator) -> Vec<String> {
    button_names(sim)
        .into_iter()
        .filter(|n| n.starts_with("Moderate "))
        .collect()
}

#[test]
fn roles_and_the_banned_section_show_for_everyone() {
    let _guard = serial();
    let (_ui, sim, _sink) = member_list(0);
    let id = |l: &str| fixtures::user_id(l).as_str().to_owned();
    assert!(mentions(
        &sim,
        &format!("{}, {}", id("bob"), members::MODERATOR)
    ));
    assert!(mentions(
        &sim,
        &format!("{}, {}", id("carol"), members::custom(20))
    ));
    assert!(
        !mentions(&sim, &format!("{},", id("dave"))),
        "default level: no role"
    );
    assert!(mentions(&sim, members::BANNED));
    assert!(button_names(&sim).contains(&"Mallory".to_owned()));
    assert!(menus(&sim).is_empty(), "a plain member gets no actions");
}

#[test]
fn an_admin_kicks_with_a_reason() {
    let _guard = serial();
    let (ui, mut sim, sink) = member_list(100);
    // Nobody at her own level or above, and not herself.
    let offered = menus(&sim);
    assert!(offered.contains(&members::moderate("Dave")));
    // A banned person has Unban beside their row, not a menu.
    assert!(!offered.contains(&members::moderate("Mallory")));
    assert!(button_names(&sim).contains(&members::unban("Mallory")));
    assert!(!offered.contains(&members::moderate("Alice")));
    click(&ui, &mut sim, Role::Button, &members::moderate("Dave"));
    click(&ui, &mut sim, Role::MenuItem, members::KICK);
    assert!(mentions(&sim, &moderation::kick("Dave")));
    type_into(&ui, &mut sim, moderation::REASON, " flooding ");
    click(&ui, &mut sim, Role::Button, &moderation::kick("Dave"));
    let kick = Command::Moderate {
        room: help(),
        user: fixtures::user_id("dave"),
        action: ModerationAction::Kick,
        reason: "flooding".into(),
    };
    assert_eq!(sink.commands(), vec![kick]);
    assert!(mentions(&sim, "Sending to the server…"));
    ui.apply_event(Event::Moderated {
        room: help(),
        user: fixtures::user_id("dave"),
        action: ModerationAction::Kick,
        result: Ok(()),
    });
    settle(&ui, &mut sim);
    assert!(
        !mentions(&sim, &moderation::kick("Dave")),
        "the dialog closed"
    );
}

#[test]
fn a_banned_member_offers_only_unban_and_a_refusal_shows() {
    let _guard = serial();
    let (ui, mut sim, sink) = member_list(100);
    assert!(!button_names(&sim).contains(&members::moderate("Mallory")));
    click(&ui, &mut sim, Role::Button, &members::unban("Mallory"));
    click(&ui, &mut sim, Role::Button, &moderation::unban("Mallory"));
    assert_eq!(
        sink.commands(),
        vec![Command::Moderate {
            room: help(),
            user: fixtures::user_id("mallory"),
            action: ModerationAction::Unban,
            reason: String::new(),
        }]
    );
    ui.apply_event(Event::Moderated {
        room: help(),
        user: fixtures::user_id("mallory"),
        action: ModerationAction::Unban,
        result: Err(common::raw("M_FORBIDDEN")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, &moderation::failed_unban("Mallory")));
}

#[test]
fn a_moderator_cannot_touch_a_moderator() {
    let _guard = serial();
    let (_ui, sim, _sink) = member_list(50);
    let offered = menus(&sim);
    assert!(offered.contains(&members::moderate("Carol")));
    assert!(!offered.contains(&members::moderate("Bob")), "same level");
}

#[test]
fn a_message_report_sends_its_reason() {
    let _guard = serial();
    let (ui, mut sim, sink) = member_list(0);
    let items = fixtures::action_messages();
    let theirs = items.last().unwrap();
    ui.toggle_message_actions(&theirs.id);
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, message::REPORT);
    assert!(mentions(&sim, moderation::REPORT_MESSAGE));
    type_into(&ui, &mut sim, moderation::REASON, "phishing");
    click(&ui, &mut sim, Role::Button, moderation::SEND_REPORT);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::Report {
            room: help(),
            target: ReportTarget::Event(theirs.event_id.clone().unwrap()),
            reason: "phishing".into(),
        })
    );
}

#[test]
fn the_room_menu_reports_the_room_and_shows_a_refusal() {
    let _guard = serial();
    let (ui, mut sim, sink) = member_list(0);
    click(&ui, &mut sim, Role::Button, members::ROOM_MENU);
    click(&ui, &mut sim, Role::MenuItem, members::REPORT_ROOM);
    click(&ui, &mut sim, Role::Button, moderation::SEND_REPORT);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::Report {
            room: help(),
            target: ReportTarget::Room,
            reason: String::new(),
        })
    );
    ui.apply_event(Event::Reported {
        room: help(),
        target: ReportTarget::Room,
        result: Err(common::raw("M_UNRECOGNIZED")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, moderation::REPORT_FAILED));
    assert!(mentions(
        &sim,
        "Your server does not support reporting rooms."
    ));
}

#[test]
fn the_room_menu_opens_room_settings() {
    let _guard = serial();
    let (ui, mut sim, _sink) = member_list(0);
    assert!(
        sim.find(Role::Button, Some(room_settings::OPEN)).is_err(),
        "the header has no Settings button of its own"
    );
    click(&ui, &mut sim, Role::Button, members::ROOM_MENU);
    click(&ui, &mut sim, Role::MenuItem, room_settings::OPEN);
    assert!(ui.with_state(|s| s.room_settings.as_ref().is_some_and(|p| p.open)));
}

/// The help room's settings open for an admin, with nothing sent yet.
fn admin_settings() -> (Ui, Simulator, RecordingSink) {
    use gacast_core::{HistoryVisibility, JoinRule, RoomSettings, SettingsPower};
    let (ui, mut sim, sink) = member_list(100);
    click(&ui, &mut sim, Role::Button, members::ROOM_MENU);
    click(&ui, &mut sim, Role::MenuItem, room_settings::OPEN);
    ui.apply_event(Event::RoomSettingsChanged {
        room: help(),
        settings: RoomSettings {
            name: "help".into(),
            topic: "Questions about Rust".into(),
            avatar: None,
            join_rule: JoinRule::Invite,
            history: HistoryVisibility::Shared,
            canonical_alias: None,
            alt_aliases: Vec::new(),
            encrypted: true,
            published: Some(false),
            server: "synapse.test".into(),
            power: SettingsPower {
                name: true,
                topic: true,
                avatar: true,
                join_rule: true,
                history: true,
                aliases: true,
                encryption: true,
                directory: true,
            },
        },
    });
    settle(&ui, &mut sim);
    sink.clear();
    (ui, sim, sink)
}

fn setting_changes(sink: &RecordingSink) -> Vec<gacast_core::SettingChange> {
    sink.commands()
        .into_iter()
        .filter_map(|c| match c {
            Command::ChangeRoomSetting { change, .. } => Some(change),
            _ => None,
        })
        .collect()
}

/// The name saves like every other setting: on its own, when the keyboard leaves the field,
/// also after the dialog was built again while the field had it. There is no Save to press.
#[test]
fn the_room_name_saves_when_its_field_loses_the_keyboard() {
    use gacast_core::{JoinRule, SettingChange};
    use schnellui::UiKey;
    let _guard = serial();
    let (ui, mut sim, sink) = admin_settings();
    assert!(sim.find(Role::Button, Some("Save")).is_err(), "no Save");
    assert!(sim.find(Role::Button, Some(room_settings::DONE)).is_ok());
    sim.focus(Role::TextInput, Some(room_settings::NAME))
        .expect("focus");
    sim.type_text("s");
    settle(&ui, &mut sim);
    assert!(
        setting_changes(&sink).is_empty(),
        "typing alone sends nothing"
    );
    // Another setting saving builds the dialog again while the field has the keyboard.
    ui.change_room_setting(SettingChange::JoinRule(JoinRule::Public));
    settle(&ui, &mut sim);
    assert_eq!(
        sim.focused().and_then(|n| n.name).as_deref(),
        Some(room_settings::NAME),
        "the field keeps the keyboard"
    );
    assert_eq!(
        setting_changes(&sink),
        vec![SettingChange::JoinRule(JoinRule::Public)],
        "building the dialog again sends no half-typed name"
    );
    sink.clear();
    sim.key(UiKey::Tab { shift: false });
    settle(&ui, &mut sim);
    assert_eq!(
        setting_changes(&sink),
        vec![SettingChange::Name("helps".into())]
    );
}

/// Enter sends the topic at once and the field keeps the keyboard. A topic that failed is
/// not sent again when the field is left, only by Enter.
#[test]
fn enter_saves_the_topic_and_a_refusal_waits_for_enter() {
    use gacast_core::{SettingChange, SettingsField};
    use schnellui::UiKey;
    let _guard = serial();
    let (ui, mut sim, sink) = admin_settings();
    sim.focus(Role::TextInput, Some(room_settings::TOPIC))
        .expect("focus");
    sim.type_text("!");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    let topic = SettingChange::Topic("Questions about Rust!".into());
    assert_eq!(setting_changes(&sink), vec![topic.clone()]);
    assert_eq!(
        sim.focused().and_then(|n| n.name).as_deref(),
        Some(room_settings::TOPIC),
        "the field keeps the keyboard"
    );
    // A failure that is not about rights, so the field stays open for another try.
    ui.apply_event(Event::RoomSettingSaved {
        room: help(),
        field: SettingsField::Topic,
        error: Some(gacast_core::Message::new("err.external").with("error", "M_LIMIT_EXCEEDED")),
    });
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some(room_settings::UNDO)).is_ok());
    sink.clear();
    sim.key(UiKey::Tab { shift: false });
    settle(&ui, &mut sim);
    assert!(
        setting_changes(&sink).is_empty(),
        "leaving sends no refused words again"
    );
    sim.focus(Role::TextInput, Some(room_settings::TOPIC))
        .expect("focus");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(setting_changes(&sink), vec![topic]);
}

/// A topic the server refuses as not allowed keeps the typed words in a field that is not
/// greyed, with Undo under it. It wears no lock, and the note over the tabs, which counts
/// the locked settings, does not show: the refusal's own line says why.
#[test]
fn a_refusal_for_want_of_rights_keeps_the_words_with_undo() {
    use gacast_core::SettingsField;
    use schnellui::UiKey;
    let _guard = serial();
    let (ui, mut sim, _sink) = admin_settings();
    assert!(!sim.has_state(Role::TextInput, Some(room_settings::TOPIC), "disabled"));
    sim.focus(Role::TextInput, Some(room_settings::TOPIC))
        .expect("focus");
    sim.type_text("!");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    ui.apply_event(Event::RoomSettingSaved {
        room: help(),
        field: SettingsField::Topic,
        error: Some(gacast_core::Message::new("err.forbidden")),
    });
    settle(&ui, &mut sim);
    assert!(!sim.has_state(Role::TextInput, Some(room_settings::TOPIC), "disabled"));
    assert!(sim.find(Role::Button, Some(room_settings::UNDO)).is_ok());
    assert!(!mentions(&sim, room_settings::SOME_RIGHTS));
    assert!(mentions(&sim, room_settings::NOT_SAVED));
}

/// The dialog opens on its first page. A tab shows its page, and the dialog opened again
/// starts on the first page.
#[test]
fn the_tabs_show_one_page_at_a_time() {
    let _guard = serial();
    let (ui, mut sim, _sink) = admin_settings();
    assert!(sim.find(Role::TextInput, Some(room_settings::NAME)).is_ok());
    assert!(sim.find(Role::Radio, Some(room_settings::PUBLIC)).is_err());
    click(&ui, &mut sim, Role::Tab, room_settings::ACCESS);
    assert!(sim.find(Role::Radio, Some(room_settings::PUBLIC)).is_ok());
    assert!(
        sim.find(Role::TextInput, Some(room_settings::NAME))
            .is_err()
    );
    click(&ui, &mut sim, Role::Button, room_settings::DONE);
    click(&ui, &mut sim, Role::Button, members::ROOM_MENU);
    click(&ui, &mut sim, Role::MenuItem, room_settings::OPEN);
    assert!(sim.find(Role::TextInput, Some(room_settings::NAME)).is_ok());
}
