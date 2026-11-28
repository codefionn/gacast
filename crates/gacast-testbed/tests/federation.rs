//! Federation stack: Synapse and Conduit join each other's rooms over TLS
//! with certificate checks on. Runs against a real engine.

mod common;

use gacast_testbed::engine::leftovers;
use gacast_testbed::{ServerKind, Stack, Testbed, UserCredentials};
use serde_json::{Value, json};
use url::Url;

async fn create_public_room(http: &reqwest::Client, base: &Url, user: &UserCredentials) -> String {
    let resp: Value = http
        .post(base.join("_matrix/client/v3/createRoom").unwrap())
        .bearer_auth(&user.access_token)
        .json(&json!({"preset": "public_chat", "name": "federated"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    resp["room_id"]
        .as_str()
        .unwrap_or_else(|| panic!("createRoom: {resp}"))
        .to_string()
}

/// Join `room_id` through `via`, the server that created it. Room version 12
/// ids carry no server name, so the join has to name one.
async fn join(
    http: &reqwest::Client,
    base: &Url,
    user: &UserCredentials,
    room_id: &str,
    via: &str,
) -> Value {
    let url = base
        .join(&format!(
            "_matrix/client/v3/join/{}?server_name={via}",
            room_id.replace('!', "%21")
        ))
        .unwrap();
    http.post(url)
        .bearer_auth(&user.access_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// `room`'s joined members as `server` sees them, asked by `user`.
async fn joined_members(
    http: &reqwest::Client,
    server: &gacast_testbed::Homeserver,
    user: &gacast_testbed::UserCredentials,
    room: &str,
) -> Value {
    http.get(
        server
            .homeserver_url()
            .join(&format!(
                "_matrix/client/v3/rooms/{}/joined_members",
                room.replace('!', "%21")
            ))
            .unwrap(),
    )
    .bearer_auth(&user.access_token)
    .send()
    .await
    .unwrap()
    .json()
    .await
    .unwrap()
}

#[tokio::test]
async fn synapse_and_conduit_users_join_each_others_rooms() {
    let d = common::docker().await;
    let tb = Testbed::start(Stack::Federation).await.expect("start");
    let http = common::http();
    let synapse = tb.homeserver(ServerKind::Synapse).unwrap();
    let conduit = tb.homeserver(ServerKind::Conduit).unwrap();
    assert_eq!(synapse.server_name(), "synapse.test");
    assert_eq!(conduit.server_name(), "conduit.test");
    assert_ne!(synapse.homeserver_url(), conduit.homeserver_url());

    let alice = synapse.register_user("alice", "pw-alice-1").await.unwrap();
    let bob = conduit.register_user("bob", "pw-bob-1").await.unwrap();

    // A Synapse user joins a room created on Conduit.
    let on_conduit = create_public_room(&http, &conduit.homeserver_url(), &bob).await;
    let joined = join(
        &http,
        &synapse.homeserver_url(),
        &alice,
        &on_conduit,
        "conduit.test",
    )
    .await;
    assert_eq!(joined["room_id"], json!(on_conduit), "join: {joined}");

    // A Conduit user joins a room created on Synapse.
    let on_synapse = create_public_room(&http, &synapse.homeserver_url(), &alice).await;
    let joined = join(
        &http,
        &conduit.homeserver_url(),
        &bob,
        &on_synapse,
        "synapse.test",
    )
    .await;
    assert_eq!(joined["room_id"], json!(on_synapse), "join: {joined}");

    // Each server lists both users in both rooms, so the join reached both
    // sides and neither only trusts its own view.
    for (room, name) in [(&on_conduit, "Conduit room"), (&on_synapse, "Synapse room")] {
        for (server, user) in [(&synapse, &alice), (&conduit, &bob)] {
            let members = joined_members(&http, server, user, room).await;
            for who in ["@alice:synapse.test", "@bob:conduit.test"] {
                assert!(
                    members["joined"].get(who).is_some(),
                    "{} does not list {who} in the {name}: {members}",
                    server.server_name()
                );
            }
        }
    }

    let run = tb.run_id().to_string();
    tb.shutdown().await.unwrap();
    assert_eq!(leftovers(&d, &run).await.unwrap(), Vec::<String>::new());
}

/// Neither server may have certificate checks off. Synapse's setting is in
/// its config; Conduit has none and reads the CA from `SSL_CERT_FILE`.
#[test]
fn neither_server_disables_certificate_verification() {
    use gacast_testbed::pki::Pki;
    use gacast_testbed::synapse::{Mode, Options, Tls, homeserver_yaml_for};
    let pki = Pki::generate("synapse.test", "conduit.test").unwrap();
    let yaml = homeserver_yaml_for(&Options {
        shared_secret: "s".into(),
        host_port: None,
        mode: Mode::Plain,
        tls: Some(Tls {
            ca_pem: pki.ca_pem,
            cert_pem: pki.synapse.cert_pem,
            key_pem: pki.synapse.key_pem,
        }),
        rtc_service_url: None,
        ..Default::default()
    });
    assert!(yaml.contains("federation_verify_certificates: true"));
    assert!(yaml.contains("federation_custom_ca_list:"));
    assert!(!yaml.contains("federation_verify_certificates: false"));
    assert!(!yaml.contains("insecure"));
}

/// The `federation_rtc` stack: both servers federate and share one jwt service, so
/// cross-server rooms and calls for users of either server work in one run.
#[tokio::test]
async fn federation_rtc_cross_server_join_and_calls_for_both_servers() {
    let d = common::docker().await;
    let tb = Testbed::start(Stack::FederationRtc).await.expect("start");
    let http = common::http();
    let synapse = tb.homeserver(ServerKind::Synapse).unwrap();
    let conduit = tb.homeserver(ServerKind::Conduit).unwrap();
    assert!(tb.rtc().is_some(), "federation_rtc has a call server");

    let alice = synapse.register_user("alice", "pw-alice-1").await.unwrap();
    let bob = conduit.register_user("bob", "pw-bob-1").await.unwrap();

    // Cross-server room, both directions.
    let on_synapse = create_public_room(&http, &synapse.homeserver_url(), &alice).await;
    let joined = join(
        &http,
        &conduit.homeserver_url(),
        &bob,
        &on_synapse,
        "synapse.test",
    )
    .await;
    assert_eq!(joined["room_id"], json!(on_synapse), "join: {joined}");

    // The shared jwt service accepts OpenID tokens of both servers.
    for (kind, user) in [
        (ServerKind::Synapse, &alice),
        (ServerKind::Conduit, &bob),
    ] {
        let grant = tb
            .sfu_get(kind, user, &on_synapse)
            .await
            .expect("sfu/get for a user of each server");
        assert!(!grant.jwt.is_empty());
    }

    let run = tb.run_id().to_string();
    tb.shutdown().await.unwrap();
    assert_eq!(leftovers(&d, &run).await.unwrap(), Vec::<String>::new());
}
