#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Typing notifications through `MatrixService`, on Synapse and Conduit: typing in the composer
//! shows to the other side, and a send, a cleared composer, idle time and a room switch stop
//! it. With the setting off nothing goes out.
//!
//! No exclusions: every test runs on both servers.

use std::time::Duration;

use gacast_core::{Command, Event, PendingOp, RoomId, TYPING_IDLE_MS, UserId};
use gacast_testbed::ServerKind;
use matrix_sdk::ruma::api::client::room::create_room::v3::Request as CreateRoom;
use tempfile::tempdir;

mod common;
use common::*;

fn sees_typing(l: &Log, room: &RoomId, user: &UserId) -> bool {
    l.core
        .state()
        .typing
        .get(room)
        .is_some_and(|t| t.iter().any(|t| &t.user == user))
}

async fn typing_starts_and_stops_on_send_clear_idle_and_switch(server: ServerKind) {
    let tb = testbed(server).await;
    // Alice's account and a second room of hers, made before her app signs in.
    let raw = other_client(&tb, "alice", "pw-alice-1").await;
    raw.create_room(CreateRoom::new()).await.unwrap();
    tb.homeserver(server)
        .unwrap()
        .register_user("bob", "pw-bob-1")
        .await
        .unwrap();
    let (da, db) = (tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start(da.path());
    let bob = App::start(db.path());
    alice.login(&tb, "alice", "pw-alice-1").await;
    bob.login(&tb, "bob", "pw-bob-1").await;
    let bob_id = UserId::new(format!("@bob:{}", tb.server_name())).unwrap();
    let alice_id = UserId::new(format!("@alice:{}", tb.server_name())).unwrap();
    alice.dispatch(Command::CreateDm {
        user: bob_id.clone(),
    });
    alice
        .wait_for("dm made", |l| {
            l.events.iter().any(|e| {
                matches!(
                    e,
                    Event::OpFinished {
                        op: PendingOp::CreateDm,
                        error: None
                    }
                )
            })
        })
        .await;
    let room = selected_room(&alice);
    bob.wait_for("bob has the dm", |l| {
        l.core.state().rooms.iter().any(|r| r.id == room)
    })
    .await;
    bob.dispatch(Command::Join {
        address: room.to_string(),
    });
    bob.dispatch(Command::SelectRoom(room.clone()));
    alice
        .wait_for("bob joined", |l| {
            l.core
                .state()
                .header
                .as_ref()
                .is_some_and(|(r, h)| *r == room && h.members >= 2)
        })
        .await;
    let typing = |empty| Command::ComposerTyping {
        room: room.clone(),
        empty,
    };
    let bob_sees = |on: bool, what: &'static str| {
        let room = room.clone();
        let alice_id = alice_id.clone();
        let bob = &bob;
        async move {
            bob.wait_for(what, |l| sees_typing(l, &room, &alice_id) == on)
                .await;
        }
    };

    // Typing shows; a send stops it.
    alice.dispatch(typing(false));
    bob_sees(true, "bob sees alice typing").await;
    alice.dispatch(Command::StopTyping);
    bob_sees(false, "a send stops typing").await;

    // Clearing the composer stops it.
    alice.dispatch(typing(false));
    bob_sees(true, "typing again").await;
    alice.dispatch(typing(true));
    bob_sees(false, "a cleared composer stops typing").await;

    // A keystroke and a send back to back: the stop must not be overtaken by the start.
    for _ in 0..3 {
        alice.dispatch(typing(false));
        alice.dispatch(Command::StopTyping);
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    bob_sees(false, "back-to-back start and stop ends off").await;
    assert!(!sees_typing(&bob.sink.lock(), &room, &alice_id));

    // Idle stops it, long before the 30 s timeout of the server.
    alice.dispatch(typing(false));
    bob_sees(true, "typing before idle").await;
    let start = std::time::Instant::now();
    bob_sees(false, "idle stops typing").await;
    let idle = start.elapsed();
    assert!(
        idle < Duration::from_millis(TYPING_IDLE_MS + 10_000),
        "typing stopped after {idle:?}"
    );

    // A room switch stops it.
    alice.dispatch(typing(false));
    bob_sees(true, "typing before the switch").await;
    let other = alice
        .sink
        .lock()
        .core
        .state()
        .rooms
        .iter()
        .find(|r| r.id != room)
        .map(|r| r.id.clone())
        .expect("alice's second room");
    alice.dispatch(Command::SelectRoom(other));
    bob_sees(false, "a room switch stops typing").await;

    // Bob never sees himself typing. Alice watches who types only in the room she has open,
    // so she is back in it before bob types: Conduit sent bob's notice while she was still in
    // the other room, and she never saw it (CI 2026-12-09).
    // The adapter starts watching the room's typing next to its header, so the header it
    // sends after the switch says the watch is up.
    let seen = alice.sink.lock().events.len();
    alice.dispatch(Command::SelectRoom(room.clone()));
    alice
        .wait_for("alice back in the dm", |l| {
            l.events[seen..]
                .iter()
                .any(|e| matches!(e, Event::RoomHeaderChanged { room: r, .. } if *r == room))
        })
        .await;
    bob.dispatch(typing(false));
    alice
        .wait_for("alice sees bob typing", |l| sees_typing(l, &room, &bob_id))
        .await;
    assert!(!sees_typing(&bob.sink.lock(), &room, &bob_id));
}

gacast_testbed::server_matrix!(typing_starts_and_stops_on_send_clear_idle_and_switch);

async fn with_the_setting_off_nothing_is_sent(server: ServerKind) {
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
    let bob_id = UserId::new(format!("@bob:{}", tb.server_name())).unwrap();
    let alice_id = UserId::new(format!("@alice:{}", tb.server_name())).unwrap();
    alice.dispatch(Command::CreateDm { user: bob_id });
    alice
        .wait_for("dm made", |l| {
            l.events.iter().any(|e| {
                matches!(
                    e,
                    Event::OpFinished {
                        op: PendingOp::CreateDm,
                        error: None
                    }
                )
            })
        })
        .await;
    let room = selected_room(&alice);
    bob.wait_for("bob has the dm", |l| {
        l.core.state().rooms.iter().any(|r| r.id == room)
    })
    .await;
    bob.dispatch(Command::Join {
        address: room.to_string(),
    });
    bob.dispatch(Command::SelectRoom(room.clone()));
    alice
        .wait_for("bob joined", |l| {
            l.core
                .state()
                .header
                .as_ref()
                .is_some_and(|(r, h)| *r == room && h.members >= 2)
        })
        .await;

    alice.dispatch(Command::SetSendTyping(false));
    alice.dispatch(Command::ComposerTyping {
        room: room.clone(),
        empty: false,
    });
    // A marker after the keystroke: once bob has it, a typing notice would have come first.
    alice.dispatch(Command::SendText {
        room: room.clone(),
        body: "marker".to_owned(),
    });
    bob.wait_for("bob got the marker", |l| text_item(l, "marker").is_some())
        .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let l = bob.sink.lock();
    assert!(
        !l.events.iter().any(|e| matches!(
            e,
            Event::TypingChanged { typers, .. } if typers.iter().any(|t| t.user == alice_id)
        )),
        "bob saw alice typing with the setting off"
    );
}

gacast_testbed::server_matrix!(with_the_setting_off_nothing_is_sent);
