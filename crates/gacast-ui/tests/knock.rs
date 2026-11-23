//! Knocking in the UI: the Requests to join section of the member list sends Approve and
//! Deny with the typed reason, disables its controls while an answer is on its way, and
//! offers neither to a user without the power. Explore offers the invite once a member let
//! the user in.

mod common;

use common::{button_names, click, mentions, serial, settle, start, type_into};
use gacast_core::{
    Command, Event, KnockRequest, KnockRequests, ListDiff, PendingOp, RoomHeader, UserId,
};
use gacast_ui::names::{knock, people, sidebar};
use gacast_ui::{RecordingSink, Ui, fixtures};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

fn help() -> gacast_core::RoomId {
    fixtures::room_id("help")
}

fn requests(can_invite: bool, can_kick: bool) -> KnockRequests {
    let request = |local: &str, name: &str, reason: Option<&str>| KnockRequest {
        user: fixtures::user_id(local),
        name: Some(name.to_owned()),
        avatar: None,
        reason: reason.map(str::to_owned),
    };
    KnockRequests {
        room: help(),
        requests: vec![
            request("frank", "Frank", Some("I run the meetup")),
            request("grace", "Grace", None),
        ],
        can_invite,
        can_kick,
    }
}

/// The help room open with its member list and two requests to join.
fn member_list(can_invite: bool, can_kick: bool) -> (Ui, Simulator, RecordingSink) {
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
    ui.apply_event(Event::MembersChanged {
        room: help(),
        members: fixtures::members(),
    });
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, &people::members(5));
    ui.apply_event(Event::KnockRequestsChanged(requests(can_invite, can_kick)));
    settle(&ui, &mut sim);
    sink.clear();
    (ui, sim, sink)
}

fn user(local: &str) -> UserId {
    fixtures::user_id(local)
}

#[test]
fn deny_and_approve_send_their_commands() {
    let _guard = serial();
    let (ui, mut sim, sink) = member_list(true, true);
    assert!(mentions(&sim, knock::REQUESTS));
    assert!(mentions(&sim, "Message: I run the meetup"));
    // The first Deny asks for the reason in Frank's row and sends nothing.
    assert!(!mentions(&sim, knock::DENY_REASON));
    click(&ui, &mut sim, Role::Button, &knock::deny("Frank"));
    assert!(sink.commands().is_empty());
    assert!(mentions(&sim, knock::DENY_REASON));
    assert!(mentions(&sim, "Frank can read this reason."));
    type_into(&ui, &mut sim, knock::DENY_REASON, "  not this month ");
    click(&ui, &mut sim, Role::Button, &knock::deny("Frank"));
    assert_eq!(
        sink.commands(),
        vec![Command::DenyKnock {
            room: help(),
            user: user("frank"),
            reason: Some("not this month".into()),
        }]
    );
    // While the answer is on its way, nothing else goes and the controls are disabled.
    assert!(mentions(&sim, "Sending your answer…"));
    for name in [knock::approve("Grace"), knock::deny("Grace")] {
        assert!(
            sim.has_state(Role::Button, Some(&name), "disabled"),
            "{name}"
        );
    }
    // The reason went with its denial.
    assert!(!mentions(&sim, knock::DENY_REASON));
    sink.clear();
    ui.apply_event(Event::OpFinished {
        op: PendingOp::AnswerKnock,
        error: None,
    });
    settle(&ui, &mut sim);
    assert!(!sim.has_state(Role::Button, Some(&knock::approve("Grace")), "disabled"));
    click(&ui, &mut sim, Role::Button, &knock::approve("Grace"));
    assert_eq!(
        sink.commands(),
        vec![Command::ApproveKnock {
            room: help(),
            user: user("grace"),
        }]
    );
}

#[test]
fn a_deny_without_a_reason_sends_none() {
    let _guard = serial();
    let (ui, mut sim, sink) = member_list(true, true);
    click(&ui, &mut sim, Role::Button, &knock::deny("Grace"));
    click(&ui, &mut sim, Role::Button, &knock::deny("Grace"));
    assert_eq!(
        sink.commands(),
        vec![Command::DenyKnock {
            room: help(),
            user: user("grace"),
            reason: None,
        }]
    );
}

#[test]
fn a_reason_stays_with_the_request_it_was_typed_for() {
    let _guard = serial();
    let (ui, mut sim, sink) = member_list(true, true);
    click(&ui, &mut sim, Role::Button, &knock::deny("Frank"));
    type_into(&ui, &mut sim, knock::DENY_REASON, "not this month");
    // Cancel closes it and drops the words; Grace's reason starts empty.
    click(&ui, &mut sim, Role::Button, knock::KEEP);
    assert!(!mentions(&sim, knock::DENY_REASON));
    click(&ui, &mut sim, Role::Button, &knock::deny("Grace"));
    click(&ui, &mut sim, Role::Button, &knock::deny("Grace"));
    assert_eq!(
        sink.commands(),
        vec![Command::DenyKnock {
            room: help(),
            user: user("grace"),
            reason: None,
        }]
    );
}

#[test]
fn answers_hide_without_the_power() {
    let _guard = serial();
    let (_ui, sim, _sink) = member_list(false, false);
    assert!(mentions(&sim, knock::REQUESTS), "the requests still show");
    let buttons = button_names(&sim);
    for name in [
        knock::approve("Frank"),
        knock::deny("Frank"),
        knock::approve("Grace"),
        knock::deny("Grace"),
    ] {
        assert!(!buttons.contains(&name), "{name}");
    }
    assert!(!mentions(&sim, knock::DENY_REASON));
    assert!(mentions(
        &sim,
        "You don't have permission to respond to join requests in this room."
    ));
}

#[test]
fn invite_only_or_kick_only_shows_its_answer() {
    let _guard = serial();
    let (_ui, sim, _sink) = member_list(true, false);
    let buttons = button_names(&sim);
    assert!(buttons.contains(&knock::approve("Frank")));
    assert!(!buttons.contains(&knock::deny("Frank")));
    assert!(!mentions(&sim, knock::DENY_REASON));
    drop(sim);
    let (_ui, sim, _sink) = member_list(false, true);
    let buttons = button_names(&sim);
    assert!(!buttons.contains(&knock::approve("Frank")));
    assert!(buttons.contains(&knock::deny("Frank")));
}

#[test]
fn explore_offers_the_invite_after_an_approval() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, sidebar::EXPLORE);
    let mut rooms = fixtures::public_rooms();
    rooms.insert(1, fixtures::knock_public_room());
    ui.apply_event(Event::PublicRooms(rooms));
    ui.apply_event(Event::Knocked {
        room: fixtures::knock_public_room().id,
        result: Ok(()),
    });
    settle(&ui, &mut sim);
    assert!(button_names(&sim).contains(&knock::requested("Book club")));
    // The approval: the knock leaves the server's set and the invite arrives.
    ui.apply_event(Event::KnockedRooms(Default::default()));
    settle(&ui, &mut sim);
    ui.apply_event(Event::RoomsChanged(ListDiff::PushBack(fixtures::invited(
        "pub-books",
        "Book club",
        false,
        "Alice",
    ))));
    settle(&ui, &mut sim);
    let buttons = button_names(&sim);
    assert!(!buttons.contains(&knock::ask("Book club")), "{buttons:?}");
    sink.clear();
    click(&ui, &mut sim, Role::Button, &knock::accept("Book club"));
    assert_eq!(
        sink.commands(),
        vec![Command::AcceptInvite {
            room: fixtures::knock_public_room().id,
        }]
    );
}
