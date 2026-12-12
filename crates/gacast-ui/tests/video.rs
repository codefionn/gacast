//! Camera, screen sharing and the QR scanner through the simulator.

mod common;

use std::cell::Cell;
use std::rc::Rc;

use common::{button_names, click, flatten, mentions, open_tab, serial, settle, start};
use gacast_core::{
    CallParticipant, Command, Core, Event, PendingOp, QrPhase, QrPurpose, Selection,
    VerificationPhase,
};
use gacast_ui::fixtures::{self, StillPictures};
use gacast_ui::names::{calls, composer as composer_names, trust, video};
use gacast_ui::{Picture, PictureSpot, Pictures, RecordingSink, Ui};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

fn bob_room() -> gacast_core::RoomId {
    fixtures::room_id("dm-bob")
}

/// Starts over `core` with `pictures`, and opens the DM with Bob.
fn start_with(core: Core, pictures: impl Pictures + 'static) -> (Ui, Simulator, RecordingSink) {
    let sink = RecordingSink::new();
    let ui = Ui::new(core, sink.clone());
    ui.set_language(gacast_ui::Language::En, None);
    ui.set_pictures(pictures);
    ui.set_clipboard(gacast_ui::MemoryClipboard::new());
    let mut sim = Simulator::new(ui.mount(common::WIDTH, common::HEIGHT, 1.0));
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

fn open_bob(ui: &Ui, sim: &mut Simulator) {
    click(ui, sim, Role::Button, "Bob");
}

fn has_button(sim: &Simulator, name: &str) -> bool {
    button_names(sim).iter().any(|n| n == name)
}

fn has_radio(sim: &Simulator, name: &str) -> bool {
    sim.find(Role::Radio, Some(name)).is_ok()
}

fn has_image(sim: &Simulator, name: &str) -> bool {
    sim.find(Role::Image, Some(name)).is_ok()
}

/// Whether the image draws pixels.
fn draws(sim: &Simulator, name: &str) -> bool {
    let id = sim.find(Role::Image, Some(name)).expect("the image");
    sim.app().scene().paint(id).is_some_and(|p| {
        p.primitives
            .iter()
            .any(|p| matches!(p, schnellui::scene::Primitive::ImageQuad { .. }))
    })
}

fn call_core() -> Core {
    fixtures::signed_in_in_call()
}

fn person(local: &str, name: &str, camera: bool, screen: bool) -> CallParticipant {
    fixtures::presenter(local, name, (false, false), (camera, screen))
}

fn participants(ui: &Ui, list: Vec<CallParticipant>) {
    ui.apply_event(Event::CallParticipants {
        room: bob_room(),
        participants: list,
    });
}

// ---- the call bar ----

#[test]
fn the_camera_button_toggles_and_follows_the_click_at_once() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(call_core());
    open_bob(&ui, &mut sim);
    assert!(has_button(&sim, video::CAMERA_ON));
    assert!(!has_button(&sim, video::CAMERA_OFF));
    sink.clear();

    click(&ui, &mut sim, Role::Button, video::CAMERA_ON);
    assert_eq!(sink.commands(), vec![Command::SetCamera(true)]);
    // Core flips the button in the same frame, before the media layer answers.
    assert!(has_button(&sim, video::CAMERA_OFF));
    assert!(!has_button(&sim, video::CAMERA_ON));
    // Our own preview tile shows, mirrored, named.
    assert!(has_image(&sim, video::OWN_CAMERA));

    click(&ui, &mut sim, Role::Button, video::CAMERA_OFF);
    assert_eq!(
        sink.commands(),
        vec![Command::SetCamera(true), Command::SetCamera(false)]
    );
    assert!(has_button(&sim, video::CAMERA_ON));
    assert!(!has_image(&sim, video::OWN_CAMERA));
}

#[test]
fn a_camera_that_will_not_open_turns_the_button_back_and_says_why() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(call_core());
    open_bob(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, video::CAMERA_ON);
    ui.apply_event(Event::OpFinished {
        op: PendingOp::Camera,
        error: Some(common::raw("Camera access was refused")),
    });
    settle(&ui, &mut sim);
    assert!(has_button(&sim, video::CAMERA_ON));
    assert!(mentions(&sim, "Camera access was refused"));
}

#[test]
fn sharing_without_a_picker_starts_at_once_and_stop_ends_it() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(call_core());
    open_bob(&ui, &mut sim);
    sink.clear();
    click(&ui, &mut sim, Role::Button, video::SHARE);
    // The OS asks by itself: no picker, one command with no choice.
    assert_eq!(sink.commands(), vec![Command::StartScreenShare(None)]);
    assert!(
        sim.find(Role::Dialog, Some(video::PICKER_TITLE)).is_err(),
        "a picker opened on a platform with its own"
    );
    // The capture started.
    ui.apply_event(Event::OpFinished {
        op: PendingOp::ScreenShare,
        error: None,
    });
    settle(&ui, &mut sim);
    assert!(has_button(&sim, video::STOP_SHARE));
    assert!(!has_button(&sim, video::SHARE));
    sink.clear();

    click(&ui, &mut sim, Role::Button, video::STOP_SHARE);
    assert_eq!(sink.commands(), vec![Command::StopScreenShare]);
    assert!(has_button(&sim, video::SHARE));
}

#[test]
fn sharing_with_a_picker_lists_the_sources_and_sends_the_choice() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(call_core());
    open_bob(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, video::SHARE);
    ui.apply_event(Event::ScreenSources(Some(fixtures::screen_sources())));
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Dialog, Some(video::PICKER_TITLE)).is_ok());
    sink.clear();

    click(
        &ui,
        &mut sim,
        Role::Button,
        &video::share_source("Terminal window"),
    );
    // A card only chooses. Share sends the choice.
    assert!(sink.commands().is_empty());
    click(&ui, &mut sim, Role::Button, video::PICKER_SHARE);
    assert_eq!(
        sink.commands(),
        vec![Command::StartScreenShare(Some(
            gacast_core::ScreenSourceId("window-7".to_owned())
        ))]
    );
    // The picker closes with the choice.
    assert!(sim.find(Role::Dialog, Some(video::PICKER_TITLE)).is_err());
}

#[test]
fn cancelling_the_picker_closes_it_and_shares_nothing() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(call_core());
    open_bob(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, video::SHARE);
    ui.apply_event(Event::ScreenSources(Some(fixtures::screen_sources())));
    settle(&ui, &mut sim);
    sink.clear();
    click(&ui, &mut sim, Role::Button, video::PICKER_CANCEL);
    assert!(sim.find(Role::Dialog, Some(video::PICKER_TITLE)).is_err());
    assert!(
        !sink
            .commands()
            .iter()
            .any(|c| matches!(c, Command::StartScreenShare(_)))
    );
    assert!(has_button(&sim, video::SHARE));
}

#[test]
fn a_share_that_ends_on_its_own_says_so_and_offers_sharing_again() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(call_core());
    open_bob(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, video::SHARE);
    ui.apply_event(Event::ScreenShareEnded(common::raw(
        "Screen sharing was cancelled",
    )));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Screen sharing was cancelled"));
    assert!(has_button(&sim, video::SHARE));
    assert!(
        !has_button(&sim, video::STOP_SHARE),
        "Stop sharing stays after the share ended"
    );
}

// ---- tiles ----

#[test]
fn tiles_appear_and_drop_as_people_turn_video_on_and_off() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start_with(call_core(), StillPictures::call());
    open_bob(&ui, &mut sim);
    // A voice call has the participant rows and no tiles.
    assert!(!has_image(&sim, &video::camera_tile("Bob")));
    assert!(mentions(&sim, "Call participants"));

    participants(
        &ui,
        vec![
            person("alice", "Alice", false, false),
            person("bob", "Bob", true, false),
            person("carol", "Carol", false, false),
        ],
    );
    settle(&ui, &mut sim);
    assert!(has_image(&sim, &video::camera_tile("Bob")));
    assert!(draws(&sim, &video::camera_tile("Bob")));
    // Carol's camera is off: no picture, her name still has a tile.
    assert!(!has_image(&sim, &video::camera_tile("Carol")));
    assert!(mentions(&sim, "Carol"));
    // Nobody shares a screen.
    assert!(!has_image(&sim, &video::screen_tile("Bob")));

    participants(
        &ui,
        vec![
            person("alice", "Alice", false, false),
            person("bob", "Bob", true, true),
            person("carol", "Carol", true, false),
        ],
    );
    settle(&ui, &mut sim);
    assert!(has_image(&sim, &video::screen_tile("Bob")));
    assert!(has_image(&sim, &video::camera_tile("Carol")));

    // Bob stops his share and his camera.
    participants(
        &ui,
        vec![
            person("alice", "Alice", false, false),
            person("bob", "Bob", false, false),
            person("carol", "Carol", true, false),
        ],
    );
    settle(&ui, &mut sim);
    assert!(!has_image(&sim, &video::screen_tile("Bob")));
    assert!(!has_image(&sim, &video::camera_tile("Bob")));
    assert!(has_image(&sim, &video::camera_tile("Carol")));

    // Nobody shows anything any more: the participant rows are back.
    participants(
        &ui,
        vec![
            person("alice", "Alice", false, false),
            person("bob", "Bob", false, false),
            person("carol", "Carol", false, false),
        ],
    );
    settle(&ui, &mut sim);
    assert!(!has_image(&sim, &video::camera_tile("Carol")));
    assert!(mentions(&sim, "Call participants"));
}

#[test]
fn the_screen_share_is_the_large_first_tile_and_tiles_say_who_speaks_and_is_muted() {
    let _guard = serial();
    let (ui, mut sim, _sink) =
        start_with(fixtures::signed_in_in_video_call(), StillPictures::call());
    open_bob(&ui, &mut sim);
    let rect = |name: &str| {
        let id = sim.find(Role::Image, Some(name)).expect("the tile");
        sim.app().scene().layout(id).expect("a layout").rect
    };
    let screen = rect(&video::screen_tile("Bob"));
    let camera = rect(&video::camera_tile("Carol"));
    assert!(screen.width > camera.width && screen.height > camera.height);
    // People stand under the screen or beside it, whichever gives them bigger tiles: either
    // way the screen comes first in reading order.
    assert!(
        screen.y < camera.y || (screen.y <= camera.y && screen.x < camera.x),
        "the screen comes first"
    );
    // Alice's own entry is her preview, not a remote tile.
    assert!(has_image(&sim, video::OWN_CAMERA));
    assert!(!has_image(&sim, &video::camera_tile("Alice")));
    assert!(mentions(&sim, "Speaking"));
    assert!(mentions(&sim, "Muted"));
}

/// Alice shares her screen and has no camera on: the grid still shows, with her own avatar tile
/// and the note that the share runs.
#[test]
fn sharing_without_a_camera_still_shows_the_grid_with_our_own_tile() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start_with(call_core(), StillPictures::call());
    open_bob(&ui, &mut sim);
    assert!(!mentions(&sim, video::SHARING_NOW));
    assert!(mentions(&sim, "Call participants"));
    click(&ui, &mut sim, Role::Button, video::SHARE);
    ui.apply_event(Event::OpFinished {
        op: PendingOp::ScreenShare,
        error: None,
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, video::SHARING_NOW));
    assert!(!has_image(&sim, video::OWN_CAMERA));
    // Her avatar tile is there, named, though her camera is off.
    assert!(mentions(&sim, "Alice"));
    assert!(mentions(&sim, "Bob"));
}

/// Our other device is a participant like any other: it gets a tile, and our own device does
/// not get a second one.
#[test]
fn our_second_device_gets_a_tile_and_our_own_device_only_one() {
    let _guard = serial();
    let pictures = StillPictures::call().with(
        PictureSpot::Participant {
            user: fixtures::user_id("alice").as_str().to_owned(),
            device: "PHONE".to_owned(),
            kind: gacast_ui::PictureKind::Camera,
        },
        fixtures::swatch(320, 180, [200, 60, 60]),
    );
    let (ui, mut sim, _sink) = start_with(fixtures::signed_in_in_video_call(), pictures);
    ui.apply_event(Event::SessionsChanged(vec![gacast_core::Session {
        device_id: "DEVICE".to_owned(),
        display_name: None,
        this_session: true,
        verified: true,
        last_seen_ts: None,
    }]));
    let phone = CallParticipant {
        device: "PHONE".to_owned(),
        ..person("alice", "Alice", true, false)
    };
    participants(
        &ui,
        vec![
            person("alice", "Alice", false, false),
            phone,
            person("bob", "Bob", true, false),
        ],
    );
    open_bob(&ui, &mut sim);
    // Her phone's camera is a tile, and this device's own tile is the mirrored preview.
    assert!(draws(&sim, &video::camera_tile("Alice")));
    assert!(has_image(&sim, video::OWN_CAMERA));
    // With the camera off, our own device shows an avatar tile and no picture of its own.
    click(&ui, &mut sim, Role::Button, video::CAMERA_OFF);
    assert!(!has_image(&sim, video::OWN_CAMERA));
    assert!(has_image(&sim, &video::camera_tile("Alice")));
    assert!(mentions(&sim, "Alice"));
}

/// A name wider than a tile ends in an ellipsis. It never spreads the grid.
#[test]
fn a_long_name_stays_inside_its_tile() {
    use gacast_ui::theme::size;
    let _guard = serial();
    let name = "Bartholomew Montgomery-Featherstonehaugh the Third of Westmoreland";
    let (ui, mut sim, _sink) = start_with(call_core(), StillPictures::call());
    open_bob(&ui, &mut sim);
    participants(
        &ui,
        vec![
            person("alice", "Alice", false, false),
            person("bob", "Bob", true, false),
            person("carol", name, false, false),
        ],
    );
    settle(&ui, &mut sim);
    let caption = |label: &str| {
        let id = sim.find(Role::Label, Some(label)).expect("the caption");
        sim.app().scene().layout(id).expect("a layout").rect
    };
    let long = caption(name);
    assert!(long.width <= size::tile_w(), "{long:?}");
    // Three tiles stand in one row at their own width, so the long name did not spread them.
    let first = caption("Alice (you)");
    assert!(
        long.x - first.x <= 2.0 * (size::tile_w() + 20.0),
        "{first:?} {long:?}"
    );
}

#[test]
fn a_tile_redraws_only_when_its_picture_is_new() {
    let _guard = serial();

    /// One picture whose revision the test moves. Counts how often the view reads it.
    struct Counting {
        revision: Rc<Cell<u64>>,
        reads: Rc<Cell<u32>>,
    }

    impl Pictures for Counting {
        fn revision(&self, _: &PictureSpot) -> u64 {
            self.revision.get()
        }

        fn picture(&self, _: &PictureSpot) -> Option<Picture> {
            self.reads.set(self.reads.get() + 1);
            Some(fixtures::swatch(64, 36, [10, 20, 30]))
        }
    }

    let (revision, reads) = (Rc::new(Cell::new(1)), Rc::new(Cell::new(0)));
    let (ui, mut sim, _sink) = start_with(
        fixtures::signed_in_in_video_call(),
        Counting {
            revision: revision.clone(),
            reads: reads.clone(),
        },
    );
    open_bob(&ui, &mut sim);
    let after_build = reads.get();
    assert!(after_build >= 1, "the tiles read their first picture");
    // Many frames with no new picture read nothing: the copy happens only for a new frame.
    for _ in 0..20 {
        sim.frame();
    }
    assert_eq!(reads.get(), after_build);
    // A new picture is read once per tile that shows it.
    revision.set(2);
    sim.frame();
    let tiles = 4;
    assert_eq!(reads.get(), after_build + tiles);
    for _ in 0..5 {
        sim.frame();
    }
    assert_eq!(reads.get(), after_build + tiles);
}

#[test]
fn the_host_asks_for_frames_only_while_video_shows() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start_with(call_core(), StillPictures::call());
    open_bob(&ui, &mut sim);
    assert!(!ui.shows_video());
    click(&ui, &mut sim, Role::Button, video::CAMERA_ON);
    assert!(ui.shows_video());
    click(&ui, &mut sim, Role::Button, video::CAMERA_OFF);
    assert!(!ui.shows_video());
}

// ---- Profile ----

#[test]
fn the_camera_picker_selects_and_the_preview_follows_the_toggle() {
    let _guard = serial();
    let (ui, mut sim, sink) =
        start_with(fixtures::signed_in_with_video(), StillPictures::preview());
    open_tab(&ui, &mut sim, gacast_ui::SettingsTab::Audio);
    assert!(mentions(&sim, gacast_ui::names::calls::PAGE));
    // The camera is a dropdown like the microphone, closed until asked.
    let camera = gacast_ui::names::calls::CAMERA;
    assert!(sim.find(Role::ComboBox, Some(camera)).is_ok());
    assert!(!has_radio(&sim, &video::camera("Integrated Camera")));
    assert!(
        !has_image(&sim, video::PREVIEW),
        "the camera is off until asked"
    );
    sink.clear();

    click(&ui, &mut sim, Role::ComboBox, camera);
    click(&ui, &mut sim, Role::ListBoxOption, "USB Webcam");
    assert_eq!(
        sink.commands(),
        vec![Command::SelectCamera("USB Webcam".to_owned())]
    );
    sink.clear();

    click(&ui, &mut sim, Role::Button, video::SHOW_PREVIEW);
    assert_eq!(sink.commands(), vec![Command::PreviewCamera(true)]);
    assert!(has_image(&sim, video::PREVIEW));
    assert!(draws(&sim, video::PREVIEW));
    assert!(has_button(&sim, video::HIDE_PREVIEW));

    // Leaving Profile ends the preview.
    sink.clear();
    click(&ui, &mut sim, Role::Button, "Direct messages");
    assert_eq!(sink.commands().last(), Some(&Command::PreviewCamera(false)));
    assert!(!ui.with_state(|s| s.camera_preview));
}

#[test]
fn leaving_the_audio_tab_ends_the_preview() {
    let _guard = serial();
    let (ui, mut sim, sink) =
        start_with(fixtures::signed_in_with_video(), StillPictures::preview());
    open_tab(&ui, &mut sim, gacast_ui::SettingsTab::Audio);
    click(&ui, &mut sim, Role::Button, video::SHOW_PREVIEW);
    assert!(ui.with_state(|s| s.camera_preview));
    sink.clear();
    click(&ui, &mut sim, Role::Tab, "Account");
    assert_eq!(sink.commands().last(), Some(&Command::PreviewCamera(false)));
    assert!(!ui.with_state(|s| s.camera_preview));
}

#[test]
fn a_preview_that_fails_says_why() {
    let _guard = serial();
    let (ui, mut sim, _sink) =
        start_with(fixtures::signed_in_with_video(), StillPictures::preview());
    open_tab(&ui, &mut sim, gacast_ui::SettingsTab::Audio);
    click(&ui, &mut sim, Role::Button, video::SHOW_PREVIEW);
    ui.apply_event(Event::OpFinished {
        op: PendingOp::CameraPreview,
        error: Some(common::raw("Camera access was refused")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Camera access was refused"));
}

// ---- verification by QR ----

fn qr_flow(
    incoming: bool,
    phase: VerificationPhase,
    pictures: StillPictures,
) -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start_with(fixtures::signed_in_verifying(), pictures);
    // The flow runs in the docked panel, which a Verify button or Accept opens first.
    if incoming {
        ui.apply_event(Event::VerificationChanged(Some(fixtures::self_flow(
            true,
            VerificationPhase::Requested,
        ))));
        ui.dispatch(Command::AcceptVerification);
    } else {
        ui.dispatch(Command::RequestSelfVerification);
    }
    ui.apply_event(Event::VerificationChanged(Some(fixtures::self_flow(
        incoming, phase,
    ))));
    sink.clear();
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

fn shown() -> VerificationPhase {
    VerificationPhase::QrShown {
        payload: fixtures::verification_payload(),
    }
}

#[test]
fn show_qr_code_puts_our_code_on_screen_without_its_bytes() {
    let _guard = serial();
    let (ui, mut sim, sink) = qr_flow(false, shown(), StillPictures::default());
    assert!(has_button(&sim, trust::SHOW_QR));
    assert!(!has_image(&sim, trust::QR_CODE));
    assert!(sink.commands().is_empty());

    click(&ui, &mut sim, Role::Button, trust::SHOW_QR);
    assert!(has_image(&sim, trust::QR_CODE));
    assert!(draws(&sim, trust::QR_CODE));
    assert!(mentions(&sim, trust::SCAN_THIS));
    // Showing the code is local: no command, and no node carries the bytes.
    assert!(sink.commands().is_empty());
    assert!(!mentions(&sim, "MATRIX"));
    let image = flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "image" && n.name.as_deref() == Some(trust::QR_CODE))
        .map(|n| n.value.clone());
    assert_eq!(image, Some(None));

    // Back to the choice of methods.
    click(&ui, &mut sim, Role::Button, trust::OTHER_WAYS);
    assert!(!has_image(&sim, trust::QR_CODE));
    assert!(has_button(&sim, trust::COMPARE_EMOJI));
}

#[test]
fn the_code_goes_when_the_flow_moves_on() {
    let _guard = serial();
    let (ui, mut sim, _sink) = qr_flow(false, shown(), StillPictures::default());
    click(&ui, &mut sim, Role::Button, trust::SHOW_QR);
    assert!(has_image(&sim, trust::QR_CODE));
    ui.apply_event(Event::VerificationChanged(Some(fixtures::self_flow(
        false,
        VerificationPhase::QrScannedByOther,
    ))));
    settle(&ui, &mut sim);
    assert!(!has_image(&sim, trust::QR_CODE));
    // The next flow starts at the choice again.
    ui.apply_event(Event::VerificationChanged(Some(fixtures::self_flow(
        false,
        shown(),
    ))));
    settle(&ui, &mut sim);
    assert!(!has_image(&sim, trust::QR_CODE));
    assert!(has_button(&sim, trust::SHOW_QR));
}

#[test]
fn scan_their_code_opens_the_camera_view_and_stop_closes_it() {
    let _guard = serial();
    let payload = fixtures::verification_payload();
    let (ui, mut sim, sink) = qr_flow(false, shown(), StillPictures::scanning(&payload));
    click(&ui, &mut sim, Role::Button, trust::SCAN_THEIRS);
    assert_eq!(
        sink.commands(),
        vec![Command::StartQrScan(QrPurpose::Verification)]
    );
    assert!(has_image(&sim, video::SCAN_VIEW));
    assert!(draws(&sim, video::SCAN_VIEW));
    // The cameras to pick from are on the view.
    assert!(has_radio(&sim, &video::camera("USB Webcam")));
    sink.clear();
    click(&ui, &mut sim, Role::Radio, &video::camera("USB Webcam"));
    assert_eq!(
        sink.commands(),
        vec![Command::SelectCamera("USB Webcam".to_owned())]
    );
    sink.clear();

    click(&ui, &mut sim, Role::Button, trust::STOP_SCANNING);
    assert_eq!(sink.commands(), vec![Command::StopQrScan]);
    assert!(!has_image(&sim, video::SCAN_VIEW));
    assert!(has_button(&sim, trust::SCAN_THEIRS));
}

#[test]
fn a_refused_code_and_a_camera_that_fails_show_on_the_scan_view() {
    let _guard = serial();
    let (ui, mut sim, _sink) = qr_flow(false, shown(), StillPictures::default());
    click(&ui, &mut sim, Role::Button, trust::SCAN_THEIRS);
    ui.apply_event(Event::OpFinished {
        op: PendingOp::ScanVerificationQr,
        error: Some(common::raw(
            "That code is not a verification code for this request",
        )),
    });
    ui.apply_event(Event::OpFinished {
        op: PendingOp::QrScan,
        error: Some(common::raw("Camera access was refused")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(
        &sim,
        "That code is not a verification code for this request"
    ));
    assert!(mentions(&sim, "Camera access was refused"));
}

#[test]
fn the_other_side_scanning_asks_confirm_or_deny() {
    let _guard = serial();
    let (ui, mut sim, sink) = qr_flow(
        false,
        VerificationPhase::QrScannedByOther,
        StillPictures::default(),
    );
    assert!(mentions(
        &sim,
        "The other device scanned your code. Does the other device show a green checkmark?"
    ));
    click(&ui, &mut sim, Role::Button, trust::CONFIRM_SCAN);
    assert_eq!(sink.commands(), vec![Command::ConfirmQrScanned]);
    // Core shows the wait in the same frame.
    assert!(mentions(&sim, "Waiting for"));

    let (ui, mut sim, sink) = qr_flow(
        false,
        VerificationPhase::QrScannedByOther,
        StillPictures::default(),
    );
    click(&ui, &mut sim, Role::Button, trust::DENY_SCAN);
    assert_eq!(sink.commands(), vec![Command::DenyQrScanned]);
}

// ---- sign-in and linking ----

#[test]
fn qr_sign_in_scans_their_code_with_the_same_camera_view() {
    let _guard = serial();
    let sink = RecordingSink::new();
    let ui = Ui::new(Core::new(), sink.clone());
    ui.set_language(gacast_ui::Language::En, None);
    ui.set_pictures(StillPictures::scanning(&fixtures::verification_payload()));
    let mut sim = Simulator::new(ui.mount(common::WIDTH, common::HEIGHT, 1.0));
    settle(&ui, &mut sim);
    ui.dispatch(Command::DiscoverServer {
        server: "https://synapse.test".to_owned(),
    });
    ui.apply_event(Event::ServerDiscovered {
        server: "https://synapse.test".to_owned(),
        methods: vec![gacast_core::LoginMethod::Qr],
    });
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, gacast_ui::names::login::QR);
    ui.apply_event(Event::LoginQrPhase {
        flow: 1,
        phase: QrPhase::ShowingCode {
            qr: fixtures::verification_payload(),
        },
    });
    settle(&ui, &mut sim);
    sink.clear();
    click(
        &ui,
        &mut sim,
        Role::Button,
        gacast_ui::names::login::SCAN_INSTEAD,
    );
    assert_eq!(
        sink.commands(),
        vec![Command::StartQrScan(QrPurpose::Login)]
    );
    assert!(has_image(&sim, video::SCAN_VIEW));
    assert!(!has_image(&sim, gacast_ui::names::login::QR_CODE));
    click(&ui, &mut sim, Role::Button, video::STOP_SCAN);
    assert_eq!(sink.commands().last(), Some(&Command::StopQrScan));
    assert!(has_image(&sim, gacast_ui::names::login::QR_CODE));
}

#[test]
fn linking_a_device_scans_their_code_with_the_same_camera_view() {
    let _guard = serial();
    let (ui, mut sim, sink) = start_with(
        fixtures::signed_in_with_video(),
        StillPictures::scanning(&fixtures::verification_payload()),
    );
    ui.apply_event(Event::SyncModeChanged(gacast_core::SyncMode::Sliding));
    ui.apply_event(Event::QrLoginOffered(true));
    settle(&ui, &mut sim);
    open_tab(&ui, &mut sim, gacast_ui::SettingsTab::Security);
    sink.clear();
    click(&ui, &mut sim, Role::Button, video::SCAN_THEIRS);
    assert_eq!(
        sink.commands(),
        vec![Command::StartQrScan(QrPurpose::LinkDevice)]
    );
    assert!(has_image(&sim, video::SCAN_VIEW));
    click(&ui, &mut sim, Role::Button, video::STOP_SCAN);
    assert!(!has_image(&sim, video::SCAN_VIEW));
    assert!(ui.with_state(|s| s.selection == Selection::Profile));
}

fn rect_of(sim: &Simulator, role: Role, name: &str) -> schnellui::scene::Rect {
    let id = sim
        .find(role, Some(name))
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    sim.app().scene().layout(id).unwrap().rect
}

/// The QR code and the camera view lie inside the panel and the window at every width.
#[test]
fn the_qr_steps_fit_the_docked_panel_at_every_width() {
    let _guard = serial();
    for scan in [false, true] {
        let (ui, mut sim, _sink) = qr_flow(
            false,
            shown(),
            StillPictures::scanning(&fixtures::verification_payload()),
        );
        click(
            &ui,
            &mut sim,
            Role::Button,
            if scan {
                trust::SCAN_THEIRS
            } else {
                trust::SHOW_QR
            },
        );
        for width in [640.0_f32, 720.0, 760.0, 1100.0] {
            sim.resize(width, 700.0);
            settle(&ui, &mut sim);
            let panel = rect_of(&sim, Role::Group, trust::PANEL);
            let (role, name) = if scan {
                (Role::Image, video::SCAN_VIEW)
            } else {
                (Role::Image, trust::QR_CODE)
            };
            let item = rect_of(&sim, role, name);
            let what = format!("{name} at {width}: {item:?} in {panel:?}");
            assert!(item.width > 40.0, "{what}");
            assert!(item.x >= panel.x - 0.5, "{what}");
            assert!(item.x + item.width <= panel.x + panel.width + 0.5, "{what}");
            assert!(item.x + item.width <= width + 0.5, "{what}");
        }
    }
}

// ---- a call stacked over the chat in a small window ----

/// A window of `width` by `height`.
fn sized(ui: &Ui, sim: &mut Simulator, width: f32, height: f32) {
    ui.set_window_size(width, height);
    sim.resize(width, height);
    settle(ui, sim);
}

/// A call with a shared screen in a window too low for a large tile over the people: the card
/// starts folded, and opened it keeps the composer inside the window. The large screen as wide
/// as the card pushed the composer out of the window at 720 by 560.
#[test]
fn a_small_window_keeps_the_composer_inside_it_with_the_call_open() {
    let _guard = serial();
    let (ui, mut sim, _sink) =
        start_with(fixtures::signed_in_in_video_call(), StillPictures::call());
    open_bob(&ui, &mut sim);
    sized(&ui, &mut sim, 720.0, 560.0);
    assert!(has_button(&sim, "Expand call"), "{:?}", button_names(&sim));
    click(&ui, &mut sim, Role::Button, "Expand call");
    assert!(has_button(&sim, "Collapse call"));
    let field = rect_of(&sim, Role::MultilineTextInput, "Message");
    assert!(field.y + field.height <= 560.0, "{field:?}");
    let card = rect_of(&sim, Role::Image, &video::screen_tile("Bob"));
    assert!(card.y + card.height < field.y, "{card:?} {field:?}");
}

/// With the room list gone, the folded card has the call's controls: the call bar went with
/// the list, and nothing on screen muted the microphone or left the call.
#[test]
fn a_folded_card_without_the_call_bar_has_the_controls() {
    let _guard = serial();
    let (ui, mut sim, sink) =
        start_with(fixtures::signed_in_in_video_call(), StillPictures::call());
    open_bob(&ui, &mut sim);
    sized(&ui, &mut sim, 628.0, 480.0);
    assert!(has_button(&sim, "Expand call"), "{:?}", button_names(&sim));
    assert!(has_button(&sim, calls::MUTE) || has_button(&sim, calls::UNMUTE));
    sink.clear();
    click(&ui, &mut sim, Role::Button, calls::LEAVE);
    assert_eq!(sink.commands(), vec![Command::LeaveCall]);
}

// ---- theater mode, a larger tile and one tile in the whole window ----

fn image_rect(sim: &Simulator, name: &str) -> schnellui::scene::Rect {
    rect_of(sim, Role::Image, name)
}

/// A window of a large screen, where the chat moves beside the call.
fn wide(ui: &Ui, sim: &mut Simulator) {
    ui.set_window_size(1600.0, 900.0);
    sim.resize(1600.0, 900.0);
    settle(ui, sim);
}

fn press(ui: &Ui, sim: &mut Simulator, key: schnellui::UiKey<'_>) {
    sim.key(key);
    settle(ui, sim);
}

/// A click on a tile makes it the large one and the shared screen a thumbnail; a second click
/// gives every tile its own size again.
#[test]
fn a_clicked_tile_gets_larger_than_the_rest_and_a_second_click_gives_it_back() {
    let _guard = serial();
    let (ui, mut sim, _sink) =
        start_with(fixtures::signed_in_in_video_call(), StillPictures::call());
    open_bob(&ui, &mut sim);
    let carol = video::camera_tile("Carol");
    let screen = video::screen_tile("Bob");
    let before = image_rect(&sim, &carol);
    assert!(image_rect(&sim, &screen).width > before.width);
    click(&ui, &mut sim, Role::Button, &video::focus(&carol));
    let large = image_rect(&sim, &carol);
    assert!(large.width > before.width, "{large:?} {before:?}");
    assert!(large.width > image_rect(&sim, &screen).width);
    // The screen is still there, as a thumbnail, and can be made the large one again.
    assert!(has_button(&sim, &video::focus(&screen)));
    click(&ui, &mut sim, Role::Button, &video::unfocus(&carol));
    assert_eq!(image_rect(&sim, &carol).width, before.width);
    assert!(image_rect(&sim, &screen).width > before.width);
}

/// A tile whose person leaves takes the focus with it.
#[test]
fn the_large_tile_goes_back_to_the_grid_when_its_person_leaves() {
    let _guard = serial();
    let (ui, mut sim, _sink) =
        start_with(fixtures::signed_in_in_video_call(), StillPictures::call());
    open_bob(&ui, &mut sim);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &video::focus(&video::camera_tile("Carol")),
    );
    participants(
        &ui,
        vec![
            person("alice", "Alice", true, false),
            person("bob", "Bob", true, true),
        ],
    );
    settle(&ui, &mut sim);
    // Bob's screen is the large tile again, as with no focus.
    let screen = image_rect(&sim, &video::screen_tile("Bob"));
    let camera = image_rect(&sim, &video::camera_tile("Bob"));
    assert!(screen.width > camera.width);
    assert!(!has_button(
        &sim,
        &calls::full(&video::camera_tile("Carol"))
    ));
}

/// Theater mode gives the call the window right of the rail: the room list and its call bar
/// go, the card has the controls, and the chat is under the call until it is hidden.
#[test]
fn theater_mode_fills_the_window_and_the_chat_can_be_hidden() {
    let _guard = serial();
    let (ui, mut sim, sink) =
        start_with(fixtures::signed_in_in_video_call(), StillPictures::call());
    wide(&ui, &mut sim);
    open_bob(&ui, &mut sim);
    assert!(sim.find(Role::Group, Some(calls::BAR)).is_ok());
    let list = rect_of(&sim, Role::Group, calls::BAR);
    click(&ui, &mut sim, Role::Button, calls::THEATER);
    assert!(sim.find(Role::Group, Some(calls::BAR)).is_err());
    let theater = image_rect(&sim, &video::screen_tile("Bob"));
    // The call's card starts where the room list and its call bar were.
    let title = rect_of(&sim, Role::Label, "Call participants");
    assert!(title.x < list.x + list.width, "{title:?} {list:?}");
    let composer = rect_of(&sim, Role::MultilineTextInput, composer_names::INPUT);
    assert!(composer.y > theater.y + theater.height);
    assert!(composer.y + composer.height <= 900.0);
    // The people stand beside the screen, not under it.
    let carol = image_rect(&sim, &video::camera_tile("Carol"));
    assert!(carol.x > theater.x + theater.width, "{carol:?} {theater:?}");
    // The controls moved into the card, once.
    assert_eq!(
        button_names(&sim)
            .iter()
            .filter(|n| *n == calls::MUTE)
            .count(),
        1
    );
    click(&ui, &mut sim, Role::Button, calls::MUTE);
    assert_eq!(sink.commands().last(), Some(&Command::SetMuted(true)));
    // Without the chat the call takes the whole height.
    click(&ui, &mut sim, Role::Button, calls::HIDE_CHAT);
    assert!(
        sim.find(Role::MultilineTextInput, Some(composer_names::INPUT))
            .is_err()
    );
    let tall = image_rect(&sim, &video::screen_tile("Bob"));
    assert!(tall.height > theater.height, "{tall:?} {theater:?}");
    click(&ui, &mut sim, Role::Button, calls::SHOW_CHAT);
    assert!(
        sim.find(Role::MultilineTextInput, Some(composer_names::INPUT))
            .is_ok()
    );
    // Leaving theater mode brings the list and the call bar back.
    click(&ui, &mut sim, Role::Button, calls::LEAVE_THEATER);
    assert!(sim.find(Role::Group, Some(calls::BAR)).is_ok());
    assert!(has_button(&sim, calls::THEATER));
}

/// Theater mode belongs to the call's room: another room shows the list, and coming back
/// shows the call in theater mode again. Escape ends it.
#[test]
fn theater_mode_stays_with_the_calls_room_and_escape_ends_it() {
    let _guard = serial();
    let (ui, mut sim, _sink) =
        start_with(fixtures::signed_in_in_video_call(), StillPictures::call());
    open_bob(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, calls::THEATER);
    // The homeserver's rooms: Direct messages would open Bob again, the DM open last.
    let rooms = button_names(&sim)
        .into_iter()
        .find(|n| n.starts_with("Homeserver "))
        .expect("the homeserver entry");
    click(&ui, &mut sim, Role::Button, &rooms);
    assert!(sim.find(Role::Group, Some(calls::BAR)).is_ok());
    click(&ui, &mut sim, Role::Button, "Direct messages");
    assert!(has_button(&sim, calls::LEAVE_THEATER));
    press(&ui, &mut sim, schnellui::UiKey::Escape);
    assert!(has_button(&sim, calls::THEATER));
    assert!(sim.find(Role::Group, Some(calls::BAR)).is_ok());
}

/// The large tile fills the window right of the rail and nothing else shows; Back to the call
/// and Escape give the call back, and a share that ends does too.
#[test]
fn one_picture_fills_the_window_until_the_way_back() {
    let _guard = serial();
    let (ui, mut sim, _sink) =
        start_with(fixtures::signed_in_in_video_call(), StillPictures::call());
    open_bob(&ui, &mut sim);
    let screen = video::screen_tile("Bob");
    // With no tile focused the card still offers the whole window, for the shared screen.
    assert!(
        has_button(&sim, &calls::full(&screen)),
        "{:?}",
        button_names(&sim)
    );
    click(&ui, &mut sim, Role::Button, &video::focus(&screen));
    let large = image_rect(&sim, &screen);
    click(&ui, &mut sim, Role::Button, &calls::full(&screen));
    let full = image_rect(&sim, &screen);
    assert!(full.width > large.width, "{full:?} {large:?}");
    assert!(!has_image(&sim, &video::camera_tile("Carol")));
    assert!(sim.find(Role::Group, Some(calls::BAR)).is_err());
    assert!(
        sim.find(Role::MultilineTextInput, Some(composer_names::INPUT))
            .is_err()
    );
    assert!(has_button(&sim, calls::MUTE));
    click(&ui, &mut sim, Role::Button, calls::LEAVE_FULL);
    assert!(has_image(&sim, &video::camera_tile("Carol")));
    assert_eq!(image_rect(&sim, &screen).width, large.width);
    click(&ui, &mut sim, Role::Button, &calls::full(&screen));
    press(&ui, &mut sim, schnellui::UiKey::Escape);
    assert!(has_image(&sim, &video::camera_tile("Carol")));
    // Bob stops sharing while his screen fills the window: the call comes back.
    click(&ui, &mut sim, Role::Button, &calls::full(&screen));
    participants(
        &ui,
        vec![
            person("alice", "Alice", true, false),
            person("bob", "Bob", true, false),
            person("carol", "Carol", true, false),
        ],
    );
    settle(&ui, &mut sim);
    assert!(has_image(&sim, &video::camera_tile("Carol")));
    assert!(!has_image(&sim, &screen));
    assert!(sim.find(Role::Group, Some(calls::BAR)).is_ok());
}

/// High-resolution (4K) screenshare and camera frames fit in the shared image atlas and draw
/// pixels both in the call grid and when expanded to fill the window.
#[test]
fn large_screenshare_and_fullscreen_frames_draw_pixels() {
    let _guard = serial();
    let bob = fixtures::user_id("bob").as_str().to_owned();
    let pictures = StillPictures::call()
        .with(
            PictureSpot::Participant {
                user: bob.clone(),
                device: "DEVICE".to_owned(),
                kind: gacast_ui::PictureKind::Screen,
            },
            fixtures::swatch(3840, 2160, [20, 120, 220]),
        )
        .with(
            PictureSpot::Participant {
                user: bob,
                device: "DEVICE".to_owned(),
                kind: gacast_ui::PictureKind::Camera,
            },
            fixtures::swatch(1920, 1080, [200, 80, 60]),
        );
    let (ui, mut sim, _sink) = start_with(fixtures::signed_in_in_video_call(), pictures);
    wide(&ui, &mut sim);
    open_bob(&ui, &mut sim);
    let screen = video::screen_tile("Bob");
    let camera = video::camera_tile("Bob");
    assert!(draws(&sim, &screen), "4K screenshare tile draws pixels");
    assert!(draws(&sim, &camera), "1080p camera tile draws pixels");

    // Expand the 4K screenshare to fill a wide window (different aspect ratio, letterboxed).
    click(&ui, &mut sim, Role::Button, &calls::full(&screen));
    assert!(
        draws(&sim, &screen),
        "4K screenshare draws pixels in full screen"
    );
    click(&ui, &mut sim, Role::Button, calls::LEAVE_FULL);

    // Expand the 1080p camera to fill the window too.
    click(&ui, &mut sim, Role::Button, &video::focus(&camera));
    click(&ui, &mut sim, Role::Button, &calls::full(&camera));
    assert!(
        draws(&sim, &camera),
        "1080p camera draws pixels in full screen"
    );
}
