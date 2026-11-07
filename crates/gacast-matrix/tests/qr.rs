//! QR login (MSC4108) against Synapse with MAS, in both directions, and a
//! wrong check code. Approval in the browser is the testbed's `FormBrowser`.
//!
//! Exclusions (Synapse only, QR login needs Stack::Mas and MSC4108):
//!
//! - `new_device_shows_the_code_and_a_signed_in_device_scans_it`: QrLogin
//! - `signed_in_device_shows_the_code_and_the_new_device_scans_it`: QrLogin
//! - `a_wrong_check_code_fails_cleanly_in_both_directions`: QrLogin

use gacast_core::{AuthState, Command, LinkDeviceState, LoginMethod, QrPhase, SyncState};
use gacast_testbed::{ServerKind, Stack, Testbed};
use tempfile::tempdir;
use url::Url;

mod common;
use common::*;

const PW: &str = "Sup3r-secret-pw";

fn server(tb: &Testbed) -> String {
    tb.homeserver_url().to_string()
}

async fn discover(app: &App, tb: &Testbed) -> Vec<LoginMethod> {
    app.dispatch(Command::DiscoverServer { server: server(tb) });
    app.wait_for("the sign-in methods", |l| {
        matches!(l.core.state().auth, AuthState::Choose { .. })
    })
    .await;
    match &app.sink.lock().core.state().auth {
        AuthState::Choose { methods, .. } => methods.clone(),
        other => panic!("{other:?}"),
    }
}

/// Starts MAS and Synapse with `alice` signed in through OAuth.
async fn alice(tb: &Testbed, dir: &std::path::Path) -> App {
    tb.mas_register_user("alice", PW).await.expect("mas user");
    let app = App::start(dir);
    let methods = discover(&app, tb).await;
    assert!(methods.contains(&LoginMethod::Qr), "{methods:?}");
    app.dispatch(Command::LoginOAuth {
        flow: 0,
        server: server(tb),
        register: false,
    });
    app.wait_for("the browser url", |l| {
        matches!(l.core.state().auth, AuthState::WaitingForBrowser { .. })
    })
    .await;
    let url = match &app.sink.lock().core.state().auth {
        AuthState::WaitingForBrowser { url, .. } => Url::parse(url).unwrap(),
        other => panic!("{other:?}"),
    };
    let outcome = tb
        .browser()
        .unwrap()
        .complete(url, "alice", PW)
        .await
        .expect("browser flow");
    assert!(outcome.delivered, "{outcome:?}");
    ready(&app).await;
    app
}

async fn ready(app: &App) {
    app.wait_for("ready", |l| l.core.state().auth == AuthState::Ready)
        .await;
}

fn qr_phase(app: &App) -> Option<QrPhase> {
    match &app.sink.lock().core.state().auth {
        AuthState::QrLogin { phase, .. } => Some(phase.clone()),
        _ => None,
    }
}

fn link_state(app: &App) -> Option<LinkDeviceState> {
    app.sink.lock().core.state().link_device.clone()
}

async fn qr_code_of_new_device(app: &App) -> Vec<u8> {
    app.wait_for("the new device's QR code", |l| {
        matches!(
            &l.core.state().auth,
            AuthState::QrLogin {
                phase: QrPhase::ShowingCode { .. },
                ..
            }
        )
    })
    .await;
    match qr_phase(app) {
        Some(QrPhase::ShowingCode { qr }) => qr,
        other => panic!("{other:?}"),
    }
}

async fn qr_code_of_alice(app: &App) -> Vec<u8> {
    app.wait_for("alice's QR code", |l| {
        matches!(
            l.core.state().link_device,
            Some(LinkDeviceState::ShowingCode { .. })
        )
    })
    .await;
    match link_state(app) {
        Some(LinkDeviceState::ShowingCode { qr }) => qr,
        other => panic!("{other:?}"),
    }
}

/// Alice types the code the new device shows into MAS's approval page.
async fn approve(tb: &Testbed, new: &App, url: &str) {
    new.wait_for("the new device to show its user code", |l| {
        matches!(
            &l.core.state().auth,
            AuthState::QrLogin {
                phase: QrPhase::ShowUserCode { .. },
                ..
            }
        )
    })
    .await;
    let Some(QrPhase::ShowUserCode { code }) = qr_phase(new) else {
        panic!("no user code");
    };
    tb.browser()
        .unwrap()
        .with_device_code(code)
        .complete_device(Url::parse(url).unwrap(), "alice", PW)
        .await
        .expect("approval in the browser");
}

/// The new session is alice's, has its own device and syncs.
async fn assert_new_session(new: &App, old: &App) {
    ready(new).await;
    new.wait_for("sync", |l| l.core.state().sync == SyncState::Syncing)
        .await;
    let g = new.sink.lock();
    let o = old.sink.lock();
    assert_eq!(
        g.core.state().accounts[0].id.as_str(),
        "@alice:synapse.test"
    );
    assert_eq!(g.blobs.len(), 1, "the new session reaches the app");
    assert!(g.blobs[0].1.as_str().contains("\"oauth\""));
    assert_ne!(
        g.blobs[0].1.as_str(),
        o.blobs[0].1.as_str(),
        "a different session"
    );
}

async fn new_device_shows_the_code_and_a_signed_in_device_scans_it(_kind: ServerKind) {
    let tb = Testbed::start(Stack::Mas).await.expect("start mas");
    let old_dir = tempdir().unwrap();
    let old = alice(&tb, old_dir.path()).await;

    let new_dir = tempdir().unwrap();
    let new = App::start(new_dir.path());
    discover(&new, &tb).await;
    new.dispatch(Command::LoginQr {
        flow: 0,
        server: server(&tb),
    });
    let qr = qr_code_of_new_device(&new).await;
    assert!(qr.starts_with(b"MATRIX"));

    // Alice's session scans it and shows the check code.
    old.dispatch(Command::LinkDeviceScanned { flow: 0, data: qr });
    old.wait_for("a check code on alice's side", |l| {
        matches!(
            l.core.state().link_device,
            Some(LinkDeviceState::ShowCheckCode { .. })
        )
    })
    .await;
    let Some(LinkDeviceState::ShowCheckCode { code }) = link_state(&old) else {
        panic!("no check code");
    };
    new.wait_for("the new device asks for the code", |l| {
        matches!(
            &l.core.state().auth,
            AuthState::QrLogin {
                phase: QrPhase::EnterCheckCode,
                ..
            }
        )
    })
    .await;
    // Core only takes the code in the phase that asks for it, and the
    // adapter's flow is waiting on it.
    new.dispatch(Command::SubmitCheckCode { flow: 0, code });
    assert_eq!(qr_phase(&new), Some(QrPhase::WaitingForOther));

    // MAS asks alice to approve the new device.
    old.wait_for("the approval page", |l| {
        matches!(
            l.core.state().link_device,
            Some(LinkDeviceState::ConfirmInBrowser { .. })
        )
    })
    .await;
    let Some(LinkDeviceState::ConfirmInBrowser { url }) = link_state(&old) else {
        panic!("no url");
    };
    approve(&tb, &new, &url).await;

    old.wait_for("the link to finish", |l| {
        l.core.state().link_device == Some(LinkDeviceState::Done)
    })
    .await;
    assert_new_session(&new, &old).await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    new_device_shows_the_code_and_a_signed_in_device_scans_it,
    needs = [Capability::QrLogin]
);

async fn signed_in_device_shows_the_code_and_the_new_device_scans_it(_kind: ServerKind) {
    let tb = Testbed::start(Stack::Mas).await.expect("start mas");
    let old_dir = tempdir().unwrap();
    let old = alice(&tb, old_dir.path()).await;

    old.dispatch(Command::LinkDevice { flow: 0 });
    let qr = qr_code_of_alice(&old).await;
    assert!(qr.starts_with(b"MATRIX"));

    let new_dir = tempdir().unwrap();
    let new = App::start(new_dir.path());
    discover(&new, &tb).await;
    new.dispatch(Command::LoginQrScanned {
        flow: 0,
        server: server(&tb),
        data: qr,
    });
    new.wait_for("a check code on the new device", |l| {
        matches!(
            &l.core.state().auth,
            AuthState::QrLogin {
                phase: QrPhase::ShowCheckCode { .. },
                ..
            }
        )
    })
    .await;
    let Some(QrPhase::ShowCheckCode { code }) = qr_phase(&new) else {
        panic!("no check code");
    };
    old.wait_for("alice asks for the code", |l| {
        l.core.state().link_device == Some(LinkDeviceState::EnterCheckCode)
    })
    .await;
    old.dispatch(Command::SubmitCheckCode { flow: 0, code });

    old.wait_for("the approval page", |l| {
        matches!(
            l.core.state().link_device,
            Some(LinkDeviceState::ConfirmInBrowser { .. })
        )
    })
    .await;
    let Some(LinkDeviceState::ConfirmInBrowser { url }) = link_state(&old) else {
        panic!("no url");
    };
    approve(&tb, &new, &url).await;

    old.wait_for("the link to finish", |l| {
        l.core.state().link_device == Some(LinkDeviceState::Done)
    })
    .await;
    assert_new_session(&new, &old).await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    signed_in_device_shows_the_code_and_the_new_device_scans_it,
    needs = [Capability::QrLogin]
);

async fn a_wrong_check_code_fails_cleanly_in_both_directions(_kind: ServerKind) {
    let tb = Testbed::start(Stack::Mas).await.expect("start mas");
    let old_dir = tempdir().unwrap();
    let old = alice(&tb, old_dir.path()).await;

    // The new device shows the code, alice scans it, the new device types
    // a code that is not the one alice shows.
    let new_dir = tempdir().unwrap();
    let new = App::start(new_dir.path());
    discover(&new, &tb).await;
    new.dispatch(Command::LoginQr {
        flow: 0,
        server: server(&tb),
    });
    let qr = qr_code_of_new_device(&new).await;
    old.dispatch(Command::LinkDeviceScanned { flow: 0, data: qr });
    old.wait_for("a check code on alice's side", |l| {
        matches!(
            l.core.state().link_device,
            Some(LinkDeviceState::ShowCheckCode { .. })
        )
    })
    .await;
    let Some(LinkDeviceState::ShowCheckCode { code }) = link_state(&old) else {
        panic!("no check code");
    };
    new.wait_for("the new device asks for the code", |l| {
        matches!(
            &l.core.state().auth,
            AuthState::QrLogin {
                phase: QrPhase::EnterCheckCode,
                ..
            }
        )
    })
    .await;
    new.dispatch(Command::SubmitCheckCode {
        flow: 0,
        code: (code + 1) % 100,
    });
    new.wait_for("the new device to fail", |l| {
        matches!(
            &l.core.state().auth,
            AuthState::QrLogin {
                phase: QrPhase::Failed(_),
                ..
            }
        )
    })
    .await;
    {
        let g = new.sink.lock();
        let AuthState::QrLogin {
            phase: QrPhase::Failed(why),
            ..
        } = &g.core.state().auth
        else {
            panic!("not failed");
        };
        assert_eq!(*why, "err.check_code_mismatch");
        assert!(g.core.state().pending.is_empty());
        assert!(g.core.state().accounts.is_empty());
        assert!(g.blobs.is_empty(), "no session was made");
    }
    // Back to the choice, which still offers QR.
    new.dispatch(Command::CancelLogin);
    assert!(matches!(
        new.sink.lock().core.state().auth,
        AuthState::Choose { error: None, .. }
    ));
    // Alice's side ends too: it either fails or the user cancels.
    old.dispatch(Command::CancelLinkDevice);
    assert_eq!(link_state(&old), None);

    // The other way round: alice shows the code, the new device scans it,
    // alice types a wrong code and her link fails with the reason.
    old.dispatch(Command::LinkDevice { flow: 0 });
    let qr = qr_code_of_alice(&old).await;
    new.dispatch(Command::LoginQrScanned {
        flow: 0,
        server: server(&tb),
        data: qr,
    });
    new.wait_for("a check code on the new device", |l| {
        matches!(
            &l.core.state().auth,
            AuthState::QrLogin {
                phase: QrPhase::ShowCheckCode { .. },
                ..
            }
        )
    })
    .await;
    let Some(QrPhase::ShowCheckCode { code }) = qr_phase(&new) else {
        panic!("no check code");
    };
    old.wait_for("alice asks for the code", |l| {
        l.core.state().link_device == Some(LinkDeviceState::EnterCheckCode)
    })
    .await;
    old.dispatch(Command::SubmitCheckCode {
        flow: 0,
        code: (code + 1) % 100,
    });
    old.wait_for("alice's link to fail", |l| {
        matches!(l.core.state().link_device, Some(LinkDeviceState::Failed(_)))
    })
    .await;
    let Some(LinkDeviceState::Failed(why)) = link_state(&old) else {
        panic!("not failed");
    };
    assert_eq!(why, "err.check_code_mismatch");
    // The new device gives up when the user cancels.
    new.dispatch(Command::CancelLogin);
    assert!(new.sink.lock().core.state().accounts.is_empty());
    // Alice is still signed in and can start again.
    assert_eq!(old.sink.lock().core.state().auth, AuthState::Ready);
    old.dispatch(Command::CancelLinkDevice);
    old.dispatch(Command::LinkDevice { flow: 0 });
    qr_code_of_alice(&old).await;
    old.dispatch(Command::CancelLinkDevice);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    a_wrong_check_code_fails_cleanly_in_both_directions,
    needs = [Capability::QrLogin]
);
