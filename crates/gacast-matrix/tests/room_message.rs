#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! `RoomMessage` events for the extension host, on Synapse and Conduit.
//!
//! No exclusions: every test runs on both servers.

use std::time::Duration;

use gacast_core::{Command, Event, RoomId, UserId};
use gacast_testbed::ServerKind;
use matrix_sdk::ruma::{
    api::client::room::create_room::v3::{Request as CreateRoom, RoomPreset},
    events::room::message::RoomMessageEventContent,
};
use tempfile::tempdir;

mod common;
use common::*;

/// Every `RoomMessage` the app saw, as (room, sender, body, event id, ts).
fn room_messages(l: &Log) -> Vec<(RoomId, UserId, String, String, u64)> {
    l.events
        .iter()
        .filter_map(|e| match e {
            Event::RoomMessage {
                room,
                sender,
                body,
                event_id,
                ts,
                ..
            } => Some((
                room.clone(),
                sender.clone(),
                body.clone(),
                event_id.to_string(),
                *ts,
            )),
            _ => None,
        })
        .collect()
}

fn count_of(app: &App, body: &str) -> usize {
    room_messages(&app.sink.lock())
        .iter()
        .filter(|m| m.2 == body)
        .count()
}

/// A message bob sends in an encrypted DM arrives at alice as one `RoomMessage` with the
/// decrypted body. Alice's own message comes back as one too (the remote echo).
async fn a_message_in_an_encrypted_room_arrives_once_decrypted(server: ServerKind) {
    let tb = testbed(server).await;
    for (user, pw) in [("alice", "pw-alice-1"), ("bob", "pw-bob-1")] {
        tb.homeserver(server)
            .unwrap()
            .register_user(user, pw)
            .await
            .unwrap();
    }
    let (da, db) = (tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start(da.path());
    let bob = App::start(db.path());
    alice.login(&tb, "alice", "pw-alice-1").await;
    bob.login(&tb, "bob", "pw-bob-1").await;

    let bob_id = format!("@bob:{}", tb.server_name());
    let alice_id = format!("@alice:{}", tb.server_name());
    let room = dm_between(&alice, &bob, &bob_id).await;
    for app in [&alice, &bob] {
        app.wait_for("the dm is listed as encrypted", |l| {
            l.core
                .state()
                .rooms
                .iter()
                .any(|r| r.id == room && r.encrypted)
        })
        .await;
        app.wait_for("the timeline is open", |l| {
            l.events
                .iter()
                .any(|e| matches!(e, Event::TimelineChanged { .. }))
        })
        .await;
    }
    // A message sent within the second the watcher started in may be taken for history (the
    // server's `Date` has whole seconds, see messages.rs), and on a fast server sign-in, the
    // DM and both messages all fit in one second.
    tokio::time::sleep(Duration::from_secs(2)).await;

    bob.dispatch(Command::SendText {
        room: room.clone(),
        body: "hello from bob".into(),
    });
    alice
        .wait_for("bob's message as a RoomMessage", |l| {
            room_messages(l).iter().any(|m| m.2 == "hello from bob")
        })
        .await;

    alice.dispatch(Command::SendText {
        room: room.clone(),
        body: "hello from alice".into(),
    });
    alice
        .wait_for("alice's own remote echo as a RoomMessage", |l| {
            room_messages(l).iter().any(|m| m.2 == "hello from alice")
        })
        .await;
    bob.wait_for("alice's message at bob", |l| {
        room_messages(l).iter().any(|m| m.2 == "hello from alice")
    })
    .await;

    // Give a duplicate (a second path to the same event) time to show up.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(count_of(&alice, "hello from bob"), 1);
    assert_eq!(count_of(&alice, "hello from alice"), 1);
    assert_eq!(count_of(&bob, "hello from bob"), 1, "bob sees his own echo");
    assert_eq!(count_of(&bob, "hello from alice"), 1);

    let log = alice.sink.lock();
    let all = room_messages(&log);
    let from_bob = all.iter().find(|m| m.2 == "hello from bob").unwrap();
    assert_eq!(from_bob.0, room);
    assert_eq!(from_bob.1.as_str(), bob_id);
    assert!(from_bob.3.starts_with('$'));
    assert!(
        from_bob.4 > 1_600_000_000_000,
        "ts is in milliseconds: {}",
        from_bob.4
    );
    let from_alice = all.iter().find(|m| m.2 == "hello from alice").unwrap();
    assert_eq!(from_alice.1.as_str(), alice_id);
    // Nothing else showed up in the DM. (Conduit also puts a welcome message in the admin room,
    // which is a joined room too, so only this room is counted.)
    assert_eq!(all.iter().filter(|m| m.0 == room).count(), 2);
    drop(log);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_message_in_an_encrypted_room_arrives_once_decrypted);

/// A message sent before alice signed in on a fresh device shows up in her sync as history. It
/// must not be delivered; the message sent afterwards must be, exactly once.
async fn history_is_not_delivered_as_new(server: ServerKind) {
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
    room.send(RoomMessageEventContent::text_plain("old news"))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;

    let dir = tempdir().unwrap();
    let alice = App::start(dir.path());
    alice.login(&tb, "alice", "pw-alice-1").await;
    alice.dispatch(Command::Join {
        address: room.room_id().to_string(),
    });
    alice
        .wait_for("the room is listed", |l| {
            l.core.state().rooms.iter().any(|r| r.name == "Chat")
        })
        .await;
    let id = room_named(&alice, "Chat");
    alice.dispatch(Command::SelectRoom(id));
    alice
        .wait_for("the timeline is open", |l| {
            l.events
                .iter()
                .any(|e| matches!(e, Event::TimelineChanged { .. }))
        })
        .await;
    tokio::time::sleep(Duration::from_secs(3)).await;

    room.send(RoomMessageEventContent::text_plain("fresh news"))
        .await
        .unwrap();
    alice
        .wait_for("the new message", |l| {
            room_messages(l).iter().any(|m| m.2 == "fresh news")
        })
        .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(count_of(&alice, "fresh news"), 1);
    assert_eq!(count_of(&alice, "old news"), 0, "history is not new");
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(history_is_not_delivered_as_new);
