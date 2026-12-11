#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Messaging through `MatrixService`, on Synapse and Conduit.
//!
//! No exclusions: every test runs on both servers.

use gacast_core::{
    Command, Event, ListDiff, MessageTrust, NewRoom, PendingOp, SendState, TimelineBody,
    TimelineItem, UserId,
};
use gacast_testbed::ServerKind;
use matrix_sdk::{
    Client,
    ruma::{
        api::client::room::create_room::v3::{Request as CreateRoom, RoomPreset},
        events::space::child::SpaceChildEventContent,
    },
};
use tempfile::tempdir;

mod common;
use common::*;

/// A bare client for a user that already exists.
async fn login_client(tb: &gacast_testbed::Testbed, user: &str, pw: &str) -> Client {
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
    c.sync_once(Default::default()).await.expect("sync");
    c
}

fn open_items(l: &Log) -> Vec<TimelineItem> {
    l.core
        .state()
        .timeline
        .as_ref()
        .map(|(_, i)| i.clone())
        .unwrap_or_default()
}

fn has_text(items: &[TimelineItem], text: &str) -> bool {
    items
        .iter()
        .any(|i| i.body.text().is_some_and(|t| t == text))
}

/// Every item that ever appeared in a timeline diff.
fn seen_items(l: &Log) -> Vec<TimelineItem> {
    seen_items_from(l, 0)
}

/// Like [`seen_items`], for the events from index `from` on.
fn seen_items_from(l: &Log, from: usize) -> Vec<TimelineItem> {
    let mut out = Vec::new();
    for e in &l.events[from..] {
        if let Event::TimelineChanged { diff, .. } = e {
            match diff {
                ListDiff::Append(v) | ListDiff::Reset(v) => out.extend(v.iter().cloned()),
                ListDiff::Insert { value, .. }
                | ListDiff::Set { value, .. }
                | ListDiff::PushBack(value)
                | ListDiff::PushFront(value) => out.push(value.clone()),
                _ => {}
            }
        }
    }
    out
}

async fn wait_op(app: &App, op: PendingOp) {
    app.wait_for("op finished", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::OpFinished { op: o, error: None } if *o == op))
    })
    .await;
}

/// A message keeps one timeline id from its local echo to its remote echo.
///
/// The test waits until the DM has come back from `/sync` before it sends.
/// The first sync that carries a new room has `limited: true` and a
/// `prev_batch` on both Synapse and Conduit (7 events for a fresh DM), and
/// the SDK's event cache answers that by resetting the room's timeline,
/// which gives every item a new id. After that, steady-state syncs have
/// `limited: false` on both servers. Conduit delivers the first sync of the
/// room later than Synapse, so a send right after `CreateDm` can land its
/// local echo before the reset. That is test ordering, not a Conduit gap, so
/// there is no capability for it.
async fn a_message_keeps_its_timeline_id_from_local_to_remote_echo(server: ServerKind) {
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
    let dir = tempdir().unwrap();
    let alice = App::start(dir.path());
    alice.login(&tb, "alice", "pw-alice-1").await;
    alice.dispatch(Command::CreateDm {
        user: UserId::new(format!("@bob:{}", tb.server_name())).unwrap(),
    });
    wait_op(&alice, PendingOp::CreateDm).await;
    let room = selected_room(&alice);
    alice
        .wait_for("alice timeline open", |l| {
            l.events
                .iter()
                .any(|e| matches!(e, Event::TimelineChanged { .. }))
        })
        .await;
    // The room list is built from a sync response, so once the DM is
    // listed encrypted, the first sync of the room (the one that resets
    // the timeline) has been processed.
    alice
        .wait_for("the dm came back from sync", |l| {
            l.core
                .state()
                .rooms
                .iter()
                .any(|r| r.id == room && r.encrypted)
        })
        .await;
    alice.dispatch(Command::SendText {
        room,
        body: "one message".into(),
    });
    alice
        .wait_for("the message is sent", |l| {
            open_items(l).iter().any(|i| {
                i.send_state == SendState::Sent
                    && i.event_id.is_some()
                    && has_text(std::slice::from_ref(i), "one message")
            })
        })
        .await;
    // Give a late remote echo time to arrive before counting ids.
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let g = alice.sink.lock();
    let seen = seen_items(&g);
    let ids: std::collections::BTreeSet<_> = seen
        .iter()
        .filter(|i| has_text(std::slice::from_ref(i), "one message"))
        .map(|i| i.id.clone())
        .collect();
    assert_eq!(ids.len(), 1, "the id changed: {seen:#?}");
    drop(g);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_message_keeps_its_timeline_id_from_local_to_remote_echo);

async fn encrypted_dm_message_reaches_bob_decrypted(server: ServerKind) {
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
    let bob = App::start(db.path());
    alice.login(&tb, "alice", "pw-alice-1").await;
    bob.login(&tb, "bob", "pw-bob-1").await;

    alice.dispatch(Command::CreateDm {
        user: UserId::new(format!("@bob:{}", tb.server_name())).unwrap(),
    });
    assert!(
        alice
            .sink
            .lock()
            .core
            .state()
            .pending
            .contains(&PendingOp::CreateDm)
    );
    wait_op(&alice, PendingOp::CreateDm).await;
    let room = selected_room(&alice);
    alice
        .wait_for("alice room is encrypted", |l| {
            l.core
                .state()
                .header
                .as_ref()
                .is_some_and(|(r, h)| *r == room && h.encrypted)
        })
        .await;
    alice
        .wait_for("alice dm listed encrypted", |l| {
            l.core
                .state()
                .rooms
                .iter()
                .any(|r| r.id == room && r.encrypted && r.is_dm)
        })
        .await;

    bob.dispatch(Command::Join {
        address: room.to_string(),
    });
    // The invite lists the room before the join is through. A timeline opened on the invite
    // can miss what arrives after the join, so wait for the joined room, as dm_between does.
    bob.wait_for("bob joined the dm", |l| {
        l.core
            .state()
            .rooms
            .iter()
            .any(|r| r.id == room && !r.is_invited())
    })
    .await;
    bob.dispatch(Command::SelectRoom(room.clone()));
    bob.wait_for("bob timeline open", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::TimelineChanged { .. }))
    })
    .await;

    alice.dispatch(Command::SendText {
        room: room.clone(),
        body: "hello *bob*".into(),
    });
    alice
        .wait_for("alice item sent", |l| {
            open_items(l).iter().any(|i| {
                i.own
                    && i.send_state == SendState::Sent
                    && i.event_id.is_some()
                    && i.body.text().is_some_and(|t| t.contains("hello"))
            })
        })
        .await;
    {
        let g = alice.sink.lock();
        let seen = seen_items(&g);
        let mine: Vec<_> = seen
            .iter()
            .filter(|i| has_text(std::slice::from_ref(i), "hello *bob*"))
            .collect();
        assert!(
            mine.iter().any(|i| i.send_state == SendState::Sending),
            "never Sending: {mine:#?}"
        );
        // The id of one message staying the same from local echo to remote
        // echo has its own test below. Here the echo may be swapped once,
        // and the list must still end with one item.
        let ids: std::collections::BTreeSet<_> = mine.iter().map(|i| i.id.clone()).collect();
        assert!(ids.len() <= 2, "more than one echo swap: {mine:#?}");
    }

    bob.wait_for("bob got the message", |l| {
        has_text(&open_items(l), "hello *bob*")
    })
    .await;
    alice
        .wait_for("alice shows the message once", |l| {
            open_items(l)
                .iter()
                .filter(|i| has_text(std::slice::from_ref(i), "hello *bob*"))
                .count()
                == 1
        })
        .await;
    {
        let g = alice.sink.lock();
        let bad: Vec<_> = open_items(&g)
            .into_iter()
            .filter(|i| i.body.text().is_none() && matches!(i.trust, MessageTrust::Warning(_)))
            .collect();
        assert!(bad.is_empty(), "state items warn: {bad:#?}");
    }
    let g = bob.sink.lock();
    let item = open_items(&g)
        .into_iter()
        .find(|i| has_text(std::slice::from_ref(i), "hello *bob*"))
        .unwrap();
    assert!(!item.own);
    assert!(
        matches!(
            item.trust,
            MessageTrust::Encrypted | MessageTrust::Unverified(_)
        ),
        "trust: {:?}",
        item.trust
    );
    assert_eq!(item.send_state, SendState::Sent);
    drop(g);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(encrypted_dm_message_reaches_bob_decrypted);

async fn create_room_in_space_writes_parent_and_child(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::CreateRoom(NewRoom::space("Club")));
    // Rooms and spaces share one pending op. The room goes out only after the space's op is
    // over, not when the space shows up in the list, which can come first.
    app.wait_for("space created", |l| {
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
    app.wait_for("space", |l| {
        l.core.state().spaces.iter().any(|s| s.name == "Club")
    })
    .await;
    let space = app.sink.lock().core.state().spaces[0].id.clone();

    app.dispatch(Command::CreateRoom(NewRoom::room(
        "general",
        Some(space.clone()),
    )));
    assert!(
        app.sink
            .lock()
            .core
            .state()
            .pending
            .contains(&PendingOp::CreateRoom)
    );
    // The space's create finished under the same op, so wait for the room to open instead.
    app.wait_for("room selected", |l| {
        matches!(l.core.state().selection, gacast_core::Selection::Room(_))
    })
    .await;
    let room = selected_room(&app);
    app.wait_for("new room open", |l| {
        l.core
            .state()
            .timeline
            .as_ref()
            .is_some_and(|(r, _)| *r == room)
    })
    .await;

    let c = login_client(&tb, "alice", "pw-alice-1").await;
    let sdk_room = matrix_sdk::ruma::RoomId::parse(room.as_str()).unwrap();
    let sdk_space = matrix_sdk::ruma::RoomId::parse(space.as_str()).unwrap();
    let child = c.get_room(&sdk_room).expect("room");
    let parent = c.get_room(&sdk_space).expect("space");
    assert!(
        child.encryption_state().is_encrypted(),
        "room not encrypted"
    );
    assert!(
        parent
            .get_state_event_static_for_key::<SpaceChildEventContent, _>(&sdk_room)
            .await
            .unwrap()
            .is_some(),
        "no m.space.child"
    );
    let raw = child
        .get_state_events(matrix_sdk::ruma::events::StateEventType::SpaceParent)
        .await
        .unwrap();
    assert_eq!(raw.len(), 1, "no m.space.parent");
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(create_room_in_space_writes_parent_and_child);

async fn sending_to_left_room_fails_and_retry_resends(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Lobby".into());
    req.preset = Some(RoomPreset::PublicChat);
    let bob_room = bob.create_room(req).await.unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: bob_room.room_id().to_string(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Lobby")
    })
    .await;
    let room = room_named(&app, "Lobby");
    app.dispatch(Command::SelectRoom(room.clone()));
    app.wait_for("timeline", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::TimelineChanged { .. }))
    })
    .await;

    // Alice leaves from a second device.
    let other = login_client(&tb, "alice", "pw-alice-1").await;
    let sdk_room = matrix_sdk::ruma::RoomId::parse(room.as_str()).unwrap();
    other
        .get_room(&sdk_room)
        .expect("room")
        .leave()
        .await
        .unwrap();
    app.wait_for("room gone", |l| {
        !l.core.state().rooms.iter().any(|r| r.id == room)
    })
    .await;

    app.dispatch(Command::SendText {
        room: room.clone(),
        body: "into the void".into(),
    });
    app.wait_for("failed item", |l| {
        open_items(l).iter().any(|i| {
            has_text(std::slice::from_ref(i), "into the void")
                && matches!(i.send_state, SendState::Failed(_))
        })
    })
    .await;
    let failed = open_items(&app.sink.lock())
        .into_iter()
        .find(|i| has_text(std::slice::from_ref(i), "into the void"))
        .unwrap();

    // Back in the room, the retry goes through.
    other.join_room_by_id(&sdk_room).await.unwrap();
    app.wait_for("room back", |l| {
        l.core.state().rooms.iter().any(|r| r.id == room)
    })
    .await;
    app.dispatch(Command::RetrySend {
        room: room.clone(),
        item: failed.id.clone(),
    });
    app.wait_for("resent", |l| {
        open_items(l).iter().any(|i| {
            has_text(std::slice::from_ref(i), "into the void") && i.send_state == SendState::Sent
        })
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(sending_to_left_room_fails_and_retry_resends);

async fn discarding_a_failed_send_drops_it(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Lobby".into());
    req.preset = Some(RoomPreset::PublicChat);
    let bob_room = bob.create_room(req).await.unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: bob_room.room_id().to_string(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Lobby")
    })
    .await;
    let room = room_named(&app, "Lobby");
    app.dispatch(Command::SelectRoom(room.clone()));
    app.wait_for("timeline", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::TimelineChanged { .. }))
    })
    .await;

    // Alice leaves from a second device.
    let other = login_client(&tb, "alice", "pw-alice-1").await;
    let sdk_room = matrix_sdk::ruma::RoomId::parse(room.as_str()).unwrap();
    other
        .get_room(&sdk_room)
        .expect("room")
        .leave()
        .await
        .unwrap();
    app.wait_for("room gone", |l| {
        !l.core.state().rooms.iter().any(|r| r.id == room)
    })
    .await;

    app.dispatch(Command::SendText {
        room: room.clone(),
        body: "into the void".into(),
    });
    app.wait_for("failed item", |l| {
        open_items(l).iter().any(|i| {
            has_text(std::slice::from_ref(i), "into the void")
                && matches!(i.send_state, SendState::Failed(_))
        })
    })
    .await;
    let failed = open_items(&app.sink.lock())
        .into_iter()
        .find(|i| has_text(std::slice::from_ref(i), "into the void"))
        .unwrap();

    // Discarded, it leaves the timeline and is never sent.
    app.dispatch(Command::DiscardSend {
        room: room.clone(),
        item: failed.id.clone(),
    });
    app.wait_for("discarded", |l| !has_text(&open_items(l), "into the void"))
        .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(discarding_a_failed_send_drops_it);

async fn send_right_after_room_created_is_not_lost(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;

    app.dispatch(Command::CreateRoom(NewRoom::room("Quick", None)));
    // Send as soon as core has the room, before OpFinished and before the
    // adapter has necessarily installed its timeline.
    app.wait_for("room created", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::RoomCreated { .. }))
    })
    .await;
    let room = selected_room(&app);
    app.dispatch(Command::SendText {
        room,
        body: "early bird".into(),
    });
    app.wait_for("early message sent", |l| {
        open_items(l).iter().any(|i| {
            i.body.text().is_some_and(|t| t == "early bird")
                && matches!(i.send_state, SendState::Sent)
        })
    })
    .await;
    let _ = tb.shutdown().await;
}

gacast_testbed::server_matrix!(send_right_after_room_created_is_not_lost);

async fn messages_sent_back_to_back_keep_their_order(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;

    app.dispatch(Command::CreateRoom(NewRoom::room("Order", None)));
    wait_op(&app, PendingOp::CreateRoom).await;
    let room = selected_room(&app);
    app.wait_for("timeline open", |l| l.core.state().timeline.is_some())
        .await;
    for n in 0..8 {
        app.dispatch(Command::SendText {
            room: room.clone(),
            body: format!("m{n}"),
        });
    }
    app.wait_for("all sent", |l| {
        (0..8).all(|n| {
            open_items(l).iter().any(|i| {
                i.body.text().is_some_and(|t| *t == format!("m{n}"))
                    && matches!(i.send_state, SendState::Sent)
            })
        })
    })
    .await;
    let texts: Vec<String> = open_items(&app.sink.lock())
        .iter()
        .filter_map(|i| match &i.body {
            TimelineBody::Text(t) if t.starts_with('m') => Some(t.clone()),
            _ => None,
        })
        .collect();
    let want: Vec<String> = (0..8).map(|n| format!("m{n}")).collect();
    assert_eq!(texts, want);
    let _ = tb.shutdown().await;
}

gacast_testbed::server_matrix!(messages_sent_back_to_back_keep_their_order);

// Alice leaves a room, her send is refused, and the refusal is still there
// after she looks at another room and comes back.
async fn failed_sends_survive_a_room_switch(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Lobby".into());
    req.preset = Some(RoomPreset::PublicChat);
    let bob_room = bob.create_room(req).await.unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: bob_room.room_id().to_string(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Lobby")
    })
    .await;
    let room = room_named(&app, "Lobby");
    app.dispatch(Command::SelectRoom(room.clone()));
    app.wait_for("timeline", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::TimelineChanged { .. }))
    })
    .await;
    let other = login_client(&tb, "alice", "pw-alice-1").await;
    let sdk_room = matrix_sdk::ruma::RoomId::parse(room.as_str()).unwrap();
    other
        .get_room(&sdk_room)
        .expect("room")
        .leave()
        .await
        .unwrap();
    app.wait_for("room gone", |l| {
        !l.core.state().rooms.iter().any(|r| r.id == room)
    })
    .await;
    app.dispatch(Command::SendText {
        room: room.clone(),
        body: "stays failed".into(),
    });
    let failed_here = |l: &Log| {
        open_items(l).iter().any(|i| {
            has_text(std::slice::from_ref(i), "stays failed")
                && matches!(i.send_state, SendState::Failed(_))
        })
    };
    app.wait_for("failed item", failed_here).await;

    // Look at another room, then come back.
    app.dispatch(Command::CreateRoom(NewRoom::room("Elsewhere", None)));
    wait_op(&app, PendingOp::CreateRoom).await;
    let elsewhere = selected_room(&app);
    assert_ne!(elsewhere, room);
    app.wait_for(
        "other room open",
        |l| matches!(&l.core.state().timeline, Some((r, _)) if *r == elsewhere),
    )
    .await;
    assert!(!failed_here(&app.sink.lock()));
    app.dispatch(Command::SelectRoom(room.clone()));
    app.wait_for("failed item is back", |l| {
        matches!(&l.core.state().timeline, Some((r, _)) if *r == room) && failed_here(l)
    })
    .await;
    let _ = tb.shutdown().await;
}

gacast_testbed::server_matrix!(failed_sends_survive_a_room_switch);

// A send the server refuses for good wedges in the send queue. Retry
// unwedges it, and it goes through once the user may send.
async fn retry_unwedges_a_send_the_server_refused(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let alice_id = matrix_sdk::ruma::UserId::parse(format!("@alice:{}", tb.server_name())).unwrap();
    let mut req = CreateRoom::new();
    req.name = Some("Quiet".into());
    req.preset = Some(RoomPreset::PublicChat);
    // Only moderators may talk.
    req.power_level_content_override = Some(matrix_sdk::ruma::serde::Raw::from_json(
        serde_json::value::to_raw_value(&serde_json::json!({
            "events_default": 50,
        }))
        .unwrap(),
    ));
    let bob_room = bob.create_room(req).await.unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: bob_room.room_id().to_string(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Quiet")
    })
    .await;
    let room = room_named(&app, "Quiet");
    app.dispatch(Command::SelectRoom(room.clone()));
    app.wait_for("timeline", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::TimelineChanged { .. }))
    })
    .await;
    app.dispatch(Command::SendText {
        room: room.clone(),
        body: "let me in".into(),
    });
    app.wait_for("wedged item", |l| {
        open_items(l).iter().any(|i| {
            has_text(std::slice::from_ref(i), "let me in")
                && matches!(i.send_state, SendState::Failed(_))
        })
    })
    .await;
    let wedged = open_items(&app.sink.lock())
        .into_iter()
        .find(|i| has_text(std::slice::from_ref(i), "let me in"))
        .unwrap();

    // Retrying while still forbidden fails again, in the same item.
    let mark = app.sink.lock().events.len();
    app.dispatch(Command::RetrySend {
        room: room.clone(),
        item: wedged.id.clone(),
    });
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    // The retry really went through the queue: the item was sending, then
    // failed again, and the second failure is a new event, not the old state.
    let states: Vec<SendState> = seen_items_from(&app.sink.lock(), mark)
        .into_iter()
        .filter(|i| has_text(std::slice::from_ref(i), "let me in"))
        .map(|i| i.send_state)
        .collect();
    let sending = states.iter().position(|s| *s == SendState::Sending);
    let failed = states
        .iter()
        .rposition(|s| matches!(s, SendState::Failed(_)));
    assert!(
        sending.is_some() && failed > sending,
        "retry did not re-enter the queue: {states:?}"
    );
    assert!(
        open_items(&app.sink.lock()).iter().any(|i| {
            has_text(std::slice::from_ref(i), "let me in")
                && matches!(i.send_state, SendState::Failed(_))
        }),
        "still failed while forbidden"
    );

    // Bob lets alice talk; the next retry goes through.
    bob.sync_once(Default::default()).await.unwrap();
    bob_room
        .update_power_levels(vec![(&alice_id, 50.into())])
        .await
        .unwrap();
    let mut sent = false;
    for _ in 0..10 {
        let id = open_items(&app.sink.lock())
            .into_iter()
            .find(|i| has_text(std::slice::from_ref(i), "let me in"))
            .map(|i| i.id);
        if let Some(id) = id {
            app.dispatch(Command::RetrySend {
                room: room.clone(),
                item: id,
            });
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        if open_items(&app.sink.lock()).iter().any(|i| {
            has_text(std::slice::from_ref(i), "let me in") && i.send_state == SendState::Sent
        }) {
            sent = true;
            break;
        }
    }
    assert!(
        sent,
        "retry never got through: {:#?}",
        app.sink.lock().events
    );
    let _ = tb.shutdown().await;
}

gacast_testbed::server_matrix!(retry_unwedges_a_send_the_server_refused);

// With no timeline installed, a send the queue refuses still shows up as a
// failed item once the room opens.
async fn a_refused_send_without_a_timeline_shows_failed(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Lobby".into());
    req.preset = Some(RoomPreset::PublicChat);
    let bob_room = bob.create_room(req).await.unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: bob_room.room_id().to_string(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Lobby")
    })
    .await;
    let room = room_named(&app, "Lobby");
    let other = login_client(&tb, "alice", "pw-alice-1").await;
    let sdk_room = matrix_sdk::ruma::RoomId::parse(room.as_str()).unwrap();
    other
        .get_room(&sdk_room)
        .expect("room")
        .leave()
        .await
        .unwrap();
    app.wait_for("room gone", |l| {
        !l.core.state().rooms.iter().any(|r| r.id == room)
    })
    .await;

    // Straight to the adapter: no timeline is open for the room.
    app.handle.send(Command::SendText {
        room: room.clone(),
        body: "nobody home".into(),
    });
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    app.dispatch(Command::SelectRoom(room.clone()));
    app.wait_for("failed item", |l| {
        open_items(l).iter().any(|i| {
            has_text(std::slice::from_ref(i), "nobody home")
                && matches!(i.send_state, SendState::Failed(_))
        })
    })
    .await;
    let _ = tb.shutdown().await;
}

gacast_testbed::server_matrix!(a_refused_send_without_a_timeline_shows_failed);

// The room is made even when the space refuses the child link, and the op
// reports the missing link.
async fn a_failed_space_link_still_opens_the_room(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    // A public space where members cannot write state.
    let mut req = CreateRoom::new();
    req.name = Some("Bobs".into());
    req.preset = Some(RoomPreset::PublicChat);
    let mut content = matrix_sdk::ruma::api::client::room::create_room::v3::CreationContent::new();
    content.room_type = Some(matrix_sdk::ruma::room::RoomType::Space);
    req.creation_content = Some(matrix_sdk::ruma::serde::Raw::new(&content).unwrap());
    let space = bob.create_room(req).await.unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: space.room_id().to_string(),
    });
    app.wait_for("space listed", |l| {
        l.core.state().spaces.iter().any(|s| s.name == "Bobs")
    })
    .await;
    let space_id = app.sink.lock().core.state().spaces[0].id.clone();

    app.dispatch(Command::CreateRoom(NewRoom::room("mine", Some(space_id))));
    app.wait_for("op finished with the link error", |l| {
        l.events.iter().any(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::CreateRoom,
                    error: Some(_)
                }
            )
        })
    })
    .await;
    let room = selected_room(&app);
    app.wait_for("new room open", |l| {
        l.core
            .state()
            .timeline
            .as_ref()
            .is_some_and(|(r, _)| *r == room)
    })
    .await;
    assert!(
        app.sink
            .lock()
            .core
            .state()
            .error_of(PendingOp::CreateRoom)
            .is_some()
    );
    let _ = tb.shutdown().await;
}

gacast_testbed::server_matrix!(a_failed_space_link_still_opens_the_room);
