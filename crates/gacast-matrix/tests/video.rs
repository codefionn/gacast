#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Videos through `MatrixService`, on Synapse and Conduit: an MP4 goes out encrypted as
//! `m.video`, the receiver sees a video, Play asks the app's video player, and the adapter
//! downloads and decrypts the file byte for byte. Decoding is the player's job (gacast-media's
//! film tests), so the bytes there need not be a real film.
//!
//! A real film, made by the user's FFmpeg, goes out with its size, length and first frame,
//! and the receiver loads that frame as the video's poster. An AAC clip, which gacast's own
//! decoder does not read, decodes through FFmpeg on the receiver's side.
//!
//! No exclusions: every test runs on both servers.

use gacast_core::{
    ClipPhase, Command, Event, MediaState, PendingOp, RoomId, TimelineBody, TimelineItem, UserId,
};
use gacast_testbed::ServerKind;
use tempfile::tempdir;

mod common;
use common::*;

/// Stands in for a film: the adapter never looks inside.
const FILM: &[u8] = b"\x00\x00\x00\x18ftypmp42 not really a film, but bytes to carry";

async fn wait_op(app: &App, op: PendingOp) {
    app.wait_for("op finished", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::OpFinished { op: o, error: None } if *o == op))
    })
    .await;
}

/// Alice and Bob in an encrypted DM that both have open.
async fn dm(tb: &gacast_testbed::Testbed, server: ServerKind, alice: &App, bob: &App) -> RoomId {
    for (user, pw) in [("alice", "pw-alice-1"), ("bob", "pw-bob-1")] {
        tb.homeserver(server)
            .unwrap()
            .register_user(user, pw)
            .await
            .unwrap();
    }
    alice.login(tb, "alice", "pw-alice-1").await;
    bob.login(tb, "bob", "pw-bob-1").await;
    alice.dispatch(Command::CreateDm {
        user: UserId::new(format!("@bob:{}", tb.server_name())).unwrap(),
    });
    wait_op(alice, PendingOp::CreateDm).await;
    let room = selected_room(alice);
    alice
        .wait_for("alice dm listed encrypted", |l| {
            l.core
                .state()
                .rooms
                .iter()
                .any(|r| r.id == room && r.encrypted && r.is_dm)
        })
        .await;
    bob.dispatch(Command::Join {
        address: room.to_string(),
    });
    // The invite lists the room before the join is through. A timeline opened on the invite
    // can miss what arrives after the join, so wait for the joined room, as dm_between does.
    bob.wait_for("bob joined the dm", |l| {
        l.core
            .state()
            .rooms
            .iter()
            .any(|r| r.id == room && !r.is_invited())
    })
    .await;
    bob.dispatch(Command::SelectRoom(room.clone()));
    bob.wait_for("bob timeline open", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::TimelineChanged { .. }))
    })
    .await;
    room
}

fn video_named(l: &Log, name: &str) -> Option<(TimelineItem, gacast_core::VideoAttachment)> {
    open_items(l).into_iter().find_map(|i| match &i.body {
        TimelineBody::Video(v) if v.file.name == name => Some((i.clone(), (**v).clone())),
        _ => None,
    })
}

async fn an_mp4_goes_out_as_a_video_and_loads_byte_for_byte(server: ServerKind) {
    let tb = testbed(server).await;
    let (da, db, files) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start(da.path());
    let bob = App::start(db.path());
    let room = dm(&tb, server, &alice, &bob).await;

    let path = files.path().join("film.mp4");
    std::fs::write(&path, FILM).unwrap();
    alice.dispatch(Command::SendFile {
        room: room.clone(),
        path,
        thread: None,
        spoiler: false,
    });
    wait_op(&alice, PendingOp::SendFile).await;
    bob.wait_for("bob got the video", |l| {
        video_named(l, "film.mp4").is_some()
    })
    .await;
    let (item, video) = video_named(&bob.sink.lock(), "film.mp4").unwrap();
    assert_eq!(video.file.mime.as_deref(), Some("video/mp4"));
    assert_eq!(video.file.size, Some(FILM.len() as u64));
    let media = video.file.media.clone().expect("the video has media");

    // Play: core asks the app's video player, which asks the adapter for the file.
    let asked = bob.sink.lock().core.dispatch(Command::PlayAudio {
        room: room.clone(),
        item: item.id.clone(),
    });
    assert_eq!(
        asked,
        Some(Command::StartVideo {
            room: room.clone(),
            media: media.clone(),
            from_ms: 0,
        })
    );
    assert_eq!(
        bob.sink
            .lock()
            .core
            .state()
            .playback
            .clip_of(&item.id)
            .map(|c| c.phase),
        Some(ClipPhase::Loading)
    );
    bob.dispatch(Command::LoadVideo {
        room: room.clone(),
        media: media.clone(),
    });
    bob.wait_for("bob fetched the video", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::VideoLoaded { media: m, .. } if *m == media))
    })
    .await;
    let bytes = bob
        .sink
        .lock()
        .events
        .iter()
        .find_map(|e| match e {
            Event::VideoLoaded { media: m, result } if *m == media => Some(result.clone()),
            _ => None,
        })
        .unwrap()
        .expect("the video loaded");
    assert_eq!(&bytes.bytes[..], FILM, "decrypted byte for byte");
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(an_mp4_goes_out_as_a_video_and_loads_byte_for_byte);

/// The user's FFmpeg, or `None` to skip outside CI.
fn ffmpeg() -> Option<gacast_media::film::Ffmpeg> {
    let found = gacast_media::film::Ffmpeg::system();
    if found.is_none() {
        assert!(std::env::var_os("CI").is_none(), "CI must have ffmpeg");
        eprintln!("no ffmpeg on PATH, skipping");
    }
    found
}

async fn a_film_goes_out_with_its_size_length_and_poster(server: ServerKind) {
    let Some(ffmpeg) = ffmpeg() else { return };
    let tb = testbed(server).await;
    let (da, db, files) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start(da.path());
    let bob = App::start(db.path());
    let room = dm(&tb, server, &alice, &bob).await;

    let path = files.path().join("walk.mp4");
    let status = std::process::Command::new(ffmpeg.path())
        .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i"])
        .arg("color=c=blue:s=160x90:r=25:d=2")
        .args(["-c:v", "mpeg4"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(status.success());
    alice.dispatch(Command::SendFile {
        room: room.clone(),
        path,
        thread: None,
        spoiler: false,
    });
    wait_op(&alice, PendingOp::SendFile).await;
    bob.wait_for("bob got the film", |l| video_named(l, "walk.mp4").is_some())
        .await;
    let (_, video) = video_named(&bob.sink.lock(), "walk.mp4").unwrap();
    assert_eq!((video.file.width, video.file.height), (Some(160), Some(90)));
    let ms = video.duration_ms.expect("the film has a length");
    assert!((1900..=2100).contains(&ms), "{ms} ms");
    let poster = video.thumbnail.clone().expect("the film has a poster");

    // The poster loads like a picture, decrypted, blue as the film.
    bob.dispatch(Command::LoadMedia {
        room: room.clone(),
        media: poster.clone(),
    });
    bob.wait_for("bob loaded the poster", |l| {
        matches!(
            l.core.state().media.get(&poster),
            Some(MediaState::Ready(_) | MediaState::Failed(_))
        )
    })
    .await;
    let Some(MediaState::Ready(pixels)) = bob.sink.lock().core.state().media.get(&poster).cloned()
    else {
        panic!("the poster did not load");
    };
    assert_eq!((pixels.width, pixels.height), (160, 90));
    let at = ((45 * pixels.width + 80) * 4) as usize;
    let [r, g, b] = [pixels.rgba[at], pixels.rgba[at + 1], pixels.rgba[at + 2]];
    assert!(b > 200 && r < 60 && g < 60, "{r} {g} {b}");
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_film_goes_out_with_its_size_length_and_poster);

/// 0.3 s of a 440 Hz tone, AAC in M4A (`gacast-media/fixtures/make.sh`).
const TONE_M4A: &[u8] = include_bytes!("../../gacast-media/fixtures/tone.m4a");

async fn an_aac_clip_decodes_through_ffmpeg_on_the_receiving_side(server: ServerKind) {
    if ffmpeg().is_none() {
        return;
    }
    let tb = testbed(server).await;
    let (da, db, files) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start(da.path());
    let bob = App::start(db.path());
    let room = dm(&tb, server, &alice, &bob).await;

    let path = files.path().join("tone.m4a");
    std::fs::write(&path, TONE_M4A).unwrap();
    alice.dispatch(Command::SendFile {
        room: room.clone(),
        path,
        thread: None,
        spoiler: false,
    });
    wait_op(&alice, PendingOp::SendFile).await;
    let named = |l: &Log| {
        open_items(l).into_iter().find_map(|i| match &i.body {
            TimelineBody::Audio(a) if a.file.name == "tone.m4a" => Some((**a).clone()),
            _ => None,
        })
    };
    bob.wait_for("bob got the clip", |l| named(l).is_some())
        .await;
    let audio = named(&bob.sink.lock()).unwrap();
    // The sender's ffprobe measured it.
    let ms = audio.duration_ms.expect("the clip has a length");
    assert!((250..=400).contains(&ms), "{ms} ms");
    let media = audio.file.media.clone().unwrap();
    bob.dispatch(Command::LoadAudio {
        room: room.clone(),
        media: media.clone(),
    });
    bob.wait_for("bob decoded the clip", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::AudioLoaded { media: m, .. } if *m == media))
    })
    .await;
    let decoded = bob
        .sink
        .lock()
        .events
        .iter()
        .find_map(|e| match e {
            Event::AudioLoaded { media: m, result } if *m == media => Some(result.clone()),
            _ => None,
        })
        .unwrap()
        .expect("FFmpeg decoded the clip");
    let ms = decoded.duration_ms();
    assert!((250..=400).contains(&ms), "{ms} ms decoded");
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(an_aac_clip_decodes_through_ffmpeg_on_the_receiving_side);
