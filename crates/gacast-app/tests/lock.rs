//! The app lock through `gacast_app::build`: at start before any key, after idle time, and the
//! lock passphrase. The platform check is a scripted fake, so no test reaches a real reader,
//! Windows Hello, Touch ID or fprintd.
//!
//! The restart and call tests run on both servers. The test thread is the UI thread.

mod common;

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use common::*;
use gacast_app::{AppConfig, AudioBackend, SecretStoreChoice};
use gacast_core::{CallPhase, Command, LockState, RoomId, UserId};
use gacast_media::{AudioSink, AudioSource, RecordingSink, SilenceSource};
use gacast_platform::{MemorySecretStore, NoVerifier, ScriptedVerifier, UserVerifier, VerifyError};
use gacast_store::Bootstrap;
use gacast_testbed::{ServerKind, Testbed};
use schnellui::testing::Simulator;
use zeroize::Zeroizing;

const LOCK_PASS: &str = "lock pass 123";

fn pass(s: &str) -> Zeroizing<String> {
    Zeroizing::new(s.to_owned())
}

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

fn open_with(
    dir: &Path,
    secrets: SecretStoreChoice,
    verifier: Arc<dyn UserVerifier>,
    tweak: impl FnOnce(&mut AppConfig),
) -> Session {
    let mut config = AppConfig::new(dir);
    config.video = synthetic_video();
    // No test opens this machine's microphone or speakers, not even to list them.
    config.audio = Arc::new(Quiet(RecordingSink::new()));
    config.secret_store = secrets;
    config.verifier = verifier;
    tweak(&mut config);
    let (app, handle) = gacast_app::build(config);
    let mut session = Session {
        sim: Simulator::new(app),
        handle,
    };
    session.step();
    session
}

fn lock<R>(app: &Session, f: impl FnOnce(&LockState) -> R) -> R {
    app.handle.ui().with_state(|s| f(&s.lock))
}

fn locked(app: &Session) -> bool {
    lock(app, |l| l.locked)
}

fn accounts(app: &Session) -> usize {
    app.handle.ui().with_state(|s| s.accounts.len())
}

/// Turns the lock on with a lock passphrase and waits until both are stored. The settings
/// changes run in the order sent, so the passphrase reaching core means the switch is stored.
fn turn_lock_on(app: &mut Session, idle_minutes: u32) {
    app.wait_for("the platform method", |s| lock(s, |l| l.method.is_some()));
    app.handle.ui().dispatch(Command::SetLock {
        enabled: true,
        idle_minutes,
    });
    app.handle
        .ui()
        .dispatch(Command::SetLockPassphrase(Some(pass(LOCK_PASS))));
    app.wait_for("the stored lock passphrase", |s| {
        lock(s, |l| l.has_passphrase)
    });
    assert!(lock(app, |l| l.enabled && l.idle_minutes == idle_minutes));
}

fn restart_with_the_lock_on_opens_nothing_until_unlock_then_shows_cached_spaces(
    server: ServerKind,
) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user("ada", "pw-ada-1"),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(RecordingStore::default());
    let choice = || SecretStoreChoice::Fixed(store.clone());

    // Sign in, make a space and turn the lock on.
    {
        let verifier = Arc::new(ScriptedVerifier::new(Some("Fingerprint"), []));
        let mut app = open_with(dir.path(), choice(), verifier.clone(), |_| {});
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("sign-in", |s| s.ready() && s.has_button("Add"));
        app.click("Add");
        app.click("Create space");
        app.type_into("Space name", "Harbor Lights");
        app.click("Create");
        // A new space is listed under the homeserver. Pinned, it has its entry in the sidebar.
        app.wait_for("the pin", |s| s.has_button("Pin to sidebar"));
        app.click("Pin to sidebar");
        app.wait_for("the new space", |s| s.has_button("Harbor Lights"));
        turn_lock_on(&mut app, 15);
        assert!(!locked(&app));
        assert_eq!(verifier.calls(), 0, "turning the lock on checks nothing");
    }

    // Restart with the server gone and a reader that does not match: the lock screen shows the
    // reason, and no key and no account is read.
    rt.block_on(tb.shutdown()).unwrap();
    store.threads.lock().unwrap().clear();
    {
        let verifier = Arc::new(ScriptedVerifier::new(
            Some("Fingerprint"),
            [Err(VerifyError::NoMatch), Ok(())],
        ));
        let mut app = open_with(dir.path(), choice(), verifier.clone(), |_| {});
        app.wait_for("the check at start and its reason", |s| {
            s.mentions("Fingerprint did not match")
        });
        assert!(locked(&app));
        assert!(app.mentions("gacast is locked"), "{:?}", app.texts());
        assert_eq!(verifier.calls(), 1, "the check started by itself, once");
        // Give a wrongly started restore time to show itself.
        for _ in 0..25 {
            app.step();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(locked(&app) && !app.ready());
        assert_eq!(accounts(&app), 0);
        assert!(!app.mentions("Harbor Lights"), "{:?}", app.texts());
        assert!(
            store.threads.lock().unwrap().is_empty(),
            "the secret store was touched while locked"
        );

        // Unlock: the cached space shows.
        app.click("Unlock");
        app.wait_for("the cached space", |s| {
            s.ready() && s.has_button("Harbor Lights")
        });
        assert!(!locked(&app));
        assert_eq!(verifier.calls(), 2);
        let threads = store.threads.lock().unwrap();
        assert!(!threads.is_empty() && !threads.contains(&std::thread::current().id()));
    }

    // The same with a reader that never matches: the lock passphrase unlocks.
    store.threads.lock().unwrap().clear();
    {
        let verifier = Arc::new(ScriptedVerifier::new(
            Some("Fingerprint"),
            [Err(VerifyError::Cancelled)],
        ));
        let mut app = open_with(dir.path(), choice(), verifier.clone(), |_| {});
        app.wait_for("the reason", |s| s.mentions("Fingerprint was cancelled"));
        assert!(store.threads.lock().unwrap().is_empty());
        app.click("Use lock passphrase");
        app.type_into("Lock passphrase", LOCK_PASS);
        app.click("Unlock with passphrase");
        app.wait_for("the cached space", |s| {
            s.ready() && s.has_button("Harbor Lights")
        });
        assert_eq!(verifier.calls(), 1);
    }
}
gacast_testbed::server_matrix!(
    restart_with_the_lock_on_opens_nothing_until_unlock_then_shows_cached_spaces
);

/// The reason the OS prompt shows is in the language of the window, not the system's.
#[test]
fn the_os_prompt_reason_follows_the_language() {
    let _serial = serial();
    for (language, expected) in [
        (gacast_ui::Language::En, "Unlock gacast"),
        (gacast_ui::Language::De, "gacast entsperren"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let secrets = || SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default()));
        {
            let verifier = Arc::new(ScriptedVerifier::new(Some("Fingerprint"), []));
            let mut app = open_with(dir.path(), secrets(), verifier, |_| {});
            turn_lock_on(&mut app, 5);
        }
        // The lock is on, so the start asks the platform to check. The system speaks the
        // other language: the window's choice decides.
        let verifier = Arc::new(ScriptedVerifier::new(
            Some("Fingerprint"),
            [Err(VerifyError::NoMatch)],
        ));
        let mut app = open_with(dir.path(), secrets(), verifier.clone(), |c| {
            c.language = Some(language);
            c.system_locale = Some(
                if language == gacast_ui::Language::En {
                    "de_DE.UTF-8"
                } else {
                    "en_US.UTF-8"
                }
                .to_owned(),
            );
        });
        app.wait_for("the check at start", |_| verifier.calls() >= 1);
        assert_eq!(verifier.reasons()[0], expected);
    }
}

#[test]
fn settings_persist_and_five_wrong_passphrases_add_a_wait() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let secrets = || SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default()));
    {
        let verifier = Arc::new(ScriptedVerifier::new(Some("Fingerprint"), []));
        let mut app = open_with(dir.path(), secrets(), verifier, |_| {});
        turn_lock_on(&mut app, 5);
    }
    // Only the Argon2id hash of the passphrase is stored.
    {
        let stored = Bootstrap::open(dir.path())
            .unwrap()
            .lock_settings()
            .unwrap();
        assert!(stored.enabled && stored.idle_minutes == 5);
        let hash = stored.passphrase_hash.expect("a hash is stored");
        assert!(hash.starts_with("$argon2id$") && !hash.contains(LOCK_PASS));
    }

    // Restart with no platform check: locked, with the passphrase as the only way in.
    let mut app = open_with(dir.path(), secrets(), Arc::new(NoVerifier), |c| {
        c.lock_wait = Duration::from_millis(600);
    });
    app.wait_for("the lock screen", locked);
    assert!(lock(&app, |l| l.enabled
        && l.idle_minutes == 5
        && l.has_passphrase));
    assert!(!app.has_button("Unlock"), "no platform method, no Unlock");
    // With no platform method the passphrase field is open at once.
    app.type_into("Lock passphrase", "wrong one");
    app.click("Unlock with passphrase");
    app.wait_for("the refusal", |s| s.mentions("Wrong lock passphrase"));
    assert!(!app.mentions("Wait"), "{:?}", app.texts());

    let try_passphrase = |app: &mut Session, text: &str| {
        app.handle
            .ui()
            .dispatch(Command::UnlockWithPassphrase(pass(text)));
        assert!(lock(app, |l| l.checking));
        app.wait_for("the answer", |s| !lock(s, |l| l.checking));
    };
    for _ in 0..3 {
        try_passphrase(&mut app, "wrong again");
        assert!(lock(&app, |l| l.error
            == Some(gacast_core::Message::new("lock.wrong_passphrase"))));
    }
    // The fifth wrong one starts the wait.
    try_passphrase(&mut app, "wrong again");
    let error = lock(&app, |l| l.error.clone()).unwrap();
    assert_eq!(
        error,
        gacast_core::Message::new("lock.wrong_wait").with("seconds", 1u64)
    );
    // The right passphrase waits too.
    try_passphrase(&mut app, LOCK_PASS);
    let error = lock(&app, |l| l.error.clone()).unwrap();
    assert_eq!(
        error,
        gacast_core::Message::new("lock.too_many").with("seconds", 1u64)
    );
    assert!(locked(&app));
    // After the wait it unlocks.
    std::thread::sleep(Duration::from_millis(700));
    try_passphrase(&mut app, LOCK_PASS);
    app.wait_for("unlocked", |s| !locked(s));
}

#[test]
fn a_lock_with_nothing_to_unlock_starts_unlocked_and_a_stray_idle_time_reads_as_15() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    {
        let mut boot = Bootstrap::open(dir.path()).unwrap();
        let mut stored = boot.lock_settings().unwrap();
        stored.enabled = true;
        stored.idle_minutes = 7;
        boot.set_lock_settings(&stored).unwrap();
    }
    let mut app = open_with(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        Arc::new(NoVerifier),
        |_| {},
    );
    app.wait_for("the stored settings", |s| lock(s, |l| l.enabled));
    assert_eq!(lock(&app, |l| l.idle_minutes), 15);
    for _ in 0..10 {
        app.step();
        std::thread::sleep(Duration::from_millis(20));
        assert!(!locked(&app));
    }
    // The start went on: the sign-in form is there.
    app.wait_for("the sign-in form", |s| s.has_button("Continue"));
}

// Unreadable lock settings fail closed: the lock may be on, so no account opens.
#[test]
fn unreadable_lock_settings_open_no_account() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    {
        let mut boot = Bootstrap::open(dir.path()).unwrap();
        boot.set_app_setting("lock.enabled", "maybe").unwrap();
        assert!(boot.lock_settings().is_err(), "the bad row must not read");
    }
    let mut app = open_with(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        Arc::new(NoVerifier),
        |_| {},
    );
    app.wait_for("the failure", |s| {
        s.auth_error()
            .is_some_and(|e| e.is("lock.settings_unreadable"))
    });
    assert_eq!(accounts(&app), 0);
}

#[test]
fn idle_time_locks_and_input_postpones_it() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let verifier = Arc::new(ScriptedVerifier::new(Some("Fingerprint"), []));
    let mut app = open_with(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        verifier,
        |c| c.idle_minute = Duration::from_millis(300),
    );
    app.wait_for("the platform method", |s| lock(s, |l| l.method.is_some()));
    app.handle.ui().dispatch(Command::SetLock {
        enabled: true,
        idle_minutes: 1,
    });
    // Input every 50 ms keeps it open for three times the idle time.
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(900) {
        app.handle.note_input();
        app.step();
        assert!(!locked(&app), "locked while input kept coming");
        std::thread::sleep(Duration::from_millis(50));
    }
    let quiet = Instant::now();
    app.wait_for("the idle lock", locked);
    assert!(
        quiet.elapsed() >= Duration::from_millis(250),
        "{:?}",
        quiet.elapsed()
    );
    assert!(app.mentions("gacast is locked"), "{:?}", app.texts());
}

fn the_idle_lock_waits_for_a_joined_call_and_starts_again_when_it_ends(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::rtc_server(server)))
        .unwrap();
    for name in ["alice", "bob"] {
        rt.block_on(
            tb.homeserver(server)
                .unwrap()
                .register_user(name, &format!("pw-{name}-1")),
        )
        .unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let dir_bob = tempfile::tempdir().unwrap();
    let verifier = Arc::new(ScriptedVerifier::new(Some("Fingerprint"), []));
    let idle = Duration::from_millis(300);
    let mut app = open_with(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        verifier,
        |c| c.idle_minute = idle,
    );
    app.submit_login(
        tb.homeserver_url().as_str(),
        "alice",
        "pw-alice-1",
        "Sign in",
    );
    app.wait_for("signed in", |s| s.ready());
    let ui = app.handle.ui().clone();
    let bob = UserId::new(format!("@bob:{}", tb.server_name())).unwrap();
    // Bob has the app open and joins the DM, so alice's call has someone to share keys with.
    let mut bob_app = open_with(
        dir_bob.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        Arc::new(NoVerifier),
        |_| {},
    );
    bob_app.submit_login(tb.homeserver_url().as_str(), "bob", "pw-bob-1", "Sign in");
    bob_app.wait_for("bob signed in", |s| s.ready());
    ui.dispatch(Command::CreateDm { user: bob });
    let invited = |s: &Session| {
        s.handle
            .ui()
            .with_state(|st| st.rooms.iter().any(|r| r.is_invited()))
    };
    bob_app.wait_for("bob's invite", invited);
    let invite = bob_app
        .handle
        .ui()
        .with_state(|s| s.rooms.iter().find(|r| r.is_invited()).unwrap().id.clone());
    bob_app
        .handle
        .ui()
        .dispatch(Command::AcceptInvite { room: invite });
    bob_app.wait_for("bob joined", |s| !invited(s) && s.ready());
    app.wait_for("the DM", |s| {
        s.handle
            .ui()
            .with_state(|st| st.rooms.iter().any(|r| !r.is_invited()))
    });
    let room: RoomId =
        ui.with_state(|s| s.rooms.iter().find(|r| !r.is_invited()).unwrap().id.clone());
    ui.dispatch(Command::SetCallServer(Some(
        tb.rtc().unwrap().jwt_url.to_string(),
    )));
    app.wait_for("the call server", |s| {
        s.handle.ui().with_state(|st| st.call_server.is_some())
    });
    app.wait_for("the platform method", |s| lock(s, |l| l.method.is_some()));
    ui.dispatch(Command::SetLock {
        enabled: true,
        idle_minutes: 1,
    });

    ui.dispatch(Command::JoinCall { room: room.clone() });
    app.wait_for("the call", |s| {
        s.handle.ui().with_state(|st| {
            st.active_call
                .as_ref()
                .is_some_and(|c| c.room == room && c.state == CallPhase::Connected)
        })
    });
    // Five times the idle time in the call, with no input: still open.
    let started = Instant::now();
    while started.elapsed() < idle * 5 {
        app.step();
        assert!(!locked(&app), "locked during a joined call");
        std::thread::sleep(Duration::from_millis(20));
    }

    // The timer starts when the call ends, not before.
    ui.dispatch(Command::LeaveCall);
    // Measure from the start of the step that saw the call end. The app resets its idle
    // clock inside that step, and the frame after it can take long under load.
    let ended = {
        let waiting = Instant::now();
        loop {
            let before = Instant::now();
            app.step();
            if app.handle.ui().with_state(|st| st.active_call.is_none()) {
                break before;
            }
            assert!(
                waiting.elapsed() < Duration::from_secs(90),
                "timeout waiting for the call to end"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    assert!(!locked(&app), "locked at the moment the call ended");
    app.wait_for("the idle lock", locked);
    assert!(
        ended.elapsed() >= idle - Duration::from_millis(50),
        "{:?}",
        ended.elapsed()
    );
    drop(app);
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(the_idle_lock_waits_for_a_joined_call_and_starts_again_when_it_ends);
