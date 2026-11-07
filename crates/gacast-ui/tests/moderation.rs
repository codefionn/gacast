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
    assert!(offered.contains(&members::moderate("Mallory")));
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
    click(&ui, &mut sim, Role::Button, &members::moderate("Mallory"));
    assert!(!mentions(&sim, members::KICK));
    click(&ui, &mut sim, Role::MenuItem, members::UNBAN);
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
    assert!(mentions(&sim, "This server does not support this."));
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
