#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! `NotifyCandidate` events and the notification core makes of them, on Synapse and Conduit.
//!
//! No exclusions: every test runs on both servers.

use std::time::Duration;

use gacast_core::{Command, Event, Message, Notification, NotifyCandidate, notification_for};
use gacast_testbed::ServerKind;
use tempfile::tempdir;

mod common;
use common::*;

fn candidates(l: &Log) -> Vec<NotifyCandidate> {
    l.events
        .iter()
        .filter_map(|e| match e {
            Event::NotifyCandidate(c) => Some(c.clone()),
            _ => None,
        })
        .collect()
}

/// Waits for the candidate of the message `body`, then asks core what the notification is,
/// with the window focused.
async fn notification_of(app: &App, body: &str) -> (NotifyCandidate, Option<Notification>) {
    app.wait_for(&format!("the candidate of {body:?}"), |l| {
        candidates(l)
            .iter()
            .any(|c| c.body.as_deref() == Some(body))
    })
    .await;
    let log = app.sink.lock();
    let all = candidates(&log);
    let mine: Vec<_> = all
        .iter()
        .filter(|c| c.body.as_deref() == Some(body))
        .collect();
    assert_eq!(mine.len(), 1, "one candidate per message: {mine:?}");
    let c = mine[0].clone();
    let shown = notification_for(log.core.state(), &c, true);
    (c, shown)
}

/// Bob writes to alice in their encrypted DM. With the DM open in a focused window nothing
/// shows; with the DM list open the notification names bob and says the decrypted text; with
/// "Show message content" off it names bob only. Alice's own message never notifies.
async fn bob_messages_alice_and_she_is_notified(server: ServerKind) {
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
    // Alice made the DM, so it is open for her.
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
    }
    // A message sent within the second the watcher started in may be taken for history (the
    // server's `Date` has whole seconds, see messages.rs).
    tokio::time::sleep(Duration::from_secs(2)).await;

    // The open room in a focused window: the push rules say notify, core says no.
    bob.dispatch(Command::SendText {
        room: room.clone(),
        body: "while you look".into(),
    });
    let (c, shown) = notification_of(&alice, "while you look").await;
    assert!(c.notify, "a DM message notifies by the default push rules");
    assert!(!c.sender_ignored);
    assert_eq!(c.room, room);
    assert_eq!(c.sender.as_str(), bob_id);
    assert_eq!(shown, None, "the focused open room shows nothing");

    // Somewhere else: one notification with bob and his text.
    alice.dispatch(Command::SelectDms);
    bob.dispatch(Command::SendText {
        room: room.clone(),
        body: "hello alice".into(),
    });
    let (c, shown) = notification_of(&alice, "hello alice").await;
    let n = shown.expect("a notification");
    assert_eq!(n.room, room);
    let sender = c.sender_name.clone().unwrap_or_else(|| bob_id.clone());
    assert!(sender.contains("bob"), "{sender}");
    assert_eq!(
        n.title,
        Message::new("notify.title").with("sender", sender.clone())
    );
    assert_eq!(n.body.as_deref(), Some("hello alice"));

    // Content off: bob, no text.
    alice.dispatch(Command::SetNotificationContent(false));
    bob.dispatch(Command::SendText {
        room: room.clone(),
        body: "a secret".into(),
    });
    let (_, shown) = notification_of(&alice, "a secret").await;
    let n = shown.expect("a notification");
    assert_eq!(n.title, Message::new("notify.title").with("sender", sender));
    assert_eq!(n.body, None);

    // Alice's own message: the push rules never notify the sender, and core drops it anyway.
    alice.dispatch(Command::SendText {
        room: room.clone(),
        body: "from alice".into(),
    });
    let (c, shown) = notification_of(&alice, "from alice").await;
    assert!(!c.notify || shown.is_none());
    assert_eq!(shown, None);

    // A second path to an event would show up by now.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let log = alice.sink.lock();
    for body in ["while you look", "hello alice", "a secret", "from alice"] {
        assert_eq!(
            candidates(&log)
                .iter()
                .filter(|c| c.body.as_deref() == Some(body))
                .count(),
            1,
            "{body}"
        );
    }
    drop(log);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(bob_messages_alice_and_she_is_notified);
