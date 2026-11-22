//! Camera, screen sharing and the QR scanner as core sees them.

use crate::Message;
use crate::{
    Account, AccountId, CallParticipant, CallPhase, Change, Command, Core, Event, ListDiff,
    Membership, PendingOp, Protection, QrPurpose, RoomId, RoomSummary, ScreenSource,
    ScreenSourceId, UserId, Verification, VerificationPhase, VideoSettings,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn uid(s: &str) -> UserId {
    UserId::new(s).unwrap()
}

/// Signed in, in a connected call in `!one:x` with ourselves and bob in it.
fn in_call() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![RoomSummary {
        id: rid("!one:x"),
        name: "one".into(),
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
    }])));
    c.dispatch(Command::JoinCall {
        room: rid("!one:x"),
    });
    c.apply(Event::CallState {
        room: rid("!one:x"),
        state: CallPhase::Connected,
    });
    c.apply(Event::CallParticipants {
        room: rid("!one:x"),
        participants: vec![person("@a:x", "A"), person("@b:x", "B")],
    });
    c
}

fn person(user: &str, device: &str) -> CallParticipant {
    CallParticipant {
        user: uid(user),
        device: device.into(),
        display_name: None,
        speaking: false,
        muted: false,
        encrypted: true,
        camera: false,
        screen: false,
    }
}

fn call(c: &Core) -> &crate::ActiveCall {
    c.state.active_call.as_ref().unwrap()
}

#[test]
fn the_camera_follows_the_click_and_the_open_decides() {
    let mut c = in_call();
    assert_eq!(
        c.dispatch(Command::SetCamera(true)),
        Some(Command::SetCamera(true))
    );
    assert!(call(&c).camera_on);
    assert!(c.state.pending.contains(&PendingOp::Camera));
    // The same click again is nothing.
    assert_eq!(c.dispatch(Command::SetCamera(true)), None);
    // The camera opened.
    let ch = c.apply(Event::OpFinished {
        op: PendingOp::Camera,
        error: None,
    });
    assert!(ch.contains(&Change::Pending));
    assert!(call(&c).camera_on);
    // Off again.
    assert!(c.dispatch(Command::SetCamera(false)).is_some());
    assert!(!call(&c).camera_on);
    assert!(c.state.pending.is_empty());
}

#[test]
fn a_camera_that_will_not_open_turns_itself_off_and_says_why() {
    let mut c = in_call();
    c.dispatch(Command::SetCamera(true));
    let ch = c.apply(Event::OpFinished {
        op: PendingOp::Camera,
        error: Some("Camera access was refused".into()),
    });
    assert!(ch.contains(&Change::ActiveCall) && ch.contains(&Change::Error));
    assert!(!call(&c).camera_on);
    assert_eq!(
        c.state.error_of(PendingOp::Camera),
        Some(&Message::new("Camera access was refused"))
    );
    // Trying again clears the old reason.
    c.dispatch(Command::SetCamera(true));
    assert_eq!(c.state.error_of(PendingOp::Camera), None);
}

#[test]
fn the_camera_needs_a_call_that_has_not_failed() {
    let mut c = Core::new();
    assert_eq!(c.dispatch(Command::SetCamera(true)), None);
    let mut c = in_call();
    c.apply(Event::CallState {
        room: rid("!one:x"),
        state: CallPhase::Failed("gone".into(), crate::CallFailure::Other),
    });
    assert_eq!(c.dispatch(Command::SetCamera(true)), None);
    assert!(!call(&c).camera_on);
}

#[test]
fn a_screen_share_starts_when_the_capture_does() {
    let mut c = in_call();
    // The platform asks for itself: no picker.
    assert_eq!(
        c.dispatch(Command::StartScreenShare(None)),
        Some(Command::StartScreenShare(None))
    );
    assert!(c.state.pending.contains(&PendingOp::ScreenShare));
    assert!(!call(&c).screen_sharing, "not sharing until it runs");
    // A second click while it starts is nothing.
    assert_eq!(c.dispatch(Command::StartScreenShare(None)), None);
    c.apply(Event::OpFinished {
        op: PendingOp::ScreenShare,
        error: None,
    });
    assert!(call(&c).screen_sharing);
    assert!(c.state.pending.is_empty());
    // No second share while one runs.
    assert_eq!(c.dispatch(Command::StartScreenShare(None)), None);
    // Stopping is at once.
    assert_eq!(
        c.dispatch(Command::StopScreenShare),
        Some(Command::StopScreenShare)
    );
    assert!(!call(&c).screen_sharing);
}

#[test]
fn gacasts_own_picker_opens_and_its_choice_starts_the_share() {
    let mut c = in_call();
    let sources = vec![ScreenSource {
        id: ScreenSourceId("w1".into()),
        name: Message::new("video.source_named").with("name", "Terminal"),
    }];
    // A choice without a picker is nothing.
    assert_eq!(
        c.dispatch(Command::StartScreenShare(Some(ScreenSourceId("w1".into())))),
        None
    );
    c.dispatch(Command::StartScreenShare(None));
    let ch = c.apply(Event::ScreenSources(Some(sources.clone())));
    assert!(ch.contains(&Change::ScreenSources) && ch.contains(&Change::Pending));
    assert_eq!(c.state.screen_sources.as_deref(), Some(sources.as_slice()));
    assert!(c.state.pending.is_empty(), "the picker is the answer");
    // Starting again without a choice while the picker is open is nothing.
    assert_eq!(c.dispatch(Command::StartScreenShare(None)), None);
    let choice = Command::StartScreenShare(Some(ScreenSourceId("w1".into())));
    assert_eq!(c.dispatch(choice.clone()), Some(choice));
    assert!(c.state.screen_sources.is_none());
    assert!(c.state.pending.contains(&PendingOp::ScreenShare));
}

#[test]
fn closing_the_picker_asks_nothing_of_the_app() {
    let mut c = in_call();
    c.dispatch(Command::StartScreenShare(None));
    c.apply(Event::ScreenSources(Some(vec![])));
    assert_eq!(c.dispatch(Command::StopScreenShare), None);
    assert!(c.state.screen_sources.is_none());
    // And a late list after leaving the call opens nothing.
    c.dispatch(Command::LeaveCall);
    assert!(c.apply(Event::ScreenSources(Some(vec![]))).is_empty());
    assert!(c.state.screen_sources.is_none());
}

#[test]
fn a_refused_or_cancelled_share_leaves_its_words() {
    let mut c = in_call();
    c.dispatch(Command::StartScreenShare(None));
    c.apply(Event::OpFinished {
        op: PendingOp::ScreenShare,
        error: Some("Screen sharing was cancelled".into()),
    });
    assert!(!call(&c).screen_sharing);
    assert!(c.state.pending.is_empty());
    assert_eq!(
        c.state.error_of(PendingOp::ScreenShare),
        Some(&Message::new("Screen sharing was cancelled"))
    );
}

#[test]
fn a_share_that_ends_on_its_own_says_so() {
    let mut c = in_call();
    c.dispatch(Command::StartScreenShare(None));
    c.apply(Event::OpFinished {
        op: PendingOp::ScreenShare,
        error: None,
    });
    let ch = c.apply(Event::ScreenShareEnded("The shared window closed".into()));
    assert!(ch.contains(&Change::ActiveCall) && ch.contains(&Change::Error));
    assert!(!call(&c).screen_sharing);
    assert_eq!(
        c.state.error_of(PendingOp::ScreenShare),
        Some(&Message::new("The shared window closed"))
    );
}

#[test]
fn participant_video_flips_one_row_and_only_for_the_active_call() {
    let mut c = in_call();
    let ev = |room: &str, camera, screen| Event::ParticipantVideo {
        room: rid(room),
        user: uid("@b:x"),
        device: "B".into(),
        camera,
        screen,
    };
    assert_eq!(c.apply(ev("!one:x", true, false)), vec![Change::ActiveCall]);
    let bob = &call(&c).participants[1];
    assert!(bob.camera && !bob.screen);
    assert!(!call(&c).participants[0].camera);
    // Nothing new, nothing reported.
    assert!(c.apply(ev("!one:x", true, false)).is_empty());
    // Another room's call, and someone who is not there.
    assert!(c.apply(ev("!two:x", false, true)).is_empty());
    assert!(
        c.apply(Event::ParticipantVideo {
            room: rid("!one:x"),
            user: uid("@z:x"),
            device: "Z".into(),
            camera: true,
            screen: true,
        })
        .is_empty()
    );
    assert!(
        c.apply(ev("!one:x", true, true))
            .contains(&Change::ActiveCall)
    );
    assert!(call(&c).participants[1].screen);
}

#[test]
fn leaving_the_call_drops_what_belonged_to_it() {
    let mut c = in_call();
    c.dispatch(Command::SetCamera(true));
    c.dispatch(Command::LeaveCall);
    assert!(c.state.pending.is_empty());
    assert!(c.state.active_call.is_none());
    // The next call starts with the camera off.
    c.dispatch(Command::JoinCall {
        room: rid("!one:x"),
    });
    assert!(!call(&c).camera_on && !call(&c).screen_sharing);
}

#[test]
fn the_camera_choice_must_be_a_camera_that_exists() {
    let mut c = in_call();
    c.apply(Event::VideoDevices(VideoSettings {
        cameras: vec!["Front".into(), "Back".into()],
        camera: None,
    }));
    assert_eq!(c.dispatch(Command::SelectCamera("Side".into())), None);
    assert_eq!(
        c.dispatch(Command::SelectCamera("Back".into())),
        Some(Command::SelectCamera("Back".into()))
    );
    assert_eq!(c.state.video.camera.as_deref(), Some("Back"));
    // Again is nothing.
    assert_eq!(c.dispatch(Command::SelectCamera("Back".into())), None);
    // The same list is no change.
    assert!(
        c.apply(Event::VideoDevices(c.state.video.clone()))
            .is_empty()
    );
}

// --- QR verification ---

fn flow(phase: VerificationPhase) -> Verification {
    Verification {
        id: "f".into(),
        other_user: uid("@a:x"),
        other_device: Some("OTHER".into()),
        incoming: false,
        self_verification: true,
        phase,
    }
}

fn shown() -> VerificationPhase {
    VerificationPhase::QrShown {
        payload: b"MATRIX\x02\x00".to_vec(),
    }
}

fn verifying(phase: VerificationPhase) -> Core {
    let mut c = in_call();
    c.apply(Event::VerificationChanged(Some(flow(phase))));
    c
}

#[test]
fn a_scanned_code_goes_to_the_adapter_while_a_method_is_still_open() {
    for phase in [VerificationPhase::Ready, shown()] {
        let mut c = verifying(phase);
        let cmd = Command::ScanVerificationQr(b"MATRIX\x02".to_vec());
        assert_eq!(c.dispatch(cmd.clone()), Some(cmd));
        assert!(c.state.pending.contains(&PendingOp::ScanVerificationQr));
        // One check at a time.
        assert_eq!(
            c.dispatch(Command::ScanVerificationQr(b"MATRIX\x03".to_vec())),
            None
        );
    }
}

#[test]
fn a_scan_is_refused_without_a_flow_that_takes_one() {
    let mut c = in_call();
    assert_eq!(c.dispatch(Command::ScanVerificationQr(vec![1])), None);
    for phase in [
        VerificationPhase::Requested,
        VerificationPhase::QrScannedByOther,
        VerificationPhase::WaitingForOther,
        VerificationPhase::Done,
    ] {
        let mut c = verifying(phase);
        assert_eq!(c.dispatch(Command::ScanVerificationQr(vec![1])), None);
    }
    let mut c = verifying(VerificationPhase::Ready);
    assert_eq!(c.dispatch(Command::ScanVerificationQr(vec![])), None);
}

#[test]
fn a_code_that_does_not_fit_leaves_its_reason_and_the_flow_open() {
    let mut c = verifying(VerificationPhase::Ready);
    c.dispatch(Command::ScanVerificationQr(vec![1, 2, 3]));
    let ch = c.apply(Event::OpFinished {
        op: PendingOp::ScanVerificationQr,
        error: Some("That code is not a verification code for this request".into()),
    });
    assert!(ch.contains(&Change::Error));
    assert!(c.state.pending.is_empty());
    assert_eq!(
        c.state.error_of(PendingOp::ScanVerificationQr),
        Some(&Message::new(
            "That code is not a verification code for this request"
        ))
    );
    assert_eq!(
        c.state.trust.verification.as_ref().unwrap().phase,
        VerificationPhase::Ready
    );
    // Scanning again clears the reason.
    c.dispatch(Command::ScanVerificationQr(vec![4]));
    assert_eq!(c.state.error_of(PendingOp::ScanVerificationQr), None);
}

#[test]
fn startsas_works_from_a_shown_code_too() {
    let mut c = verifying(shown());
    assert_eq!(c.dispatch(Command::StartSas), Some(Command::StartSas));
    let mut c = verifying(VerificationPhase::Requested);
    assert_eq!(c.dispatch(Command::StartSas), None);
}

#[test]
fn confirming_the_other_sides_scan_waits_at_once() {
    let mut c = verifying(VerificationPhase::QrScannedByOther);
    assert_eq!(
        c.dispatch(Command::ConfirmQrScanned),
        Some(Command::ConfirmQrScanned)
    );
    assert_eq!(
        c.state.trust.verification.as_ref().unwrap().phase,
        VerificationPhase::WaitingForOther
    );
    // Only once.
    assert_eq!(c.dispatch(Command::ConfirmQrScanned), None);
    assert_eq!(c.dispatch(Command::DenyQrScanned), None);
}

#[test]
fn denying_goes_to_the_adapter_and_the_flow_reports_the_cancel() {
    let mut c = verifying(VerificationPhase::QrScannedByOther);
    assert_eq!(
        c.dispatch(Command::DenyQrScanned),
        Some(Command::DenyQrScanned)
    );
    c.apply(Event::VerificationChanged(Some(flow(
        VerificationPhase::Cancelled("The other side said the code did not match".into()),
    ))));
    assert!(
        c.state
            .trust
            .verification
            .as_ref()
            .unwrap()
            .phase
            .is_finished()
    );
    // Neither answer fits a flow that is not waiting on one.
    let mut c = verifying(VerificationPhase::Ready);
    assert_eq!(c.dispatch(Command::ConfirmQrScanned), None);
    assert_eq!(c.dispatch(Command::DenyQrScanned), None);
}

#[test]
fn the_scanner_opens_for_a_flow_that_takes_a_code_and_closes_when_it_moves_on() {
    let mut c = verifying(VerificationPhase::Ready);
    assert_eq!(
        c.dispatch(Command::StartQrScan(QrPurpose::Verification)),
        Some(Command::StartQrScan(QrPurpose::Verification))
    );
    assert_eq!(c.state.qr_scan, Some(QrPurpose::Verification));
    // Open already.
    assert_eq!(
        c.dispatch(Command::StartQrScan(QrPurpose::Verification)),
        None
    );
    // Our own code appearing keeps it open: the user may still scan theirs.
    c.apply(Event::VerificationChanged(Some(flow(shown()))));
    assert_eq!(c.state.qr_scan, Some(QrPurpose::Verification));
    // The other side scanned ours: the camera is not needed.
    let ch = c.apply(Event::VerificationChanged(Some(flow(
        VerificationPhase::QrScannedByOther,
    ))));
    assert!(ch.contains(&Change::QrScan));
    assert_eq!(c.state.qr_scan, None);
    assert_eq!(c.take_forwards(), vec![Command::StopQrScan]);
}

#[test]
fn a_scan_that_went_through_closes_the_scanner() {
    let mut c = verifying(VerificationPhase::Ready);
    c.dispatch(Command::StartQrScan(QrPurpose::Verification));
    c.dispatch(Command::ScanVerificationQr(b"MATRIX".to_vec()));
    c.apply(Event::VerificationChanged(Some(flow(
        VerificationPhase::WaitingForOther,
    ))));
    assert_eq!(c.state.qr_scan, None);
    assert_eq!(c.take_forwards(), vec![Command::StopQrScan]);
    // A dropped flow does too.
    let mut c = verifying(VerificationPhase::Ready);
    c.dispatch(Command::StartQrScan(QrPurpose::Verification));
    c.apply(Event::VerificationChanged(None));
    assert_eq!(c.state.qr_scan, None);
}

#[test]
fn verification_scanning_needs_a_flow_and_stop_is_idempotent() {
    let mut c = in_call();
    assert_eq!(
        c.dispatch(Command::StartQrScan(QrPurpose::Verification)),
        None
    );
    assert_eq!(c.dispatch(Command::StopQrScan), None);
    let mut c = verifying(VerificationPhase::Requested);
    assert_eq!(
        c.dispatch(Command::StartQrScan(QrPurpose::Verification)),
        None
    );
    let mut c = verifying(VerificationPhase::Ready);
    c.dispatch(Command::StartQrScan(QrPurpose::Verification));
    assert_eq!(c.dispatch(Command::StopQrScan), Some(Command::StopQrScan));
    assert_eq!(c.state.qr_scan, None);
    assert_eq!(c.dispatch(Command::StopQrScan), None);
}

#[test]
fn scanning_for_sign_in_needs_the_sign_in_screen_and_for_linking_an_account() {
    let mut signed_out = Core::new();
    // No server was discovered yet.
    assert_eq!(
        signed_out.dispatch(Command::StartQrScan(QrPurpose::Login)),
        None
    );
    assert_eq!(
        signed_out.dispatch(Command::StartQrScan(QrPurpose::LinkDevice)),
        None
    );
    let mut c = in_call();
    assert_eq!(c.dispatch(Command::StartQrScan(QrPurpose::Login)), None);
    assert_eq!(
        c.dispatch(Command::StartQrScan(QrPurpose::LinkDevice)),
        Some(Command::StartQrScan(QrPurpose::LinkDevice))
    );
    assert_eq!(c.state.qr_scan, Some(QrPurpose::LinkDevice));
}

#[test]
fn signing_out_closes_the_scanner_and_forgets_the_camera_choice() {
    let mut c = verifying(VerificationPhase::Ready);
    c.apply(Event::VideoDevices(VideoSettings {
        cameras: vec!["Front".into()],
        camera: Some("Front".into()),
    }));
    c.dispatch(Command::StartQrScan(QrPurpose::Verification));
    c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
    assert_eq!(c.state.qr_scan, None);
    assert_eq!(c.state.video.camera, None);
    assert!(c.take_forwards().contains(&Command::StopQrScan));
}

#[test]
fn a_scanner_failure_leaves_the_call_camera_on() {
    let mut c = in_call();
    c.dispatch(Command::SetCamera(true));
    c.apply(Event::OpFinished {
        op: PendingOp::Camera,
        error: None,
    });
    c.apply(Event::OpFinished {
        op: PendingOp::QrScan,
        error: Some("Camera access was refused".into()),
    });
    assert!(call(&c).camera_on);
    assert_eq!(
        c.state.error_of(PendingOp::QrScan),
        Some(&Message::new("Camera access was refused"))
    );
    assert_eq!(c.state.error_of(PendingOp::Camera), None);
}

#[test]
fn a_new_scan_clears_the_old_refusal() {
    let mut c = verifying(VerificationPhase::Ready);
    c.dispatch(Command::StartQrScan(QrPurpose::Verification));
    c.apply(Event::OpFinished {
        op: PendingOp::QrScan,
        error: Some("Camera access was refused".into()),
    });
    assert!(c.state.error_of(PendingOp::QrScan).is_some());
    c.dispatch(Command::StopQrScan);
    c.dispatch(Command::StartQrScan(QrPurpose::Verification));
    assert_eq!(c.state.error_of(PendingOp::QrScan), None);
}

#[test]
fn a_scan_replaces_the_code_that_the_sign_in_screen_shows() {
    use crate::login::LoginMethod;
    let mut c = Core::new();
    c.dispatch(Command::DiscoverServer {
        server: "h.test".into(),
    });
    c.apply(Event::ServerDiscovered {
        server: "h.test".into(),
        methods: vec![LoginMethod::Qr],
    });
    let shown = Command::LoginQr {
        server: "h.test".into(),
        flow: 0,
    };
    let scanned = || Command::LoginQrScanned {
        server: "h.test".into(),
        flow: 0,
        data: vec![1, 2],
    };
    assert!(c.dispatch(shown).is_some());
    c.dispatch(Command::StartQrScan(QrPurpose::Login));
    // The running flow refuses a second one...
    assert_eq!(c.dispatch(scanned()), None);
    // ...so the app ends it first, and then the scan goes through.
    assert_eq!(c.dispatch(Command::CancelLogin), Some(Command::CancelLogin));
    assert!(matches!(
        c.dispatch(scanned()),
        Some(Command::LoginQrScanned { data, .. }) if data == vec![1, 2]
    ));
}

#[test]
fn a_scan_replaces_the_code_that_the_link_screen_shows() {
    let mut c = in_call();
    assert!(c.dispatch(Command::LinkDevice { flow: 0 }).is_some());
    c.dispatch(Command::StartQrScan(QrPurpose::LinkDevice));
    let scanned = || Command::LinkDeviceScanned {
        flow: 0,
        data: vec![3],
    };
    assert_eq!(c.dispatch(scanned()), None);
    assert_eq!(
        c.dispatch(Command::CancelLinkDevice),
        Some(Command::CancelLinkDevice)
    );
    assert!(matches!(
        c.dispatch(scanned()),
        Some(Command::LinkDeviceScanned { data, .. }) if data == vec![3]
    ));
}

#[test]
fn the_camera_preview_is_a_toggle_that_signing_out_ends() {
    let mut signed_out = Core::new();
    assert_eq!(signed_out.dispatch(Command::PreviewCamera(true)), None);
    let mut c = in_call();
    assert_eq!(c.dispatch(Command::PreviewCamera(false)), None);
    assert_eq!(
        c.dispatch(Command::PreviewCamera(true)),
        Some(Command::PreviewCamera(true))
    );
    assert!(c.state.camera_preview);
    assert_eq!(c.dispatch(Command::PreviewCamera(true)), None);
    // A refusal stays on screen after the app ends the preview, until the next try.
    c.apply(Event::OpFinished {
        op: PendingOp::CameraPreview,
        error: Some("Camera access was refused".into()),
    });
    c.dispatch(Command::PreviewCamera(false));
    assert!(c.state.error_of(PendingOp::CameraPreview).is_some());
    c.dispatch(Command::PreviewCamera(true));
    assert_eq!(c.state.error_of(PendingOp::CameraPreview), None);
    c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
    assert!(!c.state.camera_preview);
    assert!(c.take_forwards().contains(&Command::PreviewCamera(false)));
}

#[test]
fn the_microphone_test_is_a_toggle_that_signing_out_ends() {
    let mut signed_out = Core::new();
    assert_eq!(signed_out.dispatch(Command::TestMicrophone(true)), None);
    let mut c = in_call();
    // The call has the microphone: Settings shows its level, no test runs beside it.
    assert_eq!(c.dispatch(Command::TestMicrophone(true)), None);
    c.dispatch(Command::LeaveCall);
    assert_eq!(c.dispatch(Command::TestMicrophone(false)), None);
    assert_eq!(
        c.dispatch(Command::TestMicrophone(true)),
        Some(Command::TestMicrophone(true))
    );
    assert!(c.state.mic_test);
    assert_eq!(c.dispatch(Command::TestMicrophone(true)), None);
    // A microphone that would not open stays said after the app ends the test, until the
    // next try.
    c.apply(Event::OpFinished {
        op: PendingOp::MicTest,
        error: Some("No microphone".into()),
    });
    c.dispatch(Command::TestMicrophone(false));
    assert!(c.state.error_of(PendingOp::MicTest).is_some());
    c.dispatch(Command::TestMicrophone(true));
    assert_eq!(c.state.error_of(PendingOp::MicTest), None);
    // Joining a call ends the test: the call takes the microphone over.
    let room = c.state.rooms[0].id.clone();
    c.take_forwards();
    c.dispatch(Command::JoinCall { room: room.clone() });
    assert!(!c.state.mic_test);
    assert!(c.take_forwards().contains(&Command::TestMicrophone(false)));
    c.dispatch(Command::LeaveCall);
    c.dispatch(Command::TestMicrophone(true));
    c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
    assert!(!c.state.mic_test);
    assert!(c.take_forwards().contains(&Command::TestMicrophone(false)));
}
