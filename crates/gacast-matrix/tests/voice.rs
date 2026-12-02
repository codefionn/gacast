#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Voice messages through `MatrixService`, on Synapse and Conduit: a recording encoded to
//! Ogg/Opus goes out encrypted as `m.audio` with the MSC3245 voice marker and the MSC1767
//! duration and waveform, and the receiver reads all three back and decodes the clip.
//!
//! No exclusions: every test runs on both servers.

use gacast_core::{Command, Event, PendingOp, RoomId, TimelineBody, TimelineItem, UserId};
use gacast_media::{AudioSource, FRAME_SAMPLES, ToneSource};
use gacast_testbed::ServerKind;
use tempfile::tempdir;

mod common;
use common::*;

async fn wait_op(app: &App, op: PendingOp) {
    app.wait_for("op finished", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::OpFinished { op: o, error: None } if *o == op))
    })
    .await;
}

async fn register_both(tb: &gacast_testbed::Testbed, server: ServerKind) {
    for (user, pw) in [("alice", "pw-alice-1"), ("bob", "pw-bob-1")] {
        tb.homeserver(server)
            .unwrap()
            .register_user(user, pw)
            .await
            .unwrap();
    }
}

/// Alice and Bob in an encrypted DM that both have open.
async fn dm(tb: &gacast_testbed::Testbed, alice: &App, bob: &App) -> RoomId {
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

fn audio_named(l: &Log, name: &str) -> Option<(TimelineItem, gacast_core::AudioAttachment)> {
    open_items(l).into_iter().find_map(|i| match &i.body {
        TimelineBody::Audio(a) if a.file.name == name => Some((i.clone(), (**a).clone())),
        _ => None,
    })
}

/// Two seconds of a 440 Hz tone, then a second of silence.
fn recording() -> Vec<i16> {
    let mut tone = ToneSource::new(440.0);
    let mut pcm = vec![0i16; 200 * FRAME_SAMPLES];
    for f in pcm.chunks_mut(FRAME_SAMPLES) {
        tone.read(f);
    }
    pcm.extend(std::iter::repeat_n(0, 100 * FRAME_SAMPLES));
    pcm
}

async fn a_voice_message_arrives_encrypted_with_its_marker_length_and_waveform(server: ServerKind) {
    let tb = testbed(server).await;
    register_both(&tb, server).await;
    let (da, db) = (tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start(da.path());
    let bob = App::start(db.path());
    let room = dm(&tb, &alice, &bob).await;

    let pcm = recording();
    let waveform = gacast_media::waveform(&pcm);
    assert_eq!(waveform.len(), 100);
    alice.dispatch(Command::SendVoice {
        room: room.clone(),
        ogg: gacast_media::encode_ogg_opus(&pcm).unwrap(),
        duration_ms: 3000,
        waveform: waveform.clone(),
        thread: None,
    });
    wait_op(&alice, PendingOp::SendVoice).await;
    bob.wait_for("bob got the voice message", |l| {
        audio_named(l, "voice-message.ogg").is_some()
    })
    .await;
    let (_, audio) = audio_named(&bob.sink.lock(), "voice-message.ogg").unwrap();
    assert_eq!(audio.file.mime.as_deref(), Some("audio/ogg"));
    assert!(audio.voice, "the voice marker arrived");
    assert_eq!(audio.duration_ms, Some(3000));
    // The 0..1024 scale survives the SDK's 0..1 floats exactly.
    assert_eq!(audio.waveform, waveform);
    assert!(audio.waveform[10] > 500 && audio.waveform[90] == 0);

    let media = audio.file.media.clone().expect("the clip has media");
    bob.dispatch(Command::LoadAudio {
        room: room.clone(),
        media: media.clone(),
    });
    bob.wait_for("bob decoded the voice message", |l| {
        l.events.iter().any(|e| {
            matches!(e, Event::AudioLoaded { media: m, result: Ok(clip) }
                if *m == media && clip.duration_ms().abs_diff(3000) <= 20)
        })
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    a_voice_message_arrives_encrypted_with_its_marker_length_and_waveform
);
