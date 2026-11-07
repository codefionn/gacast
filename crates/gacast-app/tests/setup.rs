//! The start decision of the setup wizard through `gacast_app::build`: shown on a fresh data
//! dir, resumed at a stored step, never shown to a dir that has accounts, and its step and
//! marker stored by what the window does.
//!
//! These tests need no homeserver, so they run once. The test thread is the UI thread.

mod common;

use std::sync::Arc;

use common::*;
use gacast_app::{
    AppConfig, SETTING_SETUP_DONE, SETTING_SETUP_STEP, SecretStoreChoice, SetupStart,
};
use gacast_core::{Command, SetupStep};
use gacast_platform::MemorySecretStore;
use gacast_store::{AccountRecord, Bootstrap, Protection};
use schnellui::testing::Simulator;

fn config(dir: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::new(dir);
    config.video = synthetic_video();
    config.audio = Arc::new(gacast_app::testing::NoAudio::default());
    config.secret_store = SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default()));
    config.setup = SetupStart::Stored;
    config
}

fn build_in(config: AppConfig) -> Session {
    let (app, handle) = gacast_app::build(config);
    Session {
        sim: Simulator::new(app),
        handle,
    }
}

/// Steps the window until the app's own store holds `want` under `key`. The runtime stores
/// commands in the order they came, so the last write being there means the earlier ones are.
fn wait_stored(session: &mut Session, key: &'static str, want: Option<&str>) {
    session.wait_for(&format!("{key} to hold {want:?}"), |s| {
        s.handle.stored_setting(key).as_deref() == want
    });
}

fn setting(dir: &std::path::Path, key: &str) -> Option<String> {
    Bootstrap::open(dir).unwrap().app_setting(key).unwrap()
}

fn step(session: &Session) -> Option<SetupStep> {
    session.handle.ui().with_state(|s| s.setup.map(|w| w.step))
}

fn account() -> AccountRecord {
    AccountRecord {
        user_id: "@a:x".to_owned(),
        homeserver: "https://hs.example".to_owned(),
        db_dir: "acc-a".to_owned(),
        protection: Protection::Passphrase,
        backend: None,
        argon2_salt: Some(vec![1, 2, 3]),
        argon2_params: Some("m=19456,t=2,p=1".to_owned()),
        wrapped_key: None,
        created_at: 42,
    }
}

#[test]
fn a_fresh_dir_starts_the_wizard_at_language() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let session = build_in(config(dir.path()));
    assert_eq!(step(&session), Some(SetupStep::Language));
    assert!(session.mentions("Step 1 of 4"), "{:?}", session.texts());
}

#[test]
fn the_test_default_never_shows_the_wizard() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let mut config = config(dir.path());
    config.setup = AppConfig::new(dir.path()).setup;
    let session = build_in(config);
    assert_eq!(step(&session), None);
}

#[test]
fn a_stored_step_resumes_there() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    Bootstrap::open(dir.path())
        .unwrap()
        .set_app_setting(SETTING_SETUP_STEP, "appearance")
        .unwrap();
    let session = build_in(config(dir.path()));
    assert_eq!(step(&session), Some(SetupStep::Appearance));
    assert!(session.mentions("Step 2 of 4"), "{:?}", session.texts());
}

#[test]
fn a_finished_wizard_does_not_show_again() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    {
        let mut boot = Bootstrap::open(dir.path()).unwrap();
        boot.set_app_setting(SETTING_SETUP_DONE, "true").unwrap();
        boot.set_app_setting(SETTING_SETUP_STEP, "appearance")
            .unwrap();
    }
    let session = build_in(config(dir.path()));
    assert_eq!(step(&session), None);
}

#[test]
fn a_dir_with_accounts_but_no_marker_never_shows_it_and_gets_the_marker() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    {
        let mut boot = Bootstrap::open(dir.path()).unwrap();
        boot.insert(&account()).unwrap();
        // A step left over from before the account existed does not bring the wizard back.
        boot.set_app_setting(SETTING_SETUP_STEP, "sign-in").unwrap();
    }
    let session = build_in(config(dir.path()));
    assert_eq!(step(&session), None);
    drop(session);
    assert_eq!(
        setting(dir.path(), SETTING_SETUP_DONE).as_deref(),
        Some("true")
    );
    assert_eq!(setting(dir.path(), SETTING_SETUP_STEP), None);
}

/// Runs `commands` in a fresh app on `dir`, waits until `key` holds `want`, and closes the app,
/// since the store stays open while it runs.
fn run_commands(
    dir: &std::path::Path,
    commands: &[Command],
    key: &'static str,
    want: Option<&str>,
) {
    let mut session = build_in(config(dir));
    for command in commands {
        session.handle.ui().dispatch(command.clone());
    }
    wait_stored(&mut session, key, want);
}

#[test]
fn each_step_is_stored_and_finishing_stores_the_marker() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    run_commands(
        dir.path(),
        &[Command::SetupNext],
        SETTING_SETUP_STEP,
        Some("appearance"),
    );
    assert_eq!(
        setting(dir.path(), SETTING_SETUP_STEP).as_deref(),
        Some("appearance")
    );
    run_commands(
        dir.path(),
        &[Command::SetupNext, Command::SetupSignInLater],
        SETTING_SETUP_STEP,
        Some("done"),
    );
    assert_eq!(
        setting(dir.path(), SETTING_SETUP_STEP).as_deref(),
        Some("done")
    );
    assert_eq!(setting(dir.path(), SETTING_SETUP_DONE), None);
    run_commands(
        dir.path(),
        &[Command::FinishSetup],
        SETTING_SETUP_STEP,
        None,
    );
    assert_eq!(
        setting(dir.path(), SETTING_SETUP_DONE).as_deref(),
        Some("true")
    );
    assert_eq!(setting(dir.path(), SETTING_SETUP_STEP), None);
    // The next start does not show it.
    let session = build_in(config(dir.path()));
    assert_eq!(step(&session), None);
}

#[test]
fn quitting_mid_way_resumes_at_that_step() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let mut session = build_in(config(dir.path()));
    session.handle.ui().dispatch(Command::SetupNext);
    wait_stored(&mut session, SETTING_SETUP_STEP, Some("appearance"));
    drop(session);
    let session = build_in(config(dir.path()));
    assert_eq!(step(&session), Some(SetupStep::Appearance));
}
