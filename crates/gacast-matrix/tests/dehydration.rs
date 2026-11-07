#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Dehydrated devices (MSC3814) through `MatrixService`.
//!
//! Synapse only: Conduit has no `/dehydrated_device`, so the test needs
//! `Capability::DehydratedDevices` and the Conduit variant is not generated.
//!
//! After a restart the device is not rotated until the recovery key is entered again:
//! matrix-sdk 0.19.1 starts the rotation only through `DehydratedDevices::start(&SecretStore)`,
//! and only the recovery key opens a `SecretStore`.

use gacast_core::{Command, Dehydration, PendingOp, Recovery, SendState};
use std::time::Duration;
use tempfile::tempdir;
use zeroize::Zeroizing;

use gacast_testbed::ServerKind;

mod common;
use common::*;

const PW: &str = "pw-alice-1";

/// alice turns on the dehydrated device and signs out everywhere. bob writes
/// to her. Her next fresh session enters the recovery key, rehydrates, and
/// reads the message that no real device of hers was there to receive.
async fn a_dehydrated_device_receives_while_signed_out(server: ServerKind) {
    let tb = testbed(server).await;
    let hs = tb.homeserver(server).unwrap();
    hs.register_user("alice", PW).await.unwrap();
    hs.register_user("bob", "pw-bob-1").await.unwrap();
    let (d1, d2, d3, db) = (
        tempdir().unwrap(),
        tempdir().unwrap(),
        tempdir().unwrap(),
        tempdir().unwrap(),
    );
    let alice1 = App::start(d1.path());
    let bob = App::start(db.path());
    login_ready_at(&alice1, tb.homeserver_url().as_str(), "alice", PW).await;
    login_ready_at(&bob, tb.homeserver_url().as_str(), "bob", "pw-bob-1").await;
    let room = dm_between(&alice1, &bob, &format!("@bob:{}", tb.server_name())).await;

    alice1
        .wait_for("dehydration off", |l| {
            l.core.state().trust.dehydration == Dehydration::Off
        })
        .await;
    // Without recovery core refuses the toggle.
    alice1.dispatch(Command::SetDehydration {
        enabled: true,
        key: Zeroizing::new("anything".into()),
    });
    assert!(
        !alice1
            .sink
            .lock()
            .core
            .state()
            .pending
            .contains(&PendingOp::SetDehydration)
    );

    alice1.dispatch(Command::SetupRecovery);
    alice1
        .wait_for("recovery key", |l| {
            l.core.state().trust.recovery_key.is_some()
                && l.core.state().trust.recovery == Recovery::Enabled
        })
        .await;
    let key = alice1
        .sink
        .lock()
        .core
        .state()
        .trust
        .recovery_key
        .clone()
        .unwrap();
    alice1.dispatch(Command::DismissRecoveryKey);

    // Off and on again: delete works, and the second start leaves a device.
    alice1.dispatch(Command::SetDehydration {
        enabled: true,
        key: key.clone(),
    });
    alice1
        .wait_for("dehydration on", |l| {
            !l.core.state().pending.contains(&PendingOp::SetDehydration)
                && l.core.state().trust.dehydration == Dehydration::On
        })
        .await;
    alice1.dispatch(Command::SetDehydration {
        enabled: false,
        key: Zeroizing::new(String::new()),
    });
    alice1
        .wait_for("dehydration off again", |l| {
            !l.core.state().pending.contains(&PendingOp::SetDehydration)
                && l.core.state().trust.dehydration == Dehydration::Off
        })
        .await;
    alice1.dispatch(Command::SetDehydration {
        enabled: true,
        key: key.clone(),
    });
    alice1
        .wait_for("dehydration on again", |l| {
            !l.core.state().pending.contains(&PendingOp::SetDehydration)
                && l.core.state().trust.dehydration == Dehydration::On
        })
        .await;
    assert!(alice1.sink.lock().core.state().trust.dehydration_rotating);
    assert!(
        alice1
            .sink
            .lock()
            .core
            .state()
            .error_of(PendingOp::SetDehydration)
            .is_none()
    );

    alice1.dispatch(Command::SignOut);
    alice1
        .wait_for("alice signed out", |l| {
            l.core.state().auth != gacast_core::AuthState::Ready
        })
        .await;
    drop(alice1);
    // Let bob see alice's device list change: only the dehydrated device is left.
    tokio::time::sleep(Duration::from_secs(5)).await;

    bob.dispatch(Command::SendText {
        room: room.clone(),
        body: "while you were away".into(),
    });
    bob.wait_for("sent", |l| {
        text_item(l, "while you were away").is_some_and(|i| i.send_state == SendState::Sent)
    })
    .await;

    let alice2 = App::start(d2.path());
    login_ready_at(&alice2, tb.homeserver_url().as_str(), "alice", PW).await;
    alice2.dispatch(Command::EnterRecoveryKey { key: key.clone() });
    alice2
        .wait_for("alice2 verified", |l| l.core.state().trust.session_verified)
        .await;
    alice2
        .wait_for("room listed", |l| {
            l.core.state().rooms.iter().any(|r| r.id == room)
        })
        .await;
    alice2.dispatch(Command::SelectRoom(room));
    alice2
        .wait_for("bob's message decrypted", |l| {
            text_item(l, "while you were away").is_some()
        })
        .await;
    // Rehydrating replaced the old device with a fresh one.
    alice2
        .wait_for("dehydrated device kept", |l| {
            !l.core.state().pending.contains(&PendingOp::RecoverKey)
                && l.core.state().trust.dehydration == Dehydration::On
                && l.core.state().trust.dehydration_rotating
        })
        .await;

    // Off has to last: the pickle key stays in Secret Storage, but the next
    // recovery must not upload a new device from it.
    alice2.dispatch(Command::SetDehydration {
        enabled: false,
        key: Zeroizing::new(String::new()),
    });
    alice2
        .wait_for("alice2 turned it off", |l| {
            !l.core.state().pending.contains(&PendingOp::SetDehydration)
                && l.core.state().trust.dehydration == Dehydration::Off
        })
        .await;
    alice2.dispatch(Command::SignOut);
    alice2
        .wait_for("alice2 signed out", |l| {
            l.core.state().auth != gacast_core::AuthState::Ready
        })
        .await;
    drop(alice2);

    let alice3 = App::start(d3.path());
    login_ready_at(&alice3, tb.homeserver_url().as_str(), "alice", PW).await;
    alice3.dispatch(Command::EnterRecoveryKey { key });
    alice3
        .wait_for("alice3 recovered", |l| {
            l.core.state().trust.session_verified
                && !l.core.state().pending.contains(&PendingOp::RecoverKey)
        })
        .await;
    assert_eq!(
        alice3.sink.lock().core.state().trust.dehydration,
        Dehydration::Off
    );
    let probe = matrix_sdk::Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .unwrap();
    probe
        .matrix_auth()
        .login_username("alice", PW)
        .send()
        .await
        .unwrap();
    let gone = probe
        .send(
            matrix_sdk::ruma::api::client::dehydrated_device::get_dehydrated_device::unstable::Request::new(),
        )
        .await;
    assert!(gone.is_err(), "no dehydrated device may exist after off");
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    a_dehydrated_device_receives_while_signed_out,
    needs = [Capability::DehydratedDevices]
);

/// After a restart the session does not rotate the device yet, and says so. Entering the
/// recovery key starts the rotation again and keeps a device on the server.
async fn a_restart_rotates_again_after_the_recovery_key(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", PW)
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let (blob, key) = {
        let alice = App::start(dir.path());
        login_ready_at(&alice, tb.homeserver_url().as_str(), "alice", PW).await;
        alice.dispatch(Command::SetupRecovery);
        alice
            .wait_for("recovery key", |l| {
                l.core.state().trust.recovery_key.is_some()
                    && l.core.state().trust.recovery == Recovery::Enabled
            })
            .await;
        let key = alice
            .sink
            .lock()
            .core
            .state()
            .trust
            .recovery_key
            .clone()
            .unwrap();
        alice.dispatch(Command::DismissRecoveryKey);
        alice.dispatch(Command::SetDehydration {
            enabled: true,
            key: key.clone(),
        });
        alice
            .wait_for("dehydration on and rotating", |l| {
                l.core.state().trust.dehydration == Dehydration::On
                    && l.core.state().trust.dehydration_rotating
            })
            .await;
        let blob = alice.sink.lock().blobs[0].1.clone();
        (blob, key)
    };
    // Let the old service wind down so the store is free.
    tokio::time::sleep(Duration::from_millis(500)).await;

    let alice = App::start(dir.path());
    alice.handle.restore(blob, secrets(PASSPHRASE));
    alice
        .wait_for("restored with the device on", |l| {
            l.core.state().auth == gacast_core::AuthState::Ready
                && l.core.state().trust.dehydration == Dehydration::On
        })
        .await;
    assert!(
        !alice.sink.lock().core.state().trust.dehydration_rotating,
        "nothing rotates the device before the recovery key is entered"
    );
    alice.dispatch(Command::EnterRecoveryKey { key });
    alice
        .wait_for("rotating again", |l| {
            !l.core.state().pending.contains(&PendingOp::RecoverKey)
                && l.core.state().trust.dehydration == Dehydration::On
                && l.core.state().trust.dehydration_rotating
        })
        .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    a_restart_rotates_again_after_the_recovery_key,
    needs = [Capability::DehydratedDevices]
);
