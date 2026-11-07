//! Runs against a real engine (Docker or rootless Podman). A missing engine
//! is a test failure, never a skip.

use std::collections::HashMap;

use bollard::Docker;
use bollard::query_parameters::ListContainersOptionsBuilder;
use gacast_testbed::engine::{self, leftovers, local_hostname, run_labels};
use gacast_testbed::{Engine, Stack, Testbed};
use serde_json::{Value, json};

async fn docker() -> Docker {
    Engine::discover()
        .await
        .expect("a container engine is required")
        .connect()
        .expect("connect to engine")
}

#[tokio::test]
async fn synapse_register_login_sliding_sync_and_shutdown() {
    let tb = Testbed::start(Stack::Synapse).await.expect("start");
    let base = tb.homeserver_url();
    assert_eq!(base.host_str(), Some("127.0.0.1"));
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    let versions: Value = http
        .get(base.join("_matrix/client/versions").unwrap())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!versions["versions"].as_array().unwrap().is_empty());
    assert_eq!(
        versions["unstable_features"]["org.matrix.simplified_msc3575"],
        json!(true),
        "simplified sliding sync (MSC4186) must be advertised: {versions}"
    );

    let creds = tb
        .register_user("alice", "pw-alice-1", false)
        .await
        .unwrap();
    assert_eq!(creds.user_id, format!("@alice:{}", tb.server_name()));
    let admin = tb.register_user("root", "pw-root-1", true).await.unwrap();
    assert!(!admin.access_token.is_empty());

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

    // Only 127.0.0.1 bindings are published.
    let d = docker().await;
    let opts = ListContainersOptionsBuilder::new()
        .all(true)
        .filters(&HashMap::from([(
            "label".to_string(),
            vec![format!("gacast.testbed.run={}", tb.run_id())],
        )]))
        .build();
    let containers = d.list_containers(Some(opts)).await.unwrap();
    assert!(!containers.is_empty());
    for c in containers {
        let ports = c.ports.unwrap_or_default();
        assert!(!ports.is_empty(), "expected a published port");
        for p in ports {
            if p.public_port.is_some() {
                assert_eq!(p.ip.as_deref(), Some("127.0.0.1"), "{p:?}");
            }
        }
    }

    let run = tb.run_id().to_string();
    assert!(!leftovers(&d, &run).await.unwrap().is_empty());
    tb.shutdown().await.unwrap();
    assert_eq!(leftovers(&d, &run).await.unwrap(), Vec::<String>::new());
}

async fn fake_run(d: &Docker, run: &str, pid: u32) {
    let labels = run_labels(run, pid, &local_hostname());
    d.create_network(bollard::models::NetworkCreateRequest {
        name: run.to_string(),
        labels: Some(labels.clone()),
        ..Default::default()
    })
    .await
    .unwrap();
    // A created (not started) container from the Synapse image.
    gacast_testbed::synapse::pull_if_missing(d).await.unwrap();
    d.create_container(
        Some(
            bollard::query_parameters::CreateContainerOptionsBuilder::new()
                .name(&format!("{run}-fake"))
                .build(),
        ),
        bollard::models::ContainerCreateBody {
            image: Some(format!(
                "{}:{}",
                gacast_testbed::synapse::IMAGE,
                gacast_testbed::synapse::TAG
            )),
            labels: Some(labels),
            ..Default::default()
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn stale_runs_are_removed_and_live_runs_kept() {
    let d = docker().await;
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let dead_pid = child.id();
    child.wait().unwrap();
    assert!(!engine::pid_alive(dead_pid));

    let stale = format!("gacast-tb-stale-{}", dead_pid);
    let live = format!("gacast-tb-live-{}", std::process::id());
    fake_run(&d, &stale, dead_pid).await;
    fake_run(&d, &live, std::process::id()).await;

    let tb = Testbed::start(Stack::Synapse).await.expect("start");
    assert_eq!(leftovers(&d, &stale).await.unwrap(), Vec::<String>::new());
    assert_eq!(leftovers(&d, &live).await.unwrap().len(), 2);

    engine::remove_run(&d, &live).await.unwrap();
    assert_eq!(leftovers(&d, &live).await.unwrap(), Vec::<String>::new());
    tb.shutdown().await.unwrap();
}
