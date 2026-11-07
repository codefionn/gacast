//! Dropping the app does not wait for an open passphrase prompt.

mod common;

use std::time::{Duration, Instant};

use common::{open, serial};
use gacast_app::SecretStoreChoice;

#[test]
fn dropping_the_app_with_an_open_prompt_returns_without_the_shutdown_timeout() {
    let _guard = serial();
    let dir = tempfile::tempdir().expect("temp dir");
    // No secret store and no prompt object: the UI dialog asks.
    let mut session = open(dir.path(), SecretStoreChoice::None, None);
    session.submit_login_offline("http://127.0.0.1:1", "alice", "secret", "Sign in");
    session.wait_for("the passphrase dialog", |s| {
        s.handle.ui().passphrase_is_open()
    });

    let started = Instant::now();
    drop(session);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "drop took {:?}",
        started.elapsed()
    );
}
