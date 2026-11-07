use crate::Message;
use zeroize::Zeroizing;

use crate::{
    Account, AccountId, Change, Command, Core, CrossSigning, Event, PendingOp, Protection,
    Recovery, RoomId, Session, TrustPart, UserId, Verification, VerificationPhase,
};

fn uid(s: &str) -> UserId {
    UserId::new(s).unwrap()
}

fn signed_in() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c
}

fn session(id: &str, this: bool, verified: bool, seen: Option<u64>) -> Session {
    Session {
        device_id: id.into(),
        display_name: None,
        this_session: this,
        verified,
        last_seen_ts: seen,
    }
}

fn flow(incoming: bool, phase: VerificationPhase) -> Verification {
    Verification {
        id: "flow1".into(),
        other_user: uid("@a:x"),
        other_device: Some("OTHER".into()),
        incoming,
        self_verification: true,
        phase,
    }
}

fn emoji() -> VerificationPhase {
    VerificationPhase::Sas {
        emoji: (0..7).map(|i| (format!("s{i}"), format!("n{i}"))).collect(),
    }
}

fn open(c: &mut Core, v: Verification) {
    c.apply(Event::VerificationChanged(Some(v)));
}

#[test]
fn trust_parts_update_and_report_only_real_changes() {
    let mut c = signed_in();
    assert!(!c.state.trust.session_unverified());
    let ch = c.apply(Event::TrustChanged(TrustPart::CrossSigning(
        CrossSigning::Ready,
    )));
    assert_eq!(ch, vec![Change::Trust, Change::Notices]);
    assert!(c.state.trust.session_unverified());
    // Same value again: nothing changed.
    assert!(
        c.apply(Event::TrustChanged(TrustPart::CrossSigning(
            CrossSigning::Ready
        )))
        .is_empty()
    );
    assert_eq!(
        c.apply(Event::TrustChanged(TrustPart::SessionVerified(true))),
        vec![Change::Trust, Change::Notices]
    );
    assert!(!c.state.trust.session_unverified());
    c.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Enabled)));
    assert_eq!(c.state.trust.recovery, Recovery::Enabled);
    // No cross-signing identity means no "unverified" banner.
    c.apply(Event::TrustChanged(TrustPart::SessionVerified(false)));
    c.apply(Event::TrustChanged(TrustPart::CrossSigning(
        CrossSigning::NotSetUp,
    )));
    assert!(!c.state.trust.session_unverified());
}

#[test]
fn sessions_sort_this_first_then_newest() {
    let mut c = signed_in();
    let ch = c.apply(Event::SessionsChanged(vec![
        session("OLD", false, true, Some(10)),
        session("NEVER", false, false, None),
        session("ME", true, false, Some(1)),
        session("NEW", false, false, Some(99)),
    ]));
    assert_eq!(ch, vec![Change::Sessions]);
    let ids: Vec<_> = c
        .state
        .trust
        .sessions
        .iter()
        .map(|s| s.device_id.as_str())
        .collect();
    assert_eq!(ids, ["ME", "NEW", "OLD", "NEVER"]);
    // The same list again changes nothing.
    let same = c.state.trust.sessions.clone();
    assert!(c.apply(Event::SessionsChanged(same)).is_empty());
}

#[test]
fn one_verification_flow_at_a_time() {
    let mut c = signed_in();
    c.apply(Event::SessionsChanged(vec![
        session("ME", true, true, None),
        session("B", false, true, Some(5)),
    ]));
    let fwd = c.dispatch(Command::RequestSelfVerification);
    assert_eq!(fwd, Some(Command::RequestSelfVerification));
    assert!(c.state.pending.contains(&PendingOp::RequestVerification));
    // A second request while the first is in flight is dropped.
    assert_eq!(c.dispatch(Command::RequestSelfVerification), None);
    assert_eq!(
        c.dispatch(Command::RequestDeviceVerification { device: "B".into() }),
        None
    );
    c.apply(Event::OpFinished {
        op: PendingOp::RequestVerification,
        error: None,
    });
    open(&mut c, flow(false, VerificationPhase::Requested));
    // The flow is open: no other request starts.
    assert_eq!(
        c.dispatch(Command::RequestUserVerification { user: uid("@b:x") }),
        None
    );
    assert_eq!(
        c.dispatch(Command::RequestDeviceVerification { device: "B".into() }),
        None
    );
    assert!(!c.state.pending.contains(&PendingOp::RequestVerification));
    // A finished flow that was not dismissed does not block a new one.
    open(
        &mut c,
        flow(false, VerificationPhase::Cancelled("x".into())),
    );
    assert!(c.dispatch(Command::RequestSelfVerification).is_some());
    assert!(c.state.trust.verification.is_none());
}

#[test]
fn device_request_needs_another_listed_session() {
    let mut c = signed_in();
    c.apply(Event::SessionsChanged(vec![
        session("ME", true, true, None),
        session("B", false, true, Some(5)),
    ]));
    assert_eq!(
        c.dispatch(Command::RequestDeviceVerification {
            device: "ME".into()
        }),
        None
    );
    assert_eq!(
        c.dispatch(Command::RequestDeviceVerification {
            device: "ZZ".into()
        }),
        None
    );
    assert!(
        c.dispatch(Command::RequestDeviceVerification { device: "B".into() })
            .is_some()
    );
}

#[test]
fn verification_commands_follow_the_phase() {
    let mut c = signed_in();
    // Nothing open: nothing to forward.
    for cmd in [
        Command::AcceptVerification,
        Command::StartSas,
        Command::ConfirmSas,
        Command::MismatchSas,
        Command::CancelVerification,
        Command::DismissVerification,
    ] {
        assert_eq!(c.dispatch(cmd), None);
    }
    open(&mut c, flow(true, VerificationPhase::Requested));
    assert_eq!(c.dispatch(Command::StartSas), None);
    assert_eq!(c.dispatch(Command::DismissVerification), None);
    assert_eq!(
        c.dispatch(Command::AcceptVerification),
        Some(Command::AcceptVerification)
    );
    // An outgoing request cannot be accepted by this side.
    open(&mut c, flow(false, VerificationPhase::Requested));
    assert_eq!(c.dispatch(Command::AcceptVerification), None);
    open(&mut c, flow(false, VerificationPhase::Ready));
    assert_eq!(c.dispatch(Command::StartSas), Some(Command::StartSas));
    // Starting shows the wait in the same call, and a second press starts nothing.
    assert_eq!(
        c.state.trust.verification.as_ref().unwrap().phase,
        VerificationPhase::SasStarting
    );
    assert_eq!(c.dispatch(Command::StartSas), None);
    open(&mut c, flow(false, emoji()));
    assert_eq!(c.dispatch(Command::MismatchSas), Some(Command::MismatchSas));
    // Confirming shows the wait in the same call.
    assert_eq!(c.dispatch(Command::ConfirmSas), Some(Command::ConfirmSas));
    assert_eq!(
        c.state.trust.verification.as_ref().unwrap().phase,
        VerificationPhase::WaitingForOther
    );
    assert_eq!(c.dispatch(Command::ConfirmSas), None);
    assert_eq!(
        c.dispatch(Command::CancelVerification),
        Some(Command::CancelVerification)
    );
    open(&mut c, flow(false, VerificationPhase::Done));
    assert_eq!(c.dispatch(Command::CancelVerification), None);
    assert_eq!(
        c.dispatch(Command::DismissVerification),
        Some(Command::DismissVerification)
    );
    assert!(c.state.trust.verification.is_none());
}

#[test]
fn verification_changes_report_once() {
    let mut c = signed_in();
    let v = flow(true, VerificationPhase::Requested);
    assert_eq!(
        c.apply(Event::VerificationChanged(Some(v.clone()))),
        vec![Change::Verification, Change::Notices]
    );
    assert!(c.apply(Event::VerificationChanged(Some(v))).is_empty());
    assert_eq!(
        c.apply(Event::VerificationChanged(None)),
        vec![Change::Verification, Change::Notices]
    );
}

#[test]
fn recovery_key_is_dropped_when_the_dialog_closes() {
    let mut c = signed_in();
    assert!(c.dispatch(Command::SetupRecovery).is_some());
    assert!(c.state.pending.contains(&PendingOp::SetupRecovery));
    // A second tap while it runs does nothing.
    assert_eq!(c.dispatch(Command::SetupRecovery), None);
    let ch = c.apply(Event::RecoveryKey(Zeroizing::new("EsTc abcd".into())));
    assert_eq!(ch, vec![Change::RecoveryKey]);
    c.apply(Event::OpFinished {
        op: PendingOp::SetupRecovery,
        error: None,
    });
    assert_eq!(
        c.state.trust.recovery_key.as_ref().map(|k| k.as_str()),
        Some("EsTc abcd")
    );
    assert_eq!(c.dispatch(Command::DismissRecoveryKey), None);
    assert!(c.state.trust.recovery_key.is_none());
}

#[test]
fn recovery_key_is_never_in_debug_output() {
    let key = Zeroizing::new("EsTc secret words".to_owned());
    let cmd = Command::EnterRecoveryKey { key: key.clone() };
    let ev = Event::RecoveryKey(key);
    assert!(!format!("{cmd:?}").contains("secret"));
    assert!(!format!("{ev:?}").contains("secret"));
    let mut c = signed_in();
    c.apply(ev);
    assert!(!format!("{:?}", c.state).contains("secret"));
}

#[test]
fn recovery_key_is_dropped_with_the_account_data() {
    let mut c = signed_in();
    c.apply(Event::RecoveryKey(Zeroizing::new("k".into())));
    c.apply(Event::TrustChanged(TrustPart::SessionVerified(true)));
    open(&mut c, flow(true, VerificationPhase::Requested));
    c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
    assert_eq!(c.state.trust, Default::default());
}

#[test]
fn entering_a_recovery_key_pends_and_reports_errors() {
    let mut c = signed_in();
    assert_eq!(
        c.dispatch(Command::EnterRecoveryKey {
            key: Zeroizing::new("  ".into())
        }),
        None
    );
    let cmd = Command::EnterRecoveryKey {
        key: Zeroizing::new("EsTc".into()),
    };
    assert_eq!(c.dispatch(cmd.clone()), Some(cmd.clone()));
    assert!(c.state.pending.contains(&PendingOp::RecoverKey));
    assert_eq!(c.dispatch(cmd.clone()), None);
    c.apply(Event::OpFinished {
        op: PendingOp::RecoverKey,
        error: Some("wrong key".into()),
    });
    assert!(c.state.pending.is_empty());
    assert_eq!(
        c.state.error_of(PendingOp::RecoverKey),
        Some(&Message::new("wrong key"))
    );
    // A new try clears the old error.
    assert!(c.dispatch(cmd).is_some());
    assert_eq!(c.state.error_of(PendingOp::RecoverKey), None);
}

#[test]
fn signing_out_a_session_needs_another_session_and_reports_errors() {
    let mut c = signed_in();
    c.apply(Event::SessionsChanged(vec![
        session("ME", true, true, None),
        session("B", false, false, Some(5)),
    ]));
    let cmd = |d: &str| Command::SignOutSession {
        device: d.into(),
        password: Zeroizing::new("pw".into()),
    };
    assert_eq!(c.dispatch(cmd("ME")), None);
    assert_eq!(c.dispatch(cmd("NOPE")), None);
    assert_eq!(c.dispatch(cmd("B")), Some(cmd("B")));
    assert!(c.state.pending.contains(&PendingOp::SignOutSession));
    assert_eq!(c.dispatch(cmd("B")), None);
    c.apply(Event::OpFinished {
        op: PendingOp::SignOutSession,
        error: Some("Wrong password".into()),
    });
    assert!(!c.state.pending.contains(&PendingOp::SignOutSession));
    assert_eq!(
        c.state.error_of(PendingOp::SignOutSession),
        Some(&Message::new("Wrong password"))
    );
}

fn open_room(c: &mut Core, id: &str) -> RoomId {
    let id = RoomId::new(id).unwrap();
    c.dispatch(Command::SelectRoom(id.clone()));
    id
}

#[test]
fn identity_warnings_of_every_room_count_and_the_open_room_shows_its_banner() {
    let mut c = signed_in();
    let r1 = open_room(&mut c, "!r1:x");
    let other = RoomId::new("!r2:x").unwrap();
    // A warning of a room that is not open is kept and makes a notice, but no banner.
    let ch = c.apply(Event::IdentityWarnings {
        room: other.clone(),
        users: vec![uid("@b:x")],
        was_verified: Vec::new(),
    });
    assert_eq!(ch, vec![Change::IdentityWarnings, Change::Notices]);
    assert!(c.state.trust.identity_warnings.is_empty());
    let ch = c.apply(Event::IdentityWarnings {
        room: r1.clone(),
        users: vec![uid("@b:x")],
        was_verified: Vec::new(),
    });
    assert_eq!(ch, vec![Change::IdentityWarnings]);
    assert_eq!(c.state.trust.identity_warnings, vec![uid("@b:x")]);
    assert!(
        c.apply(Event::IdentityWarnings {
            room: r1.clone(),
            users: vec![uid("@b:x")],
            was_verified: Vec::new(),
        })
        .is_empty()
    );
    // The same user turning into a verification violation is a change.
    let ch = c.apply(Event::IdentityWarnings {
        room: r1.clone(),
        users: vec![uid("@b:x")],
        was_verified: vec![uid("@b:x")],
    });
    assert_eq!(ch, vec![Change::IdentityWarnings, Change::Notices]);
    assert_eq!(c.state.trust.identity_was_verified, vec![uid("@b:x")]);
    // Moving to the other room shows its banner from the kept warning.
    open_room(&mut c, "!r2:x");
    assert_eq!(c.state.trust.identity_warnings, vec![uid("@b:x")]);
    assert!(c.state.trust.identity_was_verified.is_empty());
    // A room without warnings has no banner, and the notice stays while a room warns.
    open_room(&mut c, "!r3:x");
    assert!(c.state.trust.identity_warnings.is_empty());
    assert_eq!(c.state.notices.len(), 1);
}

#[test]
fn identity_commands_need_a_warned_user() {
    let mut c = signed_in();
    let r = open_room(&mut c, "!r1:x");
    let ack = Command::PinIdentity { user: uid("@b:x") };
    let wd = Command::WithdrawVerification { user: uid("@b:x") };
    assert_eq!(c.dispatch(ack.clone()), None);
    c.apply(Event::IdentityWarnings {
        room: r,
        users: vec![uid("@b:x")],
        was_verified: Vec::new(),
    });
    assert_eq!(c.dispatch(ack.clone()), Some(ack));
    assert_eq!(c.dispatch(wd.clone()), Some(wd));
    assert_eq!(
        c.dispatch(Command::WithdrawVerification { user: uid("@c:x") }),
        None
    );
}

#[test]
fn identity_failures_land_in_the_op_error() {
    let mut c = signed_in();
    let r = open_room(&mut c, "!r1:x");
    c.apply(Event::IdentityWarnings {
        room: r,
        users: vec![uid("@b:x")],
        was_verified: Vec::new(),
    });
    c.dispatch(Command::PinIdentity { user: uid("@b:x") });
    assert!(c.state.pending.contains(&PendingOp::PinIdentity));
    c.apply(Event::OpFinished {
        op: PendingOp::PinIdentity,
        error: Some("forbidden".into()),
    });
    assert!(!c.state.pending.contains(&PendingOp::PinIdentity));
    assert_eq!(
        c.state.error_of(PendingOp::PinIdentity),
        Some(&Message::new("forbidden"))
    );
    assert_eq!(c.state.error_of(PendingOp::WithdrawVerification), None);
}

#[test]
fn unknown_session_trust_is_not_unverified() {
    let mut c = signed_in();
    c.apply(Event::TrustChanged(TrustPart::CrossSigning(
        CrossSigning::Ready,
    )));
    c.apply(Event::TrustChanged(TrustPart::SessionUnknown));
    assert!(!c.state.trust.session_unverified());
    let ch = c.apply(Event::TrustChanged(TrustPart::SessionUnknown));
    assert!(ch.is_empty());
    c.apply(Event::TrustChanged(TrustPart::SessionVerified(false)));
    assert!(c.state.trust.session_unverified());
    c.apply(Event::TrustChanged(TrustPart::SessionUnknown));
    assert!(!c.state.trust.session_unverified());
}

#[test]
fn the_dehydration_switch_needs_recovery_and_a_key_to_turn_on() {
    let on = |key: &str| Command::SetDehydration {
        enabled: true,
        key: Zeroizing::new(key.into()),
    };
    let mut c = signed_in();
    // No recovery yet: nothing goes out.
    assert_eq!(c.dispatch(on("EsTc abcd")), None);
    c.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Enabled)));
    let ch = c.apply(Event::TrustChanged(TrustPart::Dehydration(
        crate::Dehydration::Off,
    )));
    assert_eq!(ch, vec![Change::Trust]);
    // Turning on without a key does nothing.
    assert_eq!(c.dispatch(on("  ")), None);
    assert!(c.dispatch(on("EsTc abcd")).is_some());
    assert!(c.state.pending.contains(&PendingOp::SetDehydration));
    // A second toggle while it runs does nothing.
    assert_eq!(c.dispatch(on("EsTc abcd")), None);
    c.apply(Event::OpFinished {
        op: PendingOp::SetDehydration,
        error: Some(Message::new("err.external")),
    });
    assert!(c.state.error_of(PendingOp::SetDehydration).is_some());
    // Off needs no key, and a new try clears the old error.
    let off = Command::SetDehydration {
        enabled: false,
        key: Zeroizing::new(String::new()),
    };
    assert!(c.dispatch(off).is_some());
    assert!(c.state.error_of(PendingOp::SetDehydration).is_none());
    assert!(!format!("{:?}", on("EsTc secret")).contains("secret"));
}

#[test]
fn a_server_without_dehydration_refuses_the_switch() {
    let mut c = signed_in();
    c.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Enabled)));
    c.apply(Event::TrustChanged(TrustPart::Dehydration(
        crate::Dehydration::Unsupported,
    )));
    assert_eq!(c.state.trust.dehydration, crate::Dehydration::Unsupported);
    let cmd = Command::SetDehydration {
        enabled: true,
        key: Zeroizing::new("EsTc abcd".into()),
    };
    assert_eq!(c.dispatch(cmd), None);
}
