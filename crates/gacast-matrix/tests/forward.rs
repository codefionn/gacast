#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Forwarding through `MatrixService`, on Synapse and Conduit: a plain message, a formatted
//! one and a picture from an encrypted DM arrive in another room with the same content. The
//! picture keeps its `mxc` URI and its key: it is not uploaded again, and it still opens.
//!
//! No exclusions: every test runs on both servers.

use gacast_core::{
    Command, Event, MediaState, NewRoom, PendingOp, RoomId, Selection, TimelineBody, TimelineItem,
};
use gacast_testbed::ServerKind;
use tempfile::tempdir;

mod common;
use common::*;

fn png(width: u32, height: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 40, 255]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn sent(l: &Log, pick: impl Fn(&TimelineItem) -> bool) -> Option<TimelineItem> {
    open_items(l)
        .into_iter()
        .find(|i| i.event_id.is_some() && pick(i))
}

fn is_text(i: &TimelineItem, text: &str) -> bool {
    matches!(&i.body, TimelineBody::Text(t) if t == text)
}

/// The formatted message: its words, Markdown or not, hold "bold".
fn is_rich(i: &TimelineItem) -> bool {
    matches!(&i.body, TimelineBody::Rich(r) if r.plain.contains("bold"))
}

fn is_picture(i: &TimelineItem) -> bool {
    matches!(&i.body, TimelineBody::Image(a) if a.name == "dot.png")
}

async fn forward(alice: &App, room: &RoomId, item: &TimelineItem, to: &RoomId) {
    alice.dispatch(Command::OpenForward {
        room: room.clone(),
        item: item.id.clone(),
    });
    alice.dispatch(Command::ForwardMessage {
        room: room.clone(),
        item: item.id.clone(),
        to: to.clone(),
    });
    alice
        .wait_for("forwarded", |l| {
            l.events.iter().any(|e| {
                matches!(e, Event::Forwarded { item: i, result, .. }
                    if *i == item.id && result.is_ok())
            })
        })
        .await;
    assert!(alice.sink.lock().core.state().forward.is_none());
}

async fn text_rich_and_a_picture_are_forwarded_with_the_same_content(server: ServerKind) {
    let tb = testbed(server).await;
    for (user, pw) in [("alice", "pw-alice-1"), ("bob", "pw-bob-1")] {
        tb.homeserver(server)
            .unwrap()
            .register_user(user, pw)
            .await
            .unwrap();
    }
    let (da, db, files) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
    let (alice, bob) = (App::start(da.path()), App::start(db.path()));
    alice.login(&tb, "alice", "pw-alice-1").await;
    bob.login(&tb, "bob", "pw-bob-1").await;

    // The room the copies go to, made first: making it opens it.
    alice.dispatch(Command::CreateRoom(NewRoom::room("Target", None)));
    alice
        .wait_for("target listed", |l| {
            l.core.state().rooms.iter().any(|r| r.name == "Target")
        })
        .await;
    let target = room_named(&alice, "Target");
    let room = dm_between(&alice, &bob, &format!("@bob:{}", tb.server_name())).await;

    let picture = files.path().join("dot.png");
    std::fs::write(&picture, png(6, 4)).unwrap();
    alice.dispatch(Command::SendText {
        room: room.clone(),
        body: "plain words".into(),
    });
    alice.dispatch(Command::SendText {
        room: room.clone(),
        body: "some **bold** words".into(),
    });
    alice.dispatch(Command::SendFile {
        room: room.clone(),
        path: picture,
        thread: None,
        spoiler: false,
    });
    alice
        .wait_for("all three are sent", |l| {
            sent(l, |i| is_text(i, "plain words")).is_some()
                && sent(l, is_rich).is_some()
                && sent(l, is_picture).is_some()
        })
        .await;
    let originals = {
        let l = alice.sink.lock();
        [
            sent(&l, |i| is_text(i, "plain words")).unwrap(),
            sent(&l, is_rich).unwrap(),
            sent(&l, is_picture).unwrap(),
        ]
    };
    for item in &originals {
        forward(&alice, &room, item, &target).await;
    }
    // Forwarding is no send of the open room: no upload was started for the picture.
    let uploads = alice
        .sink
        .lock()
        .events
        .iter()
        .filter(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::SendFile,
                    ..
                }
            )
        })
        .count();
    assert_eq!(uploads, 1, "one upload, for the original only");

    alice.dispatch(Command::SelectRoom(target.clone()));
    alice
        .wait_for(
            "target open",
            |l| matches!(&l.core.state().selection, Selection::Room(r) if *r == target),
        )
        .await;
    alice
        .wait_for("the copies came back from the server", |l| {
            sent(l, |i| is_text(i, "plain words")).is_some()
                && sent(l, is_rich).is_some()
                && sent(l, is_picture).is_some()
        })
        .await;
    let copies = {
        let l = alice.sink.lock();
        [
            sent(&l, |i| is_text(i, "plain words")).unwrap(),
            sent(&l, is_rich).unwrap(),
            sent(&l, is_picture).unwrap(),
        ]
    };
    for (original, copy) in originals.iter().zip(&copies) {
        assert_eq!(original.body, copy.body, "same content");
        assert_ne!(original.event_id, copy.event_id, "a new event");
        assert!(copy.mentioned.is_empty());
    }
    // The picture is the same upload, and its key still opens it.
    let TimelineBody::Image(a) = &copies[2].body else {
        unreachable!()
    };
    let media = a.media.clone().expect("the picture has media");
    alice.dispatch(Command::LoadMedia {
        room: target.clone(),
        media: media.clone(),
    });
    alice
        .wait_for("the forwarded picture opens", |l| {
            matches!(l.core.state().media.get(&media), Some(MediaState::Ready(_)))
        })
        .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(text_rich_and_a_picture_are_forwarded_with_the_same_content);
