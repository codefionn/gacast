//! The pictures of people: a direct message carries its person's picture, a message its
//! sender's, and `LoadAvatar` fetches the pixels of either.
#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
use gacast_core::{Command, MediaState, Membership, RoomId, RoomSummary};
use matrix_sdk::ruma::events::room::message::RoomMessageEventContent;
use tempfile::tempdir;

use gacast_testbed::ServerKind;

mod common;
use common::*;

fn listed(l: &Log, id: &RoomId) -> Option<RoomSummary> {
    l.core.state().rooms.iter().find(|r| r.id == *id).cloned()
}

async fn a_dm_and_its_messages_carry_the_persons_picture(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;

    // Bob's picture is green, set before the room exists, so his member event carries it.
    let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 200, 0, 255]));
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let mime: mime::Mime = "image/png".parse().unwrap();
    let up = bob.media().upload(&mime, png, None).await.unwrap();
    bob.account()
        .set_avatar_url(Some(&up.content_uri))
        .await
        .unwrap();
    let face = up.content_uri.to_string();

    let alice_id = matrix_sdk::ruma::UserId::parse(format!("@alice:{}", tb.server_name())).unwrap();
    let dm = bob.create_dm(&alice_id).await.unwrap();
    let id = RoomId::new(dm.room_id().to_string()).unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.wait_for("the DM invite", |l| {
        listed(l, &id).is_some_and(|r| r.is_invited())
    })
    .await;
    app.dispatch(Command::AcceptInvite { room: id.clone() });
    // The room has no picture of its own: its row shows Bob's.
    app.wait_for("the DM with bob's picture", |l| {
        listed(l, &id).is_some_and(|r| {
            r.membership == Membership::Joined && r.is_dm && r.avatar.as_deref() == Some(&face)
        })
    })
    .await;

    dm.send(RoomMessageEventContent::text_plain("hi alice"))
        .await
        .unwrap();
    app.dispatch(Command::SelectRoom(id.clone()));
    app.wait_for("bob's message with his picture", |l| {
        l.core
            .state()
            .timeline
            .as_ref()
            .is_some_and(|(room, items)| {
                *room == id
                    && items.iter().any(|i| {
                        i.body.text().is_some_and(|t| t == "hi alice")
                            && i.sender_avatar.as_deref() == Some(&face)
                    })
            })
    })
    .await;

    app.dispatch(Command::LoadAvatar { mxc: face.clone() });
    app.wait_for("bob's picture loaded", |l| {
        matches!(
            l.core.state().avatars.get(&face),
            Some(MediaState::Ready(_))
        )
    })
    .await;
    let g = app.sink.lock();
    let Some(MediaState::Ready(t)) = g.core.state().avatars.get(&face) else {
        unreachable!()
    };
    assert_eq!(t.rgba.len() as u32, t.width * t.height * 4);
    assert_eq!(&t.rgba[..4], &[0, 200, 0, 255]);
    drop(g);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_dm_and_its_messages_carry_the_persons_picture);
