#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Verification, recovery and identity warnings through `MatrixService`, on
//! Synapse and Conduit.
//!
//! No exclusions: every test runs on both servers.
//!
//! `bobs_identity_reset_warns_alice_until_she_withdraws` once reported a pin
//! violation on Conduit instead of a lost verification. The SDK records that
//! alice verified bob only when a `/keys/query` answer carries her signature
//! on bob's master key, and it queries bob only when `/sync` lists him in
//! `device_lists.changed`. Synapse does that after the signature upload,
//! Conduit v0.10.15 does not (checked by taking the adapter's
//! `latch_verified` out: the test then fails on Conduit with an empty
//! `identity_was_verified`). The cause is Conduit's, the fix is ours: the
//! adapter asks for bob's identity itself once the flow ends, so no
//! capability is needed.

use gacast_core::{
    Command, CrossSigning, Event, MessageTrust, NewRoom, PendingOp, RoomId, Selection, SendState,
    UserId, VerificationPhase,
};
use matrix_sdk::{
    Client,
    ruma::api::client::uiaa::{AuthData, MatrixUserIdentifier, Password, UserIdentifier},
};
use std::time::Duration;
use tempfile::tempdir;
use zeroize::Zeroizing;

use gacast_matrix::{DmHold, MatrixConfig};
use gacast_testbed::ServerKind;

mod common;
use common::*;

const PW: &str = "pw-alice-1";

/// The sessions logged in through gacast. Registering a user through the
/// admin API leaves one more, nameless device.
fn gacast_sessions(l: &Log) -> Vec<gacast_core::Session> {
    l.core
        .state()
        .trust
        .sessions
        .iter()
        .filter(|s| s.display_name.as_deref() == Some("gacast"))
        .cloned()
        .collect()
}

/// Logs in and waits until the account has cross-signing.
async fn login_ready(app: &App, tb: &gacast_testbed::Testbed, user: &str, pw: &str) {
    app.login(tb, user, pw).await;
    app.wait_for("cross-signing", |l| {
        l.core.state().trust.cross_signing == CrossSigning::Ready
    })
    .await;
}

async fn sas_self_verification_between_two_sessions(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", PW)
        .await
        .unwrap();
    let (d1, d2) = (tempdir().unwrap(), tempdir().unwrap());
    let alice1 = App::start(d1.path());
    let alice2 = App::start(d2.path());
    login_ready(&alice1, &tb, "alice", PW).await;
    alice1
        .wait_for("alice1 verified", |l| l.core.state().trust.session_verified)
        .await;
    login_ready(&alice2, &tb, "alice", PW).await;
    alice2
        .wait_for("two sessions", |l| gacast_sessions(l).len() == 2)
        .await;
    assert!(!alice2.sink.lock().core.state().trust.session_verified);
    assert!(alice2.sink.lock().core.state().trust.session_unverified());
    alice1
        .wait_for("alice1 sees alice2", |l| gacast_sessions(l).len() == 2)
        .await;

    run_sas(&alice2, &alice1, Command::RequestSelfVerification).await;

    alice2
        .wait_for("alice2 session verified", |l| {
            l.core.state().trust.session_verified
        })
        .await;
    for (app, name) in [(&alice1, "alice1"), (&alice2, "alice2")] {
        app.wait_for(&format!("{name} sees both sessions verified"), |l| {
            let s = gacast_sessions(l);
            s.len() == 2 && s.iter().all(|x| x.verified)
        })
        .await;
    }
    alice1.dispatch(Command::DismissVerification);
    assert!(alice1.sink.lock().core.state().trust.verification.is_none());
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(sas_self_verification_between_two_sessions);

/// The session that was asked starts the emoji: the asking session takes a SAS it did not
/// start.
async fn the_asked_session_can_start_the_emoji(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", PW)
        .await
        .unwrap();
    let (d1, d2) = (tempdir().unwrap(), tempdir().unwrap());
    let alice1 = App::start(d1.path());
    let alice2 = App::start(d2.path());
    login_ready(&alice1, &tb, "alice", PW).await;
    login_ready(&alice2, &tb, "alice", PW).await;
    alice1
        .wait_for("alice1 sees alice2", |l| gacast_sessions(l).len() == 2)
        .await;
    alice2.dispatch(Command::RequestSelfVerification);
    finish_sas_started_by(&alice2, &alice1, true).await;
    alice2
        .wait_for("alice2 session verified", |l| {
            l.core.state().trust.session_verified
        })
        .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(the_asked_session_can_start_the_emoji);

async fn a_second_incoming_request_is_declined(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", PW)
        .await
        .unwrap();
    tb.homeserver(server)
        .unwrap()
        .register_user("bob", "pw-bob-1")
        .await
        .unwrap();
    let (d1, d2, d3) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
    let (alice1, alice2, bob) = (
        App::start(d1.path()),
        App::start(d2.path()),
        App::start(d3.path()),
    );
    login_ready(&alice1, &tb, "alice", PW).await;
    login_ready(&alice2, &tb, "alice", PW).await;
    login_ready(&bob, &tb, "bob", "pw-bob-1").await;
    dm(&tb, &alice1, &bob).await;
    bob.wait_for("bob dm open", |l| l.core.state().timeline.is_some())
        .await;
    // Bob only encrypts for alice's sessions once he has fetched their keys.
    // A message that alice1 can read proves he has, so the request below
    // reaches her.
    bob.dispatch(Command::SendText {
        room: selected_room(&bob),
        body: "hello".into(),
    });
    alice1
        .wait_for("alice1 reads bob", |l| text_item(l, "hello").is_some())
        .await;

    // alice1 has a request open. (The SDK itself cancels two requests from
    // the same user, so the second one comes from bob.)
    alice2.dispatch(Command::RequestSelfVerification);
    alice1
        .wait_for("first request", |l| verification(l).is_some())
        .await;
    let first = verification(&alice1.sink.lock()).unwrap();
    bob.dispatch(Command::RequestUserVerification {
        user: UserId::new(format!("@alice:{}", tb.server_name())).unwrap(),
    });
    bob.wait_for("bob declined", |l| {
        phase_is(l, |p| matches!(p, VerificationPhase::Cancelled(_)))
    })
    .await;
    // alice1 still has the first flow, untouched.
    let now = verification(&alice1.sink.lock()).unwrap();
    assert_eq!(now, first);
    assert_eq!(now.phase, VerificationPhase::Requested);

    // The handlers wait for the request on their own tasks: sync keeps
    // delivering while they do (a handler that blocked would hold it up for
    // its whole wait of about ten seconds).
    let started = std::time::Instant::now();
    bob.dispatch(Command::SendText {
        room: selected_room(&bob),
        body: "still syncing".into(),
    });
    alice1
        .wait_for("alice1 reads bob after the request", |l| {
            text_item(l, "still syncing").is_some()
        })
        .await;
    assert!(started.elapsed() < std::time::Duration::from_secs(9));
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_second_incoming_request_is_declined);

async fn recovery_key_restores_a_new_session_and_old_history(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", PW)
        .await
        .unwrap();
    let (d1, d3) = (tempdir().unwrap(), tempdir().unwrap());
    let alice1 = App::start(d1.path());
    login_ready(&alice1, &tb, "alice", PW).await;

    alice1.dispatch(Command::CreateRoom(NewRoom::room("history", None)));
    alice1
        .wait_for("room created", |l| {
            !l.core.state().pending.contains(&PendingOp::CreateRoom)
                && matches!(l.core.state().selection, Selection::Room(_))
        })
        .await;
    let room = selected_room(&alice1);

    alice1.dispatch(Command::SetupRecovery);
    alice1
        .wait_for("recovery key", |l| {
            l.core.state().trust.recovery_key.is_some()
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
    assert!(key.len() > 20);
    // The key shows only in the dialog: closing it drops it from state.
    alice1.dispatch(Command::DismissRecoveryKey);
    assert!(alice1.sink.lock().core.state().trust.recovery_key.is_none());

    alice1.dispatch(Command::SendText {
        room: room.clone(),
        body: "from before alice3".into(),
    });
    alice1
        .wait_for("sent", |l| {
            text_item(l, "from before alice3").is_some_and(|i| i.send_state == SendState::Sent)
        })
        .await;
    // Let the key backup upload the room key.
    tokio::time::sleep(std::time::Duration::from_secs(8)).await;

    let alice3 = App::start(d3.path());
    login_ready(&alice3, &tb, "alice", PW).await;
    assert!(!alice3.sink.lock().core.state().trust.session_verified);
    // A wrong key is an error on the op, not a state change.
    alice3.dispatch(Command::EnterRecoveryKey {
        key: Zeroizing::new("EsTc wrong wrong wrong wrong wrong wrong wrong wrong wrong".into()),
    });
    alice3
        .wait_for("wrong key refused", |l| {
            l.core.state().error_of(PendingOp::RecoverKey).is_some()
        })
        .await;
    alice3.dispatch(Command::EnterRecoveryKey { key });
    alice3
        .wait_for("alice3 verified", |l| l.core.state().trust.session_verified)
        .await;
    alice3
        .wait_for("room listed", |l| {
            l.core.state().rooms.iter().any(|r| r.id == room)
        })
        .await;
    alice3.dispatch(Command::SelectRoom(room));
    alice3
        .wait_for("old message decrypted", |l| {
            text_item(l, "from before alice3").is_some()
        })
        .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(recovery_key_restores_a_new_session_and_old_history);

/// alice and bob in an encrypted DM, both open on it.
async fn dm(tb: &gacast_testbed::Testbed, alice: &App, bob: &App) -> RoomId {
    alice.dispatch(Command::CreateDm {
        user: UserId::new(format!("@bob:{}", tb.server_name())).unwrap(),
    });
    bob.wait_for("invite", |l| {
        l.core.state().rooms.iter().any(|r| r.is_invited())
    })
    .await;
    let room = bob
        .sink
        .lock()
        .core
        .state()
        .rooms
        .iter()
        .find(|r| r.is_invited())
        .unwrap()
        .id
        .clone();
    bob.dispatch(Command::AcceptInvite { room: room.clone() });
    bob.wait_for("joined", |l| {
        l.core
            .state()
            .rooms
            .iter()
            .any(|r| r.id == room && !r.is_invited())
    })
    .await;
    bob.dispatch(Command::SelectRoom(room.clone()));
    alice
        .wait_for(
            "alice has the dm open",
            |l| matches!(&l.core.state().selection, Selection::Room(r) if *r == room),
        )
        .await;
    room
}

async fn verifying_bob_turns_his_messages_encrypted(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", PW)
        .await
        .unwrap();
    tb.homeserver(server)
        .unwrap()
        .register_user("bob", "pw-bob-1")
        .await
        .unwrap();
    let (da, db) = (tempdir().unwrap(), tempdir().unwrap());
    let (alice, bob) = (App::start(da.path()), App::start(db.path()));
    login_ready(&alice, &tb, "alice", PW).await;
    login_ready(&bob, &tb, "bob", "pw-bob-1").await;
    dm(&tb, &alice, &bob).await;

    bob.wait_for("bob dm open", |l| l.core.state().timeline.is_some())
        .await;
    let room = selected_room(&bob);
    bob.dispatch(Command::SendText {
        room,
        body: "bob one".into(),
    });
    alice
        .wait_for("alice reads bob one", |l| text_item(l, "bob one").is_some())
        .await;
    let before = text_item(&alice.sink.lock(), "bob one").unwrap();
    assert!(
        matches!(before.trust, MessageTrust::Unverified(_)),
        "before verification: {:?}",
        before.trust
    );

    run_sas(
        &alice,
        &bob,
        Command::RequestUserVerification {
            user: UserId::new(format!("@bob:{}", tb.server_name())).unwrap(),
        },
    )
    .await;

    alice
        .wait_for("existing item flips to Encrypted", |l| {
            text_item(l, "bob one").is_some_and(|i| i.trust == MessageTrust::Encrypted)
        })
        .await;
    let room = selected_room(&bob);
    bob.dispatch(Command::SendText {
        room,
        body: "bob two".into(),
    });
    alice
        .wait_for("new item is Encrypted", |l| {
            text_item(l, "bob two").is_some_and(|i| i.trust == MessageTrust::Encrypted)
        })
        .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(verifying_bob_turns_his_messages_encrypted);

async fn bobs_identity_reset_warns_alice_until_she_withdraws(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", PW)
        .await
        .unwrap();
    tb.homeserver(server)
        .unwrap()
        .register_user("bob", "pw-bob-1")
        .await
        .unwrap();
    let (da, db) = (tempdir().unwrap(), tempdir().unwrap());
    let (alice, bob) = (App::start(da.path()), App::start(db.path()));
    login_ready(&alice, &tb, "alice", PW).await;
    login_ready(&bob, &tb, "bob", "pw-bob-1").await;
    dm(&tb, &alice, &bob).await;
    let bob_id = UserId::new(format!("@bob:{}", tb.server_name())).unwrap();
    run_sas(
        &alice,
        &bob,
        Command::RequestUserVerification {
            user: bob_id.clone(),
        },
    )
    .await;
    assert!(
        alice
            .sink
            .lock()
            .core
            .state()
            .trust
            .identity_warnings
            .is_empty()
    );

    // Bob resets his cross-signing through a plain SDK client.
    let raw = Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .unwrap();
    raw.matrix_auth()
        .login_username("bob", "pw-bob-1")
        .send()
        .await
        .unwrap();
    raw.sync_once(Default::default()).await.unwrap();
    if let Some(handle) = raw.encryption().reset_cross_signing().await.unwrap() {
        let matrix_sdk::encryption::CrossSigningResetAuthType::Uiaa(info) = handle.auth_type()
        else {
            panic!("expected password UIA");
        };
        let mut pw = Password::new(
            UserIdentifier::Matrix(MatrixUserIdentifier::new("bob".to_owned())),
            "pw-bob-1".to_owned(),
        );
        pw.session = info.session.clone();
        handle.auth(Some(AuthData::Password(pw))).await.unwrap();
    }

    alice
        .wait_for("identity warning for bob", |l| {
            l.core.state().trust.identity_warnings == vec![bob_id.clone()]
        })
        .await;
    // Alice had verified bob, so this is a lost verification, not a pin
    // violation.
    assert_eq!(
        alice.sink.lock().core.state().trust.identity_was_verified,
        vec![bob_id.clone()]
    );
    assert!(
        alice
            .sink
            .lock()
            .events
            .iter()
            .any(|e| matches!(e, Event::IdentityWarnings { users, .. } if users.contains(&bob_id)))
    );

    alice.dispatch(Command::WithdrawVerification {
        user: bob_id.clone(),
    });
    alice
        .wait_for("warning cleared", |l| {
            l.core.state().trust.identity_warnings.is_empty()
        })
        .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(bobs_identity_reset_warns_alice_until_she_withdraws);

async fn signing_out_another_session_needs_the_password(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", PW)
        .await
        .unwrap();
    let (d1, d2) = (tempdir().unwrap(), tempdir().unwrap());
    let (alice1, alice2) = (App::start(d1.path()), App::start(d2.path()));
    login_ready(&alice1, &tb, "alice", PW).await;
    login_ready(&alice2, &tb, "alice", PW).await;
    alice1
        .wait_for("two sessions", |l| gacast_sessions(l).len() == 2)
        .await;
    let other = alice1
        .sink
        .lock()
        .core
        .state()
        .trust
        .sessions
        .iter()
        .find(|s| !s.this_session && s.display_name.is_some())
        .unwrap()
        .device_id
        .clone();

    alice1.dispatch(Command::SignOutSession {
        device: other.clone(),
        password: Zeroizing::new("wrong-password".into()),
    });
    assert!(
        alice1
            .sink
            .lock()
            .core
            .state()
            .pending
            .contains(&PendingOp::SignOutSession)
    );
    alice1
        .wait_for("wrong password refused", |l| {
            l.core.state().error_of(PendingOp::SignOutSession).is_some()
                && !l.core.state().pending.contains(&PendingOp::SignOutSession)
        })
        .await;
    assert_eq!(gacast_sessions(&alice1.sink.lock()).len(), 2);

    alice1.dispatch(Command::SignOutSession {
        device: other,
        password: Zeroizing::new(PW.into()),
    });
    alice1
        .wait_for("session removed", |l| {
            gacast_sessions(l).len() == 1
                && l.core.state().error_of(PendingOp::SignOutSession).is_none()
        })
        .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(signing_out_another_session_needs_the_password);

/// The bytes of the code a flow shows, once it shows one.
fn shown_code(l: &Log) -> Option<Vec<u8>> {
    match verification(l)?.phase {
        VerificationPhase::QrShown { payload } => Some(payload),
        _ => None,
    }
}

/// Two sessions of alice, `alice1` verified and `alice2` not. `alice2` asks, `alice1` accepts,
/// and both show their code.
async fn two_sessions_ready_for_qr(
    tb: &gacast_testbed::Testbed,
    server: ServerKind,
) -> (tempfile::TempDir, tempfile::TempDir, App, App) {
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", PW)
        .await
        .unwrap();
    let (d1, d2) = (tempdir().unwrap(), tempdir().unwrap());
    let alice1 = App::start(d1.path());
    let alice2 = App::start(d2.path());
    login_ready(&alice1, tb, "alice", PW).await;
    alice1
        .wait_for("alice1 verified", |l| l.core.state().trust.session_verified)
        .await;
    login_ready(&alice2, tb, "alice", PW).await;
    alice2
        .wait_for("two sessions", |l| gacast_sessions(l).len() == 2)
        .await;
    alice1
        .wait_for("alice1 sees alice2", |l| gacast_sessions(l).len() == 2)
        .await;

    alice2.dispatch(Command::RequestSelfVerification);
    alice1
        .wait_for("incoming request", |l| {
            verification(l).is_some_and(|v| v.incoming && v.phase == VerificationPhase::Requested)
        })
        .await;
    alice1.dispatch(Command::AcceptVerification);
    for (app, name) in [(&alice1, "alice1"), (&alice2, "alice2")] {
        app.wait_for(&format!("{name} shows its code"), |l| {
            shown_code(l).is_some()
        })
        .await;
    }
    (d1, d2, alice1, alice2)
}

/// Alice's two sessions verify each other by QR: one shows, the other scans the bytes, the
/// one that showed confirms. Both end verified, and the scan answer says nothing is wrong.
async fn qr_self_verification_between_two_sessions(server: ServerKind) {
    let tb = testbed(server).await;
    let (_d1, _d2, alice1, alice2) = two_sessions_ready_for_qr(&tb, server).await;

    // The codes are binary and start with the Matrix header, and each side has its own.
    let code2 = shown_code(&alice2.sink.lock()).unwrap();
    let code1 = shown_code(&alice1.sink.lock()).unwrap();
    assert!(code2.starts_with(b"MATRIX"), "{code2:?}");
    assert_ne!(code1, code2);

    // alice1 scans what alice2 shows.
    alice1.dispatch(Command::ScanVerificationQr(code2.clone()));
    alice1
        .wait_for("the scan is answered", |l| {
            !l.core
                .state()
                .pending
                .contains(&PendingOp::ScanVerificationQr)
        })
        .await;
    assert_eq!(
        alice1
            .sink
            .lock()
            .core
            .state()
            .error_of(PendingOp::ScanVerificationQr),
        None
    );
    alice1
        .wait_for("alice1 waits for alice2", |l| {
            phase_is(l, |p| *p == VerificationPhase::WaitingForOther)
        })
        .await;
    alice2
        .wait_for("alice2 is told its code was scanned", |l| {
            phase_is(l, |p| *p == VerificationPhase::QrScannedByOther)
        })
        .await;

    alice2.dispatch(Command::ConfirmQrScanned);
    for (app, name) in [(&alice1, "alice1"), (&alice2, "alice2")] {
        app.wait_for(&format!("{name} done"), |l| {
            phase_is(l, |p| *p == VerificationPhase::Done)
        })
        .await;
    }
    alice2
        .wait_for("alice2 session verified", |l| {
            l.core.state().trust.session_verified
        })
        .await;
    for (app, name) in [(&alice1, "alice1"), (&alice2, "alice2")] {
        app.wait_for(&format!("{name} sees both sessions verified"), |l| {
            let s = gacast_sessions(l);
            s.len() == 2 && s.iter().all(|x| x.verified)
        })
        .await;
    }
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(qr_self_verification_between_two_sessions);

/// Denying the other side's scan cancels the flow on both sides and verifies nothing.
async fn denying_a_scan_cancels_the_flow(server: ServerKind) {
    let tb = testbed(server).await;
    let (_d1, _d2, alice1, alice2) = two_sessions_ready_for_qr(&tb, server).await;
    let code2 = shown_code(&alice2.sink.lock()).unwrap();
    alice1.dispatch(Command::ScanVerificationQr(code2));
    alice2
        .wait_for("alice2 is told its code was scanned", |l| {
            phase_is(l, |p| *p == VerificationPhase::QrScannedByOther)
        })
        .await;
    alice2.dispatch(Command::DenyQrScanned);
    for (app, name) in [(&alice1, "alice1"), (&alice2, "alice2")] {
        app.wait_for(&format!("{name} cancelled"), |l| {
            phase_is(l, |p| matches!(p, VerificationPhase::Cancelled(_)))
        })
        .await;
    }
    assert!(!alice2.sink.lock().core.state().trust.session_verified);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(denying_a_scan_cancels_the_flow);

/// Codes that are no verification code are refused in words, the flow stays open, and the
/// right code still works afterwards.
async fn a_garbage_code_is_refused_with_readable_text(server: ServerKind) {
    let tb = testbed(server).await;
    let (_d1, _d2, alice1, alice2) = two_sessions_ready_for_qr(&tb, server).await;
    const REFUSAL: &str = "err.not_verification_code";

    let garbage: [&[u8]; 4] = [
        b"hello, this is not a code",
        b"MATRIX",
        b"MATRIX\x02\xff\xfe\x00",
        &[0xff, 0x00, 0x80],
    ];
    for bytes in garbage {
        alice1.dispatch(Command::ScanVerificationQr(bytes.to_vec()));
        alice1
            .wait_for("the refusal", |l| {
                l.core
                    .state()
                    .error_of(PendingOp::ScanVerificationQr)
                    .is_some()
            })
            .await;
        {
            let g = alice1.sink.lock();
            assert_eq!(
                g.core.state().error_of(PendingOp::ScanVerificationQr),
                Some(&gacast_core::Message::new(REFUSAL)),
                "for {bytes:?}"
            );
            assert!(
                !g.core
                    .state()
                    .pending
                    .contains(&PendingOp::ScanVerificationQr)
            );
            // Still choosing, still showing its own code.
            assert!(shown_code(&g).is_some());
        }
        // The next try starts clean.
        alice1.sink.lock().core.apply(Event::OpFinished {
            op: PendingOp::ScanVerificationQr,
            error: None,
        });
    }
    // The other side saw nothing.
    assert!(shown_code(&alice2.sink.lock()).is_some());

    // The real code still goes through.
    let code2 = shown_code(&alice2.sink.lock()).unwrap();
    alice1.dispatch(Command::ScanVerificationQr(code2));
    alice2
        .wait_for("alice2 is told its code was scanned", |l| {
            phase_is(l, |p| *p == VerificationPhase::QrScannedByOther)
        })
        .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_garbage_code_is_refused_with_readable_text);

/// Cancelling a request for a user right after the DM was made does not drop the DM
/// half way: it is made once, the request ends without a flow, and nothing stays pending.
async fn cancelling_while_the_dm_is_made_leaves_one_dm_and_no_flow(server: ServerKind) {
    let tb = testbed(server).await;
    for user in ["alice", "bob"] {
        tb.homeserver(server)
            .unwrap()
            .register_user(user, PW)
            .await
            .unwrap();
    }
    let hold = std::sync::Arc::new(DmHold::default());
    let dir = tempdir().unwrap();
    let alice = App::start_config(
        dir.path(),
        PASSPHRASE,
        MatrixConfig::default().hold_dm_creation(hold.clone()),
    );
    login_ready(&alice, &tb, "alice", PW).await;
    // A user without an identity gets no DM, so bob signs in and sets up cross-signing.
    let bob_dir = tempdir().unwrap();
    let bob_app = App::start(bob_dir.path());
    login_ready(&bob_app, &tb, "bob", PW).await;
    let bob = UserId::new(format!("@bob:{}", tb.server_name())).unwrap();
    // Synapse shows a user's identity only to users who share a room with them. A plain room
    // bob makes and alice joins is not a DM, so the request still has to make the DM itself.
    {
        let raw = Client::builder()
            .homeserver_url(tb.homeserver_url())
            .build()
            .await
            .expect("client");
        raw.matrix_auth()
            .login_username("bob", PW)
            .send()
            .await
            .expect("login");
        let mut req = matrix_sdk::ruma::api::client::room::create_room::v3::Request::new();
        req.invite =
            vec![matrix_sdk::ruma::UserId::parse(format!("@alice:{}", tb.server_name())).unwrap()];
        raw.create_room(req).await.expect("shared room");
    }
    alice
        .wait_for("the invite", |l| {
            l.core.state().rooms.iter().any(|r| r.is_invited())
        })
        .await;
    let shared = {
        let l = alice.sink.lock();
        l.core
            .state()
            .rooms
            .iter()
            .find(|r| r.is_invited())
            .unwrap()
            .id
            .clone()
    };
    alice.dispatch(Command::AcceptInvite {
        room: shared.clone(),
    });
    alice
        .wait_for("the shared room", |l| {
            l.core
                .state()
                .rooms
                .iter()
                .any(|r| r.id == shared && !r.is_invited())
        })
        .await;

    alice.dispatch(Command::RequestUserVerification { user: bob });
    tokio::time::timeout(Duration::from_secs(90), hold.reached())
        .await
        .unwrap_or_else(|_| {
            let l = alice.sink.lock();
            let ended: Vec<_> = l
                .events
                .iter()
                .filter(|e| matches!(e, Event::OpFinished { .. }))
                .collect();
            panic!("the request never reached the DM; it ended with {ended:?}")
        });
    alice.dispatch(Command::CancelVerification);
    hold.release();

    alice
        .wait_for("the request ended", |l| {
            l.events.iter().any(|e| {
                matches!(
                    e,
                    Event::OpFinished {
                        op: PendingOp::RequestVerification,
                        error: None
                    }
                )
            })
        })
        .await;
    {
        let l = alice.sink.lock();
        let state = l.core.state();
        assert!(state.trust.verification.is_none(), "a flow was left");
        assert!(!state.pending.contains(&PendingOp::RequestVerification));
    }
    // The DM was still made, and only once (the shared room is not one).
    let c = Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .expect("client");
    c.matrix_auth()
        .login_username("alice", PW)
        .send()
        .await
        .expect("login");
    c.sync_once(Default::default()).await.expect("sync");
    let mut dms = 0;
    for room in c.rooms() {
        if room.is_direct().await.unwrap() {
            dms += 1;
        }
    }
    assert_eq!(dms, 1, "alice has exactly the one DM");
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(cancelling_while_the_dm_is_made_leaves_one_dm_and_no_flow);
