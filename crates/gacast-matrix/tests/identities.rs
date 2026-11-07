#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Identities of other users through `MatrixService`, on Synapse and Conduit: loading with
//! devices, verification with a member of a group room (no DM yet), and the violation that
//! follows another user's cross-signing reset, cleared by Withdraw or Pin.
//!
//! No exclusions: every test runs on both servers.

use gacast_core::{
    Command, CrossSigning, Event, NewRoom, NoticeKind, PendingOp, RoomId, SidePanel, UserId,
};
use matrix_sdk::{
    Client,
    ruma::api::client::uiaa::{AuthData, MatrixUserIdentifier, Password, UserIdentifier},
};
use tempfile::tempdir;

use gacast_testbed::{ServerKind, Testbed};

mod common;
use common::*;

const PW_A: &str = "pw-alice-1";
const PW_B: &str = "pw-bob-1";

struct Pair {
    tb: Testbed,
    alice: App,
    bob: App,
    bob_id: UserId,
    lobby: RoomId,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

/// Alice and bob are in the encrypted group room "Lobby" and have no DM.
async fn lobby_pair(server: ServerKind) -> Pair {
    let tb = testbed(server).await;
    let hs = tb.homeserver(server).unwrap();
    hs.register_user("alice", PW_A).await.unwrap();
    hs.register_user("bob", PW_B).await.unwrap();
    let dirs = (tempdir().unwrap(), tempdir().unwrap());
    let (alice, bob) = (App::start(dirs.0.path()), App::start(dirs.1.path()));
    for (app, user, pw) in [(&alice, "alice", PW_A), (&bob, "bob", PW_B)] {
        app.login(&tb, user, pw).await;
        app.wait_for("cross-signing", |l| {
            l.core.state().trust.cross_signing == CrossSigning::Ready
        })
        .await;
    }
    alice.dispatch(Command::CreateRoom(NewRoom::room("Lobby", None)));
    alice
        .wait_for("lobby listed", |l| {
            l.core.state().rooms.iter().any(|r| r.name == "Lobby")
        })
        .await;
    let lobby = room_named(&alice, "Lobby");
    // Alice invites bob through a plain client: gacast has no invite command yet.
    let raw = Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .unwrap();
    raw.matrix_auth()
        .login_username("alice", PW_A)
        .send()
        .await
        .unwrap();
    raw.sync_once(Default::default()).await.unwrap();
    let bob_id = UserId::new(format!("@bob:{}", tb.server_name())).unwrap();
    raw.get_room(&matrix_sdk::ruma::RoomId::parse(lobby.as_str()).unwrap())
        .expect("alice's client knows the lobby")
        .invite_user_by_id(&matrix_sdk::ruma::UserId::parse(bob_id.as_str()).unwrap())
        .await
        .unwrap();
    bob.wait_for("invite", |l| {
        l.core.state().rooms.iter().any(|r| r.is_invited())
    })
    .await;
    bob.dispatch(Command::AcceptInvite {
        room: lobby.clone(),
    });
    bob.wait_for("joined", |l| {
        l.core
            .state()
            .rooms
            .iter()
            .any(|r| r.id == lobby && !r.is_invited())
    })
    .await;
    alice.dispatch(Command::SelectRoom(lobby.clone()));
    Pair {
        tb,
        alice,
        bob,
        bob_id,
        lobby,
        _dirs: dirs,
    }
}

/// Bob resets his cross-signing through a plain SDK client.
async fn bob_resets_cross_signing(tb: &Testbed) {
    let raw = Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .unwrap();
    raw.matrix_auth()
        .login_username("bob", PW_B)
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
            PW_B.to_owned(),
        );
        pw.session = info.session.clone();
        handle.auth(Some(AuthData::Password(pw))).await.unwrap();
    }
}

/// Alice asks bob from the group room. The adapter makes the DM and invites bob, and sends the
/// request once he has joined it. Alice starts the emoji.
async fn verify_bob(p: &Pair) {
    verify_bob_started_by(p, false).await;
}

/// Like `verify_bob`. With `bob_starts` bob, who accepted, starts the emoji.
async fn verify_bob_started_by(p: &Pair, bob_starts: bool) {
    p.alice.dispatch(Command::RequestUserVerification {
        user: p.bob_id.clone(),
    });
    p.bob
        .wait_for("the DM invite", |l| {
            l.core.state().rooms.iter().any(|r| r.is_invited())
        })
        .await;
    let dm = p
        .bob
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
    p.bob.dispatch(Command::AcceptInvite { room: dm });
    finish_sas_started_by(&p.alice, &p.bob, bob_starts).await;
}

fn change_notice(l: &Log, user: &UserId) -> Option<bool> {
    l.core.state().active_notices().find_map(|n| match &n.kind {
        NoticeKind::IdentityChange {
            user: u,
            was_verified,
        } if u == user => Some(*was_verified),
        _ => None,
    })
}

async fn an_identity_loads_with_its_devices(server: ServerKind) {
    let p = lobby_pair(server).await;
    let bob_id = p.bob_id.clone();
    p.alice
        .wait_for("bob's identity with devices", |l| {
            l.core
                .state()
                .identity(&bob_id)
                .is_some_and(|i| !i.devices.is_empty())
        })
        .await;
    let identity = p.alice.sink.lock().core.state().identity(&bob_id).cloned();
    let identity = identity.unwrap();
    assert!(!identity.verified && !identity.was_verified && !identity.needs_approval);
    // Bob's gacast session is one of his devices and, like the others, not verified.
    assert!(identity.devices.iter().all(|d| !d.verified));
    assert!(identity.devices.iter().any(|d| d.device_id.len() > 3));

    // The member list of the open room names both.
    p.alice.dispatch(Command::OpenMembers);
    p.alice
        .wait_for("members", |l| {
            l.core
                .state()
                .open_members()
                .is_some_and(|m| m.iter().any(|m| m.user == bob_id) && m.len() == 2)
        })
        .await;
    assert_eq!(
        p.alice.sink.lock().core.state().side_panel,
        Some(SidePanel::Members)
    );

    // The user panel asks for the identity of someone nothing else loaded.
    p.alice.dispatch(Command::OpenUserPanel(bob_id.clone()));
    assert_eq!(
        p.alice.sink.lock().core.state().side_panel,
        Some(SidePanel::User(bob_id.clone()))
    );
    p.tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(an_identity_loads_with_its_devices);

async fn verifying_a_group_member_needs_no_dm(server: ServerKind) {
    let p = lobby_pair(server).await;
    assert!(
        p.alice
            .sink
            .lock()
            .core
            .state()
            .rooms
            .iter()
            .all(|r| !r.is_dm),
        "no DM before"
    );
    verify_bob(&p).await;
    let bob_id = p.bob_id.clone();
    p.alice
        .wait_for("bob's identity is verified", |l| {
            l.core.state().identity(&bob_id).is_some_and(|i| i.verified)
        })
        .await;
    assert!(
        p.alice
            .sink
            .lock()
            .core
            .state()
            .rooms
            .iter()
            .any(|r| r.is_dm),
        "the SDK made the DM"
    );
    p.tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(verifying_a_group_member_needs_no_dm);

/// Bob accepts alice's request and starts the emoji himself. Alice takes the SAS she did not
/// start, with the lobby open and the DM where the steps arrive closed on both sides.
async fn the_user_who_was_asked_can_start_the_emoji(server: ServerKind) {
    let p = lobby_pair(server).await;
    verify_bob_started_by(&p, true).await;
    let bob_id = p.bob_id.clone();
    p.alice
        .wait_for("bob's identity is verified", |l| {
            l.core.state().identity(&bob_id).is_some_and(|i| i.verified)
        })
        .await;
    p.tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(the_user_who_was_asked_can_start_the_emoji);

async fn withdraw_clears_a_verification_violation_of_another_room(server: ServerKind) {
    let p = lobby_pair(server).await;
    verify_bob(&p).await;
    // The DM the SDK made is the open room now or soon: the violation is in the Lobby, which
    // does not have to be open.
    let dm = p
        .alice
        .sink
        .lock()
        .core
        .state()
        .rooms
        .iter()
        .find(|r| r.is_dm)
        .unwrap()
        .id
        .clone();
    p.alice.dispatch(Command::SelectRoom(dm));
    bob_resets_cross_signing(&p.tb).await;
    let bob_id = p.bob_id.clone();
    let lobby = p.lobby.clone();
    p.alice
        .wait_for("the lobby warns about bob", |l| {
            l.core
                .state()
                .violations
                .get(&lobby)
                .is_some_and(|v| v.was_verified.contains(&bob_id))
        })
        .await;
    p.alice
        .wait_for("a notice", |l| change_notice(l, &bob_id) == Some(true))
        .await;
    assert!(
        p.alice
            .sink
            .lock()
            .core
            .state()
            .identity(&bob_id)
            .is_none_or(|i| !i.needs_approval)
    );

    p.alice.dispatch(Command::WithdrawVerification {
        user: bob_id.clone(),
    });
    p.alice
        .wait_for("the violation is gone", |l| {
            l.core.state().violations.is_empty() && change_notice(l, &bob_id).is_none()
        })
        .await;
    let log = p.alice.sink.lock();
    assert!(log.events.iter().any(|e| matches!(
        e,
        Event::OpFinished {
            op: PendingOp::WithdrawVerification,
            error: None
        }
    )));
    drop(log);
    p.tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(withdraw_clears_a_verification_violation_of_another_room);

async fn pin_clears_a_pin_violation(server: ServerKind) {
    let p = lobby_pair(server).await;
    let bob_id = p.bob_id.clone();
    // Alice has seen bob's identity, so it is pinned.
    p.alice
        .wait_for("bob's identity", |l| {
            l.core.state().identity(&bob_id).is_some()
        })
        .await;
    bob_resets_cross_signing(&p.tb).await;
    p.alice
        .wait_for("a pin violation notice", |l| {
            change_notice(l, &bob_id) == Some(false)
        })
        .await;
    p.alice
        .wait_for("the identity needs approval", |l| {
            l.core
                .state()
                .identity(&bob_id)
                .is_some_and(|i| i.needs_approval)
        })
        .await;
    assert_eq!(
        p.alice.sink.lock().core.state().trust.identity_warnings,
        vec![bob_id.clone()],
        "the open room shows the banner"
    );

    p.alice.dispatch(Command::PinIdentity {
        user: bob_id.clone(),
    });
    p.alice
        .wait_for("the violation is gone", |l| {
            l.core.state().violations.is_empty() && change_notice(l, &bob_id).is_none()
        })
        .await;
    p.alice
        .wait_for("no approval needed", |l| {
            l.core
                .state()
                .identity(&bob_id)
                .is_some_and(|i| !i.needs_approval)
        })
        .await;
    p.tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(pin_clears_a_pin_violation);

async fn a_declined_dm_ends_the_request_at_once(server: ServerKind) {
    let p = lobby_pair(server).await;
    p.alice.dispatch(Command::RequestUserVerification {
        user: p.bob_id.clone(),
    });
    p.bob
        .wait_for("the DM invite", |l| {
            l.core.state().rooms.iter().any(|r| r.is_invited())
        })
        .await;
    let dm = p
        .bob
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
    p.bob.dispatch(Command::DeclineInvite { room: dm });
    // Far inside the 600 s the adapter used to wait.
    p.alice
        .wait_for("the request failed", |l| {
            l.events.iter().any(|e| {
                matches!(
                    e,
                    Event::OpFinished {
                        op: PendingOp::RequestVerification,
                        error: Some(_)
                    }
                )
            })
        })
        .await;
    assert!(
        p.alice
            .sink
            .lock()
            .core
            .state()
            .pending
            .iter()
            .all(|op| *op != PendingOp::RequestVerification)
    );
    p.tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_declined_dm_ends_the_request_at_once);

/// Bob leaves the DM that a first request made. A second request invites him into that same DM
/// again (the SDK sends the request into the first DM it finds, so a new one would never get
/// it), and the request goes through once he has joined.
async fn a_request_after_the_user_left_the_dm_reaches_them(server: ServerKind) {
    let p = lobby_pair(server).await;
    p.alice.dispatch(Command::RequestUserVerification {
        user: p.bob_id.clone(),
    });
    p.bob
        .wait_for("the DM invite", |l| {
            l.core.state().rooms.iter().any(|r| r.is_invited())
        })
        .await;
    let dm = p
        .bob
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
    p.bob.dispatch(Command::AcceptInvite { room: dm.clone() });
    p.bob
        .wait_for("the first request", |l| {
            verification(l).is_some_and(|v| v.incoming)
        })
        .await;
    // Bob turns the request down, then leaves the DM through a plain client: gacast has no
    // leave command yet.
    p.bob.dispatch(Command::CancelVerification);
    for app in [&p.alice, &p.bob] {
        app.wait_for("the first request ended", |l| {
            verification(l).is_none_or(|v| v.phase.is_finished())
        })
        .await;
        app.dispatch(Command::DismissVerification);
    }
    let raw = Client::builder()
        .homeserver_url(p.tb.homeserver_url())
        .build()
        .await
        .unwrap();
    raw.matrix_auth()
        .login_username("bob", PW_B)
        .send()
        .await
        .unwrap();
    raw.sync_once(Default::default()).await.unwrap();
    raw.get_room(&matrix_sdk::ruma::RoomId::parse(dm.as_str()).unwrap())
        .expect("bob's client knows the DM")
        .leave()
        .await
        .unwrap();
    p.alice.dispatch(Command::RequestUserVerification {
        user: p.bob_id.clone(),
    });
    p.bob
        .wait_for("an invite again", |l| {
            l.core.state().rooms.iter().any(|r| r.is_invited())
        })
        .await;
    let again = p
        .bob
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
    assert_eq!(again, dm);
    p.bob.dispatch(Command::AcceptInvite { room: again });
    finish_sas(&p.alice, &p.bob).await;
    p.tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_request_after_the_user_left_the_dm_reaches_them);

/// Cancelling a request right after it was asked for never leaves one behind that nobody
/// follows: it either stops waiting for the DM, or the send finishes and its flow is
/// cancelled. Either way alice can ask again and the second request goes through.
async fn cancelling_a_request_leaves_nothing_behind(server: ServerKind) {
    let p = lobby_pair(server).await;
    p.alice.dispatch(Command::RequestUserVerification {
        user: p.bob_id.clone(),
    });
    p.alice.dispatch(Command::CancelVerification);
    p.alice
        .wait_for("the request ended", |l| {
            !l.core
                .state()
                .pending
                .contains(&PendingOp::RequestVerification)
        })
        .await;
    p.alice
        .wait_for("no flow left open", |l| {
            verification(l).is_none_or(|v| v.phase.is_finished())
        })
        .await;
    p.alice.dispatch(Command::DismissVerification);
    p.alice.dispatch(Command::RequestUserVerification {
        user: p.bob_id.clone(),
    });
    p.bob
        .wait_for("the DM invite", |l| {
            l.core.state().rooms.iter().any(|r| r.is_invited())
        })
        .await;
    let dm = p
        .bob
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
    p.bob.dispatch(Command::AcceptInvite { room: dm });
    finish_sas(&p.alice, &p.bob).await;
    p.tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(cancelling_a_request_leaves_nothing_behind);

/// A user without cross-signing is a user who is not verified, with their devices. Core
/// does not leave them loading.
async fn a_user_without_cross_signing_is_not_verified_with_devices(server: ServerKind) {
    let p = lobby_pair(server).await;
    p.tb.homeserver(server)
        .unwrap()
        .register_user("carol", "pw-carol-1")
        .await
        .unwrap();
    // A plain SDK client uploads carol's device keys and makes no cross-signing identity.
    let raw = Client::builder()
        .homeserver_url(p.tb.homeserver_url())
        .build()
        .await
        .unwrap();
    raw.matrix_auth()
        .login_username("carol", "pw-carol-1")
        .send()
        .await
        .unwrap();
    raw.sync_once(Default::default()).await.unwrap();
    let carol = UserId::new(format!("@carol:{}", p.tb.server_name())).unwrap();
    p.alice.dispatch(Command::OpenUserPanel(carol.clone()));
    p.alice
        .wait_for("carol's identity", |l| {
            l.core.state().identity(&carol).is_some()
        })
        .await;
    let identity = p
        .alice
        .sink
        .lock()
        .core
        .state()
        .identity(&carol)
        .cloned()
        .unwrap();
    assert!(!identity.verified && !identity.was_verified && !identity.needs_approval);
    p.alice
        .wait_for("carol's devices", |l| {
            l.core
                .state()
                .identity(&carol)
                .is_some_and(|i| !i.devices.is_empty())
        })
        .await;
    p.tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_user_without_cross_signing_is_not_verified_with_devices);
