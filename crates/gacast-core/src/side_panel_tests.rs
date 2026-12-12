use crate::{
    Account, AccountId, Change, Command, Core, Event, PendingOp, Protection, SidePanel, UserId,
    Verification, VerificationPhase,
};

fn signed_in() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    // These tests are about verifying with other people, which is off by default.
    c.apply(Event::PeerVerificationLoaded(true));
    c
}

fn flow(incoming: bool, phase: VerificationPhase) -> Verification {
    Verification {
        id: "flow1".into(),
        other_user: UserId::new("@b:x").unwrap(),
        other_device: None,
        incoming,
        self_verification: false,
        phase,
    }
}

fn open(c: &mut Core, v: Verification) -> Vec<Change> {
    c.apply(Event::VerificationChanged(Some(v)))
}

#[test]
fn an_incoming_request_opens_no_panel_until_it_is_accepted() {
    let mut c = signed_in();
    open(&mut c, flow(true, VerificationPhase::Requested));
    assert_eq!(c.state.side_panel, None);
    assert_eq!(
        c.dispatch(Command::AcceptVerification),
        Some(Command::AcceptVerification)
    );
    assert_eq!(c.state.side_panel, Some(SidePanel::Verification));
}

#[test]
fn a_request_from_a_verify_button_opens_the_panel_at_once() {
    let mut c = signed_in();
    let cmd = Command::RequestUserVerification {
        user: UserId::new("@b:x").unwrap(),
    };
    assert!(c.dispatch(cmd).is_some());
    assert_eq!(c.state.side_panel, Some(SidePanel::Verification));
    // The flow shows up later and the panel stays.
    c.apply(Event::OpFinished {
        op: PendingOp::RequestVerification,
        error: None,
    });
    assert_eq!(c.state.side_panel, Some(SidePanel::Verification));
    open(&mut c, flow(false, VerificationPhase::Requested));
    assert_eq!(c.state.side_panel, Some(SidePanel::Verification));
}

#[test]
fn closing_the_panel_while_sending_cancels_the_flow_that_arrives() {
    let mut c = signed_in();
    let cmd = Command::RequestUserVerification {
        user: UserId::new("@b:x").unwrap(),
    };
    assert!(c.dispatch(cmd).is_some());
    // No flow exists yet: the adapter is told to stop the request, and a flow that already
    // got away is cancelled when it arrives.
    assert_eq!(
        c.dispatch(Command::CloseSidePanel),
        Some(Command::CancelVerification)
    );
    assert_eq!(c.state.side_panel, None);
    c.apply(Event::OpFinished {
        op: PendingOp::RequestVerification,
        error: None,
    });
    assert!(c.take_forwards().is_empty());
    open(&mut c, flow(false, VerificationPhase::Requested));
    assert_eq!(c.take_forwards(), vec![Command::CancelVerification]);
    assert_eq!(c.state.side_panel, None);
    // Its end is ours: it is dropped and leaves no notice.
    open(
        &mut c,
        flow(false, VerificationPhase::Cancelled("by us".into())),
    );
    assert!(c.state.trust.verification.is_none());
    assert!(c.state.notices.is_empty());
}

#[test]
fn a_close_while_sending_does_not_outlive_a_failed_request() {
    let mut c = signed_in();
    let cmd = Command::RequestUserVerification {
        user: UserId::new("@b:x").unwrap(),
    };
    c.dispatch(cmd);
    c.dispatch(Command::CloseSidePanel);
    c.apply(Event::OpFinished {
        op: PendingOp::RequestVerification,
        error: Some("no".into()),
    });
    open(&mut c, flow(false, VerificationPhase::Requested));
    assert!(c.take_forwards().is_empty());
}

#[test]
fn a_failed_request_closes_the_panel() {
    let mut c = signed_in();
    let cmd = Command::RequestUserVerification {
        user: UserId::new("@b:x").unwrap(),
    };
    c.dispatch(cmd);
    let ch = c.apply(Event::OpFinished {
        op: PendingOp::RequestVerification,
        error: Some("no".into()),
    });
    assert!(ch.contains(&Change::SidePanel));
    assert_eq!(c.state.side_panel, None);
}

#[test]
fn closing_the_panel_cancels_an_open_flow() {
    let mut c = signed_in();
    open(&mut c, flow(true, VerificationPhase::Requested));
    c.dispatch(Command::AcceptVerification);
    open(&mut c, flow(true, VerificationPhase::Ready));
    assert_eq!(
        c.dispatch(Command::CloseSidePanel),
        Some(Command::CancelVerification)
    );
    assert_eq!(c.state.side_panel, None);
    // The adapter answers with the cancelled flow: it is dropped and leaves no notice.
    open(
        &mut c,
        flow(true, VerificationPhase::Cancelled("by us".into())),
    );
    assert!(c.state.trust.verification.is_none());
    assert!(c.state.notices.is_empty());
    assert_eq!(c.take_forwards(), vec![Command::DismissVerification]);
}

#[test]
fn done_closes_the_panel_and_clears_the_flow() {
    let mut c = signed_in();
    c.dispatch(Command::RequestSelfVerification);
    open(&mut c, flow(false, VerificationPhase::Done));
    // The finished flow stays on screen until Done.
    assert_eq!(c.state.side_panel, Some(SidePanel::Verification));
    assert!(c.state.trust.verification.is_some());
    assert_eq!(
        c.dispatch(Command::CloseSidePanel),
        Some(Command::DismissVerification)
    );
    assert_eq!(c.state.side_panel, None);
    assert!(c.state.trust.verification.is_none());
}

#[test]
fn the_panel_goes_with_its_flow() {
    let mut c = signed_in();
    open(&mut c, flow(true, VerificationPhase::Requested));
    c.dispatch(Command::AcceptVerification);
    let ch = c.apply(Event::VerificationChanged(None));
    assert!(ch.contains(&Change::SidePanel));
    assert_eq!(c.state.side_panel, None);
}

#[test]
fn closing_with_nothing_open_forwards_nothing() {
    let mut c = signed_in();
    assert_eq!(c.dispatch(Command::CloseSidePanel), None);
    assert_eq!(c.state.side_panel, None);
}

#[test]
fn a_new_incoming_request_closes_a_panel_left_on_a_finished_flow() {
    let mut c = signed_in();
    c.dispatch(Command::RequestSelfVerification);
    open(&mut c, flow(false, VerificationPhase::Done));
    assert_eq!(c.state.side_panel, Some(SidePanel::Verification));
    let mut other = flow(true, VerificationPhase::Requested);
    other.id = "flow2".into();
    let ch = open(&mut c, other);
    assert!(ch.contains(&Change::SidePanel));
    assert_eq!(c.state.side_panel, None);
    assert_eq!(c.state.active_notices().count(), 1);
}

#[test]
fn an_incoming_request_arriving_while_ours_is_sent_closes_the_panel() {
    let mut c = signed_in();
    c.dispatch(Command::RequestSelfVerification);
    open(&mut c, flow(true, VerificationPhase::Requested));
    assert_eq!(c.state.side_panel, None);
}

#[test]
fn closing_the_panel_during_a_pending_request_stops_it_and_lets_a_new_one_through() {
    let mut c = signed_in();
    let ask = || Command::RequestUserVerification {
        user: UserId::new("@b:x").unwrap(),
    };
    assert!(c.dispatch(ask()).is_some());
    // The adapter still waits for the other user: it is told to stop.
    assert_eq!(
        c.dispatch(Command::CloseSidePanel),
        Some(Command::CancelVerification)
    );
    assert_eq!(c.state.side_panel, None);
    // Refused until the adapter reports the request finished.
    assert_eq!(c.dispatch(ask()), None);
    c.apply(Event::OpFinished {
        op: PendingOp::RequestVerification,
        error: None,
    });
    assert!(c.dispatch(ask()).is_some());
    assert_eq!(c.state.side_panel, Some(SidePanel::Verification));
}

fn panels() -> [SidePanel; 2] {
    [
        SidePanel::User(UserId::new("@b:x").unwrap()),
        SidePanel::Members,
    ]
}

fn with_panel(panel: &SidePanel) -> Core {
    let mut c = signed_in();
    c.dispatch(Command::SelectRoom(crate::RoomId::new("!r:x").unwrap()));
    match panel {
        SidePanel::User(u) => {
            c.dispatch(Command::OpenUserPanel(u.clone()));
        }
        _ => {
            c.dispatch(Command::OpenMembers);
        }
    }
    assert_eq!(c.state.side_panel.as_ref(), Some(panel));
    c
}

#[test]
fn an_incoming_request_leaves_a_user_panel_or_the_member_list_open() {
    for panel in panels() {
        let mut c = with_panel(&panel);
        open(&mut c, flow(true, VerificationPhase::Requested));
        assert_eq!(c.state.side_panel.as_ref(), Some(&panel));
        assert_eq!(c.state.active_notices().count(), 1);
    }
}

#[test]
fn the_end_of_an_unanswered_incoming_request_leaves_the_panel_open() {
    for panel in panels() {
        let mut c = with_panel(&panel);
        open(&mut c, flow(true, VerificationPhase::Requested));
        let ch = c.apply(Event::VerificationChanged(None));
        assert!(!ch.contains(&Change::SidePanel));
        assert_eq!(c.state.side_panel.as_ref(), Some(&panel));
    }
}

#[test]
fn dismissing_a_finished_flow_leaves_the_panel_open() {
    for panel in panels() {
        let mut c = with_panel(&panel);
        open(&mut c, flow(true, VerificationPhase::Done));
        c.dispatch(Command::DismissVerification);
        assert_eq!(c.state.trust.verification, None);
        assert_eq!(c.state.side_panel.as_ref(), Some(&panel));
    }
}

#[test]
fn a_failed_request_leaves_a_user_panel_or_the_member_list_open() {
    for panel in panels() {
        let mut c = with_panel(&panel);
        c.state.pending.insert(PendingOp::RequestVerification);
        c.apply(Event::OpFinished {
            op: PendingOp::RequestVerification,
            error: Some("no".into()),
        });
        assert_eq!(c.state.side_panel.as_ref(), Some(&panel));
    }
}

/// The adapter lets a send that has begun finish, so the Cancel button's flow is cancelled
/// by core when it arrives, even after the request reported done.
#[test]
fn cancel_while_sending_cancels_the_flow_that_arrives() {
    let mut c = signed_in();
    let cmd = Command::RequestUserVerification {
        user: UserId::new("@b:x").unwrap(),
    };
    assert!(c.dispatch(cmd).is_some());
    assert_eq!(
        c.dispatch(Command::CancelVerification),
        Some(Command::CancelVerification)
    );
    c.apply(Event::OpFinished {
        op: PendingOp::RequestVerification,
        error: None,
    });
    assert!(c.take_forwards().is_empty());
    open(&mut c, flow(false, VerificationPhase::Requested));
    assert_eq!(c.take_forwards(), vec![Command::CancelVerification]);
}

#[test]
fn with_peer_verification_off_another_persons_request_is_cancelled_unseen() {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    // Before the saved setting arrives the request is held: no notice, nothing cancelled.
    open(&mut c, flow(true, VerificationPhase::Requested));
    assert!(c.take_forwards().is_empty());
    assert_eq!(c.state.active_notices().count(), 0);
    // The setting says off: the request is cancelled and leaves nothing behind.
    c.apply(Event::PeerVerificationLoaded(false));
    assert_eq!(c.take_forwards(), [Command::CancelVerification]);
    assert_eq!(c.state.trust.verification, None);
    // A new one is cancelled as it comes in.
    let mut next = flow(true, VerificationPhase::Requested);
    next.id = "flow2".into();
    open(&mut c, next);
    assert_eq!(c.take_forwards(), [Command::CancelVerification]);
    assert_eq!(c.state.active_notices().count(), 0);
    assert_eq!(c.state.side_panel, None);
    // Nor can the user start one.
    let ask = Command::RequestUserVerification {
        user: UserId::new("@b:x").unwrap(),
    };
    assert_eq!(c.dispatch(ask.clone()), None);
    // Turned on, both work again.
    assert_eq!(
        c.dispatch(Command::SetPeerVerification(true)),
        Some(Command::SetPeerVerification(true))
    );
    assert!(c.dispatch(ask).is_some());
}

#[test]
fn with_peer_verification_off_the_own_sessions_still_verify_each_other() {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c.apply(Event::PeerVerificationLoaded(false));
    let mut own = flow(true, VerificationPhase::Requested);
    own.self_verification = true;
    own.other_user = UserId::new("@a:x").unwrap();
    open(&mut c, own);
    assert!(c.take_forwards().is_empty());
    assert_eq!(c.state.active_notices().count(), 1);
    assert_eq!(
        c.dispatch(Command::AcceptVerification),
        Some(Command::AcceptVerification)
    );
}
