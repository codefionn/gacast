//! Leaving and forgetting a room, and inviting someone found in the user directory.

#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
use gacast_core::{Command, Event, NewRoom, RoomId, Selection, UserSearch};
use tempfile::tempdir;

use gacast_testbed::ServerKind;

mod common;
use common::*;

fn listed(l: &Log, id: &RoomId) -> bool {
    l.core.state().rooms.iter().any(|r| r.id == *id)
}

/// Creates the room `name` as `app` and opens it.
async fn create_and_open(app: &App, name: &str) -> RoomId {
    app.dispatch(Command::CreateRoom(NewRoom::room(name, None)));
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == name)
    })
    .await;
    let room = room_named(app, name);
    app.dispatch(Command::SelectRoom(room.clone()));
    room
}

async fn leaving_a_room_forgets_it_and_drops_it_from_the_list(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let alice = App::start(dir.path());
    alice.login(&tb, "alice", "pw-alice-1").await;
    let room = create_and_open(&alice, "Leavers").await;

    // The test app sends what core returns, not its queued forwards: ask as the UI would.
    alice.dispatch(Command::AskLeaveRoom { room: room.clone() });
    alice
        .wait_for("the leave question knows the room", |l| {
            l.core
                .state()
                .leave
                .as_ref()
                .is_some_and(|d| d.rights.is_some())
        })
        .await;
    let rights = alice
        .sink
        .lock()
        .core
        .state()
        .leave
        .clone()
        .unwrap()
        .rights
        .unwrap();
    // The creator alone is the room's only admin, and a new room is private.
    assert!(rights.last_admin, "{rights:?}");
    assert!(!rights.public, "{rights:?}");
    assert!(rights.can_invite, "{rights:?}");

    alice.dispatch(Command::LeaveRoom { room: room.clone() });
    alice
        .wait_for("left", |l| {
            l.events
                .iter()
                .any(|e| matches!(e, Event::RoomLeft { room: r, .. } if *r == room))
        })
        .await;
    let error = alice.sink.lock().events.iter().find_map(|e| match e {
        Event::RoomLeft { room: r, error } if *r == room => Some(error.clone()),
        _ => None,
    });
    assert_eq!(error, Some(None), "leave and forget went through");
    alice
        .wait_for("the room left the list", |l| !listed(l, &room))
        .await;
    {
        let g = alice.sink.lock();
        let s = g.core.state();
        assert!(s.leave.is_none());
        assert!(
            !matches!(s.selection, Selection::Room(_)),
            "{:?}",
            s.selection
        );
        assert!(s.timeline.is_none());
    }
    // A later sync does not bring it back.
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    assert!(!listed(&alice.sink.lock(), &room));

    // The server forgot it: a fresh session's sync does not know the room.
    let other = matrix_sdk::Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .unwrap();
    other
        .matrix_auth()
        .login_username("alice", "pw-alice-1")
        .send()
        .await
        .unwrap();
    other
        .sync_once(matrix_sdk::config::SyncSettings::default())
        .await
        .unwrap();
    let rid = matrix_sdk::ruma::RoomId::parse(room.as_str()).unwrap();
    assert!(
        other
            .get_room(&rid)
            .is_none_or(|r| r.state() != matrix_sdk::RoomState::Joined),
        "the room is still joined"
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(leaving_a_room_forgets_it_and_drops_it_from_the_list);

async fn invite_finds_the_other_user_and_reaches_them(server: ServerKind) {
    let tb = testbed(server).await;
    let hs = tb.homeserver(server).unwrap();
    hs.register_user("alice", "pw-alice-1").await.unwrap();
    hs.register_user("bob", "pw-bob-1").await.unwrap();
    let (da, db) = (tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start(da.path());
    let bob = App::start(db.path());
    alice.login(&tb, "alice", "pw-alice-1").await;
    bob.login(&tb, "bob", "pw-bob-1").await;
    let bob_id = format!("@bob:{}", tb.server_name());
    // The user directory lists people who share a room.
    dm_between(&alice, &bob, &bob_id).await;

    let room = create_and_open(&alice, "Party").await;
    alice.dispatch(Command::LoadRoomRights { room: room.clone() });
    alice
        .wait_for("may invite", |l| {
            matches!(&l.core.state().room_rights, Some((r, rights)) if *r == room && rights.can_invite)
        })
        .await;
    alice.dispatch(Command::OpenInvite { room: room.clone() });
    assert!(alice.sink.lock().core.state().invite.is_some());
    alice.dispatch(Command::SearchUsers {
        room: room.clone(),
        term: "bo".into(),
    });
    alice.dispatch(Command::SearchUsers {
        room: room.clone(),
        term: "bob".into(),
    });
    alice
        .wait_for("the directory finds bob", |l| {
            l.core.state().invite.as_ref().is_some_and(|d| {
                matches!(&d.search, UserSearch::Found(found)
                    if found.iter().any(|p| p.user.as_str() == bob_id))
            })
        })
        .await;
    // Only the last keystroke searched.
    let searches = alice
        .sink
        .lock()
        .events
        .iter()
        .filter(|e| matches!(e, Event::UsersFound { .. }))
        .count();
    assert_eq!(searches, 1, "the debounce let one search through");

    let user = gacast_core::UserId::new(bob_id.clone()).unwrap();
    alice.dispatch(Command::PickInvitee {
        room: room.clone(),
        user: user.clone(),
    });
    alice.dispatch(Command::SendInvite {
        room: room.clone(),
        user,
    });
    alice
        .wait_for("invite sent", |l| {
            l.events
                .iter()
                .any(|e| matches!(e, Event::InviteSent { error: None, .. }))
        })
        .await;
    assert!(alice.sink.lock().core.state().invite.is_none());
    bob.wait_for("bob has the invite", |l| {
        l.core
            .state()
            .rooms
            .iter()
            .any(|r| r.id == room && r.is_invited())
    })
    .await;

    // Bob joins; he is not an admin there, so leaving warns of nothing but the invite.
    bob.dispatch(Command::AcceptInvite { room: room.clone() });
    bob.wait_for("bob joined", |l| {
        l.core
            .state()
            .rooms
            .iter()
            .any(|r| r.id == room && !r.is_invited())
    })
    .await;
    bob.dispatch(Command::AskLeaveRoom { room: room.clone() });
    bob.wait_for("bob's leave question knows the room", |l| {
        l.core
            .state()
            .leave
            .as_ref()
            .is_some_and(|d| d.rights.is_some())
    })
    .await;
    let rights = bob
        .sink
        .lock()
        .core
        .state()
        .leave
        .clone()
        .unwrap()
        .rights
        .unwrap();
    assert!(!rights.last_admin, "{rights:?}");
    assert!(!rights.public, "{rights:?}");
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(invite_finds_the_other_user_and_reaches_them);
