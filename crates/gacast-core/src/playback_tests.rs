//! Audio clips in the timeline: play, pause, seek, progress, one clip at a time, room switch.

use std::sync::Arc;

use crate::{
    Account, AccountId, ActiveClip, Attachment, AudioAttachment, AudioClip, Change, ClipPhase,
    Command, Core, Event, ListDiff, MediaId, Membership, Message, MessageTrust, Protection, RoomId,
    RoomSummary, SendState, TimelineBody, TimelineId, TimelineItem, UserId,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn tid(s: &str) -> TimelineId {
    TimelineId::new(s)
}

fn mid(s: &str) -> MediaId {
    MediaId::new(format!("mxc://x/{s}"))
}

pub(crate) fn clip_body(media: &str, duration_ms: Option<u64>) -> TimelineBody {
    TimelineBody::Audio(Box::new(AudioAttachment {
        file: Attachment {
            name: format!("{media}.ogg"),
            caption: None,
            mime: Some("audio/ogg".into()),
            size: Some(100),
            width: None,
            height: None,
            media: Some(mid(media)),
            spoiler: false,
        },
        duration_ms,
        waveform: vec![0, 512, 1024],
        voice: true,
    }))
}

pub(crate) fn item(id: &str, body: TimelineBody) -> TimelineItem {
    TimelineItem {
        id: tid(id),
        send_state: SendState::Sent,
        own: false,
        trust: MessageTrust::Encrypted,
        event_id: None,
        sender: UserId::new("@b:x").unwrap(),
        sender_name: None,
        can_edit: false,
        read_by: Vec::new(),
        mentions: Box::default(),
        mentioned: Box::default(),
        mentions_me: false,
        thread: None,
        body,
        timestamp_ms: 1,
        reactions: Vec::new(),
        reply_to: None,
        edited: false,
        sender_avatar: None,
    }
}

/// `!r:x` open with two clips, `a` (4 s, from the event) and `b` (length unknown), and a text.
pub(crate) fn open_room() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    let room = |id: &str| RoomSummary {
        id: rid(id),
        name: id.into(),
        is_dm: false,
        unread: 0,
        highlight: 0,
        parent_spaces: vec![],
        encrypted: true,
        membership: Membership::Joined,
        dm_peer: None,
        can_join_call: true,
        marked_unread: false,
        alias: None,
        can_notify_room: false,
        can_pin: false,
        can_redact: false,
        is_call: false,
        preview: None,
        avatar: None,
    };
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        room("!r:x"),
        room("!next:x"),
    ])));
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::Reset(vec![
            item("a", clip_body("a", Some(4000))),
            item("b", clip_body("b", None)),
            item("t", TimelineBody::Text("hi".into())),
        ]),
    });
    c
}

fn play(c: &mut Core, item: &str) -> Option<Command> {
    c.dispatch(Command::PlayAudio {
        room: rid("!r:x"),
        item: tid(item),
    })
}

fn clip(c: &Core) -> Option<ActiveClip> {
    c.state().playback.clip.clone()
}

fn start(media: &str, from_ms: u64) -> Option<Command> {
    Some(Command::StartAudio {
        room: rid("!r:x"),
        media: mid(media),
        from_ms,
    })
}

fn decoded(ms: u64) -> AudioClip {
    AudioClip {
        samples: Arc::from(vec![0i16; (ms * 48) as usize]),
    }
}

#[test]
fn play_loads_then_plays_and_reports_progress() {
    let mut c = open_room();
    assert_eq!(play(&mut c, "a"), start("a", 0));
    let a = clip(&c).unwrap();
    assert_eq!(a.phase, ClipPhase::Loading);
    assert_eq!(a.duration_ms, Some(4000));
    // A second press while it loads asks for nothing more.
    assert_eq!(play(&mut c, "a"), None);
    // The decoded clip reaches core but only the player's start moves it.
    assert!(
        c.apply(Event::AudioLoaded {
            media: mid("a"),
            result: Ok(decoded(10)),
        })
        .is_empty()
    );
    assert_eq!(
        c.apply(Event::AudioStarted {
            media: mid("a"),
            duration_ms: 3990,
        }),
        vec![Change::Playback(mid("a"))]
    );
    let a = clip(&c).unwrap();
    assert_eq!((a.phase, a.duration_ms), (ClipPhase::Playing, Some(3990)));
    assert_eq!(
        c.apply(Event::AudioProgress {
            media: mid("a"),
            position_ms: 1200,
        }),
        vec![Change::Playback(mid("a"))]
    );
    assert_eq!(clip(&c).unwrap().position_ms, 1200);
}

#[test]
fn pause_holds_the_position_and_play_resumes_from_it() {
    let mut c = open_room();
    play(&mut c, "a");
    c.apply(Event::AudioStarted {
        media: mid("a"),
        duration_ms: 4000,
    });
    c.apply(Event::AudioProgress {
        media: mid("a"),
        position_ms: 700,
    });
    assert_eq!(c.dispatch(Command::PauseAudio), Some(Command::PauseAudio));
    assert_eq!(clip(&c).unwrap().phase, ClipPhase::Paused);
    // Pausing twice does nothing.
    assert_eq!(c.dispatch(Command::PauseAudio), None);
    // A report on its way when the user paused does not move the clip.
    assert!(
        c.apply(Event::AudioProgress {
            media: mid("a"),
            position_ms: 800,
        })
        .is_empty()
    );
    assert_eq!(play(&mut c, "a"), start("a", 700));
    assert_eq!(clip(&c).unwrap().phase, ClipPhase::Playing);
}

#[test]
fn seek_moves_the_active_clip_within_its_length() {
    let mut c = open_room();
    // Nothing plays: nothing seeks.
    assert_eq!(
        c.dispatch(Command::SeekAudio {
            item: tid("a"),
            position_ms: 100,
        }),
        None
    );
    play(&mut c, "a");
    assert_eq!(
        c.dispatch(Command::SeekAudio {
            item: tid("a"),
            position_ms: 2500,
        }),
        Some(Command::SeekAudio {
            item: tid("a"),
            position_ms: 2500,
        })
    );
    assert_eq!(clip(&c).unwrap().position_ms, 2500);
    // Past the end stops at the end.
    assert_eq!(
        c.dispatch(Command::SeekAudio {
            item: tid("a"),
            position_ms: 99_000,
        }),
        Some(Command::SeekAudio {
            item: tid("a"),
            position_ms: 4000,
        })
    );
    // Another row's bar does not move this clip.
    assert_eq!(
        c.dispatch(Command::SeekAudio {
            item: tid("b"),
            position_ms: 10,
        }),
        None
    );
    // A paused clip stays paused at the new place.
    c.dispatch(Command::PauseAudio);
    c.dispatch(Command::SeekAudio {
        item: tid("a"),
        position_ms: 1000,
    });
    let a = clip(&c).unwrap();
    assert_eq!((a.phase, a.position_ms), (ClipPhase::Paused, 1000));
    assert_eq!(play(&mut c, "a"), start("a", 1000));
}

#[test]
fn a_second_play_stops_the_first() {
    let mut c = open_room();
    play(&mut c, "a");
    c.apply(Event::AudioStarted {
        media: mid("a"),
        duration_ms: 4000,
    });
    assert_eq!(play(&mut c, "b"), start("b", 0));
    let b = clip(&c).unwrap();
    assert_eq!(
        (b.item, b.phase, b.duration_ms),
        (tid("b"), ClipPhase::Loading, None)
    );
    // The first clip's last reports change nothing.
    assert!(
        c.apply(Event::AudioProgress {
            media: mid("a"),
            position_ms: 900,
        })
        .is_empty()
    );
    assert!(
        c.apply(Event::AudioEnded {
            media: mid("a"),
            error: None,
        })
        .is_empty()
    );
    assert_eq!(clip(&c).unwrap().item, tid("b"));
}

#[test]
fn a_clip_that_ends_goes_back_to_idle() {
    let mut c = open_room();
    play(&mut c, "a");
    c.apply(Event::AudioStarted {
        media: mid("a"),
        duration_ms: 4000,
    });
    assert_eq!(
        c.apply(Event::AudioEnded {
            media: mid("a"),
            error: None,
        }),
        vec![Change::Playback(mid("a"))]
    );
    assert_eq!(clip(&c), None);
    // Play again starts over.
    assert_eq!(play(&mut c, "a"), start("a", 0));
}

#[test]
fn a_clip_that_does_not_decode_shows_its_error_and_does_not_play() {
    let mut c = open_room();
    play(&mut c, "a");
    let why = Message::new("error.audio_decode");
    assert_eq!(
        c.apply(Event::AudioLoaded {
            media: mid("a"),
            result: Err(why.clone()),
        }),
        vec![Change::Playback(mid("a"))]
    );
    assert_eq!(clip(&c), None);
    assert_eq!(c.state().playback.failed.get(&mid("a")), Some(&why));
    assert_eq!(play(&mut c, "a"), None);
    // The file can still be saved.
    assert!(
        c.dispatch(Command::SaveAttachment {
            room: rid("!r:x"),
            item: tid("a"),
        })
        .is_some()
    );
}

#[test]
fn only_audio_of_the_open_room_plays() {
    let mut c = open_room();
    assert_eq!(play(&mut c, "t"), None);
    assert_eq!(play(&mut c, "missing"), None);
    assert_eq!(
        c.dispatch(Command::PlayAudio {
            room: rid("!next:x"),
            item: tid("a"),
        }),
        None
    );
    assert_eq!(clip(&c), None);
}

#[test]
fn switching_rooms_stops_the_clip() {
    let mut c = open_room();
    play(&mut c, "a");
    c.apply(Event::AudioLoaded {
        media: mid("b"),
        result: Err(Message::new("error.audio_decode")),
    });
    assert!(c.take_forwards().is_empty());
    // Opening the same room again keeps it playing.
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    assert!(clip(&c).is_some());
    assert!(c.take_forwards().is_empty());
    c.dispatch(Command::SelectRoom(rid("!next:x")));
    assert_eq!(clip(&c), None);
    assert!(c.state().playback.failed.is_empty());
    assert_eq!(c.take_forwards(), vec![Command::StopAudio]);
    // With nothing playing, a switch queues nothing.
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    assert!(c.take_forwards().is_empty());
}

#[test]
fn stop_forgets_the_clip() {
    let mut c = open_room();
    assert_eq!(c.dispatch(Command::StopAudio), None);
    play(&mut c, "a");
    assert_eq!(c.dispatch(Command::StopAudio), Some(Command::StopAudio));
    assert_eq!(clip(&c), None);
}

#[test]
fn play_in_the_thread_panel_starts_a_clip_that_left_the_main_timeline() {
    let mut c = open_room();
    c.state.thread = Some(crate::OpenThread {
        room: rid("!r:x"),
        root: crate::EventId::new("$root").unwrap(),
        items: vec![item("th", clip_body("th", Some(2000)))],
        read_up_to: None,
    });
    assert_eq!(play(&mut c, "th"), start("th", 0));
    assert_eq!(clip(&c).unwrap().duration_ms, Some(2000));
    // A thread of another room does not count.
    c.state.thread.as_mut().unwrap().room = rid("!next:x");
    c.dispatch(Command::StopAudio);
    assert_eq!(play(&mut c, "th"), None);
}

#[test]
fn a_clip_the_speakers_failed_plays_again_on_other_speakers_or_the_next_play() {
    let mut c = open_room();
    c.apply(Event::AudioDevices(crate::AudioSettings {
        outputs: vec!["Desk".into(), "Headset".into()],
        ..Default::default()
    }));
    let no_speakers = Message::new(crate::OUTPUT_FAILED);
    let fail = |c: &mut Core, media: &str, why: &Message| {
        c.apply(Event::AudioEnded {
            media: mid(media),
            error: Some(why.clone()),
        })
    };
    play(&mut c, "a");
    fail(&mut c, "a", &no_speakers);
    assert_eq!(c.state().playback.failed.get(&mid("a")), Some(&no_speakers));
    // Other speakers: it may play again.
    c.dispatch(Command::SelectAudioOutput("Headset".into()));
    assert!(c.state().playback.failed.is_empty());

    // The next Play, of any clip, tries the speakers again; a clip that did not decode stays
    // failed.
    play(&mut c, "a");
    fail(&mut c, "a", &no_speakers);
    fail(&mut c, "b", &Message::new("err.audio_decode"));
    play(&mut c, "t");
    assert!(!c.state().playback.failed.contains_key(&mid("a")));
    assert!(c.state().playback.failed.contains_key(&mid("b")));
    assert_eq!(play(&mut c, "a"), start("a", 0));

    // Speakers that come and go count as other speakers too.
    fail(&mut c, "a", &no_speakers);
    let changes = c.apply(Event::AudioDevices(crate::AudioSettings {
        outputs: vec!["Desk".into()],
        ..Default::default()
    }));
    assert!(changes.contains(&Change::Playback(mid("a"))));
    assert!(!c.state().playback.failed.contains_key(&mid("a")));
}

#[test]
fn a_thread_clip_plays_and_saves_by_its_own_id() {
    // The adapter gives thread items ids of their own, so a thread clip is found next to a
    // main message whose SDK id is the same.
    let mut c = open_room();
    c.state.thread = Some(crate::OpenThread {
        room: rid("!r:x"),
        root: crate::EventId::new("$root").unwrap(),
        items: vec![item("thread:t", clip_body("th", Some(2000)))],
        read_up_to: None,
    });
    assert_eq!(play(&mut c, "thread:t"), start("th", 0));
    assert!(
        c.dispatch(Command::SaveAttachment {
            room: rid("!r:x"),
            item: tid("thread:t"),
        })
        .is_some()
    );
}

pub(crate) fn video_body(media: &str, duration_ms: Option<u64>) -> TimelineBody {
    TimelineBody::Video(Box::new(crate::VideoAttachment {
        file: Attachment {
            name: format!("{media}.mp4"),
            caption: None,
            mime: Some("video/mp4".into()),
            size: Some(1000),
            width: Some(640),
            height: Some(360),
            media: Some(mid(media)),
            spoiler: false,
        },
        duration_ms,
        thumbnail: None,
    }))
}

/// `!r:x` open with clip `a` and video `v`.
fn open_with_video() -> Core {
    let mut c = open_room();
    c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::Reset(vec![
            item("a", clip_body("a", Some(4000))),
            item("v", video_body("v", Some(2000))),
        ]),
    });
    c
}

#[test]
fn a_video_plays_through_the_video_player_and_its_sound_clock() {
    let mut c = open_with_video();
    assert_eq!(
        play(&mut c, "v"),
        Some(Command::StartVideo {
            room: rid("!r:x"),
            media: mid("v"),
            from_ms: 0,
        })
    );
    let v = clip(&c).unwrap();
    assert_eq!((v.phase, v.duration_ms), (ClipPhase::Loading, Some(2000)));
    // The bytes reach core but only the player's start moves it.
    assert!(
        c.apply(Event::VideoLoaded {
            media: mid("v"),
            result: Ok(crate::VideoFile {
                bytes: Arc::from(&b"film"[..]),
            }),
        })
        .is_empty()
    );
    c.apply(Event::AudioStarted {
        media: mid("v"),
        duration_ms: 2010,
    });
    assert_eq!(clip(&c).unwrap().phase, ClipPhase::Playing);
    // Pause and resume go through the clip commands.
    assert_eq!(c.dispatch(Command::PauseAudio), Some(Command::PauseAudio));
    assert_eq!(
        play(&mut c, "v"),
        Some(Command::StartVideo {
            room: rid("!r:x"),
            media: mid("v"),
            from_ms: 0,
        })
    );
    // An audio clip replaces the video.
    assert_eq!(play(&mut c, "a"), start("a", 0));
    assert_eq!(clip(&c).unwrap().item, tid("a"));
}

#[test]
fn a_video_that_does_not_load_shows_why_and_stays_failed() {
    let mut c = open_with_video();
    play(&mut c, "v");
    let why = Message::new("err.video_ffmpeg_missing");
    assert_eq!(
        c.apply(Event::VideoLoaded {
            media: mid("v"),
            result: Err(why.clone()),
        }),
        vec![Change::Playback(mid("v"))]
    );
    assert_eq!(clip(&c), None);
    assert_eq!(c.state().playback.failed.get(&mid("v")), Some(&why));
    assert_eq!(play(&mut c, "v"), None);
}

#[test]
fn a_video_can_be_saved() {
    let mut c = open_with_video();
    assert_eq!(
        c.dispatch(Command::SaveAttachment {
            room: rid("!r:x"),
            item: tid("v"),
        }),
        Some(Command::SaveAttachment {
            room: rid("!r:x"),
            item: tid("v"),
        })
    );
}

#[test]
fn muting_videos_goes_to_the_player_once() {
    let mut c = open_room();
    assert!(!c.state().playback.video_muted);
    assert_eq!(
        c.dispatch(Command::SetVideoMuted(true)),
        Some(Command::SetVideoMuted(true))
    );
    assert!(c.state().playback.video_muted);
    // Again is nothing new.
    assert_eq!(c.dispatch(Command::SetVideoMuted(true)), None);
    assert_eq!(
        c.dispatch(Command::SetVideoMuted(false)),
        Some(Command::SetVideoMuted(false))
    );
}
