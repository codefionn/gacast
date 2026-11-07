//! Camera, screen sharing and the QR scanner through the app, with synthetic pictures: two apps
//! in a call on Synapse and Conduit, the settings per account, and a scanner that turns a QR
//! frame into a command. Never the real camera or screen.
//!
//! No exclusions: every test that needs a server runs on both. The test thread is the UI thread.

mod common;

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use common::*;
use gacast_app::{AudioBackend, PlatformVideo, SecretStoreChoice, VideoBackend, VideoKind};
use gacast_core::{
    AppState, CallPhase, Command, Event, PendingOp, QrPurpose, RoomId, UserId, Verification,
    VerificationPhase,
};
use gacast_media::{
    AudioSink, AudioSource, FrameSlot, RecordingSink, SilenceSource, VideoFrame, VideoSource, qr,
};
use gacast_platform::{
    CameraBackend, CameraInfo, CaptureError, CaptureErrorKind, MemorySecretStore, SyntheticCamera,
    SyntheticScreen,
};
use gacast_testbed::{ServerKind, Testbed};

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// Silence in, a recording out: the calls here are about pictures, and never open the
/// machine's audio devices.
struct Quiet;

impl AudioBackend for Quiet {
    fn inputs(&self) -> Vec<String> {
        vec![]
    }

    fn outputs(&self) -> Vec<String> {
        vec![]
    }

    fn source(&self, _device: Option<&str>) -> Result<Box<dyn AudioSource>, String> {
        Ok(Box::new(SilenceSource))
    }

    fn sink(&self, _device: Option<&str>) -> Result<Box<dyn AudioSink>, String> {
        Ok(Box::new(RecordingSink::new()))
    }
}

struct Person {
    app: Session,
    user: String,
    _dir: tempfile::TempDir,
}

/// What a camera the OS refuses says: the message id, with the backend's own text as the error.
fn refused() -> gacast_core::Message {
    gacast_core::Message::with_error("video.camera_refused", "camera access was denied")
}

fn person(
    rt: &tokio::runtime::Runtime,
    tb: &Testbed,
    server: ServerKind,
    name: &str,
    video: Option<Arc<dyn VideoBackend>>,
) -> Person {
    let pw = format!("pw-{name}-1");
    rt.block_on(tb.homeserver(server).unwrap().register_user(name, &pw))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut app = open_with_media(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        None,
        Some(Arc::new(Quiet)),
        video,
    );
    app.submit_login(tb.homeserver_url().as_str(), name, &pw, "Sign in");
    app.wait_for("signed in", |s| s.ready());
    Person {
        app,
        user: format!("@{name}:{}", tb.server_name()),
        _dir: dir,
    }
}

impl Person {
    fn send(&self, cmd: Command) {
        self.app.handle.ui().dispatch(cmd);
    }

    fn state<R>(&self, f: impl FnOnce(&AppState) -> R) -> R {
        self.app.handle.ui().with_state(f)
    }

    /// The device id of `who` in the active call.
    fn device_of(&self, who: &str) -> Option<String> {
        self.state(|s| {
            s.active_call
                .as_ref()?
                .participants
                .iter()
                .find(|p| p.user.as_str() == who)
                .map(|p| p.device.clone())
        })
    }

    fn row_of(&self, who: &str) -> Option<gacast_core::CallParticipant> {
        self.state(|s| {
            s.active_call
                .as_ref()?
                .participants
                .iter()
                .find(|p| p.user.as_str() == who)
                .cloned()
        })
    }

    /// The slot with `who`'s picture of `kind`, as the UI would find it.
    fn slot_of(&self, who: &str, kind: VideoKind) -> Option<FrameSlot> {
        let device = self.device_of(who)?;
        self.app
            .handle
            .video_frames()
            .participant(who, &device, kind)
    }
}

fn until(a: &mut Person, b: &mut Person, what: &str, pred: impl Fn(&Person, &Person) -> bool) {
    let start = Instant::now();
    loop {
        a.app.step();
        b.app.step();
        if pred(a, b) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(90),
            "timeout waiting for {what}\nalice: {:#?}\nbob: {:#?}",
            a.state(|s| (
                s.active_call.clone(),
                s.errors.clone(),
                s.screen_sources.clone()
            )),
            b.state(|s| (s.active_call.clone(), s.errors.clone())),
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn dm_and_call_server(alice: &mut Person, bob: &mut Person, tb: &Testbed) -> RoomId {
    alice.send(Command::CreateDm {
        user: UserId::new(bob.user.clone()).unwrap(),
    });
    until(alice, bob, "bob's invite", |_, b| {
        b.state(|s| s.rooms.iter().any(|r| r.is_invited()))
    });
    let room = bob.state(|s| s.rooms.iter().find(|r| r.is_invited()).unwrap().id.clone());
    bob.send(Command::AcceptInvite { room: room.clone() });
    until(alice, bob, "both joined", |a, b| {
        let joined =
            |p: &Person| p.state(|s| s.rooms.iter().any(|r| r.id == room && !r.is_invited()));
        joined(a) && joined(b)
    });
    let url = tb.rtc().unwrap().jwt_url.to_string();
    alice.send(Command::SetCallServer(Some(url.clone())));
    bob.send(Command::SetCallServer(Some(url)));
    until(alice, bob, "the call server is set", |a, b| {
        a.state(|s| s.call_server.is_some()) && b.state(|s| s.call_server.is_some())
    });
    room
}

fn connected(p: &Person, room: &RoomId, others: usize) -> bool {
    p.state(|s| {
        s.active_call.as_ref().is_some_and(|c| {
            c.room == *room && c.state == CallPhase::Connected && c.participants.len() == others + 1
        })
    })
}

/// Joins both in the DM's call.
fn both_in_the_call(alice: &mut Person, bob: &mut Person, room: &RoomId) {
    alice.send(Command::JoinCall { room: room.clone() });
    bob.send(Command::JoinCall { room: room.clone() });
    until(alice, bob, "both connected", |a, b| {
        connected(a, room, 1) && connected(b, room, 1)
    });
}

/// Whether the newest picture in `slot` is mostly `colour`, looking away from the marker block.
fn shows(slot: &FrameSlot, colour: [u8; 4]) -> bool {
    slot.latest().is_some_and(|f| {
        f.pixel(f.width / 2, f.height - 4)
            .iter()
            .zip(colour)
            .all(|(got, want)| got.abs_diff(want) <= 40)
    })
}

/// Alice's red camera and blue screen reach bob's participant slots, her row says so on both
/// sides, her own preview slots fill, and stopping takes the pictures away.
fn alices_camera_and_screen_reach_bob(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::rtc_server(server)))
        .unwrap();
    let video: Arc<dyn VideoBackend> = Arc::new(PlatformVideo::new(
        SyntheticCamera::new(RED),
        SyntheticScreen::new(BLUE),
    ));
    let mut alice = person(&rt, &tb, server, "alice", Some(video));
    let mut bob = person(&rt, &tb, server, "bob", None);
    let room = dm_and_call_server(&mut alice, &mut bob, &tb);
    both_in_the_call(&mut alice, &mut bob, &room);
    let a = alice.user.clone();

    // The camera: on at once in core, then it opens.
    alice.send(Command::SetCamera(true));
    assert!(alice.state(|s| s.active_call.as_ref().unwrap().camera_on));
    assert!(alice.state(|s| s.pending.contains(&PendingOp::Camera)));
    until(
        &mut alice,
        &mut bob,
        "bob sees alice's red camera",
        |al, b| {
            al.state(|s| s.pending.is_empty())
                && b.row_of(&a).is_some_and(|r| r.camera && !r.screen)
                && b.slot_of(&a, VideoKind::Camera)
                    .is_some_and(|slot| shows(&slot, RED))
        },
    );
    // Alice's own row follows, and her preview is the picture she sends.
    until(&mut alice, &mut bob, "alice's own row", |al, _| {
        al.row_of(&a).is_some_and(|r| r.camera)
    });
    let own = alice
        .app
        .handle
        .video_frames()
        .own(VideoKind::Camera)
        .expect("alice's preview slot");
    assert!(shows(&own, RED));
    // Nobody has a screen yet.
    assert!(bob.slot_of(&a, VideoKind::Screen).is_none());

    // The screen: this platform has no picker of gacast's, so the OS would ask.
    alice.send(Command::StartScreenShare(None));
    assert!(alice.state(|s| s.pending.contains(&PendingOp::ScreenShare)));
    until(
        &mut alice,
        &mut bob,
        "bob sees alice's blue screen",
        |al, b| {
            al.state(|s| s.active_call.as_ref().unwrap().screen_sharing)
                && b.row_of(&a).is_some_and(|r| r.camera && r.screen)
                && b.slot_of(&a, VideoKind::Screen)
                    .is_some_and(|slot| shows(&slot, BLUE))
        },
    );
    // Both keep coming.
    let camera = bob.slot_of(&a, VideoKind::Camera).unwrap();
    let before = camera.revision();
    until(&mut alice, &mut bob, "more frames", |_, _| {
        camera.revision() > before + 3
    });
    assert!(shows(&camera, RED));

    // Stopping the screen leaves the camera.
    alice.send(Command::StopScreenShare);
    assert!(!alice.state(|s| s.active_call.as_ref().unwrap().screen_sharing));
    until(&mut alice, &mut bob, "the screen is gone", |_, b| {
        b.row_of(&a).is_some_and(|r| r.camera && !r.screen)
            && b.slot_of(&a, VideoKind::Screen).is_none()
    });
    assert!(
        alice
            .app
            .handle
            .video_frames()
            .own(VideoKind::Screen)
            .is_none()
    );

    // The camera off.
    alice.send(Command::SetCamera(false));
    until(&mut alice, &mut bob, "the camera is gone", |_, b| {
        b.row_of(&a).is_some_and(|r| !r.camera) && b.slot_of(&a, VideoKind::Camera).is_none()
    });
    assert!(
        alice
            .app
            .handle
            .video_frames()
            .own(VideoKind::Camera)
            .is_none()
    );

    // On again, and leaving takes everything with it.
    alice.send(Command::SetCamera(true));
    until(&mut alice, &mut bob, "the camera is back", |_, b| {
        b.slot_of(&a, VideoKind::Camera)
            .is_some_and(|slot| shows(&slot, RED))
    });
    alice.send(Command::LeaveCall);
    until(
        &mut alice,
        &mut bob,
        "alice's pictures are gone",
        |al, b| {
            b.slot_of(&a, VideoKind::Camera).is_none()
                && al
                    .app
                    .handle
                    .video_frames()
                    .own(VideoKind::Camera)
                    .is_none()
        },
    );
    bob.send(Command::LeaveCall);
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(alices_camera_and_screen_reach_bob);

/// A camera the user blocked says so and turns itself off, and a platform that lists screens
/// opens gacast's picker, whose choice starts the share.
fn a_refused_camera_says_so_and_a_listed_screen_goes_through_the_picker(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::rtc_server(server)))
        .unwrap();
    let video: Arc<dyn VideoBackend> = Arc::new(PlatformVideo::new(
        SyntheticCamera::denied(),
        SyntheticScreen::with_list(BLUE),
    ));
    let mut alice = person(&rt, &tb, server, "alice", Some(video));
    let mut bob = person(&rt, &tb, server, "bob", None);
    let room = dm_and_call_server(&mut alice, &mut bob, &tb);
    both_in_the_call(&mut alice, &mut bob, &room);
    let a = alice.user.clone();

    alice.send(Command::SetCamera(true));
    until(&mut alice, &mut bob, "the camera is refused", |al, _| {
        al.state(|s| s.error_of(PendingOp::Camera).is_some())
    });
    assert_eq!(
        alice.state(|s| s.error_of(PendingOp::Camera).cloned()),
        Some(refused())
    );
    assert!(!alice.state(|s| s.active_call.as_ref().unwrap().camera_on));
    assert!(alice.state(|s| s.pending.is_empty()));
    assert!(bob.row_of(&a).is_some_and(|r| !r.camera));

    // The picker opens. Closing it asks nothing of the platform, opening it again works.
    alice.send(Command::StartScreenShare(None));
    until(&mut alice, &mut bob, "the picker opens", |al, _| {
        al.state(|s| s.screen_sources.is_some())
    });
    let sources = alice.state(|s| s.screen_sources.clone().unwrap());
    assert_eq!(sources.len(), 1);
    assert_eq!(
        sources[0].name,
        gacast_core::Message::new("video.source_named").with("name", "Synthetic screen")
    );
    assert!(alice.state(|s| s.pending.is_empty()));
    alice.send(Command::StopScreenShare);
    assert!(alice.state(|s| s.screen_sources.is_none()));
    alice.send(Command::StartScreenShare(None));
    until(&mut alice, &mut bob, "the picker opens again", |al, _| {
        al.state(|s| s.screen_sources.is_some())
    });
    alice.send(Command::StartScreenShare(Some(sources[0].id.clone())));
    assert!(alice.state(|s| s.screen_sources.is_none()));
    until(
        &mut alice,
        &mut bob,
        "bob sees the chosen screen",
        |al, b| {
            al.state(|s| s.active_call.as_ref().unwrap().screen_sharing)
                && b.slot_of(&a, VideoKind::Screen)
                    .is_some_and(|slot| shows(&slot, BLUE))
        },
    );
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(
    a_refused_camera_says_so_and_a_listed_screen_goes_through_the_picker
);

/// Two cameras by name, for the settings.
struct TwoCameras {
    names: Mutex<Vec<String>>,
    /// How often the cameras were listed.
    lists: std::sync::atomic::AtomicUsize,
}

impl CameraBackend for TwoCameras {
    fn list(&self) -> Vec<CameraInfo> {
        self.lists.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.names
            .lock()
            .unwrap()
            .iter()
            .map(|n| CameraInfo {
                id: n.to_lowercase(),
                name: n.clone(),
            })
            .collect()
    }

    fn open(&self, id: &str) -> Result<Box<dyn VideoSource>, CaptureError> {
        Err(CaptureError::new(
            CaptureErrorKind::Unavailable,
            format!("no camera {id}"),
        ))
    }
}

fn camera_of(app: &Session) -> (Vec<String>, Option<String>) {
    app.handle
        .ui()
        .with_state(|s| (s.video.cameras.clone(), s.video.camera.clone()))
}

/// The camera choice is kept per account. After a restart it comes back, and a stored camera
/// that is gone falls back to the default.
fn the_camera_choice_is_kept_per_account(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1"),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(MemorySecretStore::default());
    let choice = || SecretStoreChoice::Fixed(store.clone());
    let cameras = Arc::new(TwoCameras {
        names: Mutex::new(vec!["Front".into(), "Back".into()]),
        lists: std::sync::atomic::AtomicUsize::new(0),
    });
    struct Shared(Arc<TwoCameras>);
    impl CameraBackend for Shared {
        fn list(&self) -> Vec<CameraInfo> {
            self.0.list()
        }

        fn open(&self, id: &str) -> Result<Box<dyn VideoSource>, CaptureError> {
            self.0.open(id)
        }
    }
    let backend = || -> Option<Arc<dyn VideoBackend>> {
        Some(Arc::new(PlatformVideo::new(
            Shared(cameras.clone()),
            SyntheticScreen::new(BLUE),
        )))
    };
    {
        let mut app = open_with_media(dir.path(), choice(), None, None, backend());
        app.submit_login(
            tb.homeserver_url().as_str(),
            "alice",
            "pw-alice-1",
            "Sign in",
        );
        app.wait_for("signed in", |s| s.ready());
        // Signing in loads the call settings. Listing the cameras waits until Profile opens,
        // the only place that shows them.
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            app.step();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(cameras.lists.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(camera_of(&app).0.is_empty());
        // Profile's video section lists them.
        app.handle
            .ui()
            .select_settings_tab(gacast_ui::SettingsTab::Audio);
        app.handle.ui().dispatch(Command::OpenProfile);
        app.wait_for("the camera list", |s| !camera_of(s).0.is_empty());
        assert_eq!(camera_of(&app), (vec!["Front".into(), "Back".into()], None));
        let ui = app.handle.ui();
        // Not a camera that exists.
        ui.dispatch(Command::SelectCamera("Side".into()));
        assert_eq!(camera_of(&app).1, None);
        ui.dispatch(Command::SelectCamera("Back".into()));
        assert_eq!(camera_of(&app).1, Some("Back".into()));
        // The write happens on a background thread.
        std::thread::sleep(Duration::from_secs(2));
    }
    {
        let mut app = open_with_media(dir.path(), choice(), None, None, backend());
        app.handle
            .ui()
            .select_settings_tab(gacast_ui::SettingsTab::Audio);
        app.handle.ui().dispatch(Command::OpenProfile);
        app.wait_for("the stored camera", |s| {
            camera_of(s).1.as_deref() == Some("Back")
        });
    }
    // The camera is unplugged.
    *cameras.names.lock().unwrap() = vec!["Front".into()];
    {
        let mut app = open_with_media(dir.path(), choice(), None, None, backend());
        app.handle
            .ui()
            .select_settings_tab(gacast_ui::SettingsTab::Audio);
        app.handle.ui().dispatch(Command::OpenProfile);
        app.wait_for("the camera list again", |s| camera_of(s).0.len() == 1);
        std::thread::sleep(Duration::from_millis(300));
        app.step();
        assert_eq!(camera_of(&app), (vec!["Front".into()], None));
    }
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(the_camera_choice_is_kept_per_account);

/// A camera that shows one QR code, for ever.
struct ShowsCode(VideoFrame);

impl VideoSource for ShowsCode {
    fn poll(&mut self) -> Option<VideoFrame> {
        std::thread::sleep(Duration::from_millis(20));
        Some(self.0.clone())
    }
}

struct CodeCamera(VideoFrame);

impl CameraBackend for CodeCamera {
    fn list(&self) -> Vec<CameraInfo> {
        vec![CameraInfo {
            id: "code".into(),
            name: "Code camera".into(),
        }]
    }

    fn open(&self, _id: &str) -> Result<Box<dyn VideoSource>, CaptureError> {
        Ok(Box::new(ShowsCode(self.0.clone())))
    }
}

fn flow(phase: VerificationPhase) -> Verification {
    Verification {
        id: "flow".into(),
        other_user: UserId::new("@alice:example.test".to_owned()).unwrap(),
        other_device: Some("OTHER".into()),
        incoming: false,
        self_verification: true,
        phase,
    }
}

/// The scanner opens the chosen camera off the UI thread, shows what it sees, reads the QR code
/// in the frame (binary, with bytes above 0x7f) and the UI thread turns it into
/// `ScanVerificationQr`. No server is needed: the command is the thing under test, and the
/// adapter answers it, with "not signed in", through core's pending op.
#[test]
fn the_scanner_turns_a_qr_frame_into_scan_verification_qr() {
    let _serial = serial();
    let payload: Vec<u8> = b"MATRIX\x02\x00\xff\xfe\x80 flow-id".to_vec();
    let frame = qr::render(&payload, 6).expect("a code that fits");
    let video: Arc<dyn VideoBackend> = Arc::new(PlatformVideo::new(
        CodeCamera(frame),
        SyntheticScreen::new(BLUE),
    ));
    let dir = tempfile::tempdir().unwrap();
    let mut app = open_with_media(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        None,
        None,
        Some(video),
    );
    let ui = app.handle.ui().clone();
    // A flow that takes a code, as the SDK would report it.
    ui.apply_event(Event::VerificationChanged(Some(flow(
        VerificationPhase::Ready,
    ))));
    assert!(app.handle.video_frames().scanner().is_none());
    ui.dispatch(Command::StartQrScan(QrPurpose::Verification));
    assert_eq!(ui.with_state(|s| s.qr_scan), Some(QrPurpose::Verification));

    // The view's picture appears, and the code goes through.
    app.wait_for("the scanner's picture", |s| {
        s.handle
            .video_frames()
            .scanner()
            .is_some_and(|slot| slot.revision() > 0)
    });
    app.wait_for("the scan reaches the adapter and is answered", |s| {
        s.handle
            .ui()
            .with_state(|st| st.error_of(PendingOp::ScanVerificationQr).is_some())
    });
    // The adapter refused it only because nobody is signed in here: the command did go there.
    let error = ui.with_state(|s| s.error_of(PendingOp::ScanVerificationQr).cloned());
    assert_eq!(error, Some(gacast_core::Message::new("err.not_signed_in")));
    // The flow did not move, so the camera stays for another try.
    assert_eq!(ui.with_state(|s| s.qr_scan), Some(QrPurpose::Verification));

    // The flow moves on: the camera closes.
    ui.apply_event(Event::VerificationChanged(Some(flow(
        VerificationPhase::WaitingForOther,
    ))));
    app.wait_for("the scanner closes", |s| {
        s.handle.video_frames().scanner().is_none()
    });
    assert_eq!(ui.with_state(|s| s.qr_scan), None);
}

/// A camera that will not open stops the scan and says why.
#[test]
fn a_scanner_whose_camera_is_refused_stops_and_says_so() {
    let _serial = serial();
    let video: Arc<dyn VideoBackend> = Arc::new(PlatformVideo::new(
        SyntheticCamera::denied(),
        SyntheticScreen::new(BLUE),
    ));
    let dir = tempfile::tempdir().unwrap();
    let mut app = open_with_media(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        None,
        None,
        Some(video),
    );
    let ui = app.handle.ui().clone();
    ui.apply_event(Event::VerificationChanged(Some(flow(
        VerificationPhase::Ready,
    ))));
    ui.dispatch(Command::StartQrScan(QrPurpose::Verification));
    app.wait_for("the scan stops", |s| {
        s.handle.ui().with_state(|st| st.qr_scan.is_none())
    });
    assert_eq!(
        ui.with_state(|s| s.error_of(PendingOp::QrScan).cloned()),
        Some(refused())
    );
    assert!(app.handle.video_frames().scanner().is_none());
}

/// A camera whose `open` waits until the test lets it go, and which says when its source is
/// dropped.
struct GatedCamera {
    gate: Mutex<std::sync::mpsc::Receiver<()>>,
    opened: std::sync::mpsc::Sender<()>,
    dropped: Arc<std::sync::atomic::AtomicBool>,
}

struct Watched(Arc<std::sync::atomic::AtomicBool>);

impl VideoSource for Watched {
    fn poll(&mut self) -> Option<VideoFrame> {
        std::thread::sleep(Duration::from_millis(20));
        None
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

impl CameraBackend for GatedCamera {
    fn list(&self) -> Vec<CameraInfo> {
        vec![CameraInfo {
            id: "gated".into(),
            name: "Gated camera".into(),
        }]
    }

    fn open(&self, _id: &str) -> Result<Box<dyn VideoSource>, CaptureError> {
        let _ = self.opened.send(());
        let _ = self.gate.lock().unwrap().recv();
        Ok(Box::new(Watched(self.dropped.clone())))
    }
}

/// A stop that lands while the camera is still opening wins: the late source is dropped and no
/// scanner appears.
#[test]
fn a_scan_stopped_while_its_camera_opens_never_starts() {
    let _serial = serial();
    let (release, gate) = std::sync::mpsc::channel();
    let (opened_tx, opened) = std::sync::mpsc::channel();
    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let video: Arc<dyn VideoBackend> = Arc::new(PlatformVideo::new(
        GatedCamera {
            gate: Mutex::new(gate),
            opened: opened_tx,
            dropped: dropped.clone(),
        },
        SyntheticScreen::new(BLUE),
    ));
    let dir = tempfile::tempdir().unwrap();
    let mut app = open_with_media(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        None,
        None,
        Some(video),
    );
    let ui = app.handle.ui().clone();
    ui.apply_event(Event::VerificationChanged(Some(flow(
        VerificationPhase::Ready,
    ))));
    ui.dispatch(Command::StartQrScan(QrPurpose::Verification));
    let seen = std::cell::Cell::new(false);
    app.wait_for("the camera starts to open", |_| {
        seen.set(seen.get() || opened.try_recv().is_ok());
        seen.get()
    });
    ui.dispatch(Command::StopQrScan);
    release.send(()).unwrap();
    app.wait_for("the late source is dropped", |_| {
        dropped.load(std::sync::atomic::Ordering::SeqCst)
    });
    assert!(app.handle.video_frames().scanner().is_none());
    assert_eq!(ui.with_state(|s| s.qr_scan), None);
}

/// A camera with a name, for the choice tests below.
struct Colour(&'static str, [u8; 4]);

impl CameraBackend for Colour {
    fn list(&self) -> Vec<CameraInfo> {
        vec![CameraInfo {
            id: self.0.into(),
            name: self.0.into(),
        }]
    }

    fn open(&self, _id: &str) -> Result<Box<dyn VideoSource>, CaptureError> {
        Ok(Box::new(gacast_media::PatternSource::new(
            self.1,
            (32, 32),
            30,
        )))
    }
}

/// Two cameras, A (red) and B (blue).
struct AB;

impl CameraBackend for AB {
    fn list(&self) -> Vec<CameraInfo> {
        ["A", "B"]
            .iter()
            .map(|n| CameraInfo {
                id: (*n).into(),
                name: (*n).into(),
            })
            .collect()
    }

    fn open(&self, id: &str) -> Result<Box<dyn VideoSource>, CaptureError> {
        let colour = if id == "A" { RED } else { BLUE };
        Colour("x", colour).open(id)
    }
}

#[test]
fn choosing_another_camera_restarts_the_scanner_on_it() {
    let _serial = serial();
    let video: Arc<dyn VideoBackend> = Arc::new(PlatformVideo::new(AB, SyntheticScreen::new(BLUE)));
    let dir = tempfile::tempdir().unwrap();
    let mut app = open_with_media(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        None,
        None,
        Some(video),
    );
    let ui = app.handle.ui().clone();
    ui.apply_event(Event::VerificationChanged(Some(flow(
        VerificationPhase::Ready,
    ))));
    // Core only takes a choice from the list it was told about.
    ui.apply_event(Event::VideoDevices(gacast_core::VideoSettings {
        cameras: vec!["A".into(), "B".into()],
        camera: None,
    }));
    ui.dispatch(Command::SelectCamera("A".into()));
    ui.dispatch(Command::StartQrScan(QrPurpose::Verification));
    app.wait_for("the scanner shows A", |s| {
        s.handle
            .video_frames()
            .scanner()
            .is_some_and(|slot| shows(&slot, RED))
    });
    ui.dispatch(Command::SelectCamera("B".into()));
    app.wait_for("the scanner shows B", |s| {
        s.handle
            .video_frames()
            .scanner()
            .is_some_and(|slot| shows(&slot, BLUE))
    });
    assert_eq!(ui.with_state(|s| s.qr_scan), Some(QrPurpose::Verification));
}

/// A start followed at once by a stop leaves nothing open, however the tasks are scheduled.
#[test]
fn a_start_and_stop_back_to_back_leave_no_scanner() {
    let _serial = serial();
    let (release, gate) = std::sync::mpsc::channel();
    let (opened_tx, opened) = std::sync::mpsc::channel();
    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let video: Arc<dyn VideoBackend> = Arc::new(PlatformVideo::new(
        GatedCamera {
            gate: Mutex::new(gate),
            opened: opened_tx,
            dropped: dropped.clone(),
        },
        SyntheticScreen::new(BLUE),
    ));
    let dir = tempfile::tempdir().unwrap();
    let mut app = open_with_media(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        None,
        None,
        Some(video),
    );
    let ui = app.handle.ui().clone();
    ui.apply_event(Event::VerificationChanged(Some(flow(
        VerificationPhase::Ready,
    ))));
    ui.dispatch(Command::StartQrScan(QrPurpose::Verification));
    ui.dispatch(Command::StopQrScan);
    let seen = std::cell::Cell::new(false);
    app.wait_for("the camera is asked to open", |_| {
        seen.set(seen.get() || opened.try_recv().is_ok());
        seen.get()
    });
    release.send(()).unwrap();
    app.wait_for("the source is dropped", |_| {
        dropped.load(std::sync::atomic::Ordering::SeqCst)
    });
    assert!(app.handle.video_frames().scanner().is_none());
}

/// A code in front of the camera, while the screen shows a running link flow, still starts the
/// new flow.
#[test]
fn a_scanned_code_replaces_a_running_link_flow() {
    let _serial = serial();
    let payload: Vec<u8> = b"MATRIX\x02\x00\xff\xfe\x80 link".to_vec();
    let frame = qr::render(&payload, 6).expect("a code that fits");
    let video: Arc<dyn VideoBackend> = Arc::new(PlatformVideo::new(
        CodeCamera(frame),
        SyntheticScreen::new(BLUE),
    ));
    let dir = tempfile::tempdir().unwrap();
    let mut app = open_with_media(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        None,
        None,
        Some(video),
    );
    let ui = app.handle.ui().clone();
    ui.apply_event(Event::SignedIn(gacast_core::Account {
        id: gacast_core::AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: gacast_core::Protection::Passphrase,
        sign_in: gacast_core::SignIn::Password,
    }));
    ui.dispatch(Command::LinkDevice { flow: 0 });
    let first = ui.with_state(|s| s.link_flow).expect("a running flow");
    ui.dispatch(Command::StartQrScan(QrPurpose::LinkDevice));
    // The flow can start and fail again between two polls (nothing is signed in for real), and
    // a failed flow clears `link_flow`. The count of flows started only ever goes up.
    app.wait_for("a newer link flow begins", |s| {
        s.handle.ui().with_state(|st| st.last_flow()) > first
    });
    // The scan was handed over: the camera is closed.
    app.wait_for("the scanner closes", |s| {
        s.handle.video_frames().scanner().is_none()
    });
}

/// The camera preview of Profile opens the chosen camera when asked, shows what it sees to the
/// UI through the same slots as every other picture, and a stop releases the camera.
#[test]
fn the_camera_preview_shows_pictures_until_it_is_stopped() {
    use gacast_core::{Account, AccountId, Protection};
    use gacast_ui::{PictureSpot, Pictures};

    let _serial = serial();
    let video: Arc<dyn VideoBackend> = Arc::new(PlatformVideo::new(
        SyntheticCamera::new(RED),
        SyntheticScreen::new(BLUE),
    ));
    let dir = tempfile::tempdir().unwrap();
    let mut app = open_with_media(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        None,
        None,
        Some(video),
    );
    let ui = app.handle.ui().clone();
    ui.apply_event(Event::SignedIn(Account {
        id: AccountId::new("@alice:example.test").unwrap(),
        homeserver: "http://example.test".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: gacast_core::SignIn::Password,
    }));
    // The preview belongs to Profile and ends when it closes.
    ui.select_settings_tab(gacast_ui::SettingsTab::Audio);
    ui.dispatch(Command::OpenProfile);
    let frames = app.handle.video_frames();
    assert!(frames.preview().is_none());
    assert_eq!(frames.revision(&PictureSpot::Preview), 0);

    ui.dispatch(Command::PreviewCamera(true));
    app.wait_for("the preview's picture", |s| {
        s.handle
            .video_frames()
            .preview()
            .is_some_and(|slot| slot.revision() > 0)
    });
    // The UI reads the same bytes the capture thread made: the picture is the red pattern.
    let picture = frames.picture(&PictureSpot::Preview).expect("a picture");
    assert!(frames.revision(&PictureSpot::Preview) > 0);
    assert_eq!(
        picture.pixels.len(),
        picture.width as usize * picture.height as usize * 4
    );
    assert!(picture.pixels.chunks_exact(4).any(|px| px == RED));
    ui.dispatch(Command::PreviewCamera(false));
    app.wait_for("the preview closes", |s| {
        s.handle.video_frames().preview().is_none()
    });
    assert!(!ui.with_state(|s| s.camera_preview));
}

/// A preview whose camera is refused ends and says why, without touching the call camera.
#[test]
fn a_preview_whose_camera_is_refused_ends_and_says_so() {
    use gacast_core::{Account, AccountId, Protection};

    let _serial = serial();
    let video: Arc<dyn VideoBackend> = Arc::new(PlatformVideo::new(
        SyntheticCamera::denied(),
        SyntheticScreen::new(BLUE),
    ));
    let dir = tempfile::tempdir().unwrap();
    let mut app = open_with_media(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        None,
        None,
        Some(video),
    );
    let ui = app.handle.ui().clone();
    ui.apply_event(Event::SignedIn(Account {
        id: AccountId::new("@alice:example.test").unwrap(),
        homeserver: "http://example.test".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: gacast_core::SignIn::Password,
    }));
    ui.select_settings_tab(gacast_ui::SettingsTab::Audio);
    ui.dispatch(Command::OpenProfile);
    ui.dispatch(Command::PreviewCamera(true));
    app.wait_for("the preview ends", |s| {
        s.handle.ui().with_state(|st| !st.camera_preview)
    });
    assert_eq!(
        ui.with_state(|s| s.error_of(PendingOp::CameraPreview).cloned()),
        Some(refused())
    );
    assert!(app.handle.video_frames().preview().is_none());
}

/// A camera that counts how often it was listed and opened, and how many of its sources live.
#[derive(Default)]
struct Counts {
    lists: std::sync::atomic::AtomicUsize,
    opens: std::sync::atomic::AtomicUsize,
    live: std::sync::atomic::AtomicUsize,
}

impl Counts {
    fn opens(&self) -> usize {
        self.opens.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn live(&self) -> usize {
        self.live.load(std::sync::atomic::Ordering::SeqCst)
    }
}

struct Counting(Arc<Counts>);

struct CountedSource {
    inner: gacast_media::PatternSource,
    counts: Arc<Counts>,
}

impl VideoSource for CountedSource {
    fn poll(&mut self) -> Option<VideoFrame> {
        self.inner.poll()
    }
}

impl Drop for CountedSource {
    fn drop(&mut self) {
        self.counts
            .live
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

impl CameraBackend for Counting {
    fn list(&self) -> Vec<CameraInfo> {
        self.0
            .lists
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        vec![CameraInfo {
            id: "counted".into(),
            name: "Counted".into(),
        }]
    }

    fn open(&self, _id: &str) -> Result<Box<dyn VideoSource>, CaptureError> {
        self.0
            .opens
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.0
            .live
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(Box::new(CountedSource {
            inner: gacast_media::PatternSource::new(RED, (64, 64), 60),
            counts: self.0.clone(),
        }))
    }
}

fn counting_video() -> (Arc<Counts>, Arc<dyn VideoBackend>) {
    let counts = Arc::new(Counts::default());
    let video: Arc<dyn VideoBackend> = Arc::new(PlatformVideo::new(
        Counting(counts.clone()),
        SyntheticScreen::new(BLUE),
    ));
    (counts, video)
}

/// The preview and the scanner read one open camera, and the device closes with the last
/// reader. Opening it twice is what the OS refuses on some machines.
#[test]
fn the_preview_and_the_scanner_share_one_open_camera() {
    use gacast_core::{Account, AccountId, Protection};

    let _serial = serial();
    let (counts, video) = counting_video();
    let dir = tempfile::tempdir().unwrap();
    let mut app = open_with_media(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        None,
        None,
        Some(video),
    );
    let ui = app.handle.ui().clone();
    ui.apply_event(Event::SignedIn(Account {
        id: AccountId::new("@alice:example.test").unwrap(),
        homeserver: "http://example.test".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: gacast_core::SignIn::Password,
    }));
    ui.apply_event(Event::VerificationChanged(Some(flow(
        VerificationPhase::Ready,
    ))));
    ui.select_settings_tab(gacast_ui::SettingsTab::Audio);
    ui.dispatch(Command::OpenProfile);
    ui.dispatch(Command::PreviewCamera(true));
    ui.dispatch(Command::StartQrScan(QrPurpose::Verification));
    app.wait_for("both pictures", |s| {
        let frames = s.handle.video_frames();
        frames.preview().is_some_and(|p| p.revision() > 0)
            && frames.scanner().is_some_and(|p| p.revision() > 0)
    });
    assert_eq!(counts.opens(), 1, "the camera was opened twice");
    // The preview stops: the scanner still has its picture, from the same open camera.
    ui.dispatch(Command::PreviewCamera(false));
    app.wait_for("the preview closes", |s| {
        s.handle.video_frames().preview().is_none()
    });
    let seen = app.handle.video_frames().scanner().unwrap().revision();
    app.wait_for("the scanner goes on", |s| {
        s.handle
            .video_frames()
            .scanner()
            .is_some_and(|p| p.revision() > seen)
    });
    assert_eq!((counts.opens(), counts.live()), (1, 1));
    // The last reader goes: the device is released.
    ui.dispatch(Command::StopQrScan);
    app.wait_for("the camera is released", |_| counts.live() == 0);
    // A new reader opens it again.
    ui.dispatch(Command::PreviewCamera(true));
    app.wait_for("the preview again", |s| {
        s.handle.video_frames().preview().is_some()
    });
    app.wait_for("the second open", |_| counts.opens() == 2);
}

/// Alice turns her camera on while the call is still connecting, then opens the preview and a
/// scan. The call, the preview and the scanner all read one open camera.
fn the_call_camera_the_preview_and_the_scanner_open_the_camera_once(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::rtc_server(server)))
        .unwrap();
    let (counts, video) = counting_video();
    let mut alice = person(&rt, &tb, server, "alice", Some(video));
    let mut bob = person(&rt, &tb, server, "bob", None);
    let room = dm_and_call_server(&mut alice, &mut bob, &tb);
    // The click comes before the call is up: the join asks for the camera again once it is.
    alice.send(Command::JoinCall { room: room.clone() });
    alice.send(Command::SetCamera(true));
    bob.send(Command::JoinCall { room: room.clone() });
    until(&mut alice, &mut bob, "alice's camera is on", |a, b| {
        connected(a, &room, 1)
            && connected(b, &room, 1)
            && a.app
                .handle
                .video_frames()
                .own(VideoKind::Camera)
                .is_some_and(|s| s.revision() > 0)
    });
    alice
        .app
        .handle
        .ui()
        .select_settings_tab(gacast_ui::SettingsTab::Audio);
    alice.send(Command::OpenProfile);
    alice.send(Command::PreviewCamera(true));
    alice
        .app
        .handle
        .ui()
        .apply_event(Event::VerificationChanged(Some(flow(
            VerificationPhase::Ready,
        ))));
    alice.send(Command::StartQrScan(QrPurpose::Verification));
    until(&mut alice, &mut bob, "preview and scanner", |a, _| {
        let frames = a.app.handle.video_frames();
        frames.preview().is_some_and(|p| p.revision() > 0)
            && frames.scanner().is_some_and(|p| p.revision() > 0)
    });
    assert_eq!(counts.opens(), 1, "the camera was opened more than once");
    assert_eq!(counts.live(), 1);
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(the_call_camera_the_preview_and_the_scanner_open_the_camera_once);

/// Adding a second account shows the sign-in screen with an account still signed in. The QR
/// scanner for the login must open there.
#[test]
fn the_login_scanner_opens_while_a_second_account_is_added() {
    use gacast_core::{Account, AccountId, LoginMethod, Protection};

    let _serial = serial();
    let (counts, video) = counting_video();
    let dir = tempfile::tempdir().unwrap();
    let mut app = open_with_media(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        None,
        None,
        Some(video),
    );
    let ui = app.handle.ui().clone();
    ui.apply_event(Event::SignedIn(Account {
        id: AccountId::new("@alice:example.test").unwrap(),
        homeserver: "http://example.test".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: gacast_core::SignIn::Password,
    }));
    // The same steps as "Add account": discover the new server, then choose how to sign in.
    ui.dispatch(Command::DiscoverServer {
        server: "127.0.0.1:1".into(),
    });
    ui.apply_event(Event::ServerDiscovered {
        server: "127.0.0.1:1".into(),
        methods: vec![LoginMethod::Password],
    });
    assert!(ui.with_state(|s| s.active_account.is_some() && s.login_methods.is_some()));
    ui.dispatch(Command::StartQrScan(QrPurpose::Login));
    assert_eq!(ui.with_state(|s| s.qr_scan), Some(QrPurpose::Login));
    app.wait_for("the scanner's picture", |s| {
        s.handle
            .video_frames()
            .scanner()
            .is_some_and(|slot| slot.revision() > 0)
    });
    assert_eq!(counts.opens(), 1);
}
