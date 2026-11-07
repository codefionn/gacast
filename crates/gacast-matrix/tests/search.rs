#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Search in a room through `MatrixService`, on Synapse and Conduit: an unencrypted room asks
//! the server's `/search` and pages through it by `next_batch`, a hit older than the loaded
//! messages is loaded into the timeline by the jump, and an encrypted room searches only the
//! decrypted messages this device holds. An edit is a hit of its original, and a thread
//! reply jumps to its root.
//!
//! No exclusions: every test runs on both servers.

use gacast_core::{Command, EventId, PendingOp, RoomId, RoomSearch};
use gacast_testbed::ServerKind;
use matrix_sdk::ruma::{
    api::client::room::create_room::v3::{Request as CreateRoom, RoomPreset},
    events::room::message::RoomMessageEventContent,
};
use tempfile::tempdir;

mod common;
use common::*;

/// Hits per `/search` page, so twelve hits take three pages.
const PAGE: u32 = 5;
const NEEDLES: usize = 12;
/// Messages after the needles, so the oldest needle is not among the first loaded.
const FILLER: usize = 70;

fn search_of(l: &Log) -> Option<RoomSearch> {
    l.core.state().room_search.clone()
}

fn idle(l: &Log, op: PendingOp) -> bool {
    !l.core.state().pending.contains(&op)
}

async fn server_search_pages_through_an_unencrypted_room(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Haystack".into());
    req.preset = Some(RoomPreset::PublicChat);
    let bob_room = bob.create_room(req).await.unwrap();
    let mut needles = Vec::new();
    for n in 0..NEEDLES {
        let id = bob_room
            .send(RoomMessageEventContent::text_plain(format!(
                "a needle numbered {n}"
            )))
            .await
            .unwrap()
            .response
            .event_id;
        needles.push(id);
    }
    for n in 0..FILLER {
        bob_room
            .send(RoomMessageEventContent::text_plain(format!("straw {n}")))
            .await
            .unwrap();
    }

    let dir = tempdir().unwrap();
    let alice = App::start_config(
        dir.path(),
        PASSPHRASE,
        gacast_matrix::MatrixConfig::default().search_page_size(PAGE),
    );
    alice.login(&tb, "alice", "pw-alice-1").await;
    let room = RoomId::new(bob_room.room_id().as_str()).unwrap();
    alice.dispatch(Command::Join {
        address: room.to_string(),
    });
    alice
        .wait_for("alice has the room", |l| {
            l.core.state().rooms.iter().any(|r| r.id == room)
        })
        .await;
    alice.dispatch(Command::SelectRoom(room.clone()));
    alice
        .wait_for("the newest straw is loaded", |l| {
            text_item(l, &format!("straw {}", FILLER - 1)).is_some()
        })
        .await;
    alice.dispatch(Command::OpenRoomSearch { room: room.clone() });
    assert!(!search_of(&alice.sink.lock()).unwrap().local);

    // The server indexes in its own time, so ask until the first page is full.
    let mut found = false;
    for _ in 0..30 {
        alice.dispatch(Command::SearchRoom {
            room: room.clone(),
            term: "needle".into(),
            from: None,
        });
        alice
            .wait_for("the first page", |l| {
                search_of(l).is_some_and(|s| s.loaded) && idle(l, PendingOp::SearchRoom)
            })
            .await;
        let s = search_of(&alice.sink.lock()).unwrap();
        assert!(
            !alice
                .sink
                .lock()
                .core
                .state()
                .errors
                .contains_key(&PendingOp::SearchRoom),
            "the search failed"
        );
        if s.hits.len() == PAGE as usize && s.next_batch.is_some() {
            found = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    assert!(found, "the first page never filled");
    let first = search_of(&alice.sink.lock()).unwrap();
    assert!(!first.local);
    assert!(first.hits.iter().all(|h| h.body.contains("needle")));
    // Newest first.
    assert_eq!(
        first.hits[0].body,
        format!("a needle numbered {}", NEEDLES - 1)
    );
    assert_eq!(
        first.hits[0].sender.as_str(),
        bob.user_id().unwrap().as_str()
    );

    // The next pages follow `next_batch` until the server has no more.
    for _ in 0..10 {
        if search_of(&alice.sink.lock()).unwrap().next_batch.is_none() {
            break;
        }
        let before = search_of(&alice.sink.lock()).unwrap().hits.len();
        alice.dispatch(Command::SearchRoomMore { room: room.clone() });
        alice
            .wait_for("the next page", |l| {
                idle(l, PendingOp::SearchRoom)
                    && search_of(l).is_some_and(|s| s.hits.len() > before || s.next_batch.is_none())
            })
            .await;
    }
    let all = search_of(&alice.sink.lock()).unwrap();
    let mut ids: Vec<String> = all.hits.iter().map(|h| h.event_id.to_string()).collect();
    ids.sort();
    let mut want: Vec<String> = needles.iter().map(ToString::to_string).collect();
    want.sort();
    assert_eq!(ids, want, "every needle once, no straw");

    // A term nothing matches gives no hits and no error.
    alice.dispatch(Command::SearchRoom {
        room: room.clone(),
        term: "nothingmatchesthis".into(),
        from: None,
    });
    alice
        .wait_for("an empty answer", |l| {
            search_of(l).is_some_and(|s| s.loaded) && idle(l, PendingOp::SearchRoom)
        })
        .await;
    assert!(search_of(&alice.sink.lock()).unwrap().hits.is_empty());

    // The oldest needle is not loaded; the jump loads it into the timeline.
    let oldest = EventId::new(needles[0].as_str()).unwrap();
    let loaded = |l: &Log| {
        open_items(l)
            .iter()
            .any(|i| i.event_id.as_ref() == Some(&oldest))
    };
    assert!(
        !loaded(&alice.sink.lock()),
        "the oldest needle is loaded already"
    );
    alice.dispatch(Command::JumpToEvent {
        room: room.clone(),
        event: oldest.clone(),
    });
    assert!(alice.sink.lock().core.state().jump.is_some());
    alice
        .wait_for("the jump is done", |l| {
            l.core
                .state()
                .jump
                .as_ref()
                .is_none_or(|j| j.error.is_some())
        })
        .await;
    assert_eq!(alice.sink.lock().core.state().jump, None, "the jump failed");
    alice
        .wait_for("the oldest needle is in the timeline", loaded)
        .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(server_search_pages_through_an_unencrypted_room);

async fn server_hits_of_edits_and_thread_replies_jump_to_the_main_timeline(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Patch".into());
    req.preset = Some(RoomPreset::PublicChat);
    let bob_room = bob.create_room(req).await.unwrap();
    let send = |content: serde_json::Value| {
        let bob_room = bob_room.clone();
        async move {
            bob_room
                .send_raw("m.room.message", content)
                .await
                .unwrap()
                .response
                .event_id
        }
    };
    let edited = send(serde_json::json!({"msgtype": "m.text", "body": "a pumpkin seed"})).await;
    send(serde_json::json!({
        "msgtype": "m.text",
        "body": "* a pumpkin pie",
        "m.new_content": {"msgtype": "m.text", "body": "a pumpkin pie"},
        "m.relates_to": {"rel_type": "m.replace", "event_id": edited},
    }))
    .await;
    let root = send(serde_json::json!({"msgtype": "m.text", "body": "a thread root"})).await;
    let reply = send(serde_json::json!({
        "msgtype": "m.text",
        "body": "a pumpkin in a thread",
        "m.relates_to": {
            "rel_type": "m.thread",
            "event_id": root,
            "is_falling_back": true,
            "m.in_reply_to": {"event_id": root},
        },
    }))
    .await;

    let dir = tempdir().unwrap();
    let alice = App::start(dir.path());
    alice.login(&tb, "alice", "pw-alice-1").await;
    let room = RoomId::new(bob_room.room_id().as_str()).unwrap();
    alice.dispatch(Command::Join {
        address: room.to_string(),
    });
    alice
        .wait_for("alice has the room", |l| {
            l.core.state().rooms.iter().any(|r| r.id == room)
        })
        .await;
    alice.dispatch(Command::SelectRoom(room.clone()));
    alice
        .wait_for("the thread root is loaded", |l| {
            text_item(l, "a thread root").is_some()
        })
        .await;
    alice.dispatch(Command::OpenRoomSearch { room: room.clone() });

    // The server indexes in its own time, so ask until both hits are there.
    let mut hits = Vec::new();
    for _ in 0..30 {
        alice.dispatch(Command::SearchRoom {
            room: room.clone(),
            term: "pumpkin".into(),
            from: None,
        });
        alice
            .wait_for("an answer", |l| {
                search_of(l).is_some_and(|s| s.loaded) && idle(l, PendingOp::SearchRoom)
            })
            .await;
        hits = search_of(&alice.sink.lock()).unwrap().hits;
        if hits.len() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    let ids: Vec<&str> = hits.iter().map(|h| h.event_id.as_str()).collect();
    assert_eq!(
        ids,
        [reply.as_str(), edited.as_str()],
        "the edit counts as its original, once"
    );
    let original = &hits[1];
    assert_eq!(
        original.body, "a pumpkin pie",
        "the hit shows the new words"
    );
    assert_eq!(original.thread_root, None);
    let in_thread = &hits[0];
    assert_eq!(
        in_thread.thread_root.as_ref().map(EventId::as_str),
        Some(root.as_str())
    );
    // A thread reply jumps to its root, which the main timeline has: no loading needed.
    assert_eq!(in_thread.jump_target().as_str(), root.as_str());
    alice.dispatch(Command::JumpToEvent {
        room: room.clone(),
        event: in_thread.jump_target().clone(),
    });
    assert!(alice.sink.lock().core.state().jump.is_none());
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(server_hits_of_edits_and_thread_replies_jump_to_the_main_timeline);

async fn an_encrypted_room_searches_only_what_this_device_loaded(server: ServerKind) {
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
    let room = dm_between(&alice, &bob, &format!("@bob:{}", tb.server_name())).await;
    assert!(
        bob.sink
            .lock()
            .core
            .state()
            .rooms
            .iter()
            .any(|r| r.id == room && r.encrypted),
        "the DM is encrypted"
    );
    for body in ["the secret needle", "nothing to see", "another Needle here"] {
        alice.dispatch(Command::SendText {
            room: room.clone(),
            body: body.into(),
        });
        bob.wait_for(&format!("bob decrypted {body:?}"), |l| {
            text_item(l, body).is_some()
        })
        .await;
    }
    let files_before = files_under(db.path());

    bob.dispatch(Command::OpenRoomSearch { room: room.clone() });
    assert!(search_of(&bob.sink.lock()).unwrap().local);
    bob.dispatch(Command::SearchRoom {
        room: room.clone(),
        term: "NEEDLE".into(),
        from: None,
    });
    bob.wait_for("the local answer", |l| {
        search_of(l).is_some_and(|s| s.loaded) && idle(l, PendingOp::SearchRoom)
    })
    .await;
    let s = search_of(&bob.sink.lock()).unwrap();
    assert!(s.local, "an encrypted room is searched locally");
    assert!(s.next_batch.is_none(), "a local search has no pages");
    let bodies: Vec<&str> = s.hits.iter().map(|h| h.body.as_str()).collect();
    assert_eq!(
        bodies,
        ["another Needle here", "the secret needle"],
        "newest first"
    );
    assert!(
        s.hits
            .iter()
            .all(|h| h.sender.as_str().starts_with("@alice:"))
    );
    // Searching wrote no file of its own beside the stores that were there.
    let files_after = files_under(db.path());
    let new: Vec<_> = files_after
        .iter()
        .filter(|f| !files_before.contains(f))
        .filter(|f| !f.contains("-wal") && !f.contains("-shm") && !f.contains("-journal"))
        .collect();
    assert!(new.is_empty(), "the search wrote files: {new:?}");

    // A hit that is loaded needs no jump: core keeps it from the adapter.
    let hit = s.hits[0].event_id.clone();
    bob.dispatch(Command::JumpToEvent {
        room: room.clone(),
        event: hit,
    });
    assert!(bob.sink.lock().core.state().jump.is_none());
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(an_encrypted_room_searches_only_what_this_device_loaded);

/// Every file below `dir`, as paths relative to it.
fn files_under(dir: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else if let Ok(rel) = p.strip_prefix(dir) {
                out.push(rel.to_string_lossy().into_owned());
            }
        }
    }
    out
}
