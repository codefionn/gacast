//! Leaving a room from its row menu and the header, and the Invite buttons, which show only
//! where the power levels let the user invite.

mod common;

use common::{click, serial, settle, start};
use gacast_core::{Command, Event, RoomRights, UserProfile};
use gacast_ui::{RecordingSink, Ui, fixtures, names};
use schnellui::a11y::Role;
use schnellui::accesskit_action::Action;
use schnellui::testing::Simulator;

fn open_help() -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    (ui, sim, sink)
}

fn rights(ui: &Ui, sim: &mut Simulator, can_invite: bool) {
    ui.apply_event(Event::RoomRightsChanged {
        room: fixtures::room_id("help"),
        rights: RoomRights {
            can_invite,
            last_admin: false,
            public: true,
        },
    });
    settle(ui, sim);
}

#[test]
fn the_row_menu_asks_before_leaving_and_leave_sends_the_leave() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    sink.clear();
    sim.action(Action::ShowContextMenu, Role::Button, Some("general"), None)
        .unwrap();
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::MenuItem, names::leave::MENU);
    let room = fixtures::room_id("general");
    assert_eq!(
        sink.commands(),
        vec![Command::LoadRoomRights { room: room.clone() }]
    );
    assert!(
        sim.find(Role::Button, Some(names::leave::CONFIRM)).is_ok(),
        "the question shows"
    );
    // Leave waits until the room is checked, so a last admin is warned first.
    assert!(sim.has_state(Role::Button, Some(names::leave::CONFIRM), "disabled"));
    ui.apply_event(Event::RoomRightsChanged {
        room: room.clone(),
        rights: RoomRights {
            can_invite: true,
            last_admin: false,
            public: true,
        },
    });
    settle(&ui, &mut sim);
    sink.clear();
    click(&ui, &mut sim, Role::Button, names::leave::CONFIRM);
    assert_eq!(sink.commands(), vec![Command::LeaveRoom { room }]);
}

#[test]
fn the_header_leaves_the_open_room() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help();
    sink.clear();
    click(&ui, &mut sim, Role::Button, "Room options");
    click(&ui, &mut sim, Role::MenuItem, names::leave::BUTTON);
    assert_eq!(
        sink.commands(),
        vec![Command::LoadRoomRights {
            room: fixtures::room_id("help")
        }]
    );
}

#[test]
fn invite_shows_only_with_the_power_to_invite() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help();
    assert!(sim.find(Role::Button, Some(names::invite::BUTTON)).is_err());
    rights(&ui, &mut sim, false);
    assert!(sim.find(Role::Button, Some(names::invite::BUTTON)).is_err());
    rights(&ui, &mut sim, true);
    assert!(sim.find(Role::Button, Some(names::invite::BUTTON)).is_ok());
}

/// The member panel has no Invite of its own: the header's is the one.
#[test]
fn the_member_panel_does_not_repeat_invite() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help();
    rights(&ui, &mut sim, true);
    ui.dispatch(Command::OpenMembers);
    settle(&ui, &mut sim);
    let invites = common::flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.role == "button" && n.name.as_deref() == Some(names::invite::BUTTON))
        .count();
    assert_eq!(invites, 1, "the header's alone");
}

#[test]
fn typing_searches_and_a_pick_previews_before_the_invite() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help();
    rights(&ui, &mut sim, true);
    click(&ui, &mut sim, Role::Button, names::invite::BUTTON);
    sink.clear();
    common::type_into(&ui, &mut sim, names::invite::FIELD, "bob");
    let room = fixtures::room_id("help");
    assert_eq!(
        sink.commands(),
        vec![Command::SearchUsers {
            room: room.clone(),
            term: "bob".into()
        }]
    );
    ui.apply_event(Event::UsersFound {
        room: room.clone(),
        term: "bob".into(),
        result: Ok(vec![UserProfile {
            user: fixtures::user_id("bob"),
            name: Some("Bob".into()),
            avatar: None,
        }]),
    });
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Bob");
    assert!(sim.find(Role::Group, Some(names::invite::PREVIEW)).is_ok());
    sink.clear();
    click(&ui, &mut sim, Role::Button, names::invite::SEND);
    assert_eq!(
        sink.commands(),
        vec![Command::SendInvite {
            room,
            user: fixtures::user_id("bob")
        }]
    );
}

/// Leave space in a space's menu asks first, in the words of a space, and the list of the
/// space gives way to the homeserver's once the space is left.
#[test]
fn a_space_is_left_from_its_menu() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    let space = fixtures::room_id("rust");
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    sink.clear();
    sim.action(
        Action::ShowContextMenu,
        Role::Group,
        Some("Rust Lang"),
        None,
    )
    .unwrap();
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::MenuItem, names::leave::SPACE_MENU);
    assert_eq!(
        sink.commands(),
        vec![Command::LoadRoomRights {
            room: space.clone()
        }]
    );
    assert!(common::mentions(&sim, names::leave::ABOUT_SPACE));
    assert!(sim.has_state(Role::Button, Some(names::leave::CONFIRM), "disabled"));
    ui.apply_event(Event::RoomRightsChanged {
        room: space.clone(),
        rights: RoomRights {
            can_invite: true,
            last_admin: true,
            public: false,
        },
    });
    settle(&ui, &mut sim);
    assert!(common::mentions(&sim, names::leave::LAST_ADMIN_SPACE));
    assert!(common::mentions(&sim, names::leave::PRIVATE_SPACE));
    sink.clear();
    click(&ui, &mut sim, Role::Button, names::leave::CONFIRM);
    assert_eq!(
        sink.commands(),
        vec![Command::LeaveRoom {
            room: space.clone()
        }]
    );
    ui.apply_event(Event::RoomLeft {
        room: space,
        error: None,
    });
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some(names::leave::CONFIRM)).is_err());
    assert_eq!(
        ui.with_state(|s| s.selection.clone()),
        gacast_core::Selection::Homeserver
    );
}
