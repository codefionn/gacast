//! Runs against a real engine (Docker or rootless Podman). A missing engine
//! is a test failure, never a skip.

mod common;

use gacast_testbed::engine::leftovers;
use gacast_testbed::{Capability, ServerKind, Stack, Testbed};
use serde_json::{Value, json};

#[tokio::test]
async fn conduit_register_login_and_shutdown() {
    let d = common::docker().await;
    let tb = Testbed::start(Testbed::server(ServerKind::Conduit))
        .await
        .expect("start");
    assert_eq!(tb.stack(), Stack::Conduit);
    assert_eq!(tb.server_name(), "conduit.test");
    let hs = tb.homeserver(ServerKind::Conduit).expect("handle");
    assert_eq!(hs.kind(), ServerKind::Conduit);
    assert_eq!(hs.server_name(), "conduit.test");
    assert!(tb.homeserver(ServerKind::Synapse).is_err());
    let base = hs.homeserver_url();
    assert_eq!(base.host_str(), Some("127.0.0.1"));
    let http = common::http();

    // The pinned image still advertises sliding sync. The capability is false
    // anyway: its room list has no invites and keeps left rooms, so gacast
    // runs Conduit on `/sync` v2 (`SlidingSync` in `tests/matrix_macro.rs`).
    // A re-pin that drops the advertisement fails here, and the table's
    // comment needs a second look.
    let versions: Value = http
        .get(base.join("_matrix/client/versions").unwrap())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!versions["versions"].as_array().unwrap().is_empty());
    let advertised = versions["unstable_features"]["org.matrix.simplified_msc3575"] == json!(true);
    assert!(
        advertised,
        "the pinned Conduit no longer advertises sliding sync: {versions}"
    );
    assert!(!ServerKind::Conduit.supports(Capability::SlidingSync));

    let alice = hs.register_user("alice", "pw-alice-1").await.unwrap();
    assert_eq!(alice.user_id, "@alice:conduit.test");
    assert!(!alice.access_token.is_empty());
    assert!(
        hs.register_admin("root", "pw-root-1").await.is_err(),
        "admin registration is Synapse-only"
    );
    assert!(hs.register_user("alice", "other").await.is_err());

    let login: Value = http
        .post(base.join("_matrix/client/v3/login").unwrap())
        .json(&json!({
            "type": "m.login.password",
            "identifier": {"type": "m.id.user", "user": "alice"},
            "password": "pw-alice-1",
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        login["access_token"]
            .as_str()
            .is_some_and(|t| !t.is_empty()),
        "login: {login}"
    );
    assert_eq!(login["user_id"], json!("@alice:conduit.test"));

    let run = tb.run_id().to_string();
    assert!(!leftovers(&d, &run).await.unwrap().is_empty());
    tb.shutdown().await.unwrap();
    assert_eq!(leftovers(&d, &run).await.unwrap(), Vec::<String>::new());
}
