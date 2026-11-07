#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Stickers and locations on Synapse and Conduit: a raw `m.sticker` another client sends
//! shows as a sticker named by its body whose pixels load, and a location alice sends goes
//! out as `m.location` with the extensible fields and comes back as a location.
//!
//! Exclusions: none. Every test runs on both servers.

use std::time::Duration;

use gacast_core::{Command, LocationState, MediaState, TimelineBody};
use gacast_testbed::ServerKind;
use matrix_sdk::{
    Client, Room,
    room::MessagesOptions,
    ruma::api::client::room::create_room::v3::{Request as CreateRoom, RoomPreset},
};
use tempfile::{TempDir, tempdir};

mod common;
use common::*;

/// Bob makes a public room "Places", alice joins it in the app and opens it.
async fn places(tb: &gacast_testbed::Testbed) -> (App, TempDir, Client, Room) {
    tb.homeserver(kind_of(tb))
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Places".into());
    req.preset = Some(RoomPreset::PublicChat);
    let room = bob.create_room(req).await.unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: room.room_id().to_string(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Places")
    })
    .await;
    app.dispatch(Command::SelectRoom(room_named(&app, "Places")));
    (app, dir, bob, room)
}

fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(5, 3, image::Rgba([10, 200, 40, 255]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

/// The raw content of the newest event in `room` whose body is `body`, read by bob.
async fn received(room: &Room, body: &str) -> serde_json::Value {
    for _ in 0..120 {
        let page = room.messages(MessagesOptions::backward()).await.unwrap();
        for ev in page.chunk {
            let Ok(json) = ev.raw().deserialize_as::<serde_json::Value>() else {
                continue;
            };
            if json["content"]["body"] == body {
                return json;
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("bob never received {body:?}");
}

/// Bob sends a sticker as raw `m.sticker` content. Alice sees it named by its body, with
/// its size, and its pixels load through the picture path.
async fn a_sticker_shows_with_its_body_and_loads(server: ServerKind) {
    let tb = testbed(server).await;
    let (app, _dir, bob, room) = places(&tb).await;
    let mime: mime::Mime = "image/png".parse().unwrap();
    let up = bob.media().upload(&mime, png(), None).await.unwrap();
    room.send_raw(
        "m.sticker",
        serde_json::json!({
            "body": "A waving cat",
            "url": up.content_uri.to_string(),
            "info": { "w": 5, "h": 3, "mimetype": "image/png", "size": 70 },
        }),
    )
    .await
    .unwrap();
    let sticker_of = |l: &Log| {
        open_items(l).into_iter().find_map(|i| match i.body {
            TimelineBody::Sticker(a) => Some(a),
            _ => None,
        })
    };
    app.wait_for("sticker shown", |l| sticker_of(l).is_some())
        .await;
    let sticker = sticker_of(&app.sink.lock()).unwrap();
    assert_eq!(sticker.name, "A waving cat");
    assert_eq!((sticker.width, sticker.height), (Some(5), Some(3)));
    let media = sticker.media.clone().expect("a sticker has media");
    assert_eq!(media.as_str(), up.content_uri.as_str());
    app.dispatch(Command::LoadMedia {
        room: room_named(&app, "Places"),
        media: media.clone(),
    });
    app.wait_for("sticker pixels", |l| {
        matches!(l.core.state().media.get(&media), Some(MediaState::Ready(_)))
    })
    .await;
    {
        let g = app.sink.lock();
        let Some(MediaState::Ready(pixels)) = g.core.state().media.get(&media) else {
            unreachable!()
        };
        assert_eq!((pixels.width, pixels.height), (5, 3));
    }
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_sticker_shows_with_its_body_and_loads);

/// Alice sends a location from the dialog. Bob gets `m.location` with the legacy and the
/// extensible fields; alice's timeline shows it as a location, and the dialog closes.
async fn a_sent_location_reaches_the_other_side_and_reads_back(server: ServerKind) {
    let tb = testbed(server).await;
    let (app, _dir, _bob, room) = places(&tb).await;
    let rid = room_named(&app, "Places");
    app.dispatch(Command::OpenLocation { room: rid.clone() });
    app.dispatch(Command::SendLocation {
        room: rid,
        description: "Brandenburg Gate".into(),
        geo_uri: "geo:52.5163,13.3777".into(),
    });
    assert_eq!(
        app.sink
            .lock()
            .core
            .state()
            .location
            .as_ref()
            .map(|d| d.state.clone()),
        Some(LocationState::Sending)
    );
    let json = received(&room, "Brandenburg Gate").await;
    let content = &json["content"];
    assert_eq!(content["msgtype"], "m.location");
    assert_eq!(content["geo_uri"], "geo:52.5163,13.3777");
    assert_eq!(
        content["org.matrix.msc3488.location"]["uri"], "geo:52.5163,13.3777",
        "{content}"
    );
    app.wait_for("own location read back", |l| {
        l.core.state().location.is_none()
            && open_items(l).into_iter().any(|i| {
                i.is_remote()
                    && matches!(&i.body, TimelineBody::Location(loc)
                        if loc.description() == Some("Brandenburg Gate")
                            && loc.coordinates().is_some_and(|c|
                                (c.latitude, c.longitude) == (52.5163, 13.3777)))
            })
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_sent_location_reaches_the_other_side_and_reads_back);
