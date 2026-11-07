//! A crashed MAS run is cleaned up by the next start.

mod common;

use common::docker;
use gacast_testbed::engine::leftovers;
use gacast_testbed::{Stack, Testbed};

const CHILD_ENV: &str = "GACAST_TESTBED_STALE_CHILD";

/// Runs in a child process: starts the MAS stack, prints its run id, and
/// exits without running any destructor, as a crash would.
#[tokio::test]
async fn crashing_child() {
    if std::env::var_os(CHILD_ENV).is_none() {
        return;
    }
    let tb = Testbed::start(Stack::Mas).await.expect("start");
    println!("RUN {}", tb.run_id());
    std::process::exit(0);
}

#[tokio::test]
async fn crashed_mas_run_is_removed_by_the_next_start() {
    let exe = std::env::current_exe().unwrap();
    let out = std::process::Command::new(exe)
        .args([
            "--exact",
            "crashing_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_ENV, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let run = stdout
        .lines()
        .find_map(|l| l.split_once("RUN ").map(|(_, id)| id.trim()))
        .unwrap_or_else(|| {
            panic!(
                "child printed no run id: {stdout}\n{}",
                String::from_utf8_lossy(&out.stderr)
            )
        })
        .to_string();

    let d = docker().await;
    let left = leftovers(&d, &run).await.unwrap();
    assert!(
        left.len() >= 5,
        "the crashed run should still be there: {left:?}"
    );

    let tb = Testbed::start(Stack::SynapseSso).await.expect("start");
    assert_eq!(leftovers(&d, &run).await.unwrap(), Vec::<String>::new());
    assert!(!leftovers(&d, tb.run_id()).await.unwrap().is_empty());
    tb.shutdown().await.unwrap();
}
