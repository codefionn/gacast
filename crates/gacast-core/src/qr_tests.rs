use crate::login::{LinkDeviceState, LoginMethod, QrPhase};
use crate::state::{AuthState, Change, Command, Core, Event, PendingOp};
use crate::{Account, AccountId, Protection};

fn oauth() -> LoginMethod {
    LoginMethod::OAuth {
        issuer: "https://auth.x/".into(),
        can_register: true,
    }
}

fn discovered(methods: Vec<LoginMethod>) -> Core {
    let mut c = Core::new();
    c.dispatch(Command::DiscoverServer {
        server: "h.test".into(),
    });
    c.apply(Event::ServerDiscovered {
        server: "h.test".into(),
        methods,
    });
    c
}

fn start_qr(c: &mut Core) -> u64 {
    match c.dispatch(Command::LoginQr {
        server: "h.test".into(),
        flow: 0,
    }) {
        Some(Command::LoginQr { flow, .. }) => flow,
        other => panic!("flow not started: {other:?}"),
    }
}

fn phase(c: &Core) -> &QrPhase {
    match &c.state.auth {
        AuthState::QrLogin { phase, .. } => phase,
        other => panic!("not on the QR screen: {other:?}"),
    }
}

fn signed_in() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:h.test").unwrap(),
        homeserver: "h.test".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c
}

#[test]
fn qr_login_needs_the_qr_method() {
    let mut c = discovered(vec![oauth()]);
    assert_eq!(
        c.dispatch(Command::LoginQr {
            server: "h.test".into(),
            flow: 0
        }),
        None
    );
    assert!(c.state.pending.is_empty());
    assert!(
        c.dispatch(Command::LoginQrScanned {
            server: "h.test".into(),
            flow: 0,
            data: vec![1]
        })
        .is_none()
    );
}

#[test]
fn qr_phases_run_from_code_to_check_code_to_waiting() {
    let mut c = discovered(vec![oauth(), LoginMethod::Qr]);
    let flow = start_qr(&mut c);
    assert!(c.state.pending.contains(&PendingOp::Login));
    assert_eq!(c.state.login_flow, Some(flow));

    let ch = c.apply(Event::LoginQrPhase {
        flow,
        phase: QrPhase::ShowingCode {
            qr: b"MATRIX".to_vec(),
        },
    });
    assert_eq!(ch, [Change::Auth]);
    assert_eq!(
        phase(&c),
        &QrPhase::ShowingCode {
            qr: b"MATRIX".to_vec()
        }
    );

    c.apply(Event::LoginQrPhase {
        flow,
        phase: QrPhase::EnterCheckCode,
    });
    assert_eq!(phase(&c), &QrPhase::EnterCheckCode);

    // The UI passes flow 0. Core names the open sign-in flow.
    assert_eq!(
        c.dispatch(Command::SubmitCheckCode { flow: 0, code: 42 }),
        Some(Command::SubmitCheckCode { flow, code: 42 })
    );
    assert_eq!(phase(&c), &QrPhase::WaitingForOther);
    // A second submit has nothing to answer.
    assert_eq!(
        c.dispatch(Command::SubmitCheckCode { flow: 0, code: 42 }),
        None
    );

    c.apply(Event::LoginQrPhase {
        flow,
        phase: QrPhase::Done,
    });
    assert_eq!(phase(&c), &QrPhase::Done);
}

#[test]
fn scanning_shows_a_check_code_for_the_other_device() {
    let mut c = discovered(vec![oauth(), LoginMethod::Qr]);
    let Some(Command::LoginQrScanned { flow, data, .. }) = c.dispatch(Command::LoginQrScanned {
        server: "h.test".into(),
        flow: 0,
        data: vec![7, 7],
    }) else {
        panic!("not started");
    };
    assert_eq!(data, vec![7, 7]);
    c.apply(Event::LoginQrPhase {
        flow,
        phase: QrPhase::ShowCheckCode { code: 7 },
    });
    assert_eq!(phase(&c), &QrPhase::ShowCheckCode { code: 7 });
    // Typing a code here makes no sense: the other device asks for it.
    assert_eq!(
        c.dispatch(Command::SubmitCheckCode { flow: 0, code: 7 }),
        None
    );
}

#[test]
fn a_check_code_is_two_digits_and_only_taken_when_asked_for() {
    let mut c = discovered(vec![oauth(), LoginMethod::Qr]);
    let flow = start_qr(&mut c);
    // Before the other device scanned, there is nothing to answer.
    assert_eq!(
        c.dispatch(Command::SubmitCheckCode { flow: 0, code: 1 }),
        None
    );
    c.apply(Event::LoginQrPhase {
        flow,
        phase: QrPhase::EnterCheckCode,
    });
    assert_eq!(
        c.dispatch(Command::SubmitCheckCode { flow: 0, code: 100 }),
        None
    );
    assert_eq!(phase(&c), &QrPhase::EnterCheckCode);
    assert!(
        c.dispatch(Command::SubmitCheckCode { flow: 0, code: 99 })
            .is_some()
    );
}

#[test]
fn a_failed_qr_login_keeps_its_reason_until_the_user_goes_back() {
    let mut c = discovered(vec![oauth(), LoginMethod::Qr]);
    let flow = start_qr(&mut c);
    c.apply(Event::LoginQrPhase {
        flow,
        phase: QrPhase::EnterCheckCode,
    });
    c.dispatch(Command::SubmitCheckCode { flow: 0, code: 11 });
    c.apply(Event::LoginFailed {
        flow,
        message: "The check code did not match".into(),
    });
    assert_eq!(
        phase(&c),
        &QrPhase::Failed("The check code did not match".into())
    );
    assert!(c.state.pending.is_empty());
    assert_eq!(c.state.login_flow, None);
    // Back to the choice. The flow is over, so the adapter hears nothing.
    assert_eq!(c.dispatch(Command::CancelLogin), None);
    assert!(matches!(c.state.auth, AuthState::Choose { .. }));
}

#[test]
fn cancel_leaves_every_qr_phase_and_stale_events_are_ignored() {
    for p in [
        QrPhase::ShowingCode { qr: vec![1] },
        QrPhase::EnterCheckCode,
        QrPhase::ShowCheckCode { code: 3 },
    ] {
        let mut c = discovered(vec![oauth(), LoginMethod::Qr]);
        let flow = start_qr(&mut c);
        c.apply(Event::LoginQrPhase { flow, phase: p });
        assert_eq!(c.dispatch(Command::CancelLogin), Some(Command::CancelLogin));
        assert!(matches!(
            c.state.auth,
            AuthState::Choose { error: None, .. }
        ));
        assert!(c.state.pending.is_empty());
        assert_eq!(c.state.login_flow, None);
        // The cancelled flow's late events change nothing.
        c.apply(Event::LoginQrPhase {
            flow,
            phase: QrPhase::EnterCheckCode,
        });
        c.apply(Event::LoginFailed {
            flow,
            message: "late".into(),
        });
        assert!(matches!(
            c.state.auth,
            AuthState::Choose { error: None, .. }
        ));
    }
}

#[test]
fn cancel_before_the_first_phase_stops_the_flow() {
    let mut c = discovered(vec![oauth(), LoginMethod::Qr]);
    let first = start_qr(&mut c);
    assert_eq!(c.dispatch(Command::CancelLogin), Some(Command::CancelLogin));
    let second = start_qr(&mut c);
    assert_ne!(first, second);
    c.apply(Event::LoginQrPhase {
        flow: first,
        phase: QrPhase::EnterCheckCode,
    });
    assert!(matches!(c.state.auth, AuthState::Choose { .. }));
}

#[test]
fn a_qr_failure_from_the_generic_path_returns_to_the_choice() {
    let mut c = discovered(vec![oauth(), LoginMethod::Qr]);
    let flow = start_qr(&mut c);
    c.apply(Event::LoginQrPhase {
        flow,
        phase: QrPhase::WaitingForOther,
    });
    c.apply(Event::AuthFailed("no".into()));
    assert!(matches!(
        c.state.auth,
        AuthState::Choose { error: Some(_), .. }
    ));
}

fn link(c: &mut Core) -> u64 {
    match c.dispatch(Command::LinkDevice { flow: 0 }) {
        Some(Command::LinkDevice { flow }) => flow,
        other => panic!("link not started: {other:?}"),
    }
}

#[test]
fn linking_needs_a_signed_in_account_and_runs_one_at_a_time() {
    let mut c = Core::new();
    assert_eq!(c.dispatch(Command::LinkDevice { flow: 0 }), None);
    let mut c = signed_in();
    let flow = link(&mut c);
    assert_eq!(c.state.link_device, Some(LinkDeviceState::Waiting));
    assert_eq!(c.dispatch(Command::LinkDevice { flow: 0 }), None);
    assert_eq!(
        c.dispatch(Command::LinkDeviceScanned {
            flow: 0,
            data: vec![1]
        }),
        None
    );
    assert_eq!(c.state.link_flow, Some(flow));
}

#[test]
fn link_device_phases_and_check_code() {
    let mut c = signed_in();
    let flow = link(&mut c);
    let ch = c.apply(Event::LinkDevicePhase {
        flow,
        state: LinkDeviceState::ShowingCode { qr: vec![9] },
    });
    assert_eq!(ch, [Change::LinkDevice]);
    c.apply(Event::LinkDevicePhase {
        flow,
        state: LinkDeviceState::EnterCheckCode,
    });
    assert_eq!(
        c.dispatch(Command::SubmitCheckCode { flow: 0, code: 5 }),
        Some(Command::SubmitCheckCode { flow, code: 5 })
    );
    assert_eq!(c.state.link_device, Some(LinkDeviceState::Waiting));
    c.apply(Event::LinkDevicePhase {
        flow,
        state: LinkDeviceState::ConfirmInBrowser {
            url: "https://auth.x/consent".into(),
        },
    });
    c.apply(Event::LinkDevicePhase {
        flow,
        state: LinkDeviceState::Done,
    });
    assert_eq!(c.state.link_device, Some(LinkDeviceState::Done));
    // Done is final: stale events do not reopen it, and closing it tells the
    // adapter nothing.
    c.apply(Event::LinkDevicePhase {
        flow,
        state: LinkDeviceState::EnterCheckCode,
    });
    assert_eq!(c.state.link_device, Some(LinkDeviceState::Done));
    assert_eq!(c.dispatch(Command::CancelLinkDevice), None);
    assert_eq!(c.state.link_device, None);
}

#[test]
fn scanned_link_shows_a_check_code_and_cancel_stops_it() {
    let mut c = signed_in();
    let Some(Command::LinkDeviceScanned { flow, .. }) = c.dispatch(Command::LinkDeviceScanned {
        flow: 0,
        data: vec![1, 2],
    }) else {
        panic!("not started");
    };
    c.apply(Event::LinkDevicePhase {
        flow,
        state: LinkDeviceState::ShowCheckCode { code: 63 },
    });
    assert_eq!(
        c.state.link_device,
        Some(LinkDeviceState::ShowCheckCode { code: 63 })
    );
    assert_eq!(
        c.dispatch(Command::CancelLinkDevice),
        Some(Command::CancelLinkDevice)
    );
    assert_eq!(c.state.link_device, None);
    c.apply(Event::LinkDevicePhase {
        flow,
        state: LinkDeviceState::Done,
    });
    assert_eq!(c.state.link_device, None);
}

#[test]
fn a_link_failure_is_shown_and_can_be_closed() {
    let mut c = signed_in();
    let flow = link(&mut c);
    c.apply(Event::LinkDevicePhase {
        flow,
        state: LinkDeviceState::Failed("wrong code".into()),
    });
    assert_eq!(
        c.state.link_device,
        Some(LinkDeviceState::Failed("wrong code".into()))
    );
    // A new attempt may start from a failed one.
    let second = link(&mut c);
    assert_ne!(flow, second);
}

#[test]
fn a_check_code_goes_to_the_flow_that_asked_for_it() {
    // A QR sign-in and a device link are never open together, but each
    // check code names its own flow, so neither can take the other's.
    let mut c = discovered(vec![oauth(), LoginMethod::Qr]);
    let login_flow = start_qr(&mut c);
    c.apply(Event::LoginQrPhase {
        flow: login_flow,
        phase: QrPhase::EnterCheckCode,
    });
    assert_eq!(
        c.dispatch(Command::SubmitCheckCode { flow: 0, code: 3 }),
        Some(Command::SubmitCheckCode {
            flow: login_flow,
            code: 3
        })
    );
    let mut c = signed_in();
    let link_flow = link(&mut c);
    c.apply(Event::LinkDevicePhase {
        flow: link_flow,
        state: LinkDeviceState::EnterCheckCode,
    });
    assert_eq!(
        c.dispatch(Command::SubmitCheckCode { flow: 0, code: 4 }),
        Some(Command::SubmitCheckCode {
            flow: link_flow,
            code: 4
        })
    );
}

#[test]
fn switching_away_from_a_running_link_forwards_its_cancel() {
    let mut c = signed_in();
    let flow = link(&mut c);
    c.apply(Event::LinkDevicePhase {
        flow,
        state: LinkDeviceState::ShowingCode { qr: vec![1] },
    });
    // The account goes away (session ended, sign-out): the grant must stop.
    c.apply(Event::SignedOut(AccountId::new("@a:h.test").unwrap()));
    assert_eq!(c.take_forwards(), vec![Command::CancelLinkDevice]);
    assert_eq!(c.state.link_device, None);
    assert!(c.take_forwards().is_empty(), "drained once");
}

#[test]
fn a_finished_link_forwards_nothing_when_the_account_goes() {
    let mut c = signed_in();
    let flow = link(&mut c);
    c.apply(Event::LinkDevicePhase {
        flow,
        state: LinkDeviceState::Done,
    });
    c.apply(Event::SignedOut(AccountId::new("@a:h.test").unwrap()));
    assert!(c.take_forwards().is_empty());
}

// Adding a second account shows the sign-in screen with an active account behind it. The
// scanner must open there, so a rule about "no active account" is wrong.
#[test]
fn the_login_scanner_opens_while_a_second_account_is_added() {
    use crate::QrPurpose;
    let mut c = signed_in();
    assert_eq!(c.dispatch(Command::StartQrScan(QrPurpose::Login)), None);
    c.dispatch(Command::DiscoverServer {
        server: "h.test".into(),
    });
    c.apply(Event::ServerDiscovered {
        server: "h.test".into(),
        methods: vec![oauth()],
    });
    assert!(c.state.active_account.is_some());
    assert_eq!(
        c.dispatch(Command::StartQrScan(QrPurpose::Login)),
        Some(Command::StartQrScan(QrPurpose::Login))
    );
    assert_eq!(c.state.qr_scan, Some(QrPurpose::Login));
}
