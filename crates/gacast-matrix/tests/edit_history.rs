#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! The edit history of a message through `MatrixService`, on Synapse and Conduit: a message
//! edited twice in an encrypted DM reads back as three versions from `/relations`, decrypted.
//! On Synapse the load walks one edit per `/relations` page.
//!
//! No exclusions: every test runs on both servers.

use gacast_core::{Command, EditHistoryState, TimelineBody};
use gacast_testbed::ServerKind;
use tempfile::tempdir;

mod common;
use common::*;

async fn a_message_edited_twice_reads_back_three_versions(server: ServerKind) {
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
    // On Synapse, one edit per page makes the load follow `next_batch` across pages.
    // Conduit hands out a `next_batch` whose page comes back empty, so there both edits come
    // on one page.
    let page = if server == ServerKind::Synapse { 1 } else { 50 };
    let bob = App::start_config(
        db.path(),
        PASSPHRASE,
        gacast_matrix::MatrixConfig::default().edit_page_size(page),
    );
    alice.login(&tb, "alice", "pw-alice-1").await;
    bob.login(&tb, "bob", "pw-bob-1").await;
    let room = dm_between(&alice, &bob, &format!("@bob:{}", tb.server_name())).await;
    assert!(
        alice
            .sink
            .lock()
            .core
            .state()
            .rooms
            .iter()
            .any(|r| r.id == room && r.encrypted),
        "the DM is encrypted"
    );

    alice.dispatch(Command::SendText {
        room: room.clone(),
        body: "version one".into(),
    });
    alice
        .wait_for("alice has her message from the server", |l| {
            text_item(l, "version one").is_some_and(|i| i.can_edit && i.event_id.is_some())
        })
        .await;
    let mine = text_item(&alice.sink.lock(), "version one").unwrap();
    for (before, after) in [
        ("version one", "version two"),
        ("version two", "version three"),
    ] {
        alice.dispatch(Command::EditMessage {
            room: room.clone(),
            item: mine.id.clone(),
            body: after.into(),
        });
        for (who, app) in [("alice", &alice), ("bob", &bob)] {
            app.wait_for(&format!("{who} sees {after:?}"), |l| {
                text_item(l, after).is_some_and(|i| i.edited) && text_item(l, before).is_none()
            })
            .await;
        }
    }

    // Bob, who only got the encrypted events, reads every version.
    let theirs = text_item(&bob.sink.lock(), "version three").unwrap();
    bob.dispatch(Command::OpenEditHistory {
        room: room.clone(),
        item: theirs.id.clone(),
        event: theirs.event_id.clone().unwrap(),
    });
    assert!(matches!(
        bob.sink
            .lock()
            .core
            .state()
            .edit_history
            .as_ref()
            .map(|h| &h.state),
        Some(EditHistoryState::Loading)
    ));
    bob.wait_for("bob has the edit history", |l| {
        l.core
            .state()
            .edit_history
            .as_ref()
            .is_some_and(|h| !matches!(h.state, EditHistoryState::Loading))
    })
    .await;
    let state = bob
        .sink
        .lock()
        .core
        .state()
        .edit_history
        .clone()
        .unwrap()
        .state;
    let EditHistoryState::Loaded(versions) = state else {
        panic!("the edit history did not load: {state:?}");
    };
    let words: Vec<String> = versions
        .iter()
        .map(|v| match &v.body {
            TimelineBody::Text(t) => t.clone(),
            TimelineBody::Rich(r) => r.plain.clone(),
            other => panic!("not words: {other:?}"),
        })
        .collect();
    assert_eq!(
        words,
        ["version three", "version two", "version one"],
        "{versions:#?}"
    );
    assert!(versions[2].original && !versions[0].original && !versions[1].original);
    assert!(
        versions
            .iter()
            .all(|v| v.sender.as_str() == mine.sender.as_str())
    );
    assert!(
        versions
            .windows(2)
            .all(|w| w[0].timestamp_ms >= w[1].timestamp_ms)
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_message_edited_twice_reads_back_three_versions);
