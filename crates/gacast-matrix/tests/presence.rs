#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Presence through `MatrixService`: Bob's choice of online, away and offline, and his
//! auto-away, reach Alice, who shares a direct message with him. Under sliding sync (Synapse)
//! the adapter polls `GET /presence/{userId}/status` for the users core watches, here Bob as
//! the peer of the direct message; under `/sync` v2 the `m.presence` events arrive with sync.
//!
//! Test matrix: `bobs_choice_and_auto_away_reach_alice` and
//! `a_stored_offline_choice_never_shows_online` need `Capability::Presence`, so Conduit is left
//! out (the pinned v0.10.15 runs without presence). The support check runs on
//! both: Synapse reports presence, Conduit reports none and core shows no dots.

use gacast_core::{Command, PresenceKind, UserId};
use gacast_testbed::{Capability, ServerKind};
use tempfile::tempdir;

mod common;
use common::*;

fn bob_is(l: &Log, bob: &UserId, kind: PresenceKind) -> bool {
    gacast_core::presence_of(l.core.state(), bob).is_some_and(|p| p.kind == kind)
}

async fn bobs_choice_and_auto_away_reach_alice(server: ServerKind) {
    let tb = testbed(server).await;
    let hs = tb.homeserver(server).unwrap();
    hs.register_user("alice", "pw-alice-1").await.unwrap();
    hs.register_user("bob", "pw-bob-1").await.unwrap();
    let (da, db) = (tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start(da.path());
    let bob = App::start(db.path());
    alice.login(&tb, "alice", "pw-alice-1").await;
    bob.login(&tb, "bob", "pw-bob-1").await;
    let bob_name = format!("@bob:{}", tb.server_name());
    let bob_id = UserId::new(bob_name.clone()).unwrap();
    dm_between(&alice, &bob, &bob_name).await;

    // Both sessions found that the server tracks presence.
    for app in [&alice, &bob] {
        app.wait_for("presence is supported", |l| {
            l.core.state().presence_supported
        })
        .await;
    }
    alice
        .wait_for("bob online", |l| bob_is(l, &bob_id, PresenceKind::Online))
        .await;

    bob.dispatch(Command::SetPresence(PresenceKind::Unavailable));
    alice
        .wait_for("bob away", |l| {
            bob_is(l, &bob_id, PresenceKind::Unavailable)
        })
        .await;
    let last = alice
        .sink
        .lock()
        .core
        .state()
        .presence
        .get(&bob_id)
        .and_then(|p| p.last_active);
    assert!(last.is_some(), "the server gives a last-active time");

    bob.dispatch(Command::SetPresence(PresenceKind::Online));
    alice
        .wait_for("bob back online", |l| {
            bob_is(l, &bob_id, PresenceKind::Online)
        })
        .await;

    // Idle or locked: away while the choice is online, and back on input.
    bob.dispatch(Command::AutoAway(true));
    alice
        .wait_for("bob auto-away", |l| {
            bob_is(l, &bob_id, PresenceKind::Unavailable)
        })
        .await;
    bob.dispatch(Command::AutoAway(false));
    alice
        .wait_for("bob active again", |l| {
            bob_is(l, &bob_id, PresenceKind::Online)
        })
        .await;

    bob.dispatch(Command::SetPresence(PresenceKind::Offline));
    alice
        .wait_for("bob offline", |l| bob_is(l, &bob_id, PresenceKind::Offline))
        .await;
}

gacast_testbed::server_matrix!(
    bobs_choice_and_auto_away_reach_alice,
    needs = [Capability::Presence]
);

/// The adapter asks the server whether it tracks presence and says so to core. Without it,
/// no dots show, also not after Bob shares a room and sets himself away.
async fn presence_support_matches_the_server(server: ServerKind) {
    let tb = testbed(server).await;
    let hs = tb.homeserver(server).unwrap();
    hs.register_user("alice", "pw-alice-1").await.unwrap();
    hs.register_user("bob", "pw-bob-1").await.unwrap();
    let (da, db) = (tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start(da.path());
    let bob = App::start(db.path());
    alice.login(&tb, "alice", "pw-alice-1").await;
    bob.login(&tb, "bob", "pw-bob-1").await;
    let bob_name = format!("@bob:{}", tb.server_name());
    let bob_id = UserId::new(bob_name.clone()).unwrap();
    dm_between(&alice, &bob, &bob_name).await;
    alice
        .wait_for("the support answer", |l| {
            l.events
                .iter()
                .any(|e| matches!(e, gacast_core::Event::PresenceSupported(_)))
        })
        .await;
    let supported = server.supports(Capability::Presence);
    bob.dispatch(Command::SetPresence(PresenceKind::Unavailable));
    if supported {
        alice
            .wait_for("bob away", |l| {
                bob_is(l, &bob_id, PresenceKind::Unavailable)
            })
            .await;
    } else {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        let g = alice.sink.lock();
        assert!(!g.core.state().presence_supported);
        assert!(gacast_core::presence_of(g.core.state(), &bob_id).is_none());
    }
}

gacast_testbed::server_matrix!(presence_support_matches_the_server);

/// Bob's stored choice is offline. Alice never sees him online, not at sign-in either, and
/// once he goes online his dot follows: an offline start does not hide that the server
/// tracks presence.
async fn a_stored_offline_choice_never_shows_online(server: ServerKind) {
    let tb = testbed(server).await;
    let hs = tb.homeserver(server).unwrap();
    hs.register_user("alice", "pw-alice-1").await.unwrap();
    hs.register_user("bob", "pw-bob-1").await.unwrap();
    let (da, db) = (tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start(da.path());
    let bob = App::start(db.path());
    alice.login(&tb, "alice", "pw-alice-1").await;
    bob.login_with_presence(&tb, "bob", "pw-bob-1", PresenceKind::Offline)
        .await;
    let bob_name = format!("@bob:{}", tb.server_name());
    let bob_id = UserId::new(bob_name.clone()).unwrap();
    dm_between(&alice, &bob, &bob_name).await;
    alice
        .wait_for("presence is supported", |l| {
            l.core.state().presence_supported
        })
        .await;
    // Two sliding-sync poll rounds of Bob, the peer of Alice's direct message (the `testing`
    // feature polls every 3 s), and a sync of classic sync's presence.
    tokio::time::sleep(std::time::Duration::from_secs(8)).await;
    {
        let g = alice.sink.lock();
        let seen_online = g.events.iter().any(|e| {
            matches!(e, gacast_core::Event::PresenceChanged { user, presence }
                if *user == bob_id && presence.kind != PresenceKind::Offline)
        });
        assert!(
            !seen_online,
            "bob showed as online or away with an offline choice"
        );
    }
    // Bob's own session did not conclude that the server lacks presence.
    assert!(
        !bob.sink
            .lock()
            .events
            .iter()
            .any(|e| matches!(e, gacast_core::Event::PresenceSupported(false))),
        "an offline choice made the server look like it lacks presence"
    );
    bob.dispatch(Command::SetPresence(PresenceKind::Online));
    bob.wait_for("bob finds presence", |l| l.core.state().presence_supported)
        .await;
    alice
        .wait_for("bob online", |l| bob_is(l, &bob_id, PresenceKind::Online))
        .await;
}

gacast_testbed::server_matrix!(
    a_stored_offline_choice_never_shows_online,
    needs = [Capability::Presence]
);
