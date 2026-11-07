//! Knocking through the app: two people ask to join a knock room, the admin sees both
//! requests in the member panel's state, approves one and denies the other. What a member
//! may answer follows a change of the power levels.
#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
use gacast_core::{
    Access, Command, Event, KnockState, NewRoom, PendingOp, PowerDraft, PublicRoom, RoomId, UserId,
};
use tempfile::tempdir;

use gacast_testbed::ServerKind;

mod common;
use common::*;

async fn register(tb: &gacast_testbed::Testbed, server: ServerKind, user: &str, pw: &str) {
    tb.homeserver(server)
        .unwrap()
        .register_user(user, pw)
        .await
        .unwrap();
}

fn uid(tb: &gacast_testbed::Testbed, name: &str) -> UserId {
    UserId::new(format!("@{name}:{}", tb.server_name())).unwrap()
}

fn requested(l: &Log, user: &UserId) -> bool {
    l.core
        .state()
        .knock_requests
        .as_ref()
        .is_some_and(|k| k.of(user).is_some())
}

/// Knocks on `room` from `app` through the Ask to join preview and waits for the answer.
async fn ask(app: &App, room: &RoomId, reason: &str) {
    app.dispatch(Command::OpenKnock {
        room: PublicRoom {
            id: room.clone(),
            alias: None,
            name: Some("Knock".into()),
            topic: None,
            members: 1,
            is_space: false,
            knock: true,
        },
    });
    app.dispatch(Command::Knock {
        room: room.clone(),
        address: room.as_str().to_owned(),
        reason: Some(reason.into()),
    });
    app.wait_for("the knock was answered", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::Knocked { room: r, .. } if r == room))
    })
    .await;
    let l = app.sink.lock();
    let dialog = l.core.state().knock.clone().unwrap();
    assert_eq!(dialog.state, KnockState::Pending, "{dialog:?}");
    assert!(l.core.state().knocked.contains(room));
}

async fn answer_finished(app: &App, before: usize) {
    app.wait_for("the answer finished", |l| {
        l.events
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Event::OpFinished {
                        op: PendingOp::AnswerKnock,
                        ..
                    }
                )
            })
            .count()
            > before
    })
    .await;
    assert_eq!(
        app.sink
            .lock()
            .core
            .state()
            .error_of(PendingOp::AnswerKnock),
        None
    );
}

fn answers(app: &App) -> usize {
    app.sink
        .lock()
        .events
        .iter()
        .filter(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::AnswerKnock,
                    ..
                }
            )
        })
        .count()
}

async fn knocks_are_listed_approved_and_denied(server: ServerKind) {
    let tb = testbed(server).await;
    register(&tb, server, "alice", "pw-alice-1").await;
    register(&tb, server, "bob", "pw-bob-1").await;
    register(&tb, server, "carol", "pw-carol-1").await;
    let (da, db, dc) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
    let (alice, bob, carol) = (
        App::start(da.path()),
        App::start(db.path()),
        App::start(dc.path()),
    );
    alice.login(&tb, "alice", "pw-alice-1").await;
    bob.login(&tb, "bob", "pw-bob-1").await;
    carol.login(&tb, "carol", "pw-carol-1").await;

    alice
        .wait_for("knock reported", |l| l.core.state().server_knock)
        .await;
    alice.dispatch(Command::CreateRoom(
        NewRoom::room("Knock", None).with_access(Access::Knock),
    ));
    alice
        .wait_for("the knock room is listed", |l| {
            l.core.state().rooms.iter().any(|r| r.name == "Knock")
        })
        .await;
    let room = room_named(&alice, "Knock");
    alice.dispatch(Command::SelectRoom(room.clone()));
    alice.dispatch(Command::OpenMembers);

    // Bob asks, alice sees his request with his reason and lets him in.
    ask(&bob, &room, "Friend of Alice").await;
    let bob_id = uid(&tb, "bob");
    alice
        .wait_for("alice sees bob's request", |l| requested(l, &bob_id))
        .await;
    {
        let l = alice.sink.lock();
        let k = l.core.state().knock_requests.clone().unwrap();
        assert!(k.can_invite && k.can_kick, "the creator may answer: {k:?}");
        assert_eq!(
            k.of(&bob_id).unwrap().reason.as_deref(),
            Some("Friend of Alice")
        );
    }
    let before = answers(&alice);
    alice.dispatch(Command::ApproveKnock {
        room: room.clone(),
        user: bob_id.clone(),
    });
    answer_finished(&alice, before).await;
    bob.wait_for("bob is invited", |l| {
        l.core
            .state()
            .rooms
            .iter()
            .any(|r| r.id == room && r.is_invited())
    })
    .await;
    alice
        .wait_for("bob's request is gone", |l| !requested(l, &bob_id))
        .await;

    // Carol asks too, and alice turns her away with a reason.
    ask(&carol, &room, "Let me in").await;
    let carol_id = uid(&tb, "carol");
    alice
        .wait_for("alice sees carol's request", |l| requested(l, &carol_id))
        .await;
    let before = answers(&alice);
    alice.dispatch(Command::DenyKnock {
        room: room.clone(),
        user: carol_id.clone(),
        reason: Some("Not now".into()),
    });
    answer_finished(&alice, before).await;
    alice
        .wait_for("carol's request is gone", |l| !requested(l, &carol_id))
        .await;
    assert!(
        !carol
            .sink
            .lock()
            .core
            .state()
            .rooms
            .iter()
            .any(|r| r.id == room),
        "a denied knock lists no room"
    );
    carol
        .wait_for("carol's knock is no longer pending", |l| {
            !l.core.state().knocked.contains(&room)
        })
        .await;

    // Bob joins. At the default level he may not deny; once alice makes him a moderator he
    // may, though no knock came in between.
    bob.dispatch(Command::AcceptInvite { room: room.clone() });
    bob.wait_for("bob joined", |l| {
        l.core
            .state()
            .rooms
            .iter()
            .any(|r| r.id == room && r.membership == gacast_core::Membership::Joined)
    })
    .await;
    bob.dispatch(Command::SelectRoom(room.clone()));
    bob.dispatch(Command::OpenMembers);
    let can_kick = |l: &Log| l.core.state().knock_requests.as_ref().map(|k| k.can_kick);
    bob.wait_for("bob may not deny", |l| can_kick(l) == Some(false))
        .await;
    alice.dispatch(Command::OpenPowerLevels {
        room: room.clone(),
        member: Some(bob_id.clone()),
    });
    alice
        .wait_for("alice's editor loaded", |l| {
            l.core
                .state()
                .power_levels
                .as_ref()
                .is_some_and(|d| d.loaded.is_some())
        })
        .await;
    alice.dispatch(Command::SavePowerLevels {
        room: room.clone(),
        draft: PowerDraft {
            member: Some((bob_id.clone(), "50".into())),
            requirements: vec![],
        },
        confirmed: true,
    });
    alice
        .wait_for("bob is a moderator", |l| {
            l.core.state().power_levels.is_none()
        })
        .await;
    bob.wait_for("bob may deny now", |l| can_kick(l) == Some(true))
        .await;
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(knocks_are_listed_approved_and_denied);
