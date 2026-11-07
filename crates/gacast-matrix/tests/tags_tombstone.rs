#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Room tags and room upgrades through `MatrixService`, on Synapse and Conduit: a favourite or
//! low priority tag set by the user reaches the server's `m.tag` account data, which a second
//! client of the same user reads back, and the two tags exclude each other. A room another
//! user upgrades through the room upgrade endpoint reports its successor, the user joins the
//! new room from it through `JoinSuccessor`, the new room links back to its predecessor, and the old room leaves the
//! list.
//!
//! No exclusions: `m.tag` and `POST /rooms/{id}/upgrade` are in the spec and both servers
//! implement them.

use gacast_core::{Command, Membership, RoomTag};
use gacast_testbed::ServerKind;
use matrix_sdk::{
    Client,
    config::SyncSettings,
    ruma::{
        RoomVersionId,
        api::client::room::{
            create_room::v3::{Request as CreateRoom, RoomPreset},
            upgrade_room::v3::Request as UpgradeRoom,
        },
    },
};
use tempfile::tempdir;

mod common;
use common::*;

/// A second, bare client of a user that is already registered.
async fn second_login(tb: &gacast_testbed::Testbed, user: &str, pw: &str) -> Client {
    let c = Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .expect("client");
    c.matrix_auth()
        .login_username(user, pw)
        .send()
        .await
        .expect("login");
    c
}

/// Bob's public room named `name`, which alice joins in the app.
async fn joined_room(
    tb: &gacast_testbed::Testbed,
    app: &App,
    bob: &Client,
    name: &str,
) -> matrix_sdk::Room {
    let mut req = CreateRoom::new();
    req.name = Some(name.into());
    req.preset = Some(RoomPreset::PublicChat);
    let room = bob.create_room(req).await.unwrap();
    app.login(tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: room.room_id().to_string(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == name)
    })
    .await;
    room
}

/// The tags alice's second client reads from the server, once they match `want`.
async fn server_tags(alice: &Client, room: &matrix_sdk::ruma::RoomId, want: (bool, bool)) {
    let mut seen = (false, false);
    for _ in 0..50 {
        alice.sync_once(SyncSettings::default()).await.unwrap();
        let room = alice.get_room(room).expect("alice is in the room");
        let tags = room.tags().await.unwrap().unwrap_or_default();
        seen = (
            tags.contains_key(&matrix_sdk::ruma::events::tag::TagName::Favorite),
            tags.contains_key(&matrix_sdk::ruma::events::tag::TagName::LowPriority),
        );
        if seen == want {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the server has (favourite, low priority) = {seen:?}, not {want:?}");
}

async fn tags_reach_the_server_and_exclude_each_other(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    let room = joined_room(&tb, &app, &bob, "Tagged").await;
    let rid = room_named(&app, "Tagged");
    let alice = second_login(&tb, "alice", "pw-alice-1").await;

    app.dispatch(Command::SetRoomTag {
        room: rid.clone(),
        tag: Some(RoomTag::Favourite),
    });
    app.wait_for("the room is a favourite", |l| {
        l.core.state().room_tags.get(&rid) == Some(&RoomTag::Favourite)
    })
    .await;
    server_tags(&alice, room.room_id(), (true, false)).await;

    // Low priority replaces the favourite tag.
    app.dispatch(Command::SetRoomTag {
        room: rid.clone(),
        tag: Some(RoomTag::LowPriority),
    });
    app.wait_for("the room is low priority", |l| {
        l.core.state().room_tags.get(&rid) == Some(&RoomTag::LowPriority)
    })
    .await;
    server_tags(&alice, room.room_id(), (false, true)).await;

    app.dispatch(Command::SetRoomTag {
        room: rid.clone(),
        tag: None,
    });
    app.wait_for("the room has no tag", |l| {
        !l.core.state().room_tags.contains_key(&rid)
    })
    .await;
    server_tags(&alice, room.room_id(), (false, false)).await;

    // Another client sets both tags. The app shows a favourite, and clearing removes both.
    {
        use matrix_sdk::ruma::events::tag::{TagInfo, TagName};
        let second = alice
            .get_room(room.room_id())
            .expect("alice is in the room");
        second
            .set_tag(TagName::Favorite, TagInfo::new())
            .await
            .unwrap();
        second
            .set_tag(TagName::LowPriority, TagInfo::new())
            .await
            .unwrap();
    }
    server_tags(&alice, room.room_id(), (true, true)).await;
    app.wait_for("the room with both tags is a favourite", |l| {
        l.core.state().room_tags.get(&rid) == Some(&RoomTag::Favourite)
    })
    .await;
    app.dispatch(Command::SetRoomTag {
        room: rid.clone(),
        tag: None,
    });
    server_tags(&alice, room.room_id(), (false, false)).await;
    app.wait_for("the room has no tag again", |l| {
        !l.core.state().room_tags.contains_key(&rid)
    })
    .await;
    tb.shutdown().await.unwrap();
}

async fn an_upgraded_room_leads_to_its_successor(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    let room = joined_room(&tb, &app, &bob, "Old room").await;
    let old = room_named(&app, "Old room");

    // Bob upgrades the room. Version 10 is stable on both servers.
    let upgrade = bob
        .send(UpgradeRoom::new(
            room.room_id().to_owned(),
            RoomVersionId::V10,
        ))
        .await
        .expect("upgrade the room");
    let new = gacast_core::RoomId::new(upgrade.replacement_room.to_string()).unwrap();

    app.wait_for("the old room names its successor", |l| {
        gacast_core::successor_of(l.core.state(), &old) == Some(&new)
    })
    .await;
    // Not joined yet: the old room stays in the list so its banner can offer the join.
    assert!(!gacast_core::replaced_and_joined(
        app.sink.lock().core.state(),
        &old
    ));

    {
        let l = app.sink.lock();
        let r = l.core.state().replacements.get(&old).cloned().unwrap();
        assert!(!r.via.is_empty(), "the tombstone sender's server is a via");
    }
    // Join the way the banner does: the adapter names the via servers.
    app.dispatch(Command::JoinSuccessor { room: old.clone() });
    assert!(app.sink.lock().core.state().successor_joins.contains(&old));
    app.wait_for("the join finished", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, gacast_core::Event::SuccessorJoined { room, .. } if *room == old))
    })
    .await;
    {
        let l = app.sink.lock();
        let state = l.core.state();
        assert!(
            state.successor_errors.is_empty(),
            "joining failed: {:?}",
            state.successor_errors
        );
        assert!(state.successor_joins.is_empty());
    }
    app.wait_for("alice is in the new room", |l| {
        l.core
            .state()
            .rooms
            .iter()
            .any(|r| r.id == new && r.membership == Membership::Joined)
    })
    .await;
    app.wait_for("the new room links back to the old one", |l| {
        gacast_core::predecessor_of(l.core.state(), &new) == Some(&old)
    })
    .await;
    let s = app.sink.lock();
    let state = s.core.state();
    assert!(gacast_core::replaced_and_joined(state, &old));
    let listed = gacast_core::arrange(state, state.rooms.clone());
    assert!(
        listed.iter().all(|r| r.id != old),
        "the old room left the list"
    );
    assert!(listed.iter().any(|r| r.id == new));
    // The old room's history still opens from the link.
    assert!(state.rooms.iter().any(|r| r.id == old));
    drop(s);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(tags_reach_the_server_and_exclude_each_other);
gacast_testbed::server_matrix!(an_upgraded_room_leads_to_its_successor);
