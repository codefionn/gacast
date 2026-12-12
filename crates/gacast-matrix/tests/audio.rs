#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Audio clips through `MatrixService`, on Synapse and Conduit: an Ogg/Opus clip goes out
//! encrypted as `m.audio`, the receiver's adapter downloads, decrypts and decodes it, and the
//! samples play into a test sink. A file that is no audio fails with a message. A clip sent as
//! a thread reply loads and saves from the thread panel.
//!
//! No exclusions: every test runs on both servers.

use std::sync::Arc;
use std::time::Duration;

use gacast_core::{
    ClipPhase, Command, Event, EventId, PendingOp, RoomId, SaveState, TimelineBody, TimelineItem,
    UserId,
};
use gacast_matrix::MatrixConfig;
use gacast_media::{Playback, PlayerEvent, RecordingSink};
use gacast_testbed::ServerKind;
use tempfile::tempdir;

mod common;
use common::*;

/// 0.3 s of a 440 Hz tone, mono, Ogg/Opus at 16 kbit/s (`gacast-media/fixtures/make.sh`).
const TONE: &[u8] = include_bytes!("fixtures/tone.opus");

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

async fn an_ogg_opus_clip_is_sent_encrypted_and_decoded_by_the_receiver(server: ServerKind) {
    let tb = testbed(server).await;
    register_both(&tb, server).await;
    let (da, db, files) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start(da.path());
    let bob = App::start(db.path());
    let room = dm(&tb, &alice, &bob).await;

    let clip = files.path().join("tone.opus");
    std::fs::write(&clip, TONE).unwrap();
    alice.dispatch(Command::SendFile {
        room: room.clone(),
        path: clip,
        thread: None,
        spoiler: false,
    });
    wait_op(&alice, PendingOp::SendFile).await;
    bob.wait_for("bob got the clip", |l| {
        audio_named(l, "tone.opus").is_some()
    })
    .await;
    let (item, audio) = audio_named(&bob.sink.lock(), "tone.opus").unwrap();
    assert_eq!(audio.file.mime.as_deref(), Some("audio/ogg"));
    assert!(!audio.voice);
    // The sender measured the length when it sent the clip.
    let length = audio.duration_ms.expect("the clip has a length");
    assert!((250..=400).contains(&length), "{length} ms");
    let media = audio.file.media.clone().expect("the clip has media");

    // The room is encrypted: what the server stores does not decode.
    let bare = other_client(&tb, "carol", "pw-carol-1").await;
    let request = matrix_sdk::media::MediaRequestParameters {
        source: matrix_sdk::ruma::events::room::MediaSource::Plain(media.as_str().into()),
        format: matrix_sdk::media::MediaFormat::File,
    };
    let stored = bare
        .media()
        .get_media_content(&request, false)
        .await
        .expect("the server has the media");
    assert!(
        gacast_media::decode(stored, Some("audio/ogg")).is_err(),
        "the stored media is readable audio"
    );

    // Play: core asks the app's player, which asks the adapter for the clip.
    bob.dispatch(Command::PlayAudio {
        room: room.clone(),
        item: item.id.clone(),
    });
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
    bob.dispatch(Command::LoadAudio {
        room: room.clone(),
        media: media.clone(),
    });
    bob.wait_for("bob decoded the clip", |l| {
        l.events.iter().any(|e| {
            matches!(e, Event::AudioLoaded { media: m, result } if *m == media && result.is_ok())
        })
    })
    .await;
    let decoded = bob
        .sink
        .lock()
        .events
        .iter()
        .find_map(|e| match e {
            Event::AudioLoaded {
                media: m,
                result: Ok(c),
            } if *m == media => Some(c.clone()),
            _ => None,
        })
        .unwrap();
    let ms = decoded.duration_ms();
    assert!((250..=400).contains(&ms), "{ms} ms decoded");

    // The samples play into a sink that records them: no device in tests.
    let sink = RecordingSink::default();
    let (tx, rx) = std::sync::mpsc::channel();
    let _playing = Playback::start(
        Arc::clone(&decoded.samples),
        0,
        Box::new(sink.clone()),
        move |e| {
            let _ = tx.send(e);
        },
    );
    let ended = tokio::task::spawn_blocking(move || {
        while let Ok(e) = rx.recv_timeout(Duration::from_secs(5)) {
            if e == PlayerEvent::Ended {
                return true;
            }
        }
        false
    })
    .await
    .unwrap();
    assert!(ended, "the clip played to its end");
    assert!(sink.hears(440.0), "the tone came through");

    // A file that claims to be audio and is not: the clip fails with a message.
    let broken = files.path().join("broken.ogg");
    std::fs::write(&broken, b"these bytes are no Ogg stream at all").unwrap();
    alice.dispatch(Command::SendFile {
        room: room.clone(),
        path: broken,
        thread: None,
        spoiler: false,
    });
    bob.wait_for("bob got the broken clip", |l| {
        audio_named(l, "broken.ogg").is_some()
    })
    .await;
    let (item, audio) = audio_named(&bob.sink.lock(), "broken.ogg").unwrap();
    assert_eq!(audio.duration_ms, None);
    let media = audio.file.media.clone().unwrap();
    bob.dispatch(Command::PlayAudio {
        room: room.clone(),
        item: item.id.clone(),
    });
    bob.dispatch(Command::LoadAudio {
        room: room.clone(),
        media: media.clone(),
    });
    bob.wait_for("the broken clip failed", |l| {
        l.core
            .state()
            .playback
            .failed
            .get(&media)
            .is_some_and(|m| m.id() == "err.audio_decode")
    })
    .await;
    assert_eq!(bob.sink.lock().core.state().playback.clip, None);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(an_ogg_opus_clip_is_sent_encrypted_and_decoded_by_the_receiver);

/// The audio clip called `name` in the open thread panel.
fn thread_audio(l: &Log, name: &str) -> Option<(TimelineItem, gacast_core::AudioAttachment)> {
    let thread = l.core.state().thread.as_ref()?;
    thread.items.iter().find_map(|i| match &i.body {
        TimelineBody::Audio(a) if a.file.name == name => Some((i.clone(), (**a).clone())),
        _ => None,
    })
}

async fn a_clip_in_a_thread_loads_and_saves_from_the_thread_panel(server: ServerKind) {
    use matrix_sdk::ruma::api::client::room::create_room::v3::{Request as CreateRoom, RoomPreset};
    use matrix_sdk::ruma::events::relation::Thread;
    use matrix_sdk::ruma::events::room::message::{
        AudioInfo, AudioMessageEventContent, MessageType, Relation, RoomMessageEventContent,
    };

    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let (da, downloads) = (tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start_config(
        da.path(),
        PASSPHRASE,
        MatrixConfig::default().downloads(downloads.path()),
    );

    // Bob, a bare SDK client, starts a thread and answers it with the clip.
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Clips".into());
    req.preset = Some(RoomPreset::PublicChat);
    let bob_room = bob.create_room(req).await.unwrap();
    let root_id = bob_room
        .send(RoomMessageEventContent::text_plain("the root"))
        .await
        .unwrap()
        .response
        .event_id;
    let mime: mime::Mime = "audio/ogg".parse().unwrap();
    let url = bob
        .media()
        .upload(&mime, TONE.to_vec(), None)
        .await
        .unwrap()
        .content_uri;
    let mut info = AudioInfo::new();
    info.mimetype = Some("audio/ogg".into());
    info.size = Some((TONE.len() as u32).into());
    let audio = AudioMessageEventContent::plain("tone.opus".into(), url).info(Some(Box::new(info)));
    let mut reply = RoomMessageEventContent::new(MessageType::Audio(audio));
    reply.relates_to = Some(Relation::Thread(Thread::plain(
        root_id.clone(),
        root_id.clone(),
    )));
    bob_room.send(reply).await.unwrap();

    alice.login(&tb, "alice", "pw-alice-1").await;
    let room = RoomId::new(bob_room.room_id().as_str()).unwrap();
    alice.dispatch(Command::Join {
        address: room.to_string(),
    });
    alice
        .wait_for("alice has the room", |l| {
            l.core.state().rooms.iter().any(|r| r.id == room)
        })
        .await;
    alice.dispatch(Command::SelectRoom(room.clone()));
    alice
        .wait_for("the root carries the thread summary", |l| {
            text_item(l, "the root").is_some_and(|i| i.thread.is_some())
        })
        .await;
    // The clip left the main timeline.
    assert!(audio_named(&alice.sink.lock(), "tone.opus").is_none());

    alice.dispatch(Command::OpenThread {
        room: room.clone(),
        root: EventId::new(root_id.as_str()).unwrap(),
    });
    alice
        .wait_for("the thread shows the clip", |l| {
            thread_audio(l, "tone.opus").is_some()
        })
        .await;
    let (_, audio) = thread_audio(&alice.sink.lock(), "tone.opus").unwrap();
    let media = audio.file.media.clone().expect("the clip has media");

    // Load: what Play asks the adapter for.
    alice.dispatch(Command::LoadAudio {
        room: room.clone(),
        media: media.clone(),
    });
    alice
        .wait_for("the thread's clip decoded", |l| {
            l.events.iter().any(|e| {
                matches!(e, Event::AudioLoaded { media: m, result } if *m == media && result.is_ok())
            })
        })
        .await;
    let loaded = alice.sink.lock().events.iter().find_map(|e| match e {
        Event::AudioLoaded {
            media: m,
            result: Ok(c),
        } if *m == media => Some(c.duration_ms()),
        _ => None,
    });
    let ms = loaded.unwrap();
    assert!((250..=400).contains(&ms), "{ms} ms decoded");

    // Save: the file lands in the downloads folder.
    let (item, _) = thread_audio(&alice.sink.lock(), "tone.opus").unwrap();
    alice.dispatch(Command::SaveAttachment {
        room: room.clone(),
        item: item.id.clone(),
    });
    assert_eq!(
        alice.sink.lock().core.state().saves.get(&item.id),
        Some(&SaveState::Saving),
        "core sends the save on"
    );
    alice
        .wait_for("the thread's clip is saved", |l| {
            matches!(
                l.core.state().saves.get(&item.id),
                Some(SaveState::Saved(_) | SaveState::Failed(_))
            )
        })
        .await;
    let saved = match alice.sink.lock().core.state().saves.get(&item.id).cloned() {
        Some(SaveState::Saved(path)) => path,
        other => panic!("not saved: {other:?}"),
    };
    assert_eq!(std::fs::read(&saved).unwrap(), TONE);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_clip_in_a_thread_loads_and_saves_from_the_thread_panel);
