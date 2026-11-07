#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! The core sync tests again, with classic `/sync` v2 forced through
//! `MatrixConfig::force_sync_v2`. Synapse has sliding sync, so without the
//! switch it would never run this path. `sliding_sync_is_used_where_the_server_has_it`
//! checks the other direction.
//!
//! Exclusions:
//! - `sliding_sync_is_used_where_the_server_has_it`: `Capability::SlidingSync`
//!   (Conduit's sliding sync room list lacks invites and left rooms)
//!
//! `a_server_without_usable_sliding_sync_runs_on_classic_sync` runs on the
//! Conduit stack and is not part of the matrix. Every other test runs on
//! Synapse and Conduit.

use gacast_core::{Command, Event, ListDiff, Membership, NewRoom, PendingOp, SyncMode};
use gacast_testbed::{ServerKind, Stack, Testbed};
use matrix_sdk::ruma::{
    api::client::room::create_room::v3::{Request as CreateRoom, RoomPreset},
    events::room::message::RoomMessageEventContent,
};
use tempfile::tempdir;

mod common;
use common::*;

mod sync_v2 {
    use super::*;

    fn is_v2(l: &Log) -> bool {
        l.core.state().sync_mode == Some(SyncMode::V2)
    }

    async fn space_appears(server: ServerKind) {
        let tb = testbed(server).await;
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1")
            .await
            .unwrap();
        let dir = tempdir().unwrap();
        let app = App::start_v2(dir.path());
        app.login(&tb, "alice", "pw-alice-1").await;
        app.dispatch(Command::CreateRoom(NewRoom::space("Rust Club")));
        app.wait_for("space in state", |l| {
            l.core.state().spaces.iter().any(|s| s.name == "Rust Club")
        })
        .await;
        app.wait_for("created", |l| {
            l.events.iter().any(|e| {
                matches!(
                    e,
                    Event::OpFinished {
                        op: PendingOp::CreateRoom,
                        error: None
                    }
                )
            })
        })
        .await;
        let g = app.sink.lock();
        assert!(is_v2(&g), "the switch must force v2");
        let inserted = g.events.iter().any(|e| match e {
            Event::SpacesChanged(
                ListDiff::Insert { value, .. }
                | ListDiff::PushBack(value)
                | ListDiff::PushFront(value),
            ) => value.name == "Rust Club",
            Event::SpacesChanged(ListDiff::Append(v) | ListDiff::Reset(v)) => {
                v.iter().any(|s| s.name == "Rust Club")
            }
            _ => false,
        });
        assert!(inserted, "no insert diff: {:#?}", g.events);
        drop(g);
        tb.shutdown().await.unwrap();
    }

    gacast_testbed::server_matrix!(space_appears);

    async fn invite_appears_and_accepting_it_joins(server: ServerKind) {
        let tb = testbed(server).await;
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1")
            .await
            .unwrap();
        tb.homeserver(server)
            .unwrap()
            .register_user("bob", "pw-bob-1")
            .await
            .unwrap();
        let (da, db) = (tempdir().unwrap(), tempdir().unwrap());
        let alice = App::start(da.path());
        let bob = App::start_v2(db.path());
        alice.login(&tb, "alice", "pw-alice-1").await;
        bob.login(&tb, "bob", "pw-bob-1").await;
        alice.dispatch(Command::CreateDm {
            user: gacast_core::UserId::new(format!("@bob:{}", tb.server_name())).unwrap(),
        });
        bob.wait_for("invite", |l| {
            l.core.state().rooms.iter().any(|r| {
                r.is_dm
                    && matches!(&r.membership, Membership::Invited { inviter } if inviter.contains("alice"))
            })
        })
        .await;
        let id = bob
            .sink
            .lock()
            .core
            .state()
            .rooms
            .iter()
            .find(|r| r.is_invited())
            .unwrap()
            .id
            .clone();
        bob.dispatch(Command::AcceptInvite { room: id.clone() });
        bob.wait_for("joined", |l| {
            l.core
                .state()
                .rooms
                .iter()
                .any(|r| r.id == id && !r.is_invited() && r.is_dm)
        })
        .await;
        assert!(is_v2(&bob.sink.lock()));
        assert_eq!(bob.sink.lock().core.state().rooms.len(), 1);
        tb.shutdown().await.unwrap();
    }

    gacast_testbed::server_matrix!(invite_appears_and_accepting_it_joins);

    async fn timeline_receives_a_message(server: ServerKind) {
        let tb = testbed(server).await;
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1")
            .await
            .unwrap();
        let bob = other_client(&tb, "bob", "pw-bob-1").await;
        let mut req = CreateRoom::new();
        req.name = Some("Chat".into());
        req.preset = Some(RoomPreset::PublicChat);
        let room = bob.create_room(req).await.unwrap();
        let dir = tempdir().unwrap();
        let app = App::start_v2(dir.path());
        app.login(&tb, "alice", "pw-alice-1").await;
        app.dispatch(Command::Join {
            address: room.room_id().to_string(),
        });
        app.wait_for("room listed", |l| {
            l.core.state().rooms.iter().any(|r| r.name == "Chat")
        })
        .await;
        let id = app
            .sink
            .lock()
            .core
            .state()
            .rooms
            .iter()
            .find(|r| r.name == "Chat")
            .unwrap()
            .id
            .clone();
        app.dispatch(Command::SelectRoom(id.clone()));
        app.wait_for("timeline opened", |l| {
            l.events
                .iter()
                .any(|e| matches!(e, Event::TimelineChanged { .. }))
        })
        .await;
        room.send(RoomMessageEventContent::text_plain("hello from bob"))
            .await
            .unwrap();
        app.wait_for("message", |l| {
            l.core.state().timeline.as_ref().is_some_and(|(r, items)| {
                *r == id
                    && items.iter().any(|i| {
                        i.body.text().is_some_and(|t| t == "hello from bob")
                            && i.sender.as_str() == format!("@bob:{}", tb.server_name())
                    })
            })
        })
        .await;
        assert!(is_v2(&app.sink.lock()));
        tb.shutdown().await.unwrap();
    }

    gacast_testbed::server_matrix!(timeline_receives_a_message);

    async fn unread_count_follows_new_messages(server: ServerKind) {
        let tb = testbed(server).await;
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1")
            .await
            .unwrap();
        let bob = other_client(&tb, "bob", "pw-bob-1").await;
        let mut req = CreateRoom::new();
        req.name = Some("Pings".into());
        req.preset = Some(RoomPreset::PublicChat);
        let room = bob.create_room(req).await.unwrap();
        let dir = tempdir().unwrap();
        let app = App::start_v2(dir.path());
        app.login(&tb, "alice", "pw-alice-1").await;
        app.dispatch(Command::Join {
            address: room.room_id().to_string(),
        });
        app.wait_for("room listed", |l| {
            l.core.state().rooms.iter().any(|r| r.name == "Pings")
        })
        .await;
        for n in 0..2 {
            room.send(RoomMessageEventContent::text_plain(format!("ping {n}")))
                .await
                .unwrap();
        }
        app.wait_for("unread count", |l| {
            l.core
                .state()
                .rooms
                .iter()
                .any(|r| r.name == "Pings" && r.unread >= 1)
        })
        .await;
        tb.shutdown().await.unwrap();
    }

    gacast_testbed::server_matrix!(unread_count_follows_new_messages);

    async fn a_space_with_a_room_lists_the_room_under_it(server: ServerKind) {
        let tb = testbed(server).await;
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1")
            .await
            .unwrap();
        let dir = tempdir().unwrap();
        let app = App::start_v2(dir.path());
        app.login(&tb, "alice", "pw-alice-1").await;
        app.dispatch(Command::CreateRoom(NewRoom::space("Club")));
        app.wait_for("space", |l| {
            l.core.state().spaces.iter().any(|s| s.name == "Club")
        })
        .await;
        let space = app.sink.lock().core.state().spaces[0].id.clone();
        app.dispatch(Command::CreateRoom(NewRoom::room(
            "general",
            Some(space.clone()),
        )));
        app.wait_for("room under the space", |l| {
            l.core
                .state()
                .rooms
                .iter()
                .any(|r| r.name == "general" && r.parent_spaces.contains(&space))
        })
        .await;
        tb.shutdown().await.unwrap();
    }

    gacast_testbed::server_matrix!(a_space_with_a_room_lists_the_room_under_it);

    /// Where the server has sliding sync that gacast can run on, the adapter
    /// uses it.
    async fn sliding_sync_is_used_where_the_server_has_it(server: ServerKind) {
        let tb = testbed(server).await;
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1")
            .await
            .unwrap();
        let dir = tempdir().unwrap();
        let app = App::start(dir.path());
        app.login(&tb, "alice", "pw-alice-1").await;
        app.wait_for("sync mode", |l| l.core.state().sync_mode.is_some())
            .await;
        assert_eq!(
            app.sink.lock().core.state().sync_mode,
            Some(SyncMode::Sliding)
        );
        tb.shutdown().await.unwrap();
    }

    gacast_testbed::server_matrix!(
        sliding_sync_is_used_where_the_server_has_it,
        needs = [Capability::SlidingSync]
    );

    /// Conduit advertises sliding sync, but its room list leaves out invites
    /// and keeps left rooms, so the adapter runs it on classic sync. This runs
    /// on the federation-off Conduit stack itself, not in the matrix: the
    /// matrix has no way to say "a server without sliding sync".
    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_without_usable_sliding_sync_runs_on_classic_sync() {
        let tb = Testbed::start(Stack::Conduit).await.expect("start conduit");
        tb.homeserver(kind_of(&tb))
            .unwrap()
            .register_user("alice", "pw-alice-1")
            .await
            .unwrap();
        let dir = tempdir().unwrap();
        let app = App::start(dir.path());
        app.login(&tb, "alice", "pw-alice-1").await;
        app.wait_for("sync mode", |l| l.core.state().sync_mode.is_some())
            .await;
        assert_eq!(app.sink.lock().core.state().sync_mode, Some(SyncMode::V2));
        tb.shutdown().await.unwrap();
    }
}
