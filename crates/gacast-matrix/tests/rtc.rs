#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! MatrixRTC on the Matrix side: the membership event, who is in a call, media keys over
//! Olm to-device, and the delayed leave. Every test runs on a stack with LiveKit and the jwt
//! service next to the homeserver, because the call server's address comes from there.
//!
//! Exclusions (Synapse only):
//!
//! - `a_delayed_leave_fires_when_refreshing_stops`: DelayedEvents (Conduit has no MSC4140)
//!
//! The two plain tests at the end name their stack. They check where the call server comes
//! from, which differs on purpose: Synapse advertises it, Conduit does not.

use std::{collections::BTreeMap, time::Duration};

use gacast_core::{Command, NewRoom, RoomId, UserId};
use gacast_matrix::{
    CallKey, CallSession, DEFAULT_EXPIRES_MS, Focus, JoinOptions, KEYS_EVENT, MEMBER_EVENT,
    MemberContent, Rtc, member_state_key,
};
use gacast_testbed::{ServerKind, Stack, Testbed};
use matrix_sdk::{
    Client,
    config::SyncSettings,
    ruma::{
        OwnedUserId,
        api::client::{state::get_state_event_for_key, to_device::send_event_to_device},
        events::AnyToDeviceEventContent,
        serde::Raw,
        to_device::DeviceIdOrAllDevices,
    },
};
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

mod common;
use common::*;

const PW_A: &str = "pw-alice-1";
const PW_B: &str = "pw-bob-1";
const PW_C: &str = "pw-carol-1";

/// Joins with a delayed leave that will not fire during a test and a short key rotation.
fn options() -> JoinOptions {
    JoinOptions {
        expires_ms: DEFAULT_EXPIRES_MS,
        delayed_leave: Duration::from_secs(120),
        delayed_restart: Duration::from_secs(20),
        rotation_delay: Duration::from_millis(300),
    }
}

async fn rtc_testbed(server: ServerKind) -> Testbed {
    Testbed::start(Testbed::rtc_server(server))
        .await
        .unwrap_or_else(|e| panic!("start {server:?} with LiveKit: {e}"))
}

/// A room with no call, for asking which call server a join would use.
fn nowhere() -> gacast_core::RoomId {
    gacast_core::RoomId::new("!nowhere:example.test").unwrap()
}

fn focus(tb: &Testbed) -> Focus {
    Focus::service(tb.rtc().expect("an rtc stack").jwt_url.as_ref())
}

/// A signed-in app of a user that already exists.
async fn signed_in(tb: &Testbed, user: &str, pw: &str) -> (App, TempDir) {
    tb.homeserver(kind_of_rtc(tb))
        .unwrap()
        .register_user(user, pw)
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(tb, user, pw).await;
    (app, dir)
}

/// The kind of server of an rtc stack.
fn kind_of_rtc(tb: &Testbed) -> ServerKind {
    ServerKind::ALL
        .into_iter()
        .find(|k| k.server_name() == tb.server_name())
        .expect("a known server")
}

fn uid(tb: &Testbed, user: &str) -> String {
    format!("@{user}:{}", tb.server_name())
}

/// A bare client for an existing user: a second session of that account.
async fn raw_login(tb: &Testbed, user: &str, pw: &str) -> Client {
    let c = Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .expect("client");
    c.matrix_auth()
        .login_username(user, pw)
        .send()
        .await
        .expect("login");
    c.sync_once(SyncSettings::default()).await.expect("sync");
    c
}

/// Alice makes an encrypted room with gacast's own `CreateRoom`, a second session of hers
/// invites the others, and they accept. Members are at power level 0.
async fn group_room(tb: &Testbed, alice: &App, others: &[(&App, &str)]) -> RoomId {
    alice.dispatch(Command::CreateRoom(NewRoom::room("Call room", None)));
    alice
        .wait_for("the room", |l| {
            l.core.state().rooms.iter().any(|r| r.name == "Call room")
        })
        .await;
    let room = room_named(alice, "Call room");
    let raw = raw_login(tb, "alice", PW_A).await;
    let r = raw
        .get_room(<&matrix_sdk::ruma::RoomId>::try_from(room.as_str()).unwrap())
        .expect("the room on the second session");
    for (app, user) in others {
        r.invite_user_by_id(&OwnedUserId::try_from(uid(tb, user)).unwrap())
            .await
            .expect("invite");
        app.wait_for("an invite", |l| {
            l.core
                .state()
                .rooms
                .iter()
                .any(|x| x.id == room && x.is_invited())
        })
        .await;
        app.dispatch(Command::AcceptInvite { room: room.clone() });
        app.wait_for("joined", |l| {
            l.core
                .state()
                .rooms
                .iter()
                .any(|x| x.id == room && !x.is_invited())
        })
        .await;
    }
    room
}

/// The (user, device) pairs core shows in the call of `room`.
fn members(l: &Log, room: &RoomId) -> Vec<(String, String)> {
    l.core
        .state()
        .calls
        .iter()
        .find(|c| c.room == *room)
        .map(|c| {
            c.members
                .iter()
                .map(|m| (m.user.as_str().to_owned(), m.device.clone()))
                .collect()
        })
        .unwrap_or_default()
}

fn has_member(l: &Log, room: &RoomId, user: &str) -> bool {
    members(l, room).iter().any(|(u, _)| u == user)
}

async fn join(rtc: &Rtc, room: &RoomId, focus: &Focus, options: JoinOptions) -> CallSession {
    rtc.join(room, focus, options).await.expect("join the call")
}

/// Keys that arrive within `window`.
async fn keys_within(session: &mut CallSession, window: Duration) -> Vec<CallKey> {
    let mut out = Vec::new();
    let end = tokio::time::Instant::now() + window;
    while let Ok(Some(k)) = tokio::time::timeout_at(end, session.keys.recv()).await {
        out.push(k);
    }
    out
}

/// The next key that satisfies `pred`, within 60 seconds. Conduit on a busy CI runner took
/// over 30 to deliver the first key.
async fn key_where(
    what: &str,
    session: &mut CallSession,
    pred: impl Fn(&CallKey) -> bool,
) -> CallKey {
    let end = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        match tokio::time::timeout_at(end, session.keys.recv()).await {
            Ok(Some(k)) if pred(&k) => return k,
            Ok(Some(_)) => {}
            other => panic!("no media key arrived for {what}: {other:?}"),
        }
    }
}

fn fill(fixture: &str, user: &str, device: &str, room: &str, url: &str) -> Value {
    serde_json::from_str(
        &fixture
            .replace("@alice:example.org", user)
            .replace("ABCDEFGHIJ", device)
            .replace("!room:example.org", room)
            .replace("https://livekit-jwt.example.org", url),
    )
    .expect("fixture json")
}

const FIXTURE: &str = include_str!("fixtures/element_call_member.json");
const FIXTURE_UPDATE: &str = include_str!("fixtures/element_call_member_update.json");

/// What a second session of alice reads from the server under `state_key`.
async fn state_content(raw: &Client, room: &RoomId, state_key: &str) -> Option<Value> {
    let request = get_state_event_for_key::v3::Request::new(
        <&matrix_sdk::ruma::RoomId>::try_from(room.as_str())
            .unwrap()
            .to_owned(),
        MEMBER_EVENT.into(),
        state_key.to_owned(),
    );
    let body = raw.send(request).await.ok()?.event_or_content;
    serde_json::from_str(body.get()).ok()
}

/// The membership event matches what Element Call 0.28.2 sends, byte for byte as JSON, and so
/// does a refresh.
async fn the_membership_matches_the_element_call_fixture(server: ServerKind) {
    let tb = rtc_testbed(server).await;
    let (alice, _da) = signed_in(&tb, "alice", PW_A).await;
    let (bob, _db) = signed_in(&tb, "bob", PW_B).await;
    let room = dm_between(&alice, &bob, &uid(&tb, "bob")).await;
    let rtc = alice.handle.rtc().await.unwrap();
    let (user, device) = (rtc.user_id().unwrap(), rtc.device_id().unwrap());
    let focus = focus(&tb);

    let session = join(&rtc, &room, &focus, options()).await;
    let raw = raw_login(&tb, "alice", PW_A).await;
    let key = member_state_key(&user, &device);
    assert_eq!(key, format!("_{user}_{device}_m.call"));
    let got = state_content(&raw, &room, &key)
        .await
        .expect("a membership");
    let want = fill(FIXTURE, &user, &device, room.as_str(), focus.address());
    assert_eq!(got, want, "the sent membership differs from the fixture");
    // The same content, built and read back by gacast's own type.
    let built = MemberContent::join(&user, &device, room.as_str(), focus.address(), 14_400_000);
    assert_eq!(serde_json::to_value(&built).unwrap(), want);
    let parsed: MemberContent = serde_json::from_value(got).unwrap();
    assert_eq!(parsed, built);

    // A refresh carries created_ts and a longer expires, and nothing else changes.
    let update = fill(
        FIXTURE_UPDATE,
        &user,
        &device,
        room.as_str(),
        focus.address(),
    );
    let refreshed = built.refreshed(1_700_000_000_000, 1_700_000_000_000 + 7_200_000, 14_400_000);
    assert_eq!(refreshed.expires, 21_600_000);
    assert_eq!(serde_json::to_value(&refreshed).unwrap(), update);

    // Leaving is an empty content under the same key.
    session.leave().await.unwrap();
    assert_eq!(
        state_content(&raw, &room, &key).await,
        Some(json!({})),
        "leaving sends {{}}"
    );
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(the_membership_matches_the_element_call_fixture);

/// Joining and leaving show in the other user's calls, and a second member is added to the
/// first.
async fn join_and_leave_are_seen_by_the_other_user(server: ServerKind) {
    let tb = rtc_testbed(server).await;
    let (alice, _da) = signed_in(&tb, "alice", PW_A).await;
    let (bob, _db) = signed_in(&tb, "bob", PW_B).await;
    let room = dm_between(&alice, &bob, &uid(&tb, "bob")).await;
    let (ra, rb) = (
        alice.handle.rtc().await.unwrap(),
        bob.handle.rtc().await.unwrap(),
    );
    let focus = focus(&tb);
    let (a_id, b_id) = (uid(&tb, "alice"), uid(&tb, "bob"));

    assert!(members(&bob.sink.lock(), &room).is_empty());
    let sa = join(&ra, &room, &focus, options()).await;
    bob.wait_for("bob sees alice in the call", |l| {
        has_member(l, &room, &a_id)
    })
    .await;
    alice
        .wait_for("alice sees herself", |l| has_member(l, &room, &a_id))
        .await;
    assert_eq!(
        members(&bob.sink.lock(), &room),
        vec![(a_id.clone(), ra.device_id().unwrap())]
    );

    let sb = join(&rb, &room, &focus, options()).await;
    alice
        .wait_for("alice sees bob join", |l| has_member(l, &room, &b_id))
        .await;
    assert_eq!(members(&alice.sink.lock(), &room).len(), 2);

    sa.leave().await.unwrap();
    bob.wait_for("bob sees alice leave", |l| {
        !has_member(l, &room, &a_id) && has_member(l, &room, &b_id)
    })
    .await;
    sb.leave().await.unwrap();
    alice
        .wait_for("the call ends", |l| members(l, &room).is_empty())
        .await;
    assert!(
        alice.sink.lock().core.state().calls.is_empty(),
        "an empty call is not listed"
    );
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(join_and_leave_are_seen_by_the_other_user);

/// A member that stops refreshing drops out when its membership expires, and one that keeps
/// refreshing stays past that time.
async fn expired_members_drop_out(server: ServerKind) {
    let tb = rtc_testbed(server).await;
    let (alice, _da) = signed_in(&tb, "alice", PW_A).await;
    let (bob, _db) = signed_in(&tb, "bob", PW_B).await;
    let room = dm_between(&alice, &bob, &uid(&tb, "bob")).await;
    let ra = alice.handle.rtc().await.unwrap();
    let a_id = uid(&tb, "alice");
    let short = JoinOptions {
        expires_ms: 3_000,
        ..options()
    };

    let session = join(&ra, &room, &focus(&tb), short).await;
    bob.wait_for("bob sees alice", |l| has_member(l, &room, &a_id))
        .await;
    // Refreshed at half its life, so it outlives its first expiry.
    tokio::time::sleep(Duration::from_millis(4_500)).await;
    assert!(
        has_member(&bob.sink.lock(), &room, &a_id),
        "a refreshing member must stay"
    );
    // A crash: no leave event, no more refreshes.
    drop(session);
    bob.wait_for_within("the expired member drops out", 20, |l| {
        !has_member(l, &room, &a_id)
    })
    .await;
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(expired_members_drop_out);

/// Media keys go to everyone in the call over Olm, a newcomer gets the current key, and a
/// leave makes the rest switch to a new key at the next index.
async fn media_keys_arrive_and_rotate_on_leave(server: ServerKind) {
    let tb = rtc_testbed(server).await;
    let (alice, _da) = signed_in(&tb, "alice", PW_A).await;
    let (bob, _db) = signed_in(&tb, "bob", PW_B).await;
    let (carol, _dc) = signed_in(&tb, "carol", PW_C).await;
    let room = group_room(&tb, &alice, &[(&bob, "bob"), (&carol, "carol")]).await;
    let (ra, rb, rc) = (
        alice.handle.rtc().await.unwrap(),
        bob.handle.rtc().await.unwrap(),
        carol.handle.rtc().await.unwrap(),
    );
    let focus = focus(&tb);
    let ident = |r: &Rtc| format!("{}:{}", r.user_id().unwrap(), r.device_id().unwrap());
    let (a_ident, c_ident) = (ident(&ra), ident(&rc));

    // Alice is first. Her own key is index 0, usable at once.
    let mut sa = join(&ra, &room, &focus, options()).await;
    let a0 = key_where("alice local 0", &mut sa, |k| k.local && k.index == 0).await;
    assert_eq!(a0.identity, a_ident);
    assert_eq!(a0.key.len(), 16);
    bob.wait_for("bob sees alice", |l| {
        has_member(l, &room, &uid(&tb, "alice"))
    })
    .await;

    // Bob joins: he gets alice's current key and alice gets his.
    let mut sb = join(&rb, &room, &focus, options()).await;
    // His own key is queued first, so take it before looking for alice's.
    let b0 = key_where("bob local", &mut sb, |k| k.local).await;
    let from_alice = key_where("alice key at bob", &mut sb, |k| {
        !k.local && k.identity == a_ident
    })
    .await;
    assert_eq!((from_alice.index, &*from_alice.key), (0, &*a0.key));
    let from_bob = key_where("bob key at alice", &mut sa, |k| {
        !k.local && k.identity == ident(&rb)
    })
    .await;
    assert_eq!((from_bob.index, &*from_bob.key), (0, &*b0.key));

    // Carol joins too.
    let mut sc = join(&rc, &room, &focus, options()).await;
    let alice_to_carol = key_where("alice key at carol", &mut sc, |k| {
        !k.local && k.identity == a_ident
    })
    .await;
    assert_eq!((alice_to_carol.index, &*alice_to_carol.key), (0, &*a0.key));
    key_where("carol key at alice", &mut sa, |k| {
        !k.local && k.identity == c_ident
    })
    .await;
    key_where("carol key at bob", &mut sb, |k| {
        !k.local && k.identity == c_ident
    })
    .await;

    // Carol leaves: alice switches to a new key for bob, and starts using it herself.
    sc.leave().await.unwrap();
    let rotated = key_where("rotated key at bob", &mut sb, |k| {
        !k.local && k.identity == a_ident && k.index == 1
    })
    .await;
    assert_ne!(&*rotated.key, &*a0.key, "the key must change");
    let mine = key_where("alice local 1", &mut sa, |k| k.local && k.index == 1).await;
    assert_eq!(&*mine.key, &*rotated.key);
    drop((sa, sb));
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(media_keys_arrive_and_rotate_on_leave);

/// A media key that did not come through Olm is dropped, so a stranger cannot plant a key.
async fn an_unencrypted_media_key_is_ignored(server: ServerKind) {
    let tb = rtc_testbed(server).await;
    let (alice, _da) = signed_in(&tb, "alice", PW_A).await;
    let (bob, _db) = signed_in(&tb, "bob", PW_B).await;
    let room = dm_between(&alice, &bob, &uid(&tb, "bob")).await;
    let rb = bob.handle.rtc().await.unwrap();
    let mut sb = join(&rb, &room, &focus(&tb), options()).await;
    key_where("bob local", &mut sb, |k| k.local).await;

    let mallory = other_client(&tb, "mallory", "pw-mallory-1").await;
    let content = json!({
        "room_id": room.as_str(),
        "media_key": { "index": 5, "key": "AAAAAAAAAAAAAAAAAAAAAA" },
        "member": { "claimed_device_id": "EVIL", "id": "@mallory:x:EVIL" },
    });
    let mut per_device = BTreeMap::new();
    per_device.insert(
        DeviceIdOrAllDevices::AllDevices,
        Raw::new(&content)
            .unwrap()
            .cast_unchecked::<AnyToDeviceEventContent>(),
    );
    let mut messages = BTreeMap::new();
    messages.insert(OwnedUserId::try_from(uid(&tb, "bob")).unwrap(), per_device);
    mallory
        .send(send_event_to_device::v3::Request::new_raw(
            KEYS_EVENT.into(),
            "txn-mallory".into(),
            messages,
        ))
        .await
        .expect("send to device");

    let got = keys_within(&mut sb, Duration::from_secs(4)).await;
    assert!(
        got.iter().all(|k| !k.identity.contains("mallory")),
        "a plaintext key was accepted: {got:?}"
    );
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(an_unencrypted_media_key_is_ignored);

/// Rooms gacast creates let any member send the call membership.
async fn members_of_a_new_room_can_join_its_call(server: ServerKind) {
    let tb = rtc_testbed(server).await;
    let (alice, _da) = signed_in(&tb, "alice", PW_A).await;
    let (bob, _db) = signed_in(&tb, "bob", PW_B).await;
    let room = group_room(&tb, &alice, &[(&bob, "bob")]).await;
    let raw = raw_login(&tb, "alice", PW_A).await;
    let r = raw
        .get_room(<&matrix_sdk::ruma::RoomId>::try_from(room.as_str()).unwrap())
        .unwrap();
    let levels = r
        .get_state_event(
            matrix_sdk::ruma::events::StateEventType::RoomPowerLevels,
            "",
        )
        .await
        .unwrap()
        .expect("power levels");
    let levels: Value = match levels {
        matrix_sdk::deserialized_responses::RawAnySyncOrStrippedState::Sync(raw) => {
            raw.deserialize_as_unchecked().unwrap()
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(levels["content"]["events"][MEMBER_EVENT], 0, "{levels}");
    // The defaults the override replaced are still there.
    assert_eq!(levels["content"]["events"]["m.room.encryption"], 100);
    assert_eq!(levels["content"]["events"]["m.room.power_levels"], 100);

    // Bob is an ordinary member and can join.
    let rb = bob.handle.rtc().await.unwrap();
    let s = join(&rb, &room, &focus(&tb), options()).await;
    alice
        .wait_for("alice sees bob in the call", |l| {
            has_member(l, &room, &uid(&tb, "bob"))
        })
        .await;
    s.leave().await.unwrap();
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(members_of_a_new_room_can_join_its_call);

/// When the client stops restarting the delayed leave, the server sends the leave itself.
async fn a_delayed_leave_fires_when_refreshing_stops(server: ServerKind) {
    let tb = rtc_testbed(server).await;
    let (alice, _da) = signed_in(&tb, "alice", PW_A).await;
    let (bob, _db) = signed_in(&tb, "bob", PW_B).await;
    let room = dm_between(&alice, &bob, &uid(&tb, "bob")).await;
    let ra = alice.handle.rtc().await.unwrap();
    let a_id = uid(&tb, "alice");
    let quick = JoinOptions {
        delayed_leave: Duration::from_millis(2_000),
        delayed_restart: Duration::from_millis(500),
        ..options()
    };

    let session = join(&ra, &room, &focus(&tb), quick).await;
    bob.wait_for("bob sees alice", |l| has_member(l, &room, &a_id))
        .await;
    // Restarted every 500 ms, so it outlives the 2 s delay.
    tokio::time::sleep(Duration::from_millis(5_000)).await;
    assert!(
        has_member(&bob.sink.lock(), &room, &a_id),
        "the delayed leave fired while it was being restarted"
    );
    // The membership itself lasts four hours, so only the server can end it.
    drop(session);
    bob.wait_for_within("the delayed leave removes alice", 20, |l| {
        !has_member(l, &room, &a_id)
    })
    .await;
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(
    a_delayed_leave_fires_when_refreshing_stops,
    needs = [Capability::DelayedEvents]
);

/// Synapse advertises its call server, and that wins over the account's setting.
#[tokio::test]
async fn an_advertised_call_server_wins_over_the_setting() {
    let tb = Testbed::start(Stack::SynapseRtc).await.expect("start");
    let (alice, _d) = signed_in(&tb, "alice", PW_A).await;
    let rtc = alice.handle.rtc().await.unwrap();
    let jwt = tb.rtc().unwrap().jwt_url.to_string();
    for setting in [None, Some("https://other.test")] {
        let f = rtc.focus(setting, &nowhere()).await.expect("a focus");
        assert_eq!(f.address().trim_end_matches('/'), jwt.trim_end_matches('/'));
    }
    tb.shutdown().await.unwrap();
}

/// Conduit advertises nothing, so the account's "Call server" is used, and without one there
/// is nothing to join.
#[tokio::test]
async fn without_an_advertised_server_the_setting_is_the_call_server() {
    let tb = Testbed::start(Stack::ConduitRtc).await.expect("start");
    let (alice, _d) = signed_in(&tb, "alice", PW_A).await;
    let rtc = alice.handle.rtc().await.unwrap();
    let f = rtc
        .focus(Some("  https://sfu.example.test  "), &nowhere())
        .await
        .expect("the setting");
    assert_eq!(f.address(), "https://sfu.example.test");
    let err = rtc
        .focus(None, &nowhere())
        .await
        .expect_err("nothing to use");
    assert!(err.user_message().is("err.no_call_server"), "{err}");
    let err = rtc
        .focus(Some("   "), &nowhere())
        .await
        .expect_err("blank is nothing");
    assert!(err.user_message().is("err.no_call_server"), "{err}");
    // The OpenID token is the server's.
    let token = rtc.openid_token().await.expect("openid");
    assert_eq!(token.matrix_server_name, tb.server_name());
    let _ = UserId::new(uid(&tb, "alice")).unwrap();
    tb.shutdown().await.unwrap();
}
