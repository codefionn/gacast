#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! The power levels editor through `MatrixService`, on Synapse and Conduit: the room's levels
//! load into the editor with the user's own level, a promotion to moderator and a new invite
//! level go out as one `m.room.power_levels` change, and another member reads both back.
//! A member at the default level gets the editor read-only. (Conduit lets a moderator send
//! `m.room.power_levels` in a public room, so the read-only check runs before the promotion.)
//!
//! No exclusions: `m.room.power_levels` is a plain state event, so every test runs on both
//! servers.

use gacast_core::{Command, PowerDialogState, PowerDraft, PowerField, UserId};
use gacast_testbed::ServerKind;
use matrix_sdk::ruma::{
    UserId as SdkUserId,
    api::client::room::create_room::v3::{Request as CreateRoom, RoomPreset},
    events::room::power_levels::UserPowerLevel,
    int,
};
use tempfile::tempdir;

mod common;
use common::*;

async fn promote_and_change_the_invite_level(server: ServerKind) {
    let tb = testbed(server).await;
    let alice_bare = other_client(&tb, "alice", "pw-alice-1").await;
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Roles".into());
    req.preset = Some(RoomPreset::PublicChat);
    let room = alice_bare.create_room(req).await.unwrap();
    bob.join_room_by_id(room.room_id()).await.unwrap();
    let bob_id = UserId::new(format!("@bob:{}", tb.server_name())).unwrap();
    let alice_id = UserId::new(format!("@alice:{}", tb.server_name())).unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Roles")
    })
    .await;
    let rid = room_named(&app, "Roles");
    app.dispatch(Command::SelectRoom(rid.clone()));

    app.dispatch(Command::OpenPowerLevels {
        room: rid.clone(),
        member: Some(bob_id.clone()),
    });
    app.wait_for("the levels loaded", |l| {
        l.core
            .state()
            .power_levels
            .as_ref()
            .is_some_and(|d| d.loaded.is_some())
    })
    .await;
    {
        let l = app.sink.lock();
        let d = l.core.state().power_levels.clone().unwrap();
        let loaded = d.loaded.unwrap();
        assert!(loaded.editable, "the creator may change the levels");
        assert_eq!(loaded.own, alice_id);
        assert!(loaded.levels.level_of(&alice_id) >= 100);
        assert_eq!(loaded.levels.level_of(&bob_id), 0);
    }

    // Bob, at the default level, may not change the levels: his editor is read-only.
    let bob_dir = tempdir().unwrap();
    let bob_app = App::start(bob_dir.path());
    bob_app.login(&tb, "bob", "pw-bob-1").await;
    bob_app
        .wait_for("room listed", |l| {
            l.core.state().rooms.iter().any(|r| r.name == "Roles")
        })
        .await;
    let bob_rid = room_named(&bob_app, "Roles");
    bob_app.dispatch(Command::OpenPowerLevels {
        room: bob_rid,
        member: None,
    });
    bob_app
        .wait_for("bob's levels loaded", |l| {
            l.core
                .state()
                .power_levels
                .as_ref()
                .is_some_and(|d| d.loaded.is_some())
        })
        .await;
    let d = bob_app
        .sink
        .lock()
        .core
        .state()
        .power_levels
        .clone()
        .unwrap();
    assert!(
        !d.editable(),
        "a member at level 0 may not change the power levels"
    );
    app.dispatch(Command::SavePowerLevels {
        room: rid.clone(),
        draft: PowerDraft {
            member: Some((bob_id.clone(), "50".into())),
            requirements: vec![(PowerField::Invite, "50".into())],
        },
        confirmed: false,
    });
    app.wait_for("the save went out", |l| {
        let state = l
            .core
            .state()
            .power_levels
            .as_ref()
            .map(|d| d.state.clone());
        assert!(
            !matches!(state, Some(PowerDialogState::Failed(_))),
            "the save failed: {state:?}"
        );
        state.is_none()
    })
    .await;

    // Bob reads both changes back from the room state.
    let bob_sdk = SdkUserId::parse(bob_id.as_str()).unwrap();
    let mut ok = false;
    for _ in 0..50 {
        bob.sync_once(
            matrix_sdk::config::SyncSettings::default()
                .timeout(std::time::Duration::from_millis(500)),
        )
        .await
        .unwrap();
        let levels = bob
            .get_room(room.room_id())
            .unwrap()
            .power_levels()
            .await
            .unwrap();
        if levels.for_user(&bob_sdk) == UserPowerLevel::Int(int!(50)) && levels.invite == int!(50) {
            ok = true;
            break;
        }
    }
    assert!(ok, "bob is a moderator and inviting needs 50");

    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(promote_and_change_the_invite_level);
