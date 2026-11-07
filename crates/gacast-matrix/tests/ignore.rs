//! Ignored users through `MatrixService`, on Synapse and Conduit: alice ignores bob, bob's
//! messages (old and new), his pending invite and a new invite from him do not show, and once
//! she unignores him his new messages and the pending invite show again.
//!
//! A second test ignores two users back to back, before the sync that brings the first
//! change back, and both stay ignored.
//!
//! Test matrix: both tests run on both servers. Carol's message and invite are the marker
//! that the sync went past bob's.

use gacast_core::{Command, DialogState, Event, Membership, UserId as CoreUserId};
use gacast_testbed::ServerKind;
use matrix_sdk::ruma::{
    UserId as SdkUserId,
    api::client::room::create_room::v3::{Request as CreateRoom, RoomPreset},
    events::room::message::RoomMessageEventContent,
};
use tempfile::tempdir;

mod common;
use common::*;

fn uid(tb: &gacast_testbed::Testbed, name: &str) -> CoreUserId {
    CoreUserId::new(format!("@{name}:{}", tb.server_name())).unwrap()
}

fn invite_named(l: &Log, name: &str) -> bool {
    l.core
        .state()
        .rooms
        .iter()
        .any(|r| r.name == name && matches!(r.membership, Membership::Invited { .. }))
}

/// Sends the Ignore or Unignore of `user` through its dialog and waits for the answer.
async fn set_ignored(app: &App, user: &CoreUserId, ignore: bool) {
    app.dispatch(Command::OpenIgnore {
        user: user.clone(),
        ignore,
    });
    app.wait_for("dialog open", |l| {
        l.core
            .state()
            .ignore_dialog
            .as_ref()
            .is_some_and(|d| d.state == DialogState::Editing)
    })
    .await;
    app.dispatch(Command::SetIgnored {
        user: user.clone(),
        ignore,
    });
    app.wait_for("the answer", |l| {
        l.events.iter().any(|e| {
            matches!(e, Event::IgnoreSet { user: u, ignore: i, result: Ok(()) } if u == user && *i == ignore)
        })
    })
    .await;
    // The list the server sends back with the next sync says the same.
    app.wait_for("the synced list", |l| {
        l.events.iter().rev().find_map(|e| match e {
            Event::IgnoredUsersChanged(list) => Some(list.contains(user) == ignore),
            _ => None,
        }) == Some(true)
    })
    .await;
}

async fn ignoring_hides_messages_and_invites(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let carol = other_client(&tb, "carol", "pw-carol-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Ignore".into());
    req.preset = Some(RoomPreset::PublicChat);
    let room = bob.create_room(req).await.unwrap();
    let carol_room = carol.join_room_by_id(room.room_id()).await.unwrap();
    room.send(RoomMessageEventContent::text_plain("before"))
        .await
        .unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: room.room_id().to_string(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Ignore")
    })
    .await;
    let rid = room_named(&app, "Ignore");
    app.dispatch(Command::SelectRoom(rid.clone()));
    app.wait_for("bob's old message", |l| text_item(l, "before").is_some())
        .await;

    // A pending invite from bob that came before the ignore.
    let mut req = CreateRoom::new();
    req.name = Some("Earlier from bob".into());
    req.invite = vec![SdkUserId::parse(format!("@alice:{}", tb.server_name())).unwrap()];
    bob.create_room(req).await.unwrap();
    app.wait_for("bob's earlier invite", |l| {
        invite_named(l, "Earlier from bob")
    })
    .await;

    let bob_id = uid(&tb, "bob");
    set_ignored(&app, &bob_id, true).await;
    app.wait_for("bob's earlier invite hidden", |l| {
        !invite_named(l, "Earlier from bob")
    })
    .await;
    assert_eq!(
        app.sink.lock().core.state().ignored_users,
        vec![bob_id.clone()]
    );
    // What bob sent before goes from the open timeline.
    app.wait_for("bob's old message hidden", |l| {
        text_item(l, "before").is_none()
    })
    .await;

    // Bob writes and invites alice; then carol does the same.
    room.send(RoomMessageEventContent::text_plain("while ignored"))
        .await
        .unwrap();
    let mut req = CreateRoom::new();
    req.name = Some("From bob".into());
    req.invite = vec![SdkUserId::parse(format!("@alice:{}", tb.server_name())).unwrap()];
    bob.create_room(req).await.unwrap();
    carol_room
        .send(RoomMessageEventContent::text_plain("carol after"))
        .await
        .unwrap();
    let mut req = CreateRoom::new();
    req.name = Some("From carol".into());
    req.invite = vec![SdkUserId::parse(format!("@alice:{}", tb.server_name())).unwrap()];
    carol.create_room(req).await.unwrap();

    app.wait_for("carol's message and invite", |l| {
        text_item(l, "carol after").is_some() && invite_named(l, "From carol")
    })
    .await;
    // One more sync round, so a late event from bob would be in.
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    {
        let g = app.sink.lock();
        assert!(
            text_item(&g, "while ignored").is_none(),
            "bob's message shows"
        );
        assert!(text_item(&g, "before").is_none(), "bob's old message shows");
        assert!(!invite_named(&g, "From bob"), "bob's invite shows");
    }

    set_ignored(&app, &bob_id, false).await;
    assert!(app.sink.lock().core.state().ignored_users.is_empty());
    app.wait_for("bob's earlier invite back", |l| {
        invite_named(l, "Earlier from bob")
    })
    .await;
    room.send(RoomMessageEventContent::text_plain("after"))
        .await
        .unwrap();
    app.wait_for("bob's new message shows again", |l| {
        text_item(l, "after").is_some()
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(ignoring_hides_messages_and_invites);

async fn two_ignores_back_to_back_keep_both(server: ServerKind) {
    let tb = testbed(server).await;
    let hs = tb.homeserver(server).unwrap();
    hs.register_user("alice", "pw-alice-1").await.unwrap();
    hs.register_user("bob", "pw-bob-1").await.unwrap();
    hs.register_user("carol", "pw-carol-1").await.unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    let (bob, carol) = (uid(&tb, "bob"), uid(&tb, "carol"));
    // Straight to the adapter, one right after the other: no sync can come in between.
    for user in [&bob, &carol] {
        app.handle.send(Command::SetIgnored {
            user: user.clone(),
            ignore: true,
        });
    }
    app.wait_for("both answers", |l| {
        [&bob, &carol].iter().all(|u| {
            l.events.iter().any(|e| {
                matches!(e, Event::IgnoreSet { user, ignore: true, result: Ok(()) } if user == *u)
            })
        })
    })
    .await;
    app.wait_for("both in the synced list", |l| {
        let list = &l.core.state().ignored_users;
        list.contains(&bob) && list.contains(&carol)
    })
    .await;
    // The sync after that keeps both: nothing wrote a list with one of them missing.
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let list = app.sink.lock().core.state().ignored_users.clone();
    assert!(
        list.contains(&bob) && list.contains(&carol),
        "ignored: {list:?}"
    );
    // Unignoring one keeps the other.
    app.handle.send(Command::SetIgnored {
        user: bob.clone(),
        ignore: false,
    });
    app.wait_for("only carol left", |l| {
        l.core.state().ignored_users == vec![carol.clone()]
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(two_ignores_back_to_back_keep_both);
