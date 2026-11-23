//! The layout through `gacast_app::build` against Synapse and Conduit: a choice made in
//! Settings is stored on the device and read back before the first frame of the next start.
//!
//! No exclusions: every test runs on both servers. The test thread is the UI thread.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use gacast_app::{AppConfig, SETTING_UI_LAYOUT, SETTING_UI_LAYOUTS, SecretStoreChoice};
use gacast_platform::MemorySecretStore;
use gacast_store::Bootstrap;
use gacast_testbed::{ServerKind, Testbed};
use gacast_ui::{LayoutId, SizeId};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

/// An app that reads the layout from the store, with the secret store shared between starts.
fn start(dir: &std::path::Path, store: &Arc<RecordingStore>) -> Session {
    let mut config = AppConfig::new(dir);
    config.video = synthetic_video();
    config.audio = Arc::new(gacast_app::testing::NoAudio::default());
    config.secret_store = SecretStoreChoice::Fixed(store.clone());
    config.layout = None;
    let (app, handle) = gacast_app::build(config);
    Session {
        sim: Simulator::new(app),
        handle,
    }
}

/// Like `start`, with a fake open-file dialog that picks `file`.
fn start_picking(
    dir: &std::path::Path,
    store: &Arc<RecordingStore>,
    picker: Arc<gacast_platform::FakeFilePicker>,
) -> Session {
    let mut config = AppConfig::new(dir);
    config.video = synthetic_video();
    config.audio = Arc::new(gacast_app::testing::NoAudio::default());
    config.secret_store = SecretStoreChoice::Fixed(store.clone());
    config.layout = None;
    config.file_picker = picker;
    let (app, handle) = gacast_app::build(config);
    Session {
        sim: Simulator::new(app),
        handle,
    }
}

fn stored(dir: &std::path::Path) -> Option<String> {
    Bootstrap::open(dir)
        .unwrap()
        .app_setting(SETTING_UI_LAYOUT)
        .unwrap()
}

fn choosing_dark_then_restarting_keeps_dark(server: ServerKind) {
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
        // No choice yet: the window follows the system, which is Light in a headless window.
        assert_eq!(app.handle.ui().layout_id(), LayoutId::System);
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("sign-in", |s| s.ready() && s.has_button("Add"));
        app.click("Profile");
        app.sim.click(Role::Tab, Some("General")).unwrap();
        app.settle();
        app.sim.click(Role::Radio, Some("Dark")).unwrap();
        app.settle();
        assert_eq!(app.handle.ui().layout_id(), LayoutId::Dark);
        assert_eq!(app.sim.app().active_theme(), gacast_ui::theme::dark());
        // Runs frames until the runtime has stored the choice.
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            app.step();
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    assert_eq!(stored(dir.path()).as_deref(), Some("dark"));
    {
        // Read while the app is built: no frame ran yet, and the window is already Dark.
        let mut app = start(dir.path(), &store);
        assert_eq!(app.handle.ui().layout_id(), LayoutId::Dark);
        app.step();
        assert_eq!(app.sim.app().active_theme(), gacast_ui::theme::dark());
        app.wait_for("the restored account", |s| s.ready());
        assert_eq!(app.sim.app().active_theme(), gacast_ui::theme::dark());
    }
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(choosing_dark_then_restarting_keeps_dark);

/// A layout file the way Export writes it: Night, renamed.
fn layout_file(name: &str) -> String {
    let (layout, dark) = gacast_ui::layouts::copy_of(LayoutId::Night, false);
    gacast_ui::layouts::to_json(&gacast_ui::layouts::CustomLayout {
        id: gacast_ui::layouts::new_id(),
        name: name.to_owned(),
        dark,
        layout,
    })
}

/// The stored list text of one layout of `name`.
fn stored_layouts(name: &str) -> String {
    let (layout, dark) = gacast_ui::layouts::copy_of(LayoutId::Night, false);
    gacast_ui::layouts::list_to_json(&[gacast_ui::layouts::CustomLayout {
        id: gacast_ui::layouts::new_id(),
        name: name.to_owned(),
        dark,
        layout,
    }])
}

fn importing_a_layout_selecting_it_and_restarting_keeps_it(server: ServerKind) {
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
    let files = tempfile::tempdir().unwrap();
    let file = files.path().join("Moss.gacast-layout.json");
    std::fs::write(&file, layout_file("Moss")).unwrap();
    let store = Arc::new(RecordingStore::default());
    let picker = Arc::new(gacast_platform::FakeFilePicker::picking(&file));
    let chosen = {
        let mut app = start_picking(dir.path(), &store, picker.clone());
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("sign-in", |s| s.ready() && s.has_button("Add"));
        app.click("Profile");
        app.sim.click(Role::Tab, Some("General")).unwrap();
        app.settle();
        app.click("Import layout");
        // The dialog ran on another thread, the file was read there and the UI checked it.
        app.wait_for("the imported layout", |s| s.has_button("Edit Moss"));
        assert_eq!(picker.asked().len(), 1);
        assert_eq!(picker.asked()[0].extensions, ["json"]);
        assert_eq!(
            app.handle.ui().layout_choice(),
            gacast_ui::LayoutChoice::Builtin(LayoutId::System)
        );
        app.sim.click(Role::Radio, Some("Moss")).unwrap();
        app.settle();
        let chosen = app.handle.ui().layout_choice();
        assert!(matches!(chosen, gacast_ui::LayoutChoice::Custom(_)));
        assert_eq!(
            app.sim.app().active_theme(),
            gacast_ui::theme::night(),
            "the window runs under the imported colors"
        );
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            app.step();
            std::thread::sleep(Duration::from_millis(20));
        }
        chosen
    };
    assert_eq!(stored(dir.path()), Some(chosen.code()));
    let list = Bootstrap::open(dir.path())
        .unwrap()
        .app_setting(SETTING_UI_LAYOUTS)
        .unwrap()
        .unwrap();
    assert!(list.contains("Moss"), "{list}");
    {
        // Read while the app is built: the window is already under the imported layout.
        let mut app = start(dir.path(), &store);
        assert_eq!(app.handle.ui().layout_choice(), chosen);
        app.step();
        assert_eq!(app.sim.app().active_theme(), gacast_ui::theme::night());
        assert_eq!(app.handle.ui().custom_layouts().len(), 1);
    }
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(importing_a_layout_selecting_it_and_restarting_keeps_it);

#[test]
fn a_cancelled_dialog_and_an_unreadable_file_change_nothing_and_say_why() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(RecordingStore::default());
    let picker = Arc::new(gacast_platform::FakeFilePicker::cancelling());
    let mut app = start_picking(dir.path(), &store, picker.clone());
    app.handle.ui().set_layout(LayoutId::System);
    app.handle
        .ui()
        .dispatch(gacast_core::Command::ImportLayout {
            title: "Import".to_owned(),
            filter: "Layouts".to_owned(),
        });
    let until = Instant::now() + Duration::from_secs(5);
    while picker.asked().is_empty() && Instant::now() < until {
        app.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(picker.asked().len(), 1);
    assert!(app.handle.ui().custom_layouts().is_empty());
    // A path that is not a file: the UI hears why, and nothing changes.
    picker.set_answer(Ok(Some(dir.path().join("missing.json"))));
    app.handle
        .ui()
        .dispatch(gacast_core::Command::ImportLayout {
            title: "Import".to_owned(),
            filter: "Layouts".to_owned(),
        });
    let until = Instant::now() + Duration::from_secs(5);
    while picker.asked().len() < 2 && Instant::now() < until {
        app.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    for _ in 0..20 {
        app.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.handle.ui().custom_layouts().is_empty());
    // The reason reached the UI. The window here is signed out, so it has no Appearance card;
    // gacast-ui's layout tests check that the card shows what the UI holds.
    let reason = app.handle.ui().layout_problem();
    assert!(reason.is_some_and(|r| !r.is_empty()), "no reason shown");
}

#[test]
fn a_missing_or_unknown_stored_layout_follows_the_system() {
    let _serial = serial();
    for word in [None, Some("holographic"), Some("custom:1234")] {
        let dir = tempfile::tempdir().unwrap();
        if let Some(word) = word {
            Bootstrap::open(dir.path())
                .unwrap()
                .set_app_setting(SETTING_UI_LAYOUT, word)
                .unwrap();
        }
        let store = Arc::new(RecordingStore {
            inner: MemorySecretStore::default(),
            ..Default::default()
        });
        let app = start(dir.path(), &store);
        assert_eq!(app.handle.ui().layout_id(), LayoutId::System, "{word:?}");
    }
}

/// A config that fixes the language and the layout still reads the stored custom layouts, so the
/// first Save or Import adds to the list and does not replace it.
#[test]
fn a_config_that_fixes_language_and_layout_still_lists_the_stored_layouts() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    Bootstrap::open(dir.path())
        .unwrap()
        .set_app_setting(SETTING_UI_LAYOUTS, &stored_layouts("Moss"))
        .unwrap();
    let mut config = AppConfig::new(dir.path());
    config.video = synthetic_video();
    config.audio = Arc::new(gacast_app::testing::NoAudio::default());
    config.secret_store = SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default()));
    config.language = Some(gacast_ui::Language::En);
    config.layout = Some(LayoutId::Large);
    let (app, handle) = gacast_app::build(config);
    let _sim = Simulator::new(app);
    // Large is a size: it keeps Light colors.
    assert_eq!(handle.ui().layout_id(), LayoutId::Light);
    assert_eq!(handle.ui().size(), SizeId::Large);
    let names: Vec<String> = handle
        .ui()
        .custom_layouts()
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(names, ["Moss"]);
}

#[test]
fn a_config_layout_is_not_read_from_the_store() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    Bootstrap::open(dir.path())
        .unwrap()
        .set_app_setting(SETTING_UI_LAYOUT, "night")
        .unwrap();
    let mut config = AppConfig::new(dir.path());
    config.video = synthetic_video();
    config.audio = Arc::new(gacast_app::testing::NoAudio::default());
    config.secret_store = SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default()));
    config.layout = Some(LayoutId::Large);
    let (app, handle) = gacast_app::build(config);
    let _sim = Simulator::new(app);
    // Not the stored Night: the config's Large, which is Light colors at the large size.
    assert_eq!(handle.ui().layout_id(), LayoutId::Light);
    assert_eq!(handle.ui().size(), SizeId::Large);
}
