#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Read receipts, the fully-read marker and `m.marked_unread`, on Synapse and Conduit.
//!
//! Exclusions (the tests that exist only for Synapse):
//! - `reading_a_room_clears_its_count` and
//!   `reading_a_room_with_a_newer_thread_reply_clears_its_count`: `Capability::ReadClearsCounts`
//!   (Conduit takes the receipt but keeps sending the old notification count)

use gacast_core::{Command, Event, EventId, RoomId};
use gacast_testbed::ServerKind;
use matrix_sdk::{
    Client, Room,
    ruma::{
        OwnedEventId, OwnedUserId,
        api::client::room::create_room::v3::{Request as CreateRoom, RoomPreset},
        events::{
            receipt::{ReceiptThread, ReceiptType},
            room::message::RoomMessageEventContent,
        },
    },
};
use tempfile::{TempDir, tempdir};

mod common;
use common::*;

/// Bob makes a public room "Pings", alice joins it in the app and bob sends two messages.
/// Returns bob's room and the event id of the second message.
async fn pinged(
    tb: &gacast_testbed::Testbed,
    server: ServerKind,
) -> (App, TempDir, Client, Room, OwnedEventId) {
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Pings".into());
    req.preset = Some(RoomPreset::PublicChat);
    let room = bob.create_room(req).await.unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: room.room_id().to_string(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Pings")
    })
    .await;
    let mut last = None;
    for n in 0..2 {
        let sent = room
            .send(RoomMessageEventContent::text_plain(format!("ping {n}")))
            .await
            .unwrap();
        last = Some(sent.response.event_id);
    }
    (app, dir, bob, room, last.unwrap())
}

fn pings(app: &App) -> RoomId {
    room_named(app, "Pings")
}

fn summary(l: &Log, name: &str) -> Option<gacast_core::RoomSummary> {
    l.core
        .state()
        .rooms
        .iter()
        .find(|r| r.name == name)
        .cloned()
}

/// Opens the room, waits for `ping 1` and reads it.
async fn read_pings(app: &App) {
    app.dispatch(Command::SelectRoom(pings(app)));
    app.wait_for("ping 1 shown", |l| text_item(l, "ping 1").is_some())
        .await;
    app.dispatch(Command::MarkRead {
        room: pings(app),
        up_to: None,
        private: false,
    });
}

/// Alice's public read receipt as bob's fresh client sees it.
async fn alice_receipt_seen_by_bob(room: &Room) -> Option<OwnedEventId> {
    let bob = room.client();
    bob.sync_once(Default::default()).await.unwrap();
    let alice: OwnedUserId = format!("@alice:{}", bob.user_id().unwrap().server_name())
        .try_into()
        .unwrap();
    room.load_user_receipt(ReceiptType::Read, &ReceiptThread::Unthreaded, &alice)
        .await
        .unwrap()
        .map(|(id, _)| id)
}

/// Joins bob's second room "Other", so the test can leave Pings and open it again.
async fn join_other(app: &App, bob: &Client) {
    let mut req = CreateRoom::new();
    req.name = Some("Other".into());
    req.preset = Some(RoomPreset::PublicChat);
    let other = bob.create_room(req).await.unwrap();
    app.dispatch(Command::Join {
        address: other.room_id().to_string(),
    });
    app.wait_for("other room", |l| summary(l, "Other").is_some())
        .await;
}

/// Opens "Other", then Pings again, and waits until Pings reports its fully-read marker on
/// `last`. The marker moves after the receipt went out, so this also proves the receipt did.
async fn reopen_until_fully_read(app: &App, last: &OwnedEventId) {
    let want = EventId::new(last.to_string()).unwrap();
    for _ in 0..40 {
        app.dispatch(Command::SelectRoom(room_named(app, "Other")));
        app.sink.lock().events.clear();
        app.dispatch(Command::SelectRoom(pings(app)));
        app.wait_for("fully-read marker", |l| {
            l.events
                .iter()
                .any(|e| matches!(e, Event::FullyRead { .. }))
        })
        .await;
        let moved = app
            .sink
            .lock()
            .events
            .iter()
            .any(|e| matches!(e, Event::FullyRead { event: Some(ev), .. } if *ev == want));
        if moved {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    panic!("m.fully_read never reached {last}");
}

/// Reading a room sends a public receipt bob sees and moves `m.fully_read`.
async fn reading_a_room_sends_a_receipt_and_moves_the_marker(server: ServerKind) {
    let tb = testbed(server).await;
    let (app, _dir, bob, room, last) = pinged(&tb, server).await;
    join_other(&app, &bob).await;
    read_pings(&app).await;
    let mut seen = None;
    for _ in 0..40 {
        seen = alice_receipt_seen_by_bob(&room).await;
        if seen.as_ref() == Some(&last) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    assert_eq!(seen, Some(last.clone()), "bob sees alice's public receipt");
    reopen_until_fully_read(&app, &last).await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(reading_a_room_sends_a_receipt_and_moves_the_marker);

/// Reading a room clears its unread and highlight counts in the room list.
async fn reading_a_room_clears_its_count(server: ServerKind) {
    let tb = testbed(server).await;
    let (app, _dir, _bob, _room, _last) = pinged(&tb, server).await;
    app.wait_for("unread count", |l| {
        summary(l, "Pings").is_some_and(|r| r.unread >= 1)
    })
    .await;
    read_pings(&app).await;
    app.wait_for("count cleared", |l| {
        summary(l, "Pings").is_some_and(|r| r.unread == 0 && r.highlight == 0)
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    reading_a_room_clears_its_count,
    needs = [Capability::ReadClearsCounts]
);

/// Bob answers `root` (`ping 1`, the last main message) in a thread. Returns the reply's id.
async fn thread_reply_on(room: &Room, root: &OwnedEventId) -> OwnedEventId {
    use matrix_sdk::ruma::events::{relation::Thread, room::message::Relation};
    let mut content = RoomMessageEventContent::text_plain("in a thread");
    content.relates_to = Some(Relation::Thread(Thread::plain(root.clone(), root.clone())));
    room.send(content).await.unwrap().response.event_id
}

/// Waits until alice's client has bob's thread reply: the root `ping 1` counts it.
async fn wait_for_thread_reply(app: &App) {
    app.wait_for("thread reply on ping 1", |l| {
        text_item(l, "ping 1").is_some_and(|i| i.thread.as_ref().is_some_and(|t| t.replies >= 1))
    })
    .await;
}

/// Reads the room until bob sees alice's unthreaded receipt on `want`.
async fn read_until_receipt_on(app: &App, room: &Room, want: &OwnedEventId) {
    for _ in 0..40 {
        app.dispatch(Command::MarkRead {
            room: pings(app),
            up_to: None,
            private: false,
        });
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        if alice_receipt_seen_by_bob(room).await.as_ref() == Some(want) {
            return;
        }
    }
    panic!("alice's receipt never reached the thread reply {want}");
}

/// A thread reply newer than the last main message is read with the room: the receipt is
/// unthreaded and sits on the reply.
async fn reading_a_room_reads_its_newer_thread_replies(server: ServerKind) {
    let tb = testbed(server).await;
    let (app, _dir, _bob, room, last) = pinged(&tb, server).await;
    let reply = thread_reply_on(&room, &last).await;
    read_pings(&app).await;
    wait_for_thread_reply(&app).await;
    read_until_receipt_on(&app, &room, &reply).await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(reading_a_room_reads_its_newer_thread_replies);

/// Reading a room whose newest event is a thread reply clears its counts.
async fn reading_a_room_with_a_newer_thread_reply_clears_its_count(server: ServerKind) {
    let tb = testbed(server).await;
    let (app, _dir, _bob, room, last) = pinged(&tb, server).await;
    let reply = thread_reply_on(&room, &last).await;
    app.wait_for("unread count", |l| {
        summary(l, "Pings").is_some_and(|r| r.unread >= 1)
    })
    .await;
    read_pings(&app).await;
    wait_for_thread_reply(&app).await;
    read_until_receipt_on(&app, &room, &reply).await;
    app.wait_for("count cleared", |l| {
        summary(l, "Pings").is_some_and(|r| r.unread == 0 && r.highlight == 0)
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    reading_a_room_with_a_newer_thread_reply_clears_its_count,
    needs = [Capability::ReadClearsCounts]
);

/// With "Send read receipts" off the receipt is private: the marker moves, bob sees nothing.
async fn receipts_off_send_a_private_receipt(server: ServerKind) {
    let tb = testbed(server).await;
    let (app, _dir, bob, room, last) = pinged(&tb, server).await;
    join_other(&app, &bob).await;
    app.dispatch(Command::SetSendReadReceipts(false));
    read_pings(&app).await;
    reopen_until_fully_read(&app, &last).await;
    assert_eq!(
        alice_receipt_seen_by_bob(&room).await,
        None,
        "a private receipt stays hidden from bob"
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(receipts_off_send_a_private_receipt);

/// Bob's receipt on alice's message reaches alice's open timeline.
async fn another_members_receipt_shows_on_the_message_they_read(server: ServerKind) {
    let tb = testbed(server).await;
    let (app, _dir, bob, room, _last) = pinged(&tb, server).await;
    app.dispatch(Command::SelectRoom(pings(&app)));
    app.wait_for("ping 1 shown", |l| text_item(l, "ping 1").is_some())
        .await;
    app.dispatch(Command::SendPlainText {
        room: pings(&app),
        body: "pong".into(),
    });
    app.wait_for("pong sent", |l| {
        text_item(l, "pong").is_some_and(|i| i.event_id.is_some())
    })
    .await;
    let pong = app.sink.lock();
    let pong_id = text_item(&pong, "pong").unwrap().event_id.unwrap();
    drop(pong);
    room.send_single_receipt(
        matrix_sdk::ruma::api::client::receipt::create_receipt::v3::ReceiptType::Read,
        ReceiptThread::Unthreaded,
        OwnedEventId::try_from(pong_id.as_str()).unwrap(),
    )
    .await
    .unwrap();
    let bob_id = bob.user_id().unwrap().to_string();
    app.wait_for("bob's receipt on pong", |l| {
        text_item(l, "pong").is_some_and(|i| i.read_by.iter().any(|r| r.user.as_str() == bob_id))
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(another_members_receipt_shows_on_the_message_they_read);

/// "Mark as unread" sets `m.marked_unread`; reading the room clears it.
async fn mark_as_unread_is_cleared_by_reading(server: ServerKind) {
    let tb = testbed(server).await;
    let (app, _dir, _bob, _room, _last) = pinged(&tb, server).await;
    app.dispatch(Command::SetMarkedUnread {
        room: pings(&app),
        unread: true,
    });
    app.wait_for("marked unread", |l| {
        summary(l, "Pings").is_some_and(|r| r.marked_unread)
    })
    .await;
    read_pings(&app).await;
    app.wait_for("mark cleared", |l| {
        summary(l, "Pings").is_some_and(|r| !r.marked_unread)
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(mark_as_unread_is_cleared_by_reading);
