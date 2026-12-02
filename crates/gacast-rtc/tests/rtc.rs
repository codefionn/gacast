//! gacast-rtc against the testbed's LiveKit, with tokens from each homeserver's OpenID
//! token through lk-jwt-service. Needs a container engine.
//!
//! No exclusions: calls run on both servers.

use std::time::{Duration, Instant};

use gacast_media::{FrameSlot, PatternSource, RecordingSink, SilenceSource, ToneSource};
use gacast_rtc::{
    ConnectionState, RtcEvent, RtcSession, SfuGrant, VideoKind, element_call_key_options, get_jwt,
};
use gacast_testbed::{ServerKind, Testbed, UserCredentials};
use tokio::sync::mpsc::UnboundedReceiver;

const ROOM: &str = "!call:example.test";
const TONE: f32 = 440.0;

fn http() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

/// What a call member does with the homeserver: an OpenID token, then the jwt service.
async fn grant(tb: &Testbed, kind: ServerKind, user: &UserCredentials) -> SfuGrant {
    bounded(60, "the call grant", grant_unbounded(tb, kind, user)).await
}

async fn grant_unbounded(tb: &Testbed, kind: ServerKind, user: &UserCredentials) -> SfuGrant {
    let token = tb
        .homeserver(kind)
        .unwrap()
        .openid_token(user)
        .await
        .unwrap();
    let token = serde_json::from_value(serde_json::to_value(token).unwrap()).unwrap();
    let rtc = tb.rtc().expect("an rtc stack");
    let device = user.device_id.as_deref().unwrap();
    get_jwt(&http(), rtc.jwt_url.as_str(), &token, ROOM, device)
        .await
        .expect("get_jwt")
}

struct Member {
    session: RtcSession,
    events: UnboundedReceiver<RtcEvent>,
    sink: RecordingSink,
}

async fn join(grant: &SfuGrant, tone: bool) -> Member {
    let sink = RecordingSink::new();
    let handle = sink.clone();
    let source: Box<dyn gacast_media::AudioSource> = if tone {
        Box::new(ToneSource::new(TONE))
    } else {
        Box::new(SilenceSource)
    };
    let (session, events) = bounded(
        60,
        "connect",
        RtcSession::connect(
            &grant.url,
            &grant.jwt,
            Some(element_call_key_options()),
            source,
            Box::new(move || Box::new(handle)),
        ),
    )
    .await
    .expect("connect");
    Member {
        session,
        events,
        sink,
    }
}

/// Awaits `fut` for at most `secs`. A call that never returns fails here, naming `what`,
/// instead of holding the test until the watchdog aborts the whole binary.
async fn bounded<T>(secs: u64, what: &str, fut: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(secs), fut)
        .await
        .unwrap_or_else(|_| panic!("timed out after {secs} s: {what}"))
}

/// Polls `check` until it holds, failing with `what` after `secs`.
async fn eventually(secs: u64, what: &str, mut check: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !check() {
        assert!(Instant::now() < end, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Collects events until `pred` matches one, failing after `secs`.
async fn next_event(
    rx: &mut UnboundedReceiver<RtcEvent>,
    secs: u64,
    what: &str,
    mut pred: impl FnMut(&RtcEvent) -> bool,
) -> RtcEvent {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        let left = end.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, rx.recv()).await {
            Ok(Some(e)) if pred(&e) => return e,
            Ok(Some(_)) => {}
            Ok(None) => panic!("event channel closed while waiting for {what}"),
            Err(_) => panic!("timed out: {what}"),
        }
    }
}

fn key(seed: u8) -> Vec<u8> {
    (0..16)
        .map(|i| seed.wrapping_mul(31).wrapping_add(i))
        .collect()
}

/// Alice's tone reaches bob end-to-end encrypted. Muting gives silence, unmuting brings it
/// back, and bob sees alice join and leave. A jwt request with a bad token is refused.
async fn alices_tone_is_heard_by_bob_and_mute_gives_silence(server: ServerKind) {
    let tb = Testbed::start(Testbed::rtc_server(server))
        .await
        .expect("start");
    let hs = tb.homeserver(server).unwrap();
    let alice = hs.register_user("alice", "pw-alice-1").await.unwrap();
    let bob = hs.register_user("bob", "pw-bob-1").await.unwrap();

    let bad = gacast_rtc::OpenIdToken {
        access_token: "made-up".into(),
        token_type: "Bearer".into(),
        matrix_server_name: "example.test".into(),
        expires_in: 60,
    };
    let rtc = tb.rtc().unwrap();
    let err = get_jwt(&http(), rtc.jwt_url.as_str(), &bad, ROOM, "DEV").await;
    assert!(matches!(err, Err(gacast_rtc::Error::Jwt { .. })), "{err:?}");

    let (ga, gb) = (
        grant(&tb, server, &alice).await,
        grant(&tb, server, &bob).await,
    );
    let mut bob_m = join(&gb, false).await;
    assert_eq!(
        bob_m.session.identity(),
        format!("{}:{}", bob.user_id, bob.device_id.clone().unwrap())
    );
    let alice_m = join(&ga, true).await;

    // Alice's key, as bob and alice both hold it. Bob has a key too.
    let alice_id = alice_m.session.identity().to_owned();
    let bob_id = bob_m.session.identity().to_owned();
    assert!(alice_m.session.set_key(&alice_id, 0, &key(1)));
    assert!(bob_m.session.set_key(&alice_id, 0, &key(1)));
    assert!(bob_m.session.set_key(&bob_id, 0, &key(2)));
    assert!(alice_m.session.set_key(&bob_id, 0, &key(2)));

    let joined = next_event(
        &mut bob_m.events,
        20,
        "bob sees alice join",
        |e| matches!(e, RtcEvent::Joined(p) if p.identity == alice_id),
    )
    .await;
    let RtcEvent::Joined(p) = joined else {
        unreachable!()
    };
    assert!(!p.muted, "a new participant is not muted: {p:?}");
    assert_eq!(p.user, alice.user_id);
    assert_eq!(Some(p.device.as_str()), alice.device_id.as_deref());

    eventually(30, "bob hears alice's tone", || bob_m.sink.hears(TONE)).await;
    assert!(
        bob_m
            .session
            .participants()
            .iter()
            .any(|p| p.identity == alice_id && p.encrypted),
        "alice's media is encrypted"
    );
    // Alice hears nobody: bob sends silence.
    assert!(!alice_m.sink.hears(TONE));
    // Bob's side reports alice speaking.
    next_event(
        &mut bob_m.events,
        10,
        "alice speaking",
        |e| matches!(e, RtcEvent::Speaking { identity, speaking: true } if *identity == alice_id),
    )
    .await;

    // Mute: silence.
    alice_m.session.set_muted(true);
    assert!(alice_m.session.is_muted());
    next_event(
        &mut bob_m.events,
        10,
        "alice muted event",
        |e| matches!(e, RtcEvent::Muted { identity, muted: true } if *identity == alice_id),
    )
    .await;
    eventually(20, "bob hears silence after the mute", || {
        bob_m.sink.silent_for(500)
    })
    .await;
    assert!(!bob_m.sink.hears(TONE));
    // Unmute: the tone is back.
    alice_m.session.set_muted(false);
    next_event(
        &mut bob_m.events,
        10,
        "alice unmuted event",
        |e| matches!(e, RtcEvent::Muted { identity, muted: false } if *identity == alice_id),
    )
    .await;
    eventually(20, "bob hears the tone again", || bob_m.sink.hears(TONE)).await;

    // Deafen: bob's sink goes silent while the call continues.
    bob_m.session.set_deafened(true);
    eventually(20, "deafened bob hears silence", || {
        bob_m.sink.silent_for(500)
    })
    .await;
    bob_m.session.set_deafened(false);
    eventually(20, "undeafened bob hears the tone", || {
        bob_m.sink.hears(TONE)
    })
    .await;

    // Alice leaves.
    bounded(30, "alice_m close", alice_m.session.close())
        .await
        .expect("close");
    next_event(
        &mut bob_m.events,
        20,
        "bob sees alice leave",
        |e| matches!(e, RtcEvent::Left { identity } if *identity == alice_id),
    )
    .await;
    assert!(bob_m.session.participants().is_empty());

    bounded(30, "bob_m close", bob_m.session.close())
        .await
        .expect("close");
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(alices_tone_is_heard_by_bob_and_mute_gives_silence);

/// Bob holds the wrong key for alice and hears nothing, while carol with the right key hears
/// the tone from the same track.
async fn a_wrong_key_hears_nothing(server: ServerKind) {
    let tb = Testbed::start(Testbed::rtc_server(server))
        .await
        .expect("start");
    let hs = tb.homeserver(server).unwrap();
    let alice = hs.register_user("alice", "pw-alice-1").await.unwrap();
    let bob = hs.register_user("bob", "pw-bob-1").await.unwrap();
    let carol = hs.register_user("carol", "pw-carol-1").await.unwrap();

    let bob_m = join(&grant(&tb, server, &bob).await, false).await;
    let mut carol_m = join(&grant(&tb, server, &carol).await, false).await;
    let alice_m = join(&grant(&tb, server, &alice).await, true).await;

    let alice_id = alice_m.session.identity().to_owned();
    assert!(alice_m.session.set_key(&alice_id, 0, &key(1)));
    assert!(carol_m.session.set_key(&alice_id, 0, &key(1)));
    assert!(bob_m.session.set_key(&alice_id, 0, &key(99)));

    eventually(30, "carol hears alice's tone", || carol_m.sink.hears(TONE)).await;
    // Bob has had as long as carol, and alice is in his room.
    eventually(10, "bob sees alice", || {
        bob_m
            .session
            .participants()
            .iter()
            .any(|p| p.identity == alice_id)
    })
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(bob_m.sink.total_samples() > 0, "bob's sink is being fed");
    assert!(!bob_m.sink.hears(TONE));
    assert!(
        bob_m.sink.silent_for(1000),
        "rms {}",
        bob_m.sink.rms_last(1000)
    );
    // A point-in-time window can land on a jitter-buffer refill, and on a busy runner the
    // playout can stall for some seconds (CI, 2026-12-02), so give carol a while. Say what
    // her sink holds if she never hears the tone again.
    let end = Instant::now() + Duration::from_secs(20);
    while !carol_m.sink.hears(TONE) {
        assert!(
            Instant::now() < end,
            "timed out: carol still hears alice (samples {}, rms {})",
            carol_m.sink.total_samples(),
            carol_m.sink.rms_last(500)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // Fixing the key makes bob hear her.
    assert!(bob_m.session.set_key(&alice_id, 0, &key(1)));
    eventually(30, "bob hears the tone with the right key", || {
        bob_m.sink.hears(TONE)
    })
    .await;

    // The connection state events stay quiet while nothing goes wrong.
    while let Ok(e) = carol_m.events.try_recv() {
        assert!(
            !matches!(e, RtcEvent::State(ConnectionState::Disconnected)),
            "{e:?}"
        );
    }
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(a_wrong_key_hears_nothing);

/// A participant is reported once, however the room tells about them, and closing a session
/// ends with exactly one `State(Disconnected)`.
async fn a_participant_is_reported_once_and_close_says_disconnected(server: ServerKind) {
    let tb = Testbed::start(Testbed::rtc_server(server))
        .await
        .expect("start");
    let hs = tb.homeserver(server).unwrap();
    let alice = hs.register_user("alice", "pw-alice-1").await.unwrap();
    let bob = hs.register_user("bob", "pw-bob-1").await.unwrap();

    // Bob is already in the room when alice connects: her snapshot holds him, and the room may
    // queue a `ParticipantConnected` for him as well.
    let mut bob_m = join(&grant(&tb, server, &bob).await, false).await;
    let mut alice_m = join(&grant(&tb, server, &alice).await, false).await;
    let bob_id = bob_m.session.identity().to_owned();
    let alice_id = alice_m.session.identity().to_owned();

    tokio::time::sleep(Duration::from_secs(3)).await;
    let mut seen_by_alice = 0;
    while let Ok(e) = alice_m.events.try_recv() {
        if matches!(&e, RtcEvent::Joined(p) if p.identity == bob_id) {
            seen_by_alice += 1;
        }
    }
    assert_eq!(seen_by_alice, 1, "bob reported to alice once");
    let mut seen_by_bob = 0;
    while let Ok(e) = bob_m.events.try_recv() {
        if matches!(&e, RtcEvent::Joined(p) if p.identity == alice_id) {
            seen_by_bob += 1;
        }
    }
    assert_eq!(seen_by_bob, 1, "alice reported to bob once");

    // Closing tells the caller. The events of alice's session outlive the session itself.
    bounded(30, "alice_m close", alice_m.session.close())
        .await
        .expect("close");
    next_event(
        &mut alice_m.events,
        5,
        "alice sees Disconnected after close",
        |e| matches!(e, RtcEvent::State(ConnectionState::Disconnected)),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    while let Ok(e) = alice_m.events.try_recv() {
        assert!(
            !matches!(e, RtcEvent::State(ConnectionState::Disconnected)),
            "Disconnected came twice"
        );
    }
    bounded(30, "bob_m close", bob_m.session.close())
        .await
        .expect("close");
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(a_participant_is_reported_once_and_close_says_disconnected);

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// Whether the newest frame in `slot` is mostly `colour`. Looks at the bottom centre, away
/// from the pattern's moving marker, and allows for the encoder's loss.
fn slot_shows(slot: &FrameSlot, colour: [u8; 4]) -> bool {
    let Some(f) = slot.latest() else {
        return false;
    };
    f.pixel(f.width / 2, f.height - 4)
        .iter()
        .zip(colour)
        .all(|(got, want)| got.abs_diff(want) <= 40)
}

/// Alice publishes a red camera and a blue screen share. Bob's slots show red for her camera
/// and blue for her screen, with end-to-end encryption on. Unpublishing one track removes
/// that one and leaves the other, and unpublishing both leaves bob with no slots.
async fn alices_camera_and_screen_reach_bobs_slots_and_unpublish_removes_them(server: ServerKind) {
    let tb = Testbed::start(Testbed::rtc_server(server))
        .await
        .expect("start");
    let hs = tb.homeserver(server).unwrap();
    let alice = hs.register_user("alice", "pw-alice-1").await.unwrap();
    let bob = hs.register_user("bob", "pw-bob-1").await.unwrap();

    let mut bob_m = join(&grant(&tb, server, &bob).await, false).await;
    let alice_m = join(&grant(&tb, server, &alice).await, false).await;
    let alice_id = alice_m.session.identity().to_owned();
    assert!(alice_m.session.set_key(&alice_id, 0, &key(1)));
    assert!(bob_m.session.set_key(&alice_id, 0, &key(1)));

    assert!(!alice_m.session.is_publishing(VideoKind::Camera));
    bounded(
        30,
        "alice_m set_camera",
        alice_m
            .session
            .set_camera(Some(Box::new(PatternSource::new(RED, (320, 180), 30)))),
    )
    .await
    .expect("publish the camera");
    bounded(
        30,
        "alice_m set_screen_share",
        alice_m
            .session
            .set_screen_share(Some(Box::new(PatternSource::new(BLUE, (640, 360), 15)))),
    )
    .await
    .expect("publish the screen");
    assert!(alice_m.session.is_publishing(VideoKind::Camera));
    assert!(alice_m.session.is_publishing(VideoKind::Screen));

    // The two tracks may arrive in either order, and next_event drops what it passes over.
    let mut seen = Vec::new();
    while seen.len() < 2 {
        let e = next_event(
            &mut bob_m.events,
            30,
            "bob sees alice's video arrive",
            |e| matches!(e, RtcEvent::VideoPublished { identity, kind } if *identity == alice_id && !seen.contains(kind)),
        )
        .await;
        if let RtcEvent::VideoPublished { kind, .. } = e {
            seen.push(kind);
        }
    }
    let camera = bob_m
        .session
        .video_slot(&alice_id, VideoKind::Camera)
        .expect("the camera slot");
    let screen = bob_m
        .session
        .video_slot(&alice_id, VideoKind::Screen)
        .expect("the screen slot");
    eventually(40, "bob sees alice's camera in red", || {
        slot_shows(&camera, RED)
    })
    .await;
    eventually(40, "bob sees alice's screen in blue", || {
        slot_shows(&screen, BLUE)
    })
    .await;
    assert!(
        bob_m
            .session
            .participants()
            .iter()
            .any(|p| p.identity == alice_id && p.encrypted),
        "alice's media is encrypted"
    );
    // Frames keep coming.
    let before = camera.revision();
    eventually(10, "more camera frames", || camera.revision() > before + 3).await;

    // The screen goes, the camera stays.
    bounded(
        30,
        "alice_m set_screen_share",
        alice_m.session.set_screen_share(None),
    )
    .await
    .unwrap();
    assert!(!alice_m.session.is_publishing(VideoKind::Screen));
    next_event(
        &mut bob_m.events,
        20,
        "bob sees the screen go",
        |e| matches!(e, RtcEvent::VideoUnpublished { identity, kind: VideoKind::Screen } if *identity == alice_id),
    )
    .await;
    assert!(
        bob_m
            .session
            .video_slot(&alice_id, VideoKind::Screen)
            .is_none()
    );
    assert!(screen.closed().is_some(), "the old slot is closed");
    assert!(
        bob_m
            .session
            .video_slot(&alice_id, VideoKind::Camera)
            .is_some()
    );

    // The camera goes.
    bounded(30, "alice_m set_camera", alice_m.session.set_camera(None))
        .await
        .unwrap();
    next_event(
        &mut bob_m.events,
        20,
        "bob sees the camera go",
        |e| matches!(e, RtcEvent::VideoUnpublished { identity, kind: VideoKind::Camera } if *identity == alice_id),
    )
    .await;
    assert!(
        bob_m
            .session
            .video_slot(&alice_id, VideoKind::Camera)
            .is_none()
    );

    // A new camera publishes again, and its slot is a fresh one.
    bounded(
        30,
        "alice_m set_camera",
        alice_m
            .session
            .set_camera(Some(Box::new(PatternSource::new(BLUE, (320, 180), 30)))),
    )
    .await
    .unwrap();
    next_event(&mut bob_m.events, 30, "the camera comes back", |e| {
        matches!(
            e,
            RtcEvent::VideoPublished {
                kind: VideoKind::Camera,
                ..
            }
        )
    })
    .await;
    let again = bob_m
        .session
        .video_slot(&alice_id, VideoKind::Camera)
        .unwrap();
    eventually(40, "bob sees the new camera in blue", || {
        slot_shows(&again, BLUE)
    })
    .await;

    // Leaving takes the video with her.
    bounded(30, "alice_m close", alice_m.session.close())
        .await
        .unwrap();
    next_event(
        &mut bob_m.events,
        20,
        "bob sees the camera go with her",
        |e| {
            matches!(
                e,
                RtcEvent::VideoUnpublished {
                    kind: VideoKind::Camera,
                    ..
                }
            )
        },
    )
    .await;
    assert!(
        bob_m
            .session
            .video_slot(&alice_id, VideoKind::Camera)
            .is_none()
    );
    bounded(30, "bob_m close", bob_m.session.close())
        .await
        .unwrap();
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(
    alices_camera_and_screen_reach_bobs_slots_and_unpublish_removes_them
);

/// Bob holds the wrong key for alice's camera and gets no frame at all, while carol with the
/// right key sees red. Fixing bob's key brings the picture.
async fn a_wrong_key_gives_no_decodable_frames(server: ServerKind) {
    let tb = Testbed::start(Testbed::rtc_server(server))
        .await
        .expect("start");
    let hs = tb.homeserver(server).unwrap();
    let alice = hs.register_user("alice", "pw-alice-1").await.unwrap();
    let bob = hs.register_user("bob", "pw-bob-1").await.unwrap();
    let carol = hs.register_user("carol", "pw-carol-1").await.unwrap();

    let mut bob_m = join(&grant(&tb, server, &bob).await, false).await;
    let carol_m = join(&grant(&tb, server, &carol).await, false).await;
    let alice_m = join(&grant(&tb, server, &alice).await, false).await;
    let alice_id = alice_m.session.identity().to_owned();
    assert!(alice_m.session.set_key(&alice_id, 0, &key(1)));
    assert!(carol_m.session.set_key(&alice_id, 0, &key(1)));
    assert!(bob_m.session.set_key(&alice_id, 0, &key(99)));
    bounded(
        30,
        "alice_m set_camera",
        alice_m
            .session
            .set_camera(Some(Box::new(PatternSource::new(RED, (320, 180), 30)))),
    )
    .await
    .unwrap();

    let carols = {
        eventually(30, "carol gets alice's camera slot", || {
            carol_m
                .session
                .video_slot(&alice_id, VideoKind::Camera)
                .is_some()
        })
        .await;
        carol_m
            .session
            .video_slot(&alice_id, VideoKind::Camera)
            .unwrap()
    };
    eventually(40, "carol sees red", || slot_shows(&carols, RED)).await;

    next_event(&mut bob_m.events, 30, "bob subscribes", |e| {
        matches!(
            e,
            RtcEvent::VideoPublished {
                kind: VideoKind::Camera,
                ..
            }
        )
    })
    .await;
    let bobs = bob_m
        .session
        .video_slot(&alice_id, VideoKind::Camera)
        .unwrap();
    // Carol had her picture long ago; bob gets as long.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(bobs.revision(), 0, "bob decoded a frame with the wrong key");
    assert!(bobs.latest().is_none());

    // The right key brings the picture.
    assert!(bob_m.session.set_key(&alice_id, 0, &key(1)));
    eventually(40, "bob sees red with the right key", || {
        slot_shows(&bobs, RED)
    })
    .await;
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(a_wrong_key_gives_no_decodable_frames);
