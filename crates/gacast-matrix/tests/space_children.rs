//! Adding existing rooms to a space and removing them through `MatrixService`: the space gets
//! `m.space.child` and each room `m.space.parent` (canonical), as another session reads them
//! from the server; removing empties both, and the app's space list follows on sync.
//!
//! No exclusions: Synapse and Conduit both take space child and parent state events, so the
//! test runs on both.

use gacast_core::Access;
use gacast_core::{Command, Event, NewRoom, PendingOp, RoomId, RoomKind, SpaceChildrenDialog};
use gacast_testbed::{ServerKind, Testbed};
use matrix_sdk::{
    Client,
    ruma::{api::client::state::get_state_events, serde::Raw},
};
use serde_json::Value;
use tempfile::tempdir;

mod common;
use common::*;

/// A bare client for a user that already exists.
async fn login_client(tb: &Testbed, user: &str, pw: &str) -> Client {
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

/// Alice signed in to the app on a fresh server.
async fn alice(server: ServerKind) -> (Testbed, App, tempfile::TempDir) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    (tb, app, dir)
}

/// Creates what `new` describes and returns its id once the command finished.
async fn make(app: &App, new: NewRoom) -> RoomId {
    let is_space = new.kind == RoomKind::Space;
    if new.access == Access::Knock {
        // The adapter asks for the room versions in its own task after sign-in. The core refuses
        // Ask to join until that answer is in, so the request must not go out before it.
        app.wait_for("knock reported", |l| l.core.state().server_knock)
            .await;
    }
    let before = app
        .sink
        .lock()
        .events
        .iter()
        .filter(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::CreateRoom,
                    ..
                }
            )
        })
        .count();
    app.dispatch(Command::CreateRoom(new));
    // A refused request never starts an operation, so nothing would finish. Say why at once.
    let problem = app.sink.lock().core.state().room_problem.clone();
    assert!(problem.is_none(), "the core refused the room: {problem:?}");
    app.wait_for("create finished", |l| {
        l.events
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Event::OpFinished {
                        op: PendingOp::CreateRoom,
                        ..
                    }
                )
            })
            .count()
            > before
    })
    .await;
    assert_eq!(
        app.sink.lock().core.state().error_of(PendingOp::CreateRoom),
        None,
        "creating failed"
    );
    let l = app.sink.lock();
    let room = l
        .events
        .iter()
        .rev()
        .find_map(|e| match e {
            Event::RoomCreated { room, space } => Some((room.clone(), *space)),
            _ => None,
        })
        .expect("RoomCreated");
    assert_eq!(
        room.1, is_space,
        "RoomCreated carries the kind that was asked for"
    );
    let room = room.0;
    // A new space is announced like a room, and it opens as a space.
    if is_space {
        assert_eq!(
            l.core.state().selection,
            gacast_core::Selection::Space(room.clone()),
            "the new space opens"
        );
    }
    room
}

/// Every state event of the room, as JSON, read from the server.
async fn state(client: &Client, room: &RoomId) -> Vec<Value> {
    let id = matrix_sdk::ruma::RoomId::parse(room.as_str()).unwrap();
    let response = client
        .send(get_state_events::v3::Request::new(id))
        .await
        .expect("state");
    response
        .room_state
        .iter()
        .map(|e: &Raw<_>| serde_json::from_str(e.json().get()).unwrap())
        .collect()
}

fn event<'a>(state: &'a [Value], kind: &str, key: &str) -> Option<&'a Value> {
    state
        .iter()
        .find(|e| e["type"] == kind && e["state_key"] == key)
}

fn answers(app: &App) -> usize {
    app.sink
        .lock()
        .events
        .iter()
        .filter(|e| matches!(e, Event::SpaceChildrenChanged { .. }))
        .count()
}

async fn wait_answer(app: &App, before: usize) {
    app.wait_for("space change answered", |l| {
        l.events
            .iter()
            .filter(|e| matches!(e, Event::SpaceChildrenChanged { .. }))
            .count()
            > before
    })
    .await;
    let l = app.sink.lock();
    let last = l.events.iter().rev().find_map(|e| match e {
        Event::SpaceChildrenChanged { result, .. } => Some(result.clone()),
        _ => None,
    });
    assert_eq!(last, Some(Ok(())), "the server took the change");
    assert!(l.core.state().space_children.is_none(), "the dialog closed");
}

fn in_space(l: &Log, room: &RoomId, space: &RoomId) -> bool {
    l.core
        .state()
        .rooms
        .iter()
        .any(|r| r.id == *room && r.parent_spaces.contains(space))
}

async fn add_two_rooms_then_remove_one(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    let space = make(&app, NewRoom::space("Club")).await;
    let one = make(&app, NewRoom::room("one", None)).await;
    let two = make(&app, NewRoom::room("two", None)).await;
    app.wait_for("the space may take children", |l| {
        l.core
            .state()
            .spaces
            .iter()
            .any(|s| s.id == space && s.can_add_children)
    })
    .await;
    app.wait_for("both rooms listed", |l| {
        let rooms = &l.core.state().rooms;
        rooms.iter().any(|r| r.id == one) && rooms.iter().any(|r| r.id == two)
    })
    .await;

    app.dispatch(Command::OpenAddToSpace {
        space: space.clone(),
    });
    app.dispatch(Command::ToggleAddToSpace { room: one.clone() });
    app.dispatch(Command::ToggleAddToSpace { room: two.clone() });
    assert!(matches!(
        &app.sink.lock().core.state().space_children,
        Some(SpaceChildrenDialog::Add(d)) if d.selected.len() == 2
    ));
    let before = answers(&app);
    app.dispatch(Command::AddToSpace {
        space: space.clone(),
        rooms: Vec::new(),
    });
    wait_answer(&app, before).await;

    // Another session reads what the server holds.
    let c = login_client(&tb, "alice", "pw-alice-1").await;
    let space_state = state(&c, &space).await;
    let parent_state = |s: &[Value], room: &RoomId| {
        event(s, "m.space.child", room.as_str()).map(|e| e["content"].clone())
    };
    for room in [&one, &two] {
        let child = parent_state(&space_state, room).expect("m.space.child");
        assert_eq!(child["via"][0], tb.server_name(), "child via");
        let room_state = state(&c, room).await;
        let parent = event(&room_state, "m.space.parent", space.as_str()).expect("m.space.parent");
        assert_eq!(parent["content"]["canonical"], true);
        assert_eq!(parent["content"]["via"][0], tb.server_name(), "parent via");
    }
    app.wait_for("both rooms in the space list", |l| {
        in_space(l, &one, &space) && in_space(l, &two, &space)
    })
    .await;

    app.dispatch(Command::OpenRemoveFromSpace {
        space: space.clone(),
        room: one.clone(),
    });
    let before = answers(&app);
    app.dispatch(Command::RemoveFromSpace {
        space: space.clone(),
        room: one.clone(),
    });
    wait_answer(&app, before).await;
    let space_state = state(&c, &space).await;
    let empty = serde_json::json!({});
    assert_eq!(
        parent_state(&space_state, &one),
        Some(empty.clone()),
        "child emptied"
    );
    assert!(
        parent_state(&space_state, &two).is_some_and(|c| c != empty),
        "two stays"
    );
    let room_state = state(&c, &one).await;
    assert_eq!(
        event(&room_state, "m.space.parent", space.as_str()).map(|e| e["content"].clone()),
        Some(empty),
        "parent emptied"
    );
    app.wait_for("one left the space list", |l| {
        !in_space(l, &one, &space) && in_space(l, &two, &space)
    })
    .await;
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(add_two_rooms_then_remove_one);
