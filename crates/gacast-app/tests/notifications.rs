//! The OS notification switches through `gacast_app::build` against Synapse and Conduit: a
//! switch turned off in Settings is stored with the account and read back after a restart.
//! "Call notifications" starts on and comes back off the same way.
//!
//! No exclusions: every test runs on both servers. The test thread is the UI thread.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use gacast_app::{AppConfig, SecretStoreChoice};
use gacast_testbed::{ServerKind, Testbed};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

fn start(dir: &std::path::Path, store: &Arc<RecordingStore>) -> Session {
    let mut config = AppConfig::new(dir);
    config.video = synthetic_video();
    config.audio = Arc::new(gacast_app::testing::NoAudio::default());
    config.secret_store = SecretStoreChoice::Fixed(store.clone());
    let (app, handle) = gacast_app::build(config);
    Session {
        sim: Simulator::new(app),
        handle,
    }
}

fn show_content(app: &Session) -> bool {
    app.handle.ui().with_state(|s| s.notifications.show_content)
}

fn calls(app: &Session) -> bool {
    app.handle.ui().with_state(|s| s.notifications.calls)
}

fn message_content_off_survives_a_restart(server: ServerKind) {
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
    {
        let mut app = start(dir.path(), &store);
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("sign-in", |s| s.ready() && s.has_button("Add"));
        // The stored switches arrive after sign-in, behind the read-receipt setting. A click
        // before them is overwritten by the stored "on" (Conduit signs in fast enough for it).
        let until = Instant::now() + Duration::from_secs(10);
        while !app.handle.ui().with_state(|s| s.read_settings_loaded) && Instant::now() < until {
            app.step();
            std::thread::sleep(Duration::from_millis(20));
        }
        for _ in 0..10 {
            app.step();
        }
        assert!(show_content(&app));
        assert!(calls(&app), "call notifications start on");
        app.click("Profile");
        app.sim.click(Role::Tab, Some("Notifications")).unwrap();
        app.settle();
        app.sim
            .click(Role::Switch, Some("Show message content"))
            .unwrap();
        app.settle();
        assert!(!show_content(&app));
        app.sim
            .click(Role::Switch, Some("Call notifications"))
            .unwrap();
        app.settle();
        assert!(!calls(&app));
        // Runs frames until the runtime has stored the choice.
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            app.step();
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    {
        let mut app = start(dir.path(), &store);
        app.wait_for("the restored account", |s| s.ready() && s.has_button("Add"));
        let until = Instant::now() + Duration::from_secs(10);
        while (show_content(&app) || calls(&app)) && Instant::now() < until {
            app.step();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !show_content(&app),
            "message content came back on after a restart"
        );
        assert!(
            !calls(&app),
            "call notifications came back on after a restart"
        );
        assert!(app.handle.ui().with_state(|s| s.notifications.enabled));
    }
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(message_content_off_survives_a_restart);
