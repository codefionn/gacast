//! The interface language through `gacast_app::build`: read from the app settings before the
//! first frame, and a switch in the window stored for the next start.
//!
//! These tests need no homeserver, so they run once. The test thread is the UI thread.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use gacast_app::{AppConfig, AudioBackend, SETTING_UI_LANGUAGE, SecretStoreChoice};
use gacast_media::{AudioSink, AudioSource, RecordingSink, SilenceSource};
use gacast_platform::MemorySecretStore;
use gacast_store::Bootstrap;
use gacast_ui::Language;
use schnellui::testing::Simulator;

/// Silence for the microphone and a recording for the speakers.
struct Quiet(RecordingSink);

impl AudioBackend for Quiet {
    fn inputs(&self) -> Vec<String> {
        vec![]
    }

    fn outputs(&self) -> Vec<String> {
        vec![]
    }

    fn source(&self, _device: Option<&str>) -> Result<Box<dyn AudioSource>, String> {
        Ok(Box::new(SilenceSource))
    }

    fn sink(&self, _device: Option<&str>) -> Result<Box<dyn AudioSink>, String> {
        Ok(Box::new(self.0.clone()))
    }
}

fn config(dir: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::new(dir);
    config.video = synthetic_video();
    // No test reaches this machine's keyring, microphone or speakers.
    config.audio = Arc::new(Quiet(RecordingSink::new()));
    config.secret_store = SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default()));
    config.language = None;
    config
}

/// Runs frames for `wait`, so the runtime has stored what the window sent. The store stays
/// open while the app runs, so a test reads it after the app is gone.
fn run_for(session: &mut Session, wait: Duration) {
    let until = std::time::Instant::now() + wait;
    while std::time::Instant::now() < until {
        session.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The app as it is built, before any frame ran.
fn build_in(config: AppConfig) -> Session {
    let (app, handle) = gacast_app::build(config);
    Session {
        sim: Simulator::new(app),
        handle,
    }
}

fn open_in(config: AppConfig) -> Session {
    let mut session = build_in(config);
    session.step();
    session
}

fn stored(dir: &std::path::Path) -> Option<String> {
    Bootstrap::open(dir)
        .unwrap()
        .app_setting(SETTING_UI_LANGUAGE)
        .unwrap()
}

#[test]
fn a_stored_language_is_read_before_the_first_frame() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    Bootstrap::open(dir.path())
        .unwrap()
        .set_app_setting(SETTING_UI_LANGUAGE, "de")
        .unwrap();
    let mut config = config(dir.path());
    // The system speaks English, the choice wins.
    config.system_locale = Some("en_US.UTF-8".to_owned());
    // No step ran: the language is read while the app is built, not by a later frame.
    let session = build_in(config);
    assert_eq!(session.handle.ui().language(), Language::De);
    assert!(
        session.mentions("Bei gacast anmelden"),
        "{:?}",
        session.texts()
    );
    assert!(!session.mentions("Sign in to gacast"));
}

#[test]
fn without_a_stored_choice_the_system_language_decides() {
    let _serial = serial();
    for (system, title) in [
        (Some("de_DE.UTF-8"), "Bei gacast anmelden"),
        (Some("fr_FR.UTF-8"), "Sign in to gacast"),
        (Some("C"), "Sign in to gacast"),
        (None, "Sign in to gacast"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut config = config(dir.path());
        config.system_locale = system.map(str::to_owned);
        let session = open_in(config);
        assert_eq!(session.handle.ui().language(), Language::System);
        assert!(session.mentions(title), "{system:?}: {:?}", session.texts());
    }
}

#[test]
fn an_unknown_stored_word_reads_as_the_system_language() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    Bootstrap::open(dir.path())
        .unwrap()
        .set_app_setting(SETTING_UI_LANGUAGE, "klingon")
        .unwrap();
    let session = open_in(config(dir.path()));
    assert_eq!(session.handle.ui().language(), Language::System);
}

#[test]
fn a_config_language_is_not_read_from_the_store() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    Bootstrap::open(dir.path())
        .unwrap()
        .set_app_setting(SETTING_UI_LANGUAGE, "de")
        .unwrap();
    let mut config = config(dir.path());
    config.language = Some(Language::En);
    let session = open_in(config);
    assert_eq!(session.handle.ui().language(), Language::En);
}

#[test]
fn the_choice_is_stored_and_read_back_after_a_restart() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    {
        let mut session = open_in(config(dir.path()));
        session.handle.ui().choose_language(Language::De);
        run_for(&mut session, Duration::from_secs(2));
        assert!(
            session.mentions("Bei gacast anmelden"),
            "{:?}",
            session.texts()
        );
    }
    assert_eq!(stored(dir.path()).as_deref(), Some("de"));
    {
        let mut session = open_in(config(dir.path()));
        assert_eq!(session.handle.ui().language(), Language::De);
        // Back to the system language: stored as the word `system`.
        session.handle.ui().choose_language(Language::System);
        run_for(&mut session, Duration::from_secs(2));
    }
    assert_eq!(stored(dir.path()).as_deref(), Some("system"));
    let session = open_in(config(dir.path()));
    assert_eq!(session.handle.ui().language(), Language::System);
}
