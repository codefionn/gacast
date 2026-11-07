//! A testbed dropped without `shutdown` removes its containers and network.
//! Runs against a real engine (Docker or rootless Podman). A missing engine
//! is a test failure, never a skip.
//!
//! No exclusions: every test runs on both servers.

mod common;

use gacast_testbed::engine::leftovers;
use gacast_testbed::{ServerKind, Testbed};

/// Dropping the testbed is enough: nothing of the run stays behind.
async fn drop_without_shutdown_cleans_up(server: ServerKind) {
    let d = common::docker().await;
    let tb = Testbed::start(Testbed::server(server))
        .await
        .expect("start");
    let run = tb.run_id().to_string();
    assert!(!leftovers(&d, &run).await.unwrap().is_empty());
    drop(tb);
    assert_eq!(leftovers(&d, &run).await.unwrap(), Vec::<String>::new());
}

gacast_testbed::server_matrix!(drop_without_shutdown_cleans_up);
