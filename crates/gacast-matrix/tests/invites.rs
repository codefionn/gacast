#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
use gacast_core::{
    Command, Event, Membership, NewRoom, PendingOp, RoomId, RoomSummary, Selection, UserId,
};
use tempfile::tempdir;

use gacast_testbed::ServerKind;

mod common;
use common::*;

fn listed(l: &Log, id: &RoomId) -> Option<RoomSummary> {
    l.core.state().rooms.iter().find(|r| r.id == *id).cloned()
}

fn any_invite(l: &Log) -> Option<RoomSummary> {
    l.core
        .state()
        .rooms
        .iter()
        .find(|r| r.is_invited())
        .cloned()
}

async fn bob_sees_alices_dm_as_invited_and_accepts_it(server: ServerKind) {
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
    // The invite row can arrive before its stripped state (is_direct, the
    // inviter's member event), so wait for the row to fill in.
    bob.wait_for("bob has a DM invite from alice", |l| {
        any_invite(l).is_some_and(|r| {
            r.is_dm
                && matches!(&r.membership, Membership::Invited { inviter } if inviter.contains("alice"))
        })
    })
    .await;
    let invite = any_invite(&bob.sink.lock()).unwrap();
    assert!(invite.is_dm, "{invite:?}");
    let Membership::Invited { inviter } = &invite.membership else {
        unreachable!()
    };
    assert!(inviter.contains("alice"), "inviter {inviter:?}");

    bob.dispatch(Command::AcceptInvite {
        room: invite.id.clone(),
    });
    bob.wait_for("invite joined as a DM", |l| {
        listed(l, &invite.id).is_some_and(|r| !r.is_invited() && r.is_dm)
    })
    .await;
    let joined = listed(&bob.sink.lock(), &invite.id).unwrap();
    assert_eq!(joined.membership, Membership::Joined);
    assert!(joined.is_dm, "still a DM after joining: {joined:?}");
    assert_eq!(
        bob.sink.lock().core.state().rooms.len(),
        1,
        "the invite row became the joined row"
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(bob_sees_alices_dm_as_invited_and_accepts_it);

async fn declining_an_invite_removes_it(server: ServerKind) {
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
    bob.wait_for("bob has an invite", |l| any_invite(l).is_some())
        .await;
    let id = any_invite(&bob.sink.lock()).unwrap().id;
    bob.dispatch(Command::DeclineInvite { room: id.clone() });
    bob.wait_for("invite gone", |l| listed(l, &id).is_none())
        .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(declining_an_invite_removes_it);

async fn a_select_between_create_and_created_wins(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;

    app.dispatch(Command::CreateRoom(NewRoom::room("First", None)));
    app.wait_for("first created", |l| {
        l.events.iter().any(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::CreateRoom,
                    ..
                }
            )
        })
    })
    .await;
    app.wait_for("first listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "First")
    })
    .await;
    let first = app
        .sink
        .lock()
        .core
        .state()
        .rooms
        .iter()
        .find(|r| r.name == "First")
        .unwrap()
        .id
        .clone();

    // Leave the room, make a second one, and click the first room again
    // while the second is still being made.
    app.dispatch(Command::SelectDms);
    app.dispatch(Command::CreateRoom(NewRoom::room("Second", None)));
    app.dispatch(Command::SelectRoom(first.clone()));
    let created = |l: &Log| {
        l.events
            .iter()
            .filter(|e| matches!(e, Event::RoomCreated { .. }))
            .count()
    };
    app.wait_for("second created", |l| created(l) == 2).await;
    app.wait_for("both finished", |l| l.core.state().pending.is_empty())
        .await;
    // Let any wrongly started timeline of the second room show up.
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let g = app.sink.lock();
    assert_eq!(g.core.state().selection, Selection::Room(first.clone()));
    assert_eq!(g.core.state().timeline.as_ref().map(|t| &t.0), Some(&first));
    drop(g);
    let second = app
        .sink
        .lock()
        .core
        .state()
        .rooms
        .iter()
        .find(|r| r.name == "Second")
        .map(|r| r.id.clone());
    if let Some(second) = second {
        let g = app.sink.lock();
        let opened_second = g.events.iter().any(|e| {
            matches!(e, Event::TimelineChanged { room, .. } if *room == second)
                || matches!(e, Event::RoomHeaderChanged { room, .. } if *room == second)
        });
        assert!(!opened_second, "the adapter opened the created room itself");
    }
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_select_between_create_and_created_wins);
