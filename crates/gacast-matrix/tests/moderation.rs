//! Moderation through `MatrixService`, on Synapse and Conduit: roles and the moderation gates
//! follow the room's power levels, a kick and a ban reach the room state with their reason,
//! an unban lets the member back in, and reports of a message and of the room go through.
//!
//! A member who is kicked or banned gets a notice that names who did it and why.
//!
//! Test matrix: kick, ban, unban, the removal notice and the message report run on both servers. The room report
//! needs `Capability::RoomReport`, which Conduit lacks (it answers M_UNRECOGNIZED), so it
//! runs on Synapse only.

use gacast_core::{
    Command, Event, ModerationAction, ReportTarget, Role, RoomId, UserId as CoreUserId,
};
use gacast_testbed::ServerKind;
use matrix_sdk::{
    Client,
    ruma::{
        OwnedRoomId, UserId as SdkUserId,
        api::client::{
            room::create_room::v3::{Request as CreateRoom, RoomPreset},
            state::get_state_event_for_key::v3::Request as GetState,
        },
        events::{StateEventType, room::message::RoomMessageEventContent},
        int,
    },
};
use tempfile::tempdir;

mod common;
use common::*;

fn uid(tb: &gacast_testbed::Testbed, name: &str) -> CoreUserId {
    CoreUserId::new(format!("@{name}:{}", tb.server_name())).unwrap()
}

/// The `m.room.member` content of `user` in `room` as `reader` reads it from the server.
async fn member_state(reader: &Client, room: &OwnedRoomId, user: &str) -> serde_json::Value {
    let r = reader
        .send(GetState::new(
            room.clone(),
            StateEventType::RoomMember,
            user.to_owned(),
        ))
        .await
        .unwrap();
    serde_json::from_str(r.event_or_content.get()).unwrap()
}

/// Waits until `user`'s membership in `room` is `membership`, and returns its reason.
async fn wait_membership(
    reader: &Client,
    room: &OwnedRoomId,
    user: &str,
    membership: &str,
) -> Option<String> {
    for _ in 0..100 {
        let state = member_state(reader, room, user).await;
        if state["membership"] == membership {
            return state["reason"].as_str().map(ToOwned::to_owned);
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("{user} never became {membership}");
}

/// Bob makes a public room, alice (the app) and carol join, and alice opens it.
async fn setup(
    tb: &gacast_testbed::Testbed,
    server: ServerKind,
) -> (tempfile::TempDir, App, Client, Client, RoomId) {
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(tb, "bob", "pw-bob-1").await;
    let carol = other_client(tb, "carol", "pw-carol-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Moderated".into());
    req.preset = Some(RoomPreset::PublicChat);
    let room = bob.create_room(req).await.unwrap();
    room.send(RoomMessageEventContent::text_plain("report me"))
        .await
        .unwrap();
    carol.join_room_by_id(room.room_id()).await.unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: room.room_id().to_string(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Moderated")
    })
    .await;
    let rid = room_named(&app, "Moderated");
    app.dispatch(Command::SelectRoom(rid.clone()));
    app.dispatch(Command::OpenMembers);
    (dir, app, bob, carol, rid)
}

async fn kick_ban_and_unban_follow_the_power_levels(server: ServerKind) {
    let tb = testbed(server).await;
    let (_dir, app, bob, carol, rid) = setup(&tb, server).await;
    let room_id = OwnedRoomId::try_from(rid.as_str()).unwrap();
    let carol_id = uid(&tb, "carol");
    let bob_id = uid(&tb, "bob");

    // A plain member sees bob as the admin and gets no action against anyone. On a server
    // whose new rooms are version 12, bob made the room and is its creator instead.
    app.wait_for("bob is admin, carol is listed", |l| {
        let s = l.core.state();
        s.moderation
            .as_ref()
            .is_some_and(|m| matches!(m.role(&bob_id), Some(Role::Admin | Role::Creator)))
            && s.members
                .as_ref()
                .is_some_and(|(_, list)| list.iter().any(|m| m.user == carol_id))
    })
    .await;
    {
        let mut g = app.sink.lock();
        let m = g.core.state().moderation.clone().unwrap();
        assert!(m.actions(&carol_id).is_empty() && m.actions(&bob_id).is_empty());
        for action in [ModerationAction::Kick, ModerationAction::Ban] {
            g.core.dispatch(Command::OpenModeration {
                room: rid.clone(),
                user: carol_id.clone(),
                action,
            });
            assert!(
                g.core.state().moderation_dialog.is_none(),
                "no power: {action:?}"
            );
        }
    }

    // Bob makes alice a moderator.
    let alice_sdk = SdkUserId::parse(uid(&tb, "alice").as_str()).unwrap();
    bob.sync_once(Default::default()).await.unwrap();
    bob.get_room(&room_id)
        .unwrap()
        .update_power_levels(vec![(&alice_sdk, int!(50))])
        .await
        .unwrap();
    app.wait_for("alice is a moderator", |l| {
        l.core.state().moderation.as_ref().is_some_and(|m| {
            m.own == 50
                && m.role(&uid(&tb, "alice")) == Some(Role::Moderator)
                && m.actions(&carol_id) == [ModerationAction::Kick, ModerationAction::Ban]
                && m.actions(&bob_id).is_empty()
        })
    })
    .await;

    let moderate = |action: ModerationAction, reason: &str| {
        app.dispatch(Command::OpenModeration {
            room: rid.clone(),
            user: carol_id.clone(),
            action,
        });
        app.dispatch(Command::Moderate {
            room: rid.clone(),
            user: carol_id.clone(),
            action,
            reason: reason.into(),
        });
    };
    let answered = |action: ModerationAction| {
        move |l: &Log| {
            l.events.iter().any(
                |e| matches!(e, Event::Moderated { action: a, result: Ok(()), .. } if *a == action),
            ) && l.core.state().moderation_dialog.is_none()
        }
    };

    // Kick with a reason.
    moderate(ModerationAction::Kick, "too loud");
    app.wait_for("kicked", answered(ModerationAction::Kick))
        .await;
    let reason = wait_membership(&bob, &room_id, carol_id.as_str(), "leave").await;
    assert_eq!(reason.as_deref(), Some("too loud"));
    app.wait_for("carol left the list", |l| {
        l.core
            .state()
            .members
            .as_ref()
            .is_some_and(|(_, list)| list.iter().all(|m| m.user != carol_id))
    })
    .await;

    // She comes back; a ban with a reason puts her in the banned list.
    carol.join_room_by_id(&room_id).await.unwrap();
    app.wait_for("carol is back", |l| {
        l.core
            .state()
            .moderation
            .as_ref()
            .is_some_and(|m| m.allows(ModerationAction::Ban, &carol_id))
            && l.core
                .state()
                .members
                .as_ref()
                .is_some_and(|(_, list)| list.iter().any(|m| m.user == carol_id))
    })
    .await;
    moderate(ModerationAction::Ban, "spam");
    app.wait_for("banned", answered(ModerationAction::Ban))
        .await;
    let reason = wait_membership(&bob, &room_id, carol_id.as_str(), "ban").await;
    assert_eq!(reason.as_deref(), Some("spam"));
    app.wait_for("carol in the banned list", |l| {
        l.core.state().moderation.as_ref().is_some_and(|m| {
            m.is_banned(&carol_id) && m.actions(&carol_id) == [ModerationAction::Unban]
        })
    })
    .await;
    assert!(carol.join_room_by_id(&room_id).await.is_err(), "banned");

    // Unban lets her join again.
    moderate(ModerationAction::Unban, "");
    app.wait_for("unbanned", answered(ModerationAction::Unban))
        .await;
    app.wait_for("the banned list is empty", |l| {
        l.core
            .state()
            .moderation
            .as_ref()
            .is_some_and(|m| m.banned.is_empty())
    })
    .await;
    wait_membership(&bob, &room_id, carol_id.as_str(), "leave").await;
    carol.join_room_by_id(&room_id).await.unwrap();
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(kick_ban_and_unban_follow_the_power_levels);

/// The removal notices the app holds, as (by, reason, banned).
fn removals(app: &App) -> Vec<(String, Option<String>, bool)> {
    let g = app.sink.lock();
    g.core
        .state()
        .notices
        .iter()
        .filter_map(|n| match &n.kind {
            gacast_core::NoticeKind::RemovedFromRoom {
                by, reason, banned, ..
            } => Some((by.clone(), reason.clone(), *banned)),
            _ => None,
        })
        .collect()
}

async fn a_removed_member_learns_who_and_why(server: ServerKind) {
    let tb = testbed(server).await;
    let (_dir, app, bob, _carol, rid) = setup(&tb, server).await;
    let room_id = OwnedRoomId::try_from(rid.as_str()).unwrap();
    let alice = SdkUserId::parse(uid(&tb, "alice").as_str()).unwrap();
    let room = bob.get_room(&room_id).unwrap();

    room.kick_user(&alice, Some("off topic")).await.unwrap();
    app.wait_for("the kick notice", |l| {
        l.core.state().notices.iter().any(|n| {
            matches!(&n.kind, gacast_core::NoticeKind::RemovedFromRoom { reason, banned: false, .. }
                if reason.as_deref() == Some("off topic"))
        })
    })
    .await;
    let kicks = removals(&app);
    assert_eq!(kicks.len(), 1, "one notice per kick: {kicks:?}");
    // Conduit adds a mark to default display names, so only the start is fixed.
    assert!(
        kicks[0].0.starts_with("bob") || kicks[0].0.starts_with("@bob:"),
        "{kicks:?}"
    );

    app.dispatch(Command::Join {
        address: room_id.to_string(),
    });
    app.wait_for("back in the room", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Moderated")
    })
    .await;
    room.ban_user(&alice, Some("again")).await.unwrap();
    app.wait_for("the ban notice", |l| {
        l.core.state().notices.iter().any(|n| {
            matches!(&n.kind, gacast_core::NoticeKind::RemovedFromRoom { reason, banned: true, .. }
                if reason.as_deref() == Some("again"))
        })
    })
    .await;
    assert_eq!(removals(&app).len(), 2);
    // An unban and an invite are not removals, even though the unban is a `leave` from bob.
    room.unban_user(&alice, None).await.unwrap();
    room.invite_user_by_id(&alice).await.unwrap();
    app.wait_for("the invite", |l| {
        l.core.state().rooms.iter().any(|r| r.is_invited())
    })
    .await;
    assert_eq!(removals(&app).len(), 2, "{:?}", removals(&app));
    drop(app);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_removed_member_learns_who_and_why);

/// A plain member reports a message with a reason; the server takes it and the dialog closes.
async fn a_message_report_goes_through(server: ServerKind) {
    let tb = testbed(server).await;
    let (_dir, app, _bob, _carol, rid) = setup(&tb, server).await;
    app.wait_for("the message", |l| {
        text_item(l, "report me").is_some_and(|i| i.event_id.is_some())
    })
    .await;
    let event = text_item(&app.sink.lock(), "report me")
        .unwrap()
        .event_id
        .unwrap();
    let target = ReportTarget::Event(event);
    app.dispatch(Command::OpenReport {
        room: rid.clone(),
        target: target.clone(),
    });
    app.dispatch(Command::Report {
        room: rid.clone(),
        target: target.clone(),
        reason: "offensive".into(),
    });
    app.wait_for("the report is taken", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::Reported { result: Ok(()), .. }))
            && l.core.state().report.is_none()
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_message_report_goes_through);

/// A room report (Matrix 1.13) with a reason goes through.
async fn a_room_report_goes_through(server: ServerKind) {
    let tb = testbed(server).await;
    let (_dir, app, _bob, _carol, rid) = setup(&tb, server).await;
    app.dispatch(Command::OpenReport {
        room: rid.clone(),
        target: ReportTarget::Room,
    });
    app.dispatch(Command::Report {
        room: rid.clone(),
        target: ReportTarget::Room,
        reason: "a spam room".into(),
    });
    app.wait_for("the room report is answered", |l| {
        l.events.iter().any(|e| matches!(e, Event::Reported { .. }))
    })
    .await;
    {
        let g = app.sink.lock();
        let answer = g
            .events
            .iter()
            .find_map(|e| match e {
                Event::Reported { result, .. } => Some(result.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(answer, Ok(()));
        assert!(g.core.state().report.is_none());
    }
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_room_report_goes_through, needs = [Capability::RoomReport]);
