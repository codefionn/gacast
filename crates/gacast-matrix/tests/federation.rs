#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Alice on Synapse and bob on Conduit talk in an encrypted DM over the
//! federation stack, through `MatrixService` on both sides.
//!
//! This test needs both servers at once, so it has no `::synapse` and
//! `::conduit` variants. It is not part of the single-server matrix.

use gacast_core::{Command, MessageTrust, UserId};
use gacast_testbed::{ServerKind, Stack, Testbed};
use tempfile::tempdir;

mod common;
use common::*;

const ALICE_PW: &str = "pw-alice-1";
const BOB_PW: &str = "pw-bob-1";

#[tokio::test(flavor = "multi_thread")]
async fn synapse_and_conduit_users_verify_each_other_in_an_encrypted_dm() {
    let tb = Testbed::start(Stack::Federation).await.expect("start");
    let synapse = tb.homeserver(ServerKind::Synapse).unwrap();
    let conduit = tb.homeserver(ServerKind::Conduit).unwrap();
    synapse.register_user("alice", ALICE_PW).await.unwrap();
    conduit.register_user("bob", BOB_PW).await.unwrap();
    let (da, db) = (tempdir().unwrap(), tempdir().unwrap());
    let (alice, bob) = (App::start(da.path()), App::start(db.path()));
    login_ready_at(&alice, synapse.homeserver_url().as_str(), "alice", ALICE_PW).await;
    login_ready_at(&bob, conduit.homeserver_url().as_str(), "bob", BOB_PW).await;

    let bob_id = format!("@bob:{}", conduit.server_name());
    let alice_id = format!("@alice:{}", synapse.server_name());
    let room = dm_between(&alice, &bob, &bob_id).await;
    assert_eq!(selected_room(&bob), room);

    // Both directions, both decrypted.
    alice.dispatch(Command::SendText {
        room: room.clone(),
        body: "hello from synapse".into(),
    });
    bob.wait_for("bob reads alice", |l| {
        text_item(l, "hello from synapse").is_some_and(|i| i.sender.as_str() == alice_id)
    })
    .await;
    bob.dispatch(Command::SendText {
        room: room.clone(),
        body: "hello from conduit".into(),
    });
    alice
        .wait_for("alice reads bob", |l| {
            text_item(l, "hello from conduit").is_some_and(|i| i.sender.as_str() == bob_id)
        })
        .await;
    // Not verified yet: the message is encrypted but the sender is not trusted.
    let before = text_item(&alice.sink.lock(), "hello from conduit").unwrap();
    assert!(
        matches!(before.trust, MessageTrust::Unverified(_)),
        "before verification: {:?}",
        before.trust
    );

    run_sas(
        &alice,
        &bob,
        Command::RequestUserVerification {
            user: UserId::new(bob_id.clone()).unwrap(),
        },
    )
    .await;

    // Both timelines show Encrypted once the users trust each other. A user
    // SAS flow makes both sides trust the other's identity.
    alice
        .wait_for("alice sees bob's message as Encrypted", |l| {
            text_item(l, "hello from conduit").is_some_and(|i| i.trust == MessageTrust::Encrypted)
        })
        .await;
    bob.wait_for("bob sees alice's message as Encrypted", |l| {
        text_item(l, "hello from synapse").is_some_and(|i| i.trust == MessageTrust::Encrypted)
    })
    .await;
    tb.shutdown().await.unwrap();
}
