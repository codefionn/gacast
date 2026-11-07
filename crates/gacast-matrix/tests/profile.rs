//! Display name and avatar of the signed-in user, as the other side sees them.
#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
use gacast_core::{Command, Event, PendingOp};
use matrix_sdk::ruma::UserId;
use tempfile::tempdir;

use gacast_testbed::ServerKind;

mod common;
use common::*;

fn finished(l: &Log, op: PendingOp, nth: usize) -> bool {
    l.events
        .iter()
        .filter(|e| matches!(e, Event::OpFinished { op: o, .. } if *o == op))
        .count()
        >= nth
}

fn no_errors(l: &Log, op: PendingOp) -> bool {
    !l.events
        .iter()
        .any(|e| matches!(e, Event::OpFinished { op: o, error: Some(_) } if *o == op))
}

async fn alice_changes_her_name_and_picture_and_bob_sees_it(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let alice_id = UserId::parse(format!("@alice:{}", tb.server_name())).unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;

    app.dispatch(Command::SetDisplayName("  Alice Liddell ".into()));
    app.wait_for("name saved", |l| finished(l, PendingOp::SetDisplayName, 1))
        .await;
    {
        let g = app.sink.lock();
        assert!(no_errors(&g, PendingOp::SetDisplayName), "{:#?}", g.events);
        assert_eq!(
            g.core.state().accounts[0].display_name.as_deref(),
            Some("Alice Liddell")
        );
    }
    let profile = bob
        .account()
        .fetch_user_profile_of(&alice_id)
        .await
        .unwrap();
    let name = profile.get("displayname").and_then(|v| v.as_str());
    assert_eq!(name, Some("Alice Liddell"));

    // A wide picture goes up as a square.
    let img = image::RgbaImage::from_pixel(300, 120, image::Rgba([0, 200, 0, 255]));
    let path = dir.path().join("me.png");
    img.save(&path).unwrap();
    app.dispatch(Command::SetAvatar { path });
    app.wait_for("avatar saved", |l| finished(l, PendingOp::SetAvatar, 1))
        .await;
    let mxc = {
        let g = app.sink.lock();
        assert!(no_errors(&g, PendingOp::SetAvatar), "{:#?}", g.events);
        let face = g
            .core
            .state()
            .account_avatars
            .values()
            .next()
            .cloned()
            .unwrap();
        let t = face.thumbnail.unwrap();
        assert_eq!(t.width, t.height, "square");
        face.mxc
    };
    let profile = bob
        .account()
        .fetch_user_profile_of(&alice_id)
        .await
        .unwrap();
    let seen = profile.get("avatar_url").and_then(|v| v.as_str());
    assert_eq!(seen, Some(mxc.as_str()));

    app.dispatch(Command::RemoveAvatar);
    app.wait_for("avatar removed", |l| finished(l, PendingOp::SetAvatar, 2))
        .await;
    {
        let g = app.sink.lock();
        assert!(no_errors(&g, PendingOp::SetAvatar), "{:#?}", g.events);
        assert!(g.core.state().account_avatars.is_empty());
    }
    let profile = bob
        .account()
        .fetch_user_profile_of(&alice_id)
        .await
        .unwrap();
    let seen = profile
        .get("avatar_url")
        .and_then(|v| v.as_str())
        .filter(|u| !u.is_empty());
    assert!(seen.is_none(), "{seen:?}");
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(alice_changes_her_name_and_picture_and_bob_sees_it);

async fn a_file_that_is_no_picture_is_refused(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, "not a picture").unwrap();
    app.dispatch(Command::SetAvatar { path });
    app.wait_for("refused", |l| finished(l, PendingOp::SetAvatar, 1))
        .await;
    let g = app.sink.lock();
    assert_eq!(
        g.core
            .state()
            .errors
            .get(&PendingOp::SetAvatar)
            .map(|m| m.id()),
        Some("err.avatar_not_image")
    );
    drop(g);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_file_that_is_no_picture_is_refused);
