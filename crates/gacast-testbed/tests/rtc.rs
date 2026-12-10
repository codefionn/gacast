//! LiveKit and lk-jwt-service next to each homeserver. Runs against a real engine.
//!
//! Exclusions (the tests that exist only for Synapse):
//! - `a_delayed_event_is_accepted`: `Capability::DelayedEvents`
//!
//! `rtc/transports` (MSC4143) is checked in a plain test on the Synapse stack, because
//! Conduit has neither that endpoint nor a capability that says so.

mod common;

use gacast_testbed::engine::leftovers;
use gacast_testbed::rtc::validate;
use gacast_testbed::{ServerKind, Stack, Testbed};
use serde_json::{Value, json};

/// An OpenID token of a registered user buys a jwt from the jwt service, and LiveKit accepts
/// that jwt at the URL the service gave, from the host.
async fn openid_token_to_sfu_grant_that_livekit_accepts(server: ServerKind) {
    let tb = Testbed::start(Testbed::rtc_server(server))
        .await
        .expect("start");
    let hs = tb.homeserver(server).unwrap();
    let alice = hs.register_user("alice", "pw-alice-1").await.unwrap();
    let rtc = tb.rtc().expect("an rtc stack has LiveKit").clone();

    let grant = tb
        .sfu_get(server, &alice, "!room:example.test")
        .await
        .expect("sfu/get");
    assert!(!grant.jwt.is_empty());
    // The URL is LiveKit's own, the one the host reaches.
    assert_eq!(
        grant.url.trim_end_matches('/'),
        rtc.livekit_url.as_str().trim_end_matches('/')
    );
    // The jwt carries the identity `{mxid}:{device_id}`.
    let payload = grant.jwt.split('.').nth(1).expect("a jwt has three parts");
    let payload = {
        use base64::Engine as _;
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(payload)
            .expect("base64url payload")
    };
    let claims: Value = serde_json::from_slice(&payload).unwrap();
    let device = alice.device_id.clone().expect("a device id");
    assert_eq!(
        claims["sub"],
        json!(format!("{}:{device}", alice.user_id)),
        "{claims}"
    );

    let http = common::http();
    validate(&http, &grant.url, &grant.jwt)
        .await
        .expect("LiveKit accepts the jwt from the host");
    // The check is real: a token LiveKit did not sign is refused.
    let forged = format!("{}x", grant.jwt);
    assert!(validate(&http, &grant.url, &forged).await.is_err());

    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(openid_token_to_sfu_grant_that_livekit_accepts);

/// The jwt service refuses a token that the homeserver never issued.
async fn the_jwt_service_refuses_a_made_up_openid_token(server: ServerKind) {
    let tb = Testbed::start(Testbed::rtc_server(server))
        .await
        .expect("start");
    let rtc = tb.rtc().unwrap().clone();
    let token = gacast_testbed::rtc::OpenIdToken {
        access_token: "not-issued".into(),
        token_type: "Bearer".into(),
        matrix_server_name: server.server_name().into(),
        expires_in: 60,
    };
    // The service asks the homeserver about the token over federation. Once in a while that
    // request never ends (a run on Conduit waited 600 s), so each try gets a time limit and a
    // try that ran out is made again. Only an answer counts.
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .unwrap();
    let mut tries = 0;
    let err = loop {
        tries += 1;
        let err = gacast_testbed::rtc::sfu_get(&http, &rtc.jwt_url, "!r:x", &token, "D")
            .await
            .expect_err("a made up token");
        if err.to_string().contains("sfu/get answered") || tries == 3 {
            break err;
        }
        eprintln!("sfu/get try {tries} got no answer: {err}");
    };
    assert!(err.to_string().contains("sfu/get answered"), "{err}");
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(the_jwt_service_refuses_a_made_up_openid_token);

/// Synapse lists the jwt service as the `livekit` transport.
#[tokio::test]
async fn synapse_lists_the_jwt_service_as_a_transport() {
    let tb = Testbed::start(Stack::SynapseRtc).await.expect("start");
    let hs = tb.homeserver(ServerKind::Synapse).unwrap();
    let alice = hs.register_user("alice", "pw-alice-1").await.unwrap();
    let body = hs.rtc_transports(&alice).await.expect("transports");
    let jwt = tb.rtc().unwrap().jwt_url.to_string();
    assert_eq!(
        body["rtc_transports"],
        json!([{ "type": "livekit", "livekit_service_url": jwt }]),
        "{body}"
    );
    tb.shutdown().await.unwrap();
}

/// A state event with a delay is accepted and waits, which needs
/// `max_event_delay_duration`.
async fn a_delayed_event_is_accepted(server: ServerKind) {
    let tb = Testbed::start(Testbed::rtc_server(server))
        .await
        .expect("start");
    let hs = tb.homeserver(server).unwrap();
    let alice = hs.register_user("alice", "pw-alice-1").await.unwrap();
    let http = common::http();
    let base = hs.homeserver_url();
    let room: Value = http
        .post(base.join("_matrix/client/v3/createRoom").unwrap())
        .bearer_auth(&alice.access_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let room = room["room_id"].as_str().expect("room id");
    let url = base
        .join(&format!(
            "_matrix/client/v3/rooms/{room}/state/org.matrix.msc3401.call.member/_{}_D_m.call?org.matrix.msc4140.delay=60000",
            alice.user_id
        ))
        .unwrap();
    let resp = http
        .put(url)
        .bearer_auth(&alice.access_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    let status = resp.status();
    let body: Value = resp.json().await.unwrap();
    assert!(status.is_success(), "{status} {body}");
    assert!(body["delay_id"].is_string(), "{body}");
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(
    a_delayed_event_is_accepted,
    needs = [Capability::DelayedEvents]
);

/// Dropping the testbed removes LiveKit, the jwt service and the network too.
async fn drop_without_shutdown_removes_the_rtc_containers(server: ServerKind) {
    let d = common::docker().await;
    let tb = Testbed::start(Testbed::rtc_server(server))
        .await
        .expect("start");
    let run = tb.run_id().to_string();
    let left = leftovers(&d, &run).await.unwrap();
    assert!(left.iter().any(|l| l.starts_with("network")), "{left:?}");
    assert!(
        left.iter().filter(|l| l.starts_with("container")).count() >= 3,
        "{left:?}"
    );
    drop(tb);
    assert_eq!(leftovers(&d, &run).await.unwrap(), Vec::<String>::new());
}
gacast_testbed::server_matrix!(drop_without_shutdown_removes_the_rtc_containers);
