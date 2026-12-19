//! The built app in the simulator, against the testbed's homeservers.
//! The test thread is the UI thread.
//!
//! Every test runs on both servers through `server_matrix!`, as
//! `name_matrix::synapse` and `name_matrix::conduit`, except:
//!
//! - `mas_oauth_login_through_the_ui_restores_without_a_browser` needs
//!   `Capability::OAuth` (Synapse behind MAS only).
//! - `sso_through_synapse_and_dex_reaches_the_home_screen` needs
//!   `Capability::SynapseSso` (Synapse with Dex only).
//! - `profile_names_sliding_sync` needs `Capability::SlidingSync` (Conduit
//!   runs on classic sync).
//! - `profile_names_classic_sync_on_a_server_without_usable_sliding_sync`
//!   runs on the Conduit stack and is not part of the matrix.
//! - The extension tests (`the_ping_extension_...`, `the_panel_counter_...`,
//!   `the_spin_extension_...`) run on both servers. They use the example
//!   extensions in `crates/gacast-e2e/extensions/`.
//! - `alice_and_bob_call_through_the_ui_and_a_calls_read_extension_watches`
//!   runs on both servers. Synapse advertises the testbed's call server itself, Conduit does
//!   not, so on both the test has both people type the testbed's into Profile, Audio and calls.
//! - `alice_speaks_in_noise_and_bob_hears_less_of_it_with_suppression` runs on both servers.
//!   Alice's microphone is synthetic speech and loud pink noise, never the machine's own, and
//!   she flips noise suppression in Profile during the call.
//! - `alice_shares_her_camera_and_screen_with_bob_through_the_ui` and
//!   `alice_verifies_a_second_session_by_qr_code` run on both servers. The first uses the
//!   testbed's call server like the call test. Both use synthetic cameras and screens, never the
//!   machine's own.
//! - `alice_changes_her_password_and_downloads_her_data` runs on both servers.
//!   `an_sso_account_sets_a_password_after_confirming_with_dex` needs
//!   `Capability::SynapseSso`, and `an_oauth_account_opens_its_account_page_for_the_password`
//!   needs `Capability::OAuth`.
//! - `grace_deactivates_her_account` runs on both servers.
//! - `the_app_starts_in_german_and_switches_to_english_live_and_keeps_it` runs on both servers.
//!   It starts with `ui.language` set to `de` in the bootstrap store, signs in with a wrong and
//!   then the right password, reads the German home page and settings, switches to English in
//!   Settings, and restarts to find English kept.
//! - `the_setup_wizard_runs_in_german_with_dark_and_a_password_sign_in_and_a_restart_skips_it`
//!   and `quitting_the_setup_wizard_at_appearance_resumes_there` run on both servers. They
//!   open a fresh data dir with the wizard on, and no fixed language or layout.
//! - `alice_invites_bob_from_the_directory_and_leaves_the_room` runs on both servers. Alice
//!   and Bob first share a DM, because Synapse's user directory only lists people who share a
//!   room with the searcher.
//! - `alice_moves_her_room_keys_by_key_export_and_import` runs on both servers.
//!   Both sessions get a fake file picker that answers the save and open dialogs with a file
//!   in a temp dir; the first session is gone before the second signs in.
//! - `bob_messages_alice_and_her_notification_opens_the_dm` runs on both servers. Alice's app
//!   has a `FakeNotifier`, never the desktop's.
//! - `bob_sets_away_and_alice_sees_his_dot_change` needs `Capability::Presence` (Conduit
//!   reports no presence).
//! - `alice_turns_on_receiving_messages_while_signed_out` needs
//!   `Capability::DehydratedDevices` (Synapse with MSC3814 enabled; Conduit has no MSC3814).
//! - `alice_records_a_voice_message_and_bob_hears_it` and `alice_mutes_a_room_from_its_menu`
//!   run on both servers.
//! - `alice_on_synapse_and_bob_on_conduit_talk_through_the_ui` needs both
//!   servers at once, so it has no per-server variants. It runs on the
//!   federation stack.
//! - `alice_on_synapse_and_bob_on_conduit_call_through_their_own_call_servers` needs both
//!   servers too, each with a call server of its own, so it runs on the `FederationSplitRtc`
//!   stack and has no per-server variants. Alice and bob each publish on their own SFU and
//!   listen on the other's.

use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use gacast_app::{
    AppConfig, AppHandle, AudioBackend, PlatformVideo, SecretStoreChoice, VideoBackend,
};
use gacast_core::{AuthState, space_initials};
use gacast_platform::{
    Browser, BrowserError, MemorySecretStore, PassphrasePrompt, PromptReason, PromptReply,
    SealedString, SyntheticCamera, SyntheticScreen,
};
use gacast_testbed::{
    FormBrowser, ServerKind, Stack, Testbed,
    stacks::{DEX_EMAIL, DEX_PASSWORD},
};
use schnellui::{
    FocusedInputEvent, FocusedInputResult, RawInputState, RawKeyEvent, RawModifiers, UiKey,
    a11y::{A11yTreeDump, Role},
    raw_keyboard::{Key, KeyCode, KeyLocation, NamedKey, PhysicalKey},
    testing::Simulator,
};

const TIMEOUT: Duration = Duration::from_secs(90);

const GREY: [u8; 4] = [128, 128, 128, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

static SERIAL: Mutex<()> = Mutex::new(());

/// The schnellui signal runtime is process-global: one app at a time.
fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|p| p.into_inner())
}

fn runtime() -> tokio::runtime::Runtime {
    log_to_test_output();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
}

/// Sends the app's log to the test's output. The message worker says at debug why it passed over
/// a message and the extension worker how many extensions got one, so a message an extension
/// never saw shows where it stopped. `RUST_LOG` overrides the default.
fn log_to_test_output() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new(
            "gacast_app=warn,gacast_matrix=warn,gacast_matrix::messages=debug,\
             gacast_app::extensions=debug",
        )
    });
    let _ = tracing_subscriber::fmt()
        .with_test_writer()
        .with_env_filter(filter)
        .try_init();
}

struct FixedPrompt(Option<String>);

impl FixedPrompt {
    fn new(answer: &str) -> Arc<Self> {
        Arc::new(Self(Some(answer.to_owned())))
    }
}

impl PassphrasePrompt for FixedPrompt {
    fn passphrase(&self, _reason: PromptReason) -> PromptReply {
        match self.0.clone() {
            Some(pass) => PromptReply::Passphrase(SealedString::from(pass)),
            None => PromptReply::Cancel,
        }
    }
}

struct Session {
    sim: Simulator,
    handle: AppHandle,
    /// When set, every frame asserts that no dialog is open anywhere in the window.
    forbid_dialogs: bool,
}

fn open(
    dir: &Path,
    secret_store: SecretStoreChoice,
    prompt: Option<Arc<dyn PassphrasePrompt>>,
) -> Session {
    open_with(dir, secret_store, prompt, None)
}

/// A browser for tests: hands every page to a `FormBrowser`, which fills the
/// forms as a user would, and remembers what it opened and how it ended.
struct StubBrowser {
    form: Arc<FormBrowser>,
    login: (String, String),
    runtime: tokio::runtime::Handle,
    opened: Mutex<Vec<url::Url>>,
    /// Per page: whether the app's loopback listener got the redirect.
    outcomes: Arc<Mutex<Vec<Result<bool, String>>>>,
}

impl StubBrowser {
    fn new(
        runtime: &tokio::runtime::Runtime,
        form: FormBrowser,
        user: &str,
        password: &str,
    ) -> Arc<Self> {
        Arc::new(Self {
            form: Arc::new(form),
            login: (user.to_owned(), password.to_owned()),
            runtime: runtime.handle().clone(),
            opened: Mutex::default(),
            outcomes: Arc::default(),
        })
    }

    fn opened(&self) -> usize {
        self.opened.lock().unwrap().len()
    }

    fn last_opened(&self) -> Option<url::Url> {
        self.opened.lock().unwrap().last().cloned()
    }
}

impl Browser for StubBrowser {
    fn open(&self, url: &url::Url) -> Result<(), BrowserError> {
        self.opened.lock().unwrap().push(url.clone());
        let (form, url) = (self.form.clone(), url.clone());
        let (user, password) = self.login.clone();
        let outcomes = self.outcomes.clone();
        // The authorization server's account page is for the user alone: nothing to fill in.
        if url
            .query_pairs()
            .any(|(k, v)| k == "action" && v == "org.matrix.profile")
        {
            return Ok(());
        }
        // The homeserver's confirmation of a password change ends on a page of its own, not
        // on a redirect to the app.
        let confirmation = url.path().contains("/auth/m.login.sso/fallback/");
        self.runtime.spawn(async move {
            let result = if confirmation {
                form.complete_page(url, &user, &password)
                    .await
                    .map(|_| true)
            } else {
                form.complete(url, &user, &password)
                    .await
                    .map(|o| o.delivered)
            }
            .map_err(|e| e.to_string());
            outcomes.lock().unwrap().push(result);
        });
        Ok(())
    }
}

fn open_with(
    dir: &Path,
    secret_store: SecretStoreChoice,
    prompt: Option<Arc<dyn PassphrasePrompt>>,
    browser: Option<Arc<dyn Browser>>,
) -> Session {
    open_full(dir, secret_store, prompt, browser, None, None)
}

/// Like `open`, with the cameras and screens replaced.
fn open_with_video(
    dir: &Path,
    secret_store: SecretStoreChoice,
    video: Arc<dyn VideoBackend>,
) -> Session {
    open_full(dir, secret_store, None, None, None, Some(video))
}

/// The notifier the next `open_full` gives its app. Tests run one at a time (`serial`), so one
/// slot is enough. Taken once: the app opened after that one shows nothing.
static NEXT_NOTIFIER: Mutex<Option<Arc<dyn gacast_platform::Notifier>>> = Mutex::new(None);

fn open_full(
    dir: &Path,
    secret_store: SecretStoreChoice,
    prompt: Option<Arc<dyn PassphrasePrompt>>,
    browser: Option<Arc<dyn Browser>>,
    audio: Option<Arc<dyn AudioBackend>>,
    video: Option<Arc<dyn VideoBackend>>,
) -> Session {
    launch(configure(dir, secret_store, prompt, browser, audio, video))
}

/// Like `open`, with a file picker that answers every open and save dialog.
fn open_with_picker(
    dir: &Path,
    secret_store: SecretStoreChoice,
    picker: Arc<dyn gacast_platform::FilePicker>,
) -> Session {
    let mut config = configure(dir, secret_store, None, None, None, None);
    config.file_picker = picker;
    launch(config)
}

fn configure(
    dir: &Path,
    secret_store: SecretStoreChoice,
    prompt: Option<Arc<dyn PassphrasePrompt>>,
    browser: Option<Arc<dyn Browser>>,
    audio: Option<Arc<dyn AudioBackend>>,
    video: Option<Arc<dyn VideoBackend>>,
) -> AppConfig {
    let mut config = AppConfig::new(dir);
    // No test ever opens this machine's camera or captures its screen: without a choice, the
    // app gets a grey synthetic camera and screen.
    config.video = video.unwrap_or_else(|| {
        Arc::new(PlatformVideo::new(
            SyntheticCamera::new(GREY),
            SyntheticScreen::new(GREY),
        ))
    });
    config.secret_store = secret_store;
    config.passphrase_prompt = prompt;
    if let Some(browser) = browser {
        config.browser = browser;
    }
    // No test lists or opens this machine's microphone or speakers.
    config.audio = audio.unwrap_or_else(|| Arc::new(gacast_app::testing::NoAudio::default()));
    if let Some(notifier) = NEXT_NOTIFIER.lock().unwrap().take() {
        config.notifier = notifier;
    }
    config
}

fn launch(config: AppConfig) -> Session {
    let (app, handle) = gacast_app::build(config);
    let mut s = Session {
        sim: Simulator::new(app),
        handle,
        forbid_dialogs: false,
    };
    s.step();
    s
}

fn memory_store() -> SecretStoreChoice {
    SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default()))
}

fn dump_text(dump: &A11yTreeDump) -> String {
    format!("{dump:#?}")
}

impl Session {
    /// What the window host does each frame: pump adapter events, then draw.
    fn step(&mut self) {
        self.handle.sync(self.sim.app_mut());
        self.sim.frame();
        if self.forbid_dialogs {
            let dump = self.sim.tree();
            assert!(
                !has_any_dialog(&dump),
                "a dialog opened where only panels and notices belong:\n{}",
                dump_text(&dump)
            );
        }
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            self.step();
        }
    }

    /// Steps until `pred` holds on the a11y dump; fails with the last dump.
    fn wait_for(&mut self, what: &str, mut pred: impl FnMut(&A11yTreeDump) -> bool) {
        let start = Instant::now();
        loop {
            self.step();
            let dump = self.sim.tree();
            if pred(&dump) {
                return;
            }
            assert!(
                start.elapsed() < TIMEOUT,
                "timeout waiting for {what}; last a11y dump:\n{}",
                dump_text(&dump)
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Steps until `pred` holds on core's state.
    fn wait_state(&mut self, what: &str, pred: impl Fn(&gacast_core::AppState) -> bool) {
        let start = Instant::now();
        loop {
            self.step();
            if self.handle.ui().with_state(&pred) {
                return;
            }
            assert!(
                start.elapsed() < TIMEOUT,
                "timeout waiting for {what}; last a11y dump:\n{}",
                dump_text(&self.sim.tree())
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn wait_for_button(&mut self, name: &str) {
        self.wait_for(&format!("button {name:?}"), |d| {
            has_node(d, Role::Button, |n| n == name)
        });
    }

    fn click(&mut self, name: &str) {
        self.sim
            .click(Role::Button, Some(name))
            .unwrap_or_else(|e| panic!("click {name:?}: {e}\n{}", dump_text(&self.sim.tree())));
        self.settle();
    }

    /// Clicks the settings tab called `name`.
    fn click_tab(&mut self, name: &str) {
        self.sim
            .click(Role::Tab, Some(name))
            .unwrap_or_else(|e| panic!("click tab {name:?}: {e}\n{}", dump_text(&self.sim.tree())));
        self.settle();
    }

    /// Opens Settings from the rail and goes to the tab called `tab`.
    fn open_settings(&mut self, tab: &str) {
        self.click("Profile");
        self.click_tab(tab);
    }

    fn type_into(&mut self, name: &str, value: &str) {
        let id = self
            .sim
            .find(Role::TextInput, Some(name))
            .or_else(|_| self.sim.find(Role::PasswordInput, Some(name)))
            .unwrap_or_else(|e| panic!("field {name:?}: {e}\n{}", dump_text(&self.sim.tree())));
        self.sim.app_mut().set_text_value(id, value);
        self.settle();
    }

    /// Step 1: types the server, clicks Continue and waits for the methods.
    fn pick_server(&mut self, homeserver: &str) {
        self.type_into("Homeserver", homeserver);
        self.click("Continue");
        self.wait_for("the sign-in methods", |d| {
            has_node(d, Role::Button, |n| n == "Change server")
        });
    }

    /// Clicks the button whose name starts with `prefix`.
    fn click_starting_with(&mut self, prefix: &str) {
        self.wait_for(&format!("a button starting {prefix:?}"), |d| {
            has_node(d, Role::Button, |n| n.starts_with(prefix))
        });
        let name = self
            .sim
            .names(Role::Button)
            .into_iter()
            .find(|n| n.starts_with(prefix))
            .expect("the button is there");
        self.click(&name);
    }

    /// The wizard's sign-in step in German: types the server and submits the page's form with
    /// Enter. The wizard leaves its own Weiter out while the page shows, so the page's is the
    /// only one; Enter in the server field does the same as clicking it.
    fn pick_server_de(&mut self, homeserver: &str) {
        self.type_into("Homeserver", homeserver);
        self.sim
            .focus(Role::TextInput, Some("Homeserver"))
            .unwrap_or_else(|e| panic!("field: {e}\n{}", dump_text(&self.sim.tree())));
        // Enter in a field submits its form, like a browser.
        self.sim.key(UiKey::Enter);
        self.settle();
        self.wait_for_button("Server ändern");
    }

    /// Signs in, or with `button` "Create account" registers through the registration form,
    /// which takes the password twice.
    fn submit_login(&mut self, homeserver: &str, user: &str, password: &str, button: &str) {
        self.pick_server(homeserver);
        if button == "Create account" {
            self.click(button);
            self.type_into("Confirm password", password);
        }
        self.type_into("Username", user);
        self.type_into("Password", password);
        self.click(button);
    }

    /// Types into the composer and presses Enter, as a window would.
    fn send_from_composer(&mut self, text: &str) {
        self.sim
            .focus(Role::MultilineTextInput, Some("Message"))
            .unwrap_or_else(|e| panic!("composer: {e}\n{}", dump_text(&self.sim.tree())));
        self.sim.type_text(text);
        let result = self.press_enter();
        assert!(result.is_handled(), "Enter was not taken by the composer");
        self.settle();
    }

    /// Presses Enter in the focused widget.
    fn press_enter(&mut self) -> FocusedInputResult {
        let enter = RawKeyEvent {
            logical_key: Key::Named(NamedKey::Enter),
            physical_key: PhysicalKey::Code(KeyCode::Enter),
            key_without_modifiers: Key::Named(NamedKey::Enter),
            location: KeyLocation::Standard,
            modifiers: RawModifiers::default(),
            state: RawInputState::Pressed,
            repeat: false,
            text: None,
            text_with_all_modifiers: None,
        };
        self.sim
            .app_mut()
            .dispatch_focused_input(FocusedInputEvent::Key(enter))
    }

    fn user_id(&self) -> String {
        self.handle.ui().with_state(|s| {
            s.active_account
                .as_ref()
                .expect("signed in")
                .as_str()
                .to_owned()
        })
    }

    fn ready(&self) -> bool {
        self.handle.ui().with_state(|s| s.auth == AuthState::Ready)
    }
}

fn walk(dump: &A11yTreeDump, mut f: impl FnMut(&schnellui::a11y::A11yNodeDump)) {
    let mut stack: Vec<_> = dump.root.iter().collect();
    while let Some(n) = stack.pop() {
        f(n);
        stack.extend(n.children.iter());
    }
}

/// Steps both sessions until `pred` holds on each one's dump.
fn wait_both(
    a: &mut Session,
    b: &mut Session,
    what: &str,
    mut pred_a: impl FnMut(&A11yTreeDump) -> bool,
    mut pred_b: impl FnMut(&A11yTreeDump) -> bool,
) {
    let start = Instant::now();
    loop {
        a.step();
        b.step();
        let (da, db) = (a.sim.tree(), b.sim.tree());
        if pred_a(&da) && pred_b(&db) {
            return;
        }
        assert!(
            start.elapsed() < TIMEOUT,
            "timeout waiting for {what}; alice:\n{}\nbob:\n{}",
            dump_text(&da),
            dump_text(&db)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The English catalog text of `id`, so a reworded label does not break a test that only needs
/// to find it.
fn en(id: &str) -> String {
    gacast_ui::i18n::messages(gacast_ui::Language::En)
        .remove(id)
        .unwrap_or_else(|| panic!("no English text {id}"))
}

fn has_text(dump: &A11yTreeDump, text: &str) -> bool {
    let mut found = false;
    walk(dump, |n| {
        found |= n.name.as_deref() == Some(text) || n.value.as_deref() == Some(text);
    });
    found
}

fn has_node(dump: &A11yTreeDump, role: Role, name: impl Fn(&str) -> bool) -> bool {
    let mut found = false;
    walk(dump, |n| {
        if n.role == role.label() && n.name.as_deref().is_some_and(&name) {
            found = true;
        }
    });
    found
}

fn mentions(dump: &A11yTreeDump, needle: &str) -> bool {
    let mut found = false;
    walk(dump, |n| {
        found |= n
            .name
            .iter()
            .chain(n.value.iter())
            .any(|t| t.contains(needle));
    });
    found
}

/// Creates an account on `stack` and opens the Profile once the adapter has
/// reported its sync mode. Returns the app, the testbed and the runtime.
fn profile_after_sync_report(
    stack: Stack,
    rt: &tokio::runtime::Runtime,
) -> ((Testbed, tempfile::TempDir), Session) {
    let tb = rt.block_on(Testbed::start(stack)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut app = open(dir.path(), memory_store(), None);
    app.submit_login(
        tb.homeserver_url().as_str(),
        "grace",
        "pw-grace-1",
        "Create account",
    );
    app.wait_for("sidebar with the home server entry", |d| {
        has_node(d, Role::Button, |n| n.starts_with("Homeserver "))
            && has_node(d, Role::Button, |n| n == "Add")
    });
    assert!(app.ready());
    // Core starts with no sync mode, so this waits for the adapter's report.
    app.wait_state("the adapter's sync mode", |s| s.sync_mode.is_some());
    app.click("Profile");
    app.wait_for("the Sync row", |d| has_text(d, "Sync"));
    ((tb, dir), app)
}

fn create_account_shows_sidebar_with_home_server(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let (keep, mut app) = profile_after_sync_report(Testbed::server(server), &rt);
    // Which mode each server gets is checked by the tests below.
    let (sliding, classic) = (en("account.sync_sliding"), en("account.sync_classic"));
    app.wait_for("a known sync mode", |d| {
        has_text(d, &sliding) || has_text(d, &classic)
    });
    drop(app);
    drop(keep);
}

gacast_testbed::server_matrix!(create_account_shows_sidebar_with_home_server);

/// The homeserver is the first server in the rail. A room made from its list belongs to no
/// space, shows on that list and on no other, and opens from it.
fn homeserver_entry_lists_rooms_outside_spaces(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut app = open(dir.path(), memory_store(), None);
    app.submit_login(
        tb.homeserver_url().as_str(),
        "grace",
        "pw-grace-1",
        "Create account",
    );
    app.wait_for("the homeserver among the servers", |d| {
        has_node(d, Role::Button, |n| n.starts_with("Rooms on "))
    });
    app.click_starting_with("Rooms on ");
    // Conduit invites its first user to an admin room, so the list is not empty everywhere.
    app.wait_for("the homeserver's list", |d| {
        has_node(d, Role::Button, |n| n == "New room")
            && !has_node(d, Role::Button, |n| n == "New message")
    });

    app.click("New room");
    app.type_into("Room name", "Lobby");
    app.click("Create");
    app.wait_for("the Lobby's composer", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == "Message")
    });
    app.wait_state("the Lobby is in no space", |s| {
        s.rooms
            .iter()
            .any(|r| r.name == "Lobby" && !r.is_dm && r.parent_spaces.is_empty())
    });
    // The open room keeps the homeserver's list beside it.
    app.wait_for("the Lobby on the homeserver's list", |d| {
        has_node(d, Role::Button, |n| n == "Lobby")
            && has_node(d, Role::Button, |n| n == "New room")
    });

    // The direct messages do not list it, and the entry brings it back.
    app.click("Direct messages");
    app.wait_for("the direct messages without the Lobby", |d| {
        has_node(d, Role::Button, |n| n == "New message")
            && !has_node(d, Role::Button, |n| n == "Lobby")
    });
    app.click_starting_with("Rooms on ");
    app.wait_for_button("Lobby");
    app.click("Lobby");
    app.wait_for("the Lobby's composer again", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == "Message")
    });
    drop(app);
    drop(tb);
}

gacast_testbed::server_matrix!(homeserver_entry_lists_rooms_outside_spaces);

/// The Profile reads Sliding on a server whose sliding sync gacast uses.
fn profile_names_sliding_sync(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let (keep, mut app) = profile_after_sync_report(Testbed::server(server), &rt);
    let sliding = en("account.sync_sliding");
    app.wait_for("Sync: Sliding", |d| has_text(d, &sliding));
    drop(app);
    drop(keep);
}

gacast_testbed::server_matrix!(
    profile_names_sliding_sync,
    needs = [Capability::SlidingSync]
);

/// Conduit advertises sliding sync but the adapter runs it on classic sync.
/// Runs on the Conduit stack itself, like `sync_v2`'s
/// `a_server_without_usable_sliding_sync_runs_on_classic_sync`.
#[test]
fn profile_names_classic_sync_on_a_server_without_usable_sliding_sync() {
    let _serial = serial();
    let rt = runtime();
    let (keep, mut app) = profile_after_sync_report(Stack::Conduit, &rt);
    let classic = en("account.sync_classic");
    app.wait_for("Sync: Classic", |d| has_text(d, &classic));
    drop(app);
    drop(keep);
}

fn create_space_shows_server_button_with_initials(server: ServerKind) {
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
    let mut app = open(dir.path(), memory_store(), None);
    app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
    app.wait_for("sign-in", |d| has_node(d, Role::Button, |n| n == "Add"));
    app.click("Add");
    app.click("Create space");
    app.type_into("Space name", "Harbor Lights");
    app.click("Create");
    // A new space is listed under the homeserver. Pinned, it has its entry in the sidebar.
    app.wait_for_button("Pin to sidebar");
    app.click("Pin to sidebar");
    app.wait_for_button("Harbor Lights");
    let initials = space_initials("Harbor Lights");
    assert!(!initials.is_empty());
    app.wait_for("the initials as the server button's value", |d| {
        let mut ok = false;
        walk(d, |n| {
            ok |= n.role == Role::Button.label()
                && n.name.as_deref() == Some("Harbor Lights")
                && n.value.as_deref() == Some(initials.as_str());
        });
        ok
    });
    drop(app);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(create_space_shows_server_button_with_initials);

fn a_space_is_left_from_the_menu_of_its_sidebar_entry(server: ServerKind) {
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
    let mut app = open(dir.path(), memory_store(), None);
    app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
    app.wait_for("sign-in", |d| has_node(d, Role::Button, |n| n == "Add"));
    app.click("Add");
    app.click("Create space");
    app.type_into("Space name", "Harbor Lights");
    app.click("Create");
    app.wait_for_button("Pin to sidebar");
    app.click("Pin to sidebar");
    app.wait_for_button("Harbor Lights");
    // The button can show a frame before the group around it has its name and menu (Conduit,
    // CI 2026-12-02: a nameless group with no actions), so wait for the group itself.
    app.wait_for("the entry's group", |d| {
        has_node(d, Role::Group, |n| n == "Harbor Lights")
    });
    // The entry's menu, as a secondary click opens it. The menu belongs to the group around
    // the entry's button: sent to the button, the action opens nothing.
    let opened = app
        .sim
        .action(
            schnellui::accesskit_action::Action::ShowContextMenu,
            Role::Group,
            Some("Harbor Lights"),
            None,
        )
        .unwrap_or_else(|e| panic!("the space's menu: {e}\n{}", dump_text(&app.sim.tree())));
    assert!(
        opened,
        "the space's menu did not open\n{}",
        dump_text(&app.sim.tree())
    );
    app.settle();
    app.click_role(Role::MenuItem, &en("spaces.leave"));
    // Ada made the space: she is its only admin, and it is invite-only.
    app.wait_for("both warnings", |d| {
        has_text(d, &en("leave.last_admin_space")) && has_text(d, &en("leave.private_space"))
    });
    app.click(&en("leave.confirm"));
    app.wait_for("the space gone from the sidebar", |d| {
        !has_node(d, Role::Button, |n| n == "Harbor Lights")
            && !has_node(d, Role::Button, |n| n == en("leave.confirm"))
    });
    app.wait_state("the space left core's spaces", |s| {
        s.spaces.is_empty() && s.selection == gacast_core::Selection::Homeserver
    });
    drop(app);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(a_space_is_left_from_the_menu_of_its_sidebar_entry);

fn restart_shows_the_space_from_the_cache_before_sync_finishes(server: ServerKind) {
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
    // One store for both runs, as the OS keychain would be.
    let store = Arc::new(MemorySecretStore::default());
    let choice = || SecretStoreChoice::Fixed(store.clone());
    {
        let mut app = open(dir.path(), choice(), None);
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("sign-in", |d| has_node(d, Role::Button, |n| n == "Add"));
        app.click("Add");
        app.click("Create space");
        app.type_into("Space name", "Harbor Lights");
        app.click("Create");
        // A new space is listed under the homeserver. Pinned, it has its entry in the sidebar.
        app.wait_for_button("Pin to sidebar");
        app.click("Pin to sidebar");
        app.wait_for_button("Harbor Lights");
    }
    // Server gone: only the cache can supply the space.
    rt.block_on(tb.shutdown()).unwrap();
    let mut app = open(dir.path(), choice(), None);
    app.wait_for_button("Harbor Lights");
    assert!(app.ready());
    drop(app);
}

gacast_testbed::server_matrix!(restart_shows_the_space_from_the_cache_before_sync_finishes);

fn passphrase_protection_shows_in_profile_and_wrong_passphrase_is_rejected(server: ServerKind) {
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
    let passphrase = "correct horse battery";
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, None);
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for_button("Set passphrase");
        app.type_into("Passphrase", passphrase);
        app.type_into("Confirm passphrase", passphrase);
        app.click("Set passphrase");
        app.wait_for("sign-in", |d| has_node(d, Role::Button, |n| n == "Add"));
        app.click("Profile");
        app.wait_for("passphrase protection", |d| {
            mentions(d, "Protected by the storage passphrase")
        });
    }
    let bad: Arc<dyn PassphrasePrompt> = FixedPrompt::new("definitely wrong");
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(bad));
        app.wait_for("the refusal", |d| mentions(d, "Wrong storage passphrase"));
        assert!(!app.ready());
    }
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(
    passphrase_protection_shows_in_profile_and_wrong_passphrase_is_rejected
);

fn alice_starts_an_encrypted_dm_and_bob_reads_it(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1"),
    )
    .unwrap();
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user("bob", "pw-bob-1"),
    )
    .unwrap();
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = open(dir_a.path(), memory_store(), None);
    let mut bob = open(dir_b.path(), memory_store(), None);
    let url = tb.homeserver_url();
    alice.submit_login(url.as_str(), "alice", "pw-alice-1", "Sign in");
    bob.submit_login(url.as_str(), "bob", "pw-bob-1", "Sign in");
    wait_both(
        &mut alice,
        &mut bob,
        "both signed in",
        |d| has_node(d, Role::Button, |n| n == "Add"),
        |d| has_node(d, Role::Button, |n| n == "Add"),
    );
    let bob_id = bob.user_id();

    // Alice starts the DM from the UI.
    alice.click("Direct messages");
    alice.click("New message");
    alice.type_into("Name or user ID", &bob_id);
    alice.click("Start");
    alice.wait_for("the new room's composer", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == "Message")
    });
    alice.wait_for("the encrypted header", |d| has_text(d, "Encrypted"));
    alice.send_from_composer("hello bob, this is secret");

    // Bob sees the invite in his DM list and accepts it there. Nothing is
    // handed over from alice's side.
    bob.click("Direct messages");
    bob.wait_for("alice's invite", |d| mentions(d, "Invited by"));
    bob.click("Accept");
    bob.wait_for("the DM in bob's list", |d| {
        has_node(d, Role::Button, |n| {
            n != "Direct messages" && n.contains("alice")
        }) && !mentions(d, "Invited by")
    });
    let row = {
        let mut name = None;
        walk(&bob.sim.tree(), |n| {
            if n.role == Role::Button.label()
                && let Some(label) = n.name.as_deref()
                && label != "Direct messages"
                && label.contains("alice")
            {
                name = Some(label.to_owned());
            }
        });
        name.expect("a DM row for alice")
    };
    bob.click(&row);

    wait_both(
        &mut alice,
        &mut bob,
        "bob reads the text and alice's copy is sent",
        |d| {
            has_text(d, "hello bob, this is secret")
                && has_text(d, "Encrypted")
                && !mentions(d, &en("timeline.failed"))
                && !has_text(d, "Sending")
        },
        |d| has_text(d, "hello bob, this is secret") && has_text(d, "Encrypted"),
    );
    drop(alice);
    drop(bob);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_starts_an_encrypted_dm_and_bob_reads_it);

/// Whether a button whose name contains `part` (not the rail's Direct messages entry) has an
/// accessible value that contains `words`.
fn row_says(dump: &A11yTreeDump, part: &str, words: &str) -> bool {
    let mut found = false;
    walk(dump, |n| {
        if n.role == Role::Button.label()
            && let Some(label) = n.name.as_deref()
            && label != "Direct messages"
            && label.contains(part)
            && n.value.as_deref().is_some_and(|v| v.contains(words))
        {
            found = true;
        }
    });
    found
}

fn bob_sets_away_and_alice_sees_his_dot_change(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    for (user, pw) in [("alice", "pw-alice-1"), ("bob", "pw-bob-1")] {
        rt.block_on(tb.homeserver(server).unwrap().register_user(user, pw))
            .unwrap();
    }
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = open(dir_a.path(), memory_store(), None);
    let mut bob = open(dir_b.path(), memory_store(), None);
    let url = tb.homeserver_url();
    alice.submit_login(url.as_str(), "alice", "pw-alice-1", "Sign in");
    bob.submit_login(url.as_str(), "bob", "pw-bob-1", "Sign in");
    wait_both(
        &mut alice,
        &mut bob,
        "both signed in",
        |d| has_node(d, Role::Button, |n| n == "Add"),
        |d| has_node(d, Role::Button, |n| n == "Add"),
    );
    let bob_id = bob.user_id();
    alice.click("Direct messages");
    alice.click("New message");
    alice.type_into("Name or user ID", &bob_id);
    alice.click("Start");
    alice.wait_for("the new room's composer", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == "Message")
    });
    bob.click("Direct messages");
    bob.wait_for("alice's invite", |d| mentions(d, "Invited by"));
    bob.click("Accept");
    bob.wait_for("the DM in bob's list", |d| {
        has_node(d, Role::Button, |n| n.contains("alice")) && !mentions(d, "Invited by")
    });

    // Bob is online: his row in Alice's direct messages says so.
    alice.wait_for("bob's dot says online", |d| row_says(d, "bob", "Online"));

    // Bob picks Away in his profile.
    bob.open_settings("Account");
    click_radio(&mut bob, "Away");
    alice.wait_for("bob's dot says away", |d| row_says(d, "bob", "Away"));
    drop(alice);
    drop(bob);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(
    bob_sets_away_and_alice_sees_his_dot_change,
    needs = [Capability::Presence]
);

// ---- trust ----

/// The value of the first node with this role and name.
fn value_of(dump: &A11yTreeDump, role: Role, name: &str) -> Option<String> {
    let mut found = None;
    walk(dump, |n| {
        if found.is_none() && n.role == role.label() && n.name.as_deref() == Some(name) {
            found = n.value.clone();
        }
    });
    found
}

/// Whether the row of the sender whose name button starts with `button` carries the verified
/// mark: some node holds that one sender button and a verified label, and no other sender.
fn sender_has_mark(dump: &A11yTreeDump, button: &str) -> bool {
    fn count(
        n: &schnellui::a11y::A11yNodeDump,
        button: &str,
        shows: &mut usize,
        ours: &mut usize,
        marks: &mut usize,
    ) {
        if n.role == Role::Button.label() {
            let name = n.name.as_deref().unwrap_or("");
            if name.starts_with("Show ") {
                *shows += 1;
                if name.starts_with(button) {
                    *ours += 1;
                }
            }
        }
        // In the timeline a verified sender has the icon alone, a button named "Verified".
        let mark = [Role::Label, Role::Image, Role::Button]
            .iter()
            .any(|r| n.role == r.label());
        if mark && n.name.as_deref() == Some("Verified") {
            *marks += 1;
        }
        for c in &n.children {
            count(c, button, shows, ours, marks);
        }
    }
    let mut found = false;
    walk(dump, |n| {
        let (mut shows, mut ours, mut marks) = (0, 0, 0);
        count(n, button, &mut shows, &mut ours, &mut marks);
        found |= shows == 1 && ours == 1 && marks >= 1;
    });
    found
}

fn count_nodes(dump: &A11yTreeDump, role: Role, name: impl Fn(&str) -> bool) -> usize {
    let mut count = 0;
    walk(dump, |n| {
        if n.role == role.label() && n.name.as_deref().is_some_and(&name) {
            count += 1;
        }
    });
    count
}

/// The names of the emoji a verification dialog shows, in order.
fn emoji_names(dump: &A11yTreeDump) -> Vec<String> {
    let mut names = Vec::new();
    fn collect(node: &schnellui::a11y::A11yNodeDump, out: &mut Vec<String>) {
        if node.role == Role::ListItem.label()
            && let Some(name) = &node.name
        {
            out.push(name.clone());
        }
        for child in &node.children {
            collect(child, out);
        }
    }
    if let Some(root) = &dump.root {
        collect(root, &mut names);
    }
    names
}

/// A request is a notice on the home entry. It opens no dialog and no panel. Opens the home page
/// and accepts it from the card, which opens the verification panel.
fn accept_incoming_verification(app: &mut Session) {
    app.wait_for("the notice on the home entry", |d| {
        has_node(d, Role::Button, |n| {
            n.starts_with("Homeserver ") && n.contains("new notification")
        }) && !has_dialog(d, "Verification")
            && !has_verification_panel(d)
    });
    let mut entry = None;
    walk(&app.sim.tree(), |n| {
        if n.role == Role::Button.label()
            && let Some(name) = n.name.as_deref().filter(|n| n.starts_with("Homeserver "))
        {
            entry = Some(name.to_owned());
        }
    });
    app.click(&entry.expect("home entry"));
    app.wait_for_button("Accept verification");
    app.click("Accept verification");
    app.wait_for("the verification panel", has_verification_panel);
}

/// Whether the overlay layer holds any dialog at all.
fn has_any_dialog(dump: &A11yTreeDump) -> bool {
    let mut found = false;
    walk(dump, |n| found |= n.role == Role::Dialog.label());
    found
}

fn has_dialog(dump: &A11yTreeDump, title: &str) -> bool {
    has_node(dump, Role::Dialog, |n| n == title)
}

/// The verification flow runs in a docked panel, a labelled group beside the room.
fn has_verification_panel(dump: &A11yTreeDump) -> bool {
    has_node(dump, Role::Group, |n| n == "Verification panel")
}

fn sign_in_as(app: &mut Session, url: &str, user: &str, password: &str) {
    app.submit_login(url, user, password, "Sign in");
    app.wait_for(&format!("{user} signed in"), |d| {
        has_node(d, Role::Button, |n| n == "Add")
    });
}

/// Opens Settings, Security, and waits until this session's own row says "Verified".
fn wait_verified_in_profile(app: &mut Session) {
    app.open_settings("Security");
    app.wait_for("this session verified", |d| has_text(d, "Verified"));
}

fn alice_verifies_a_second_session_with_emoji(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1"),
    )
    .unwrap();
    let (dir_1, dir_2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice1 = open(dir_1.path(), memory_store(), None);
    let mut alice2 = open(dir_2.path(), memory_store(), None);
    let url = tb.homeserver_url();

    // The first session creates the account's cross-signing identity.
    sign_in_as(&mut alice1, url.as_str(), "alice", "pw-alice-1");
    wait_verified_in_profile(&mut alice1);
    alice1.click("Direct messages");
    alice1.wait_for_button("New message");

    // The second session signs in and finds itself unverified.
    sign_in_as(&mut alice2, url.as_str(), "alice", "pw-alice-1");
    alice2.wait_for("the unverified banner", |d| {
        has_text(
            d,
            "This session is not verified. Verify it to read encrypted history.",
        )
    });
    alice2.open_settings("Security");
    alice2.wait_for("the unverified card", |d| {
        has_text(d, "This session is not verified")
    });
    // The other sessions must be listed before the request can reach them.
    alice2.wait_for("the other sessions", |d| {
        count_nodes(d, Role::Button, |n| n.starts_with("Sign out ")) >= 2
    });
    // Alice1 has to know alice2's keys before it can take the request.
    alice1.open_settings("Security");
    alice1.wait_for("alice1 lists both sessions", |d| {
        count_nodes(d, Role::Button, |n| n.starts_with("Sign out ")) >= 2
    });
    alice1.click("Direct messages");
    alice2.click("Verify with another session");

    // Alice1 sits on the DM list and gets the request on top of it.
    accept_incoming_verification(&mut alice1);
    // Both sides choose a method. Alice2 compares emoji.
    alice2.wait_for_button("Compare emoji");
    alice2.click("Compare emoji");

    wait_both(
        &mut alice1,
        &mut alice2,
        "seven emoji on both sides",
        |d| emoji_names(d).len() == 7 && has_node(d, Role::Button, |n| n == "They match"),
        |d| emoji_names(d).len() == 7 && has_node(d, Role::Button, |n| n == "They match"),
    );
    let (one, two) = (
        emoji_names(&alice1.sim.tree()),
        emoji_names(&alice2.sim.tree()),
    );
    assert_eq!(one, two, "the two sessions show different emoji");

    alice1.click("They match");
    alice2.click("They match");
    wait_both(
        &mut alice1,
        &mut alice2,
        "both sides verified",
        |d| has_verification_panel(d) && has_text(d, "Verified"),
        |d| has_verification_panel(d) && has_text(d, "Verified"),
    );
    alice1.click("Done");
    alice2.click("Done");

    // Alice1's session list marks alice2 verified: this session and alice2.
    alice1.open_settings("Security");
    alice1.wait_for("alice2 marked Verified", |d| {
        count_nodes(d, Role::Label, |n| n == "Verified") >= 2
    });
    // Alice2 lost the card and the banner.
    alice2.click("Direct messages");
    alice2.wait_for("no unverified banner", |d| {
        !mentions(d, "This session is not verified")
    });
    alice2.open_settings("Security");
    alice2.wait_for("no unverified card", |d| {
        has_text(d, "Sessions") && !has_text(d, "This session is not verified")
    });

    drop(alice1);
    drop(alice2);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_verifies_a_second_session_with_emoji);

// ---- notices and sender verification ----

/// A plain SDK client for `user`, on its own device, synced once. gacast has no command that
/// invites someone or resets a cross-signing identity, so the test does that from here.
async fn plain_client(tb: &Testbed, user: &str, password: &str) -> matrix_sdk::Client {
    let client = matrix_sdk::Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .unwrap();
    client
        .matrix_auth()
        .login_username(user, password)
        .send()
        .await
        .unwrap();
    client.sync_once(Default::default()).await.unwrap();
    client
}

/// `inviter` invites each of `invitees` (full user ids) to `room`.
async fn invite_all(client: &matrix_sdk::Client, room: &str, invitees: &[&str]) {
    let room = client
        .get_room(&matrix_sdk::ruma::RoomId::parse(room).unwrap())
        .expect("the inviter's client knows the room");
    for user in invitees {
        room.invite_user_by_id(&matrix_sdk::ruma::UserId::parse(user).unwrap())
            .await
            .unwrap();
    }
}

/// `user` resets their cross-signing identity from a second device.
async fn reset_cross_signing(tb: &Testbed, user: &str, password: &str) {
    use matrix_sdk::ruma::api::client::uiaa::{
        AuthData, MatrixUserIdentifier, Password, UserIdentifier,
    };
    let client = plain_client(tb, user, password).await;
    if let Some(handle) = client.encryption().reset_cross_signing().await.unwrap() {
        let matrix_sdk::encryption::CrossSigningResetAuthType::Uiaa(info) = handle.auth_type()
        else {
            panic!("expected password UIA");
        };
        let mut pw = Password::new(
            UserIdentifier::Matrix(MatrixUserIdentifier::new(user.to_owned())),
            password.to_owned(),
        );
        pw.session = info.session.clone();
        handle.auth(Some(AuthData::Password(pw))).await.unwrap();
    }
}

/// The name of the homeserver entry at the top left, whose name carries the notice count.
fn home_entry(app: &mut Session) -> String {
    app.wait_for("the homeserver entry", |d| {
        has_node(d, Role::Button, |n| n.starts_with("Homeserver "))
    });
    app.sim
        .names(Role::Button)
        .into_iter()
        .find(|n| n.starts_with("Homeserver "))
        .expect("home entry")
}

/// Opens the home page, where the notices are.
fn open_home(app: &mut Session) {
    let entry = home_entry(app);
    app.click(&entry);
    app.wait_for("the notifications", |d| has_text(d, "Notifications"));
}

/// Opens the room `room` of the space `space` through the rail and the room list.
fn open_room_in_space(app: &mut Session, space: &str, room: &str) {
    app.click(space);
    let row = app.room_row(room);
    app.click_role(Role::Button, &row);
    app.wait_for("the composer", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == "Message")
    });
}

/// Settings, General: turns on "Verify with other people", which is off by default. Waits
/// for the stored settings first, so loading them cannot turn the switch back off.
fn turn_on_peer_verification(app: &mut Session) {
    const SWITCH: &str = "Verify with other people";
    app.wait_state("the stored settings", |s| s.read_settings_loaded);
    app.settle();
    app.open_settings("General");
    app.wait_for("the verification switch", |d| {
        has_node(d, Role::Switch, |n| n == SWITCH)
    });
    if !switch_on(&app.sim.tree(), SWITCH) {
        app.click_role(Role::Switch, SWITCH);
    }
    app.wait_state("verification with other people on", |s| s.peer_verification);
}

fn alice_verifies_bob_from_the_lobby_and_notices_his_identity_change(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    for (user, pw) in [
        ("alice", "pw-alice-1"),
        ("bob", "pw-bob-1"),
        ("carol", "pw-carol-1"),
    ] {
        rt.block_on(tb.homeserver(server).unwrap().register_user(user, pw))
            .unwrap();
    }
    let dirs = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let url = tb.homeserver_url();
    let mut alice = open(dirs.0.path(), memory_store(), None);
    let mut bob = open(dirs.1.path(), memory_store(), None);
    alice.submit_login(url.as_str(), "alice", "pw-alice-1", "Sign in");
    bob.submit_login(url.as_str(), "bob", "pw-bob-1", "Sign in");
    wait_both(
        &mut alice,
        &mut bob,
        "both signed in",
        |d| has_node(d, Role::Button, |n| n == "Add"),
        |d| has_node(d, Role::Button, |n| n == "Add"),
    );
    let (alice_id, bob_id) = (alice.user_id(), bob.user_id());
    turn_on_peer_verification(&mut alice);
    turn_on_peer_verification(&mut bob);

    // Alice makes the space and the Lobby in it. The two dialogs here are ones she opens herself.
    alice.click("Add");
    alice.click("Create space");
    alice.type_into("Space name", "Harbor");
    alice.click("Create");
    // A new space is listed under the homeserver. Pinned, it has its entry in the sidebar.
    alice.wait_for_button("Pin to sidebar");
    alice.click("Pin to sidebar");
    alice.wait_for_button("Harbor");
    alice.click("Harbor");
    alice.click("New room");
    alice.type_into("Room name", "Lobby");
    alice.click("Create");
    alice.wait_for("the Lobby's composer", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == "Message")
    });
    // From here on, nothing in the flow may open a dialog for alice.
    alice.forbid_dialogs = true;

    // Alice invites bob to the space and the Lobby from a second device.
    alice.wait_state("the space and the Lobby are listed", |s| {
        s.spaces.iter().any(|x| x.name == "Harbor") && s.rooms.iter().any(|r| r.name == "Lobby")
    });
    let (space_id, lobby_id) = alice.handle.ui().with_state(|s| {
        (
            s.spaces
                .iter()
                .find(|x| x.name == "Harbor")
                .expect("the space")
                .id
                .as_str()
                .to_owned(),
            s.rooms
                .iter()
                .find(|r| r.name == "Lobby")
                .expect("the Lobby")
                .id
                .as_str()
                .to_owned(),
        )
    });
    let alice_raw = rt.block_on(plain_client(&tb, "alice", "pw-alice-1"));
    rt.block_on(async {
        invite_all(&alice_raw, &space_id, &[&bob_id]).await;
        invite_all(&alice_raw, &lobby_id, &[&bob_id]).await;
    });

    // Bob joins the space through Add, a dialog he opens himself. The Lobby invite is a notice
    // with Join.
    bob.click("Add");
    bob.type_into("Address or link", &space_id);
    bob.click("Join");
    // Harbor is no server's main space, so it is listed under the homeserver. Pinned, it has
    // its entry in the sidebar.
    bob.wait_state("bob joined the space", |s| {
        s.spaces.iter().any(|x| x.name == "Harbor")
    });
    bob.click_starting_with("Rooms on ");
    bob.wait_for_button("Harbor");
    bob.click("Harbor");
    bob.wait_for_button("Pin to sidebar");
    bob.click("Pin to sidebar");
    bob.wait_for_button("Harbor");
    bob.forbid_dialogs = true;
    bob.wait_for("bob's invite as a notice", |d| {
        has_node(d, Role::Button, |n| {
            n.starts_with("Homeserver ") && n.contains("new")
        })
    });
    open_home(&mut bob);
    bob.wait_for("the invitation card", |d| {
        has_text(d, "Invitation to Lobby")
            && has_node(d, Role::Button, |n| n == "Accept invite to Lobby")
    });
    bob.click("Accept invite to Lobby");
    bob.wait_state("bob joined the Lobby", |s| {
        s.rooms.iter().any(|r| r.name == "Lobby" && !r.is_invited())
    });
    bob.wait_for_button("Harbor");
    open_room_in_space(&mut bob, "Harbor", "Lobby");
    bob.send_from_composer("hello from bob");

    // Alice sees the message under bob's name, which is a button, and no mark yet.
    alice.wait_for("bob's message in alice's Lobby", |d| {
        has_node(d, Role::Button, |n| n.starts_with("Show bob")) && mentions(d, "hello from bob")
    });
    // Alice's own message carries her mark, so the marks are counted. The room changes before
    // it are quiet lines without a sender, so she writes one.
    alice.send_from_composer("hello from alice");
    // The mark is the icon alone, a button named "Verified" that says what it means.
    let marks = |d: &A11yTreeDump| count_nodes(d, Role::Button, |n| n == "Verified");
    alice.wait_for("alice's own mark", |d| marks(d) >= 1);

    // She opens his panel and asks.
    // Conduit adds a flourish to display names, so the names are matched by their start.
    alice.click_starting_with("Show bob");
    alice.wait_for("bob's user panel", |d| {
        has_node(d, Role::Group, |n| n == "User panel")
            && has_node(d, Role::Button, |n| n.starts_with("Verify bob"))
    });
    alice.click_starting_with("Verify bob");

    // Bob gets the DM invite as a notice first, then the request. Neither is a dialog.
    bob.wait_for("the DM invite as a notice", |d| {
        has_node(d, Role::Button, |n| n.starts_with("Homeserver ")) && !has_verification_panel(d)
    });
    open_home(&mut bob);
    bob.click_starting_with("Accept invite to ");
    bob.wait_for_button("Accept verification");
    assert!(!has_verification_panel(&bob.sim.tree()));
    bob.click("Accept verification");
    bob.wait_for("bob's verification panel", has_verification_panel);

    alice.wait_for_button("Compare emoji");
    alice.click("Compare emoji");
    wait_both(
        &mut alice,
        &mut bob,
        "seven emoji on both sides",
        |d| emoji_names(d).len() == 7 && has_node(d, Role::Button, |n| n == "They match"),
        |d| emoji_names(d).len() == 7 && has_node(d, Role::Button, |n| n == "They match"),
    );
    assert_eq!(
        emoji_names(&alice.sim.tree()),
        emoji_names(&bob.sim.tree()),
        "the two people see different emoji"
    );
    alice.click("They match");
    bob.click("They match");
    wait_both(
        &mut alice,
        &mut bob,
        "both sides verified",
        // Done, not the word "Verified": alice's own timeline mark says that too.
        |d| has_verification_panel(d) && has_node(d, Role::Button, |n| n == "Done"),
        |d| has_verification_panel(d) && has_node(d, Role::Button, |n| n == "Done"),
    );
    alice.click("Done");
    bob.click("Done");

    // Alice's timeline marks bob's messages and the member list marks him.
    let bob_user = gacast_core::UserId::new(bob_id.clone()).unwrap();
    alice.wait_state("bob verified in core", |s| {
        s.identities.get(&bob_user).is_some_and(|i| i.verified)
    });
    open_room_in_space(&mut alice, "Harbor", "Lobby");
    alice.wait_for("the verified mark in the timeline", |d| {
        sender_has_mark(d, "Show bob")
    });
    alice.click_starting_with("Members");
    alice.wait_for("bob verified in the member list", |d| {
        has_node(d, Role::Group, |n| n == "Member list")
            && mentions(d, &format!("{bob_id}, Verified"))
    });
    alice.click("Close member list");

    // Bob resets his cross-signing identity. Alice gets a notice and a banner.
    rt.block_on(reset_cross_signing(&tb, "bob", "pw-bob-1"));
    alice.wait_for("the identity banner with Review", |d| {
        mentions(d, "dentity changed") && has_node(d, Role::Button, |n| n == "Review identity")
    });
    open_home(&mut alice);
    alice.wait_for("the identity-changed notice", |d| {
        mentions(d, "dentity changed")
            && has_node(d, Role::Button, |n| {
                n == format!("Withdraw verification for {bob_id}")
            })
    });

    // The banner sends to Bob's panel, and withdrawing there clears the violation everywhere.
    open_room_in_space(&mut alice, "Harbor", "Lobby");
    alice.wait_for_button("Review identity");
    alice.click("Review identity");
    alice.wait_for(
        "Bob's panel with Withdraw verification and Verify again",
        |d| {
            has_node(d, Role::Button, |n| n.starts_with("Withdraw verification"))
                && has_node(d, Role::Button, |n| {
                    n.starts_with("Verify ") && n.ends_with(" again")
                })
        },
    );
    alice.click_starting_with("Withdraw verification");
    alice.wait_for("the banner and the marks gone", |d| {
        !has_node(d, Role::Button, |n| n.starts_with("Withdraw verification"))
            && !mentions(d, "dentity changed")
            && !sender_has_mark(d, "Show bob")
    });
    open_home(&mut alice);
    alice.wait_for("no identity notice left", |d| {
        !mentions(d, "dentity changed")
            && !has_node(d, Role::Button, |n| n.starts_with("Withdraw verification"))
    });
    alice.forbid_dialogs = false;
    drop(alice_raw);

    // Carol is invited to the Lobby: a notice with Join, and Join works.
    let mut carol = open(dirs.2.path(), memory_store(), None);
    sign_in_as(&mut carol, url.as_str(), "carol", "pw-carol-1");
    carol.forbid_dialogs = true;
    let carol_id = carol.user_id();
    let alice_raw = rt.block_on(plain_client(&tb, "alice", "pw-alice-1"));
    rt.block_on(invite_all(&alice_raw, &lobby_id, &[&carol_id]));
    carol.wait_for("carol's invite as a notice", |d| {
        has_node(d, Role::Button, |n| {
            n.starts_with("Homeserver ") && n.contains("new")
        })
    });
    open_home(&mut carol);
    carol.wait_for("the invitation card", |d| {
        has_text(d, "Invitation to Lobby")
            && has_node(d, Role::Button, |n| n == "Accept invite to Lobby")
    });
    carol.click("Accept invite to Lobby");
    carol.wait_state("carol joined the Lobby", |s| {
        s.rooms.iter().any(|r| r.name == "Lobby" && !r.is_invited())
    });
    carol.wait_for("the card gone", |d| !has_text(d, "Invitation to Lobby"));
    let _ = alice_id;

    drop((alice, bob, carol, alice_raw));
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_verifies_bob_from_the_lobby_and_notices_his_identity_change);

fn alice_recovers_a_third_session_with_her_recovery_key(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1"),
    )
    .unwrap();
    let (dir_1, dir_3) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice1 = open(dir_1.path(), memory_store(), None);
    let mut alice3 = open(dir_3.path(), memory_store(), None);
    let url = tb.homeserver_url();

    sign_in_as(&mut alice1, url.as_str(), "alice", "pw-alice-1");
    wait_verified_in_profile(&mut alice1);
    alice1.wait_for_button("Set up recovery");
    alice1.click("Set up recovery");
    alice1.wait_for("the recovery key", |d| {
        has_dialog(d, "Your recovery key")
            && value_of(d, Role::MultilineTextInput, "Recovery key value")
                .is_some_and(|k| !k.trim().is_empty())
    });
    let key = value_of(
        &alice1.sim.tree(),
        Role::MultilineTextInput,
        "Recovery key value",
    )
    .expect("the key in the dialog");
    alice1.click("I saved it");
    alice1.wait_for("the key dialog gone", |d| {
        !has_dialog(d, "Your recovery key")
    });
    assert!(
        !mentions(&alice1.sim.tree(), key.trim()),
        "the key stays on screen after I saved it"
    );

    // A third session signs in: unverified until it gets the key.
    sign_in_as(&mut alice3, url.as_str(), "alice", "pw-alice-1");
    alice3.open_settings("Security");
    alice3.wait_for("the unverified card", |d| {
        has_text(d, "This session is not verified")
    });
    alice3.wait_for_button("Enter recovery key");
    alice3.click("Enter recovery key");
    alice3.type_into("Recovery key", &key);
    alice3.click("Recover");
    alice3.wait_for("the card goes away", |d| {
        !has_dialog(d, "Enter recovery key")
            && has_text(d, "Sessions")
            && !has_text(d, "This session is not verified")
    });

    drop(alice1);
    drop(alice3);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_recovers_a_third_session_with_her_recovery_key);

/// Whether the switch `name` shows on.
fn switch_on(dump: &A11yTreeDump, name: &str) -> bool {
    let mut on = false;
    walk(dump, |n| {
        if n.role == Role::Switch.label()
            && n.name.as_deref() == Some(name)
            && n.state.iter().any(|s| s == "checked")
        {
            on = true;
        }
    });
    on
}

/// With recovery set up, alice turns on "Receive messages while signed out" from Settings,
/// Security: the switch asks for her recovery key and ends up on once the server keeps the
/// dehydrated device. She turns it off again. Synapse only: Conduit has no MSC3814.
fn alice_turns_on_receiving_messages_while_signed_out(server: ServerKind) {
    const SWITCH: &str = "Receive messages while signed out";
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1"),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut alice = open(dir.path(), memory_store(), None);
    sign_in_as(
        &mut alice,
        tb.homeserver_url().as_str(),
        "alice",
        "pw-alice-1",
    );
    wait_verified_in_profile(&mut alice);
    // No recovery yet: no switch.
    alice.wait_for_button("Set up recovery");
    assert!(!has_node(&alice.sim.tree(), Role::Switch, |n| n == SWITCH));
    alice.click("Set up recovery");
    alice.wait_for("the recovery key", |d| {
        has_dialog(d, "Your recovery key")
            && value_of(d, Role::MultilineTextInput, "Recovery key value")
                .is_some_and(|k| !k.trim().is_empty())
    });
    let key = value_of(
        &alice.sim.tree(),
        Role::MultilineTextInput,
        "Recovery key value",
    )
    .expect("the key in the dialog");
    alice.click("I saved it");
    alice.wait_for("the switch, off", |d| {
        !has_dialog(d, "Your recovery key")
            && has_node(d, Role::Switch, |n| n == SWITCH)
            && !switch_on(d, SWITCH)
    });
    alice.click_role(Role::Switch, SWITCH);
    alice.wait_for("the key dialog", |d| has_dialog(d, "Enter recovery key"));
    alice.type_into("Recovery key", &key);
    alice.click("Turn on");
    alice.wait_for("the switch on", |d| {
        !has_dialog(d, "Enter recovery key") && switch_on(d, SWITCH)
    });
    alice.click_role(Role::Switch, SWITCH);
    alice.wait_for("the switch off again", |d| {
        has_node(d, Role::Switch, |n| n == SWITCH) && !switch_on(d, SWITCH)
    });

    drop(alice);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(
    alice_turns_on_receiving_messages_while_signed_out,
    needs = [Capability::DehydratedDevices]
);

fn mas_oauth_login_through_the_ui_restores_without_a_browser(_server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt.block_on(Testbed::start(Stack::Mas)).unwrap();
    rt.block_on(tb.mas_register_user("mia", "Sup3r-secret-pw"))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(MemorySecretStore::default());
    let choice = || SecretStoreChoice::Fixed(store.clone());
    {
        let browser = StubBrowser::new(&rt, tb.browser().unwrap(), "mia", "Sup3r-secret-pw");
        let mut app = open_with(dir.path(), choice(), None, Some(browser.clone()));
        app.pick_server(tb.homeserver_url().as_str());
        // MAS owns passwords: only its buttons are there.
        assert!(app.sim.find(Role::PasswordInput, Some("Password")).is_err());
        app.click("Continue in browser");
        app.wait_for("the home screen", |d| {
            has_node(d, Role::Button, |n| n == "Add")
        });
        assert!(app.ready());
        assert_eq!(app.user_id(), "@mia:synapse.test");
        assert_eq!(browser.opened(), 1);
        assert_eq!(*browser.outcomes.lock().unwrap(), vec![Ok(true)]);
    }
    // The same data dir and keychain, a new app, and no browser to open.
    let browser = StubBrowser::new(&rt, tb.browser().unwrap(), "nobody", "nothing");
    let mut app = open_with(dir.path(), choice(), None, Some(browser.clone()));
    app.wait_for("the restored home screen", |d| {
        has_node(d, Role::Button, |n| n == "Add")
    });
    assert!(app.ready());
    assert_eq!(app.user_id(), "@mia:synapse.test");
    assert_eq!(browser.opened(), 0);
    // Creating a space needs the server to accept the restored tokens.
    app.click("Add");
    app.click("Create space");
    app.type_into("Space name", "After Restart");
    app.click("Create");
    // A new space is listed under the homeserver. Pinned, it has its entry in the sidebar.
    app.wait_for_button("Pin to sidebar");
    app.click("Pin to sidebar");
    app.wait_for_button("After Restart");
    assert_eq!(browser.opened(), 0);
    drop(app);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(
    mas_oauth_login_through_the_ui_restores_without_a_browser,
    needs = [Capability::OAuth]
);

fn sso_through_synapse_and_dex_reaches_the_home_screen(_server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt.block_on(Testbed::start(Stack::SynapseSso)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let browser = StubBrowser::new(
        &rt,
        tb.browser().unwrap().with_provider("Dex"),
        DEX_EMAIL,
        DEX_PASSWORD,
    );
    let mut app = open_with(dir.path(), memory_store(), None, Some(browser.clone()));
    app.pick_server(tb.homeserver_url().as_str());
    app.click("Continue with Dex");
    app.wait_for("the home screen", |d| {
        has_node(d, Role::Button, |n| n == "Add")
    });
    assert!(app.ready());
    assert_eq!(browser.opened(), 1);
    assert_eq!(*browser.outcomes.lock().unwrap(), vec![Ok(true)]);
    drop(app);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(
    sso_through_synapse_and_dex_reaches_the_home_screen,
    needs = [Capability::SynapseSso]
);

/// On an invite-only server, Create account asks for the invite code. A wrong code is
/// refused on the form, and the right one creates the account and opens the home screen.
fn an_invite_code_creates_an_account_through_the_ui(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::invite_server(server)))
        .unwrap();
    let code = rt.block_on(tb.registration_token()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut app = open(dir.path(), memory_store(), None);
    app.pick_server(tb.homeserver_url().as_str());
    app.click("Create account");
    app.wait_for("the registration form", |d| {
        has_node(d, Role::TextInput, |n| n == "Invite code")
    });
    app.type_into("Username", "ivy");
    app.type_into("Password", "pw-ivy-1");
    app.type_into("Confirm password", "pw-ivy-1");
    // Where the server has terms, the form shows them with a box to accept them.
    if has_node(&app.sim.tree(), Role::CheckBox, |n| {
        n == "I accept these terms"
    }) {
        app.click_role(Role::CheckBox, "I accept these terms");
    }
    app.type_into("Invite code", "not-a-code");
    app.click("Create account");
    app.wait_for("the refusal", |d| {
        has_text(d, "That invite code isn't valid.")
    });
    app.type_into("Invite code", &code);
    app.click("Create account");
    app.wait_for("the home screen", |d| {
        has_node(d, Role::Button, |n| n == "Add")
    });
    assert_eq!(app.user_id(), format!("@ivy:{}", tb.server_name()));
    drop(app);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(an_invite_code_creates_an_account_through_the_ui);
/// Alice's app talks to Synapse and bob's to Conduit, and they exchange a DM
/// through the UI. See the top comment: no `::synapse` and `::conduit`
/// variants, because it needs both servers.
#[test]
fn alice_on_synapse_and_bob_on_conduit_talk_through_the_ui() {
    let _serial = serial();
    let rt = runtime();
    let tb = rt.block_on(Testbed::start(Stack::Federation)).unwrap();
    let synapse = tb.homeserver(ServerKind::Synapse).unwrap();
    let conduit = tb.homeserver(ServerKind::Conduit).unwrap();
    rt.block_on(synapse.register_user("alice", "pw-alice-1"))
        .unwrap();
    rt.block_on(conduit.register_user("bob", "pw-bob-1"))
        .unwrap();
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = open(dir_a.path(), memory_store(), None);
    let mut bob = open(dir_b.path(), memory_store(), None);
    alice.submit_login(
        synapse.homeserver_url().as_str(),
        "alice",
        "pw-alice-1",
        "Sign in",
    );
    bob.submit_login(
        conduit.homeserver_url().as_str(),
        "bob",
        "pw-bob-1",
        "Sign in",
    );
    wait_both(
        &mut alice,
        &mut bob,
        "both signed in",
        |d| has_node(d, Role::Button, |n| n == "Add"),
        |d| has_node(d, Role::Button, |n| n == "Add"),
    );
    assert_eq!(bob.user_id(), "@bob:conduit.test");

    alice.click("Direct messages");
    alice.click("New message");
    alice.type_into(&en("create.dm.user"), "@bob:conduit.test");
    alice.click("Start");
    alice.wait_for("the new room's composer", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == "Message")
    });

    // Bob accepts from his DM list.
    bob.click("Direct messages");
    bob.wait_for("alice's invite", |d| mentions(d, "Invited by"));
    bob.click("Accept");
    bob.wait_for("the DM in bob's list", |d| {
        has_node(d, Role::Button, |n| {
            n != "Direct messages" && n.contains("alice")
        }) && !mentions(d, "Invited by")
    });
    let row = {
        let mut name = None;
        walk(&bob.sim.tree(), |n| {
            if n.role == Role::Button.label()
                && let Some(label) = n.name.as_deref()
                && label != "Direct messages"
                && label.contains("alice")
            {
                name = Some(label.to_owned());
            }
        });
        name.expect("a DM row for alice")
    };
    bob.click(&row);
    // The DM is encrypted on both sides: alice created it that way and bob
    // joined an encrypted room.
    wait_both(
        &mut alice,
        &mut bob,
        "both headers say Encrypted",
        |d| has_text(d, "Encrypted"),
        |d| has_text(d, "Encrypted"),
    );
    // Alice writes once bob is in, so the message reaches his open timeline.
    alice.send_from_composer("hello from synapse");
    wait_both(
        &mut alice,
        &mut bob,
        "bob reads alice's message",
        |d| has_text(d, "hello from synapse") && !has_text(d, "Sending"),
        |d| has_text(d, "hello from synapse"),
    );

    bob.send_from_composer("hello from conduit");
    wait_both(
        &mut alice,
        &mut bob,
        "alice reads bob's message",
        |d| has_text(d, "hello from conduit"),
        |d| has_text(d, "hello from conduit") && !has_text(d, "Sending"),
    );
    // Messages in an encrypted room keep the room's Encrypted marker on
    // both sides after the exchange.
    assert!(has_text(&alice.sim.tree(), "Encrypted"));
    assert!(has_text(&bob.sim.tree(), "Encrypted"));
    drop(alice);
    drop(bob);
    rt.block_on(tb.shutdown()).unwrap();
}

// ---- extensions ----

/// The example extension in `crates/gacast-e2e/extensions/<dir>`, as the path a user types.
fn extension_dir(dir: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("extensions")
        .join(dir)
        .to_string_lossy()
        .into_owned()
}

fn count_text(dump: &A11yTreeDump, text: &str) -> usize {
    let mut count = 0;
    walk(dump, |n| {
        count += usize::from(n.name.as_deref() == Some(text) || n.value.as_deref() == Some(text));
    });
    count
}

impl Session {
    fn click_role(&mut self, role: Role, name: &str) {
        self.sim
            .click(role, Some(name))
            .unwrap_or_else(|e| panic!("click {name:?}: {e}\n{}", dump_text(&self.sim.tree())));
        self.settle();
    }

    /// Settings, Extensions: types the folder, clicks Add extension and waits for the card.
    fn add_extension(&mut self, dir: &str, name: &str) {
        self.open_settings("Extensions");
        self.type_into("Extension folder", &extension_dir(dir));
        self.click("Add extension");
        self.wait_for(&format!("the {name} card"), |d| {
            has_node(d, Role::Button, |n| n == format!("Remove {name}"))
        });
    }

    /// Turns the extension on. Without its grants it stops at load (its first call needs a
    /// table that does not exist yet), which is what the grants then fix.
    fn enable_extension(&mut self, name: &str) {
        self.click_role(Role::Switch, &format!("Enable {name}"));
        self.wait_state(&format!("{name} enabled"), |s| {
            s.extensions.iter().any(|e| e.name == name && e.enabled)
        });
    }

    /// Waits until the extension's VM reports that it runs.
    fn wait_running(&mut self, name: &str) {
        self.wait_state(&format!("{name} running"), |s| {
            s.extensions
                .iter()
                .any(|e| e.name == name && e.status == gacast_core::ExtStatus::Running)
        });
    }

    /// Grants a capability that has no rooms: its Grant button, then the confirmation.
    fn grant_capability(&mut self, name: &str, capability: &str) {
        self.click(&format!("Grant {capability} to {name}"));
        assert!(
            has_dialog(&self.sim.tree(), "Allow access?"),
            "granting must ask first"
        );
        self.click("Allow");
    }

    /// Opens the room picker of a room-scoped capability and chooses the room whose name contains
    /// `room`, then confirms. Needs the room to be joined.
    fn grant_room(&mut self, name: &str, capability: &str, room: &str) {
        self.click(&format!("Choose rooms for {name} ({capability})"));
        self.wait_for("the room picker", |d| has_dialog(d, "Choose rooms"));
        let pick = self.room_row(room);
        self.click_role(Role::Button, &pick);
        assert!(
            has_dialog(&self.sim.tree(), "Allow access?"),
            "choosing a room must ask first"
        );
        self.click("Allow");
        self.click("Done");
    }

    fn revoke_room(&mut self, name: &str, capability: &str, room: &str) {
        self.click(&format!("Choose rooms for {name} ({capability})"));
        self.wait_for("the room picker", |d| has_dialog(d, "Choose rooms"));
        let pick = self.room_row(room);
        // Choosing an allowed room takes the permission back with no question.
        self.click_role(Role::Button, &pick);
        assert!(!has_dialog(&self.sim.tree(), "Allow access?"));
        self.click("Done");
    }

    fn room_row(&mut self, room: &str) -> String {
        self.wait_for(&format!("a room {room:?} in the picker"), |d| {
            has_node(d, Role::Button, |n| n.contains(room))
        });
        self.sim
            .names(Role::Button)
            .into_iter()
            .find(|n| n.contains(room))
            .expect("the room is listed")
    }
}

/// Registers alice and bob, signs both in, and has alice start a DM that bob accepts and opens.
/// Alice is left on her DM, bob on his.
fn alice_and_bob_in_a_dm(
    rt: &tokio::runtime::Runtime,
    tb: &Testbed,
    server: ServerKind,
    dirs: &(tempfile::TempDir, tempfile::TempDir),
) -> (Session, Session) {
    alice_and_bob_in_a_dm_with(rt, tb, server, dirs, None, None)
}

/// Like `alice_and_bob_in_a_dm`, with each person's audio devices replaced when given.
fn alice_and_bob_in_a_dm_with(
    rt: &tokio::runtime::Runtime,
    tb: &Testbed,
    server: ServerKind,
    dirs: &(tempfile::TempDir, tempfile::TempDir),
    audio: Option<(Arc<dyn AudioBackend>, Arc<dyn AudioBackend>)>,
    video: Option<(Arc<dyn VideoBackend>, Arc<dyn VideoBackend>)>,
) -> (Session, Session) {
    for (user, pw) in [("alice", "pw-alice-1"), ("bob", "pw-bob-1")] {
        rt.block_on(tb.homeserver(server).unwrap().register_user(user, pw))
            .unwrap();
    }
    let (audio_a, audio_b) = audio.unzip();
    let (video_a, video_b) = video.unzip();
    let (mut alice, mut bob) = (
        open_full(dirs.0.path(), memory_store(), None, None, audio_a, video_a),
        open_full(dirs.1.path(), memory_store(), None, None, audio_b, video_b),
    );
    let url = tb.homeserver_url();
    alice.submit_login(url.as_str(), "alice", "pw-alice-1", "Sign in");
    bob.submit_login(url.as_str(), "bob", "pw-bob-1", "Sign in");
    wait_both(
        &mut alice,
        &mut bob,
        "both signed in",
        |d| has_node(d, Role::Button, |n| n == "Add"),
        |d| has_node(d, Role::Button, |n| n == "Add"),
    );
    let signed_in = Instant::now();
    let bob_id = bob.user_id();
    alice.click("Direct messages");
    alice.click("New message");
    alice.type_into("Name or user ID", &bob_id);
    alice.click("Start");
    alice.wait_for("the new room's composer", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == "Message")
    });
    bob.click("Direct messages");
    bob.wait_for("alice's invite", |d| mentions(d, "Invited by"));
    bob.click("Accept");
    bob.wait_for("the DM in bob's list", |d| {
        has_node(d, Role::Button, |n| {
            n != "Direct messages" && n.contains("alice")
        }) && !mentions(d, "Invited by")
    });
    let row = bob
        .sim
        .names(Role::Button)
        .into_iter()
        .find(|n| n != "Direct messages" && n.contains("alice"))
        .expect("a DM row for alice");
    bob.click(&row);
    bob.wait_for("bob's composer", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == "Message")
    });
    // Each message watcher started at sign-in and counts only what was sent after its start,
    // read from the server's Date header and rounded up to the end of that second. A message
    // sent within that second reaches neither extensions nor notifications, so the helper
    // returns only once that second has passed for both.
    while signed_in.elapsed() < Duration::from_millis(1100) {
        alice.step();
        bob.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    (alice, bob)
}

fn the_ping_extension_answers_in_a_granted_room_until_send_is_revoked(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = alice_and_bob_in_a_dm(&rt, &tb, server, &dirs);

    // Alice adds Ping, turns it on and lets it read and send in her DM with bob.
    alice.add_extension("ping", "Ping");
    alice.enable_extension("Ping");
    alice.grant_room("Ping", "messages.read", "bob");
    alice.grant_room("Ping", "messages.send", "bob");
    alice.wait_running("Ping");
    alice.wait_for("what Ping may do", |d| {
        count_nodes(d, Role::Button, |n| n.starts_with("Choose rooms for")) == 2
            && !mentions(d, "Not allowed in any room")
    });

    // Bob pings. The reply comes from alice.
    bob.send_from_composer("!ping");
    wait_both(
        &mut alice,
        &mut bob,
        "bob reads pong",
        |_| true,
        |d| has_text(d, "pong"),
    );
    let pongs = count_text(&bob.sim.tree(), "pong");

    // Alice takes send back. The next ping gets no reply, and her Ping shows why.
    alice.revoke_room("Ping", "messages.send", "bob");
    alice.wait_state("send revoked", |s| {
        s.extensions.iter().all(|e| {
            e.capabilities
                .iter()
                .all(|g| g.capability != gacast_core::Capability::MessagesSend || !g.granted)
        })
    });
    bob.send_from_composer("!ping");
    wait_both(
        &mut alice,
        &mut bob,
        "Ping's error on alice's side",
        |d| mentions(d, "Last error:"),
        |_| true,
    );
    // A marker behind the second ping: once alice's timeline shows it, Ping has seen the ping
    // and had its chance to answer. Only then count the pongs bob sees.
    bob.send_from_composer("marker after the revoked ping");
    // Alice is on her Profile: back to the DM, where the timeline shows it.
    alice.click("Direct messages");
    let row = alice
        .sim
        .names(Role::Button)
        .into_iter()
        .find(|n| n != "Direct messages" && n.contains("bob"))
        .expect("a DM row for bob");
    alice.click(&row);
    wait_both(
        &mut alice,
        &mut bob,
        "the marker in both timelines",
        |d| has_text(d, "marker after the revoked ping"),
        |d| has_text(d, "marker after the revoked ping"),
    );
    bob.settle();
    assert_eq!(
        count_text(&bob.sim.tree(), "pong"),
        pongs,
        "no second pong without the send grant"
    );
    // Ping sends as alice, so a pong that was sent would show in her own timeline at once (local
    // echo), before the server round trip. It holds the one pong bob counted, and no more.
    let tree = alice.sim.tree();
    assert_eq!(
        count_text(&tree, "pong"),
        pongs,
        "no local echo of a second pong in alice's timeline:\n{}",
        dump_text(&tree)
    );
    drop(alice);
    drop(bob);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(the_ping_extension_answers_in_a_granted_room_until_send_is_revoked);

/// Whether the open timeline of `s` holds a message that says `text`.
fn timeline_says(s: &gacast_core::AppState, text: &str) -> bool {
    s.timeline
        .as_ref()
        .is_some_and(|(_, items)| items.iter().any(|i| i.body.text() == Some(text)))
}

/// Whether the open timeline of `s` holds a message that says `text` and the server took.
fn timeline_has_sent(s: &gacast_core::AppState, text: &str) -> bool {
    s.timeline.as_ref().is_some_and(|(_, items)| {
        items
            .iter()
            .any(|i| i.body.text() == Some(text) && i.event_id.is_some())
    })
}

/// Alice ignores bob from his person panel, through the dialog that says what it does. His
/// earlier message leaves her timeline and his next one never shows, while bob sees it.
fn ignoring_bob_from_his_panel_hides_his_next_message(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = alice_and_bob_in_a_dm(&rt, &tb, server, &dirs);
    let bob_id = bob.user_id();

    bob.send_from_composer("hello from bob");
    alice.wait_for("bob's message", |d| {
        has_node(d, Role::Button, |n| n.starts_with("Show bob")) && mentions(d, "hello from bob")
    });
    // Conduit adds a flourish to display names, so the names are matched by their start.
    alice.click_starting_with("Show bob");
    alice.wait_for("bob's person panel", |d| {
        has_node(d, Role::Group, |n| n == "User panel")
            && has_node(d, Role::Button, |n| n.starts_with("More actions for bob"))
    });
    // Ignore sits in the menu at the end of the Message line.
    alice.click_starting_with("More actions for bob");
    alice.wait_for("the Ignore item", |d| {
        has_node(d, Role::MenuItem, |n| n.starts_with("Ignore bob"))
    });
    let item = alice
        .sim
        .names(Role::MenuItem)
        .into_iter()
        .find(|n| n.starts_with("Ignore bob"))
        .expect("the Ignore item");
    alice.click_role(Role::MenuItem, &item);
    alice.wait_for("the Ignore dialog", |d| {
        has_node(d, Role::Dialog, |n| n.starts_with("Ignore bob"))
            && mentions(d, "You will no longer see messages or invites from bob")
    });
    alice.click("Ignore");
    alice.wait_for("the panel offers Unignore", |d| {
        has_node(d, Role::Button, |n| n.starts_with("Unignore bob"))
            && !has_node(d, Role::Dialog, |n| n.starts_with("Ignore bob"))
    });
    alice.wait_state("bob on the synced list, his old message gone", |s| {
        s.ignored_users.iter().any(|u| u.as_str() == bob_id) && !timeline_says(s, "hello from bob")
    });

    bob.send_from_composer("are you there");
    bob.wait_state("bob's own message is sent", |s| {
        timeline_has_sent(s, "are you there")
    });
    // Alice writes after it; once her message is back from the server, bob's went by too.
    alice.send_from_composer("still here");
    alice.wait_state("alice's message is sent", |s| {
        timeline_has_sent(s, "still here")
    });
    bob.wait_for("bob reads alice", |d| mentions(d, "still here"));
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        alice.step();
        assert!(
            !alice
                .handle
                .ui()
                .with_state(|s| timeline_says(s, "are you there")),
            "bob's message shows to alice, who ignores him"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(ignoring_bob_from_his_panel_hides_his_next_message);

fn the_panel_counter_keeps_its_count_across_an_app_restart(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user("carol", "pw-carol-1"),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(MemorySecretStore::default());
    let choice = || SecretStoreChoice::Fixed(store.clone());
    {
        let mut app = open(dir.path(), choice(), None);
        sign_in_as(
            &mut app,
            tb.homeserver_url().as_str(),
            "carol",
            "pw-carol-1",
        );
        app.add_extension("panel-counter", "Panel counter");
        app.enable_extension("Panel counter");
        app.grant_capability("Panel counter", "panel");
        app.grant_capability("Panel counter", "storage");
        app.wait_running("Panel counter");
        // The panel exists once the extension runs with the grants.
        app.wait_for_button("Open Panel counter panel");
        app.click("Open Panel counter panel");
        app.wait_for("the empty counter", |d| has_text(d, "Count: 0"));
        app.click("Add one");
        app.wait_for("one", |d| has_text(d, "Count: 1"));
        app.click("Add one");
        app.wait_for("two", |d| has_text(d, "Count: 2"));
    }
    // A new app on the same data dir: the extension starts by itself and remembers.
    let mut app = open(dir.path(), choice(), None);
    app.wait_for("sign-in from the cache", |d| {
        has_node(d, Role::Button, |n| n == "Profile")
    });
    app.open_settings("Extensions");
    app.wait_for_button("Open Panel counter panel");
    app.click("Open Panel counter panel");
    app.wait_for("the stored count", |d| has_text(d, "Count: 2"));
    drop(app);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(the_panel_counter_keeps_its_count_across_an_app_restart);

fn the_spin_extension_is_stopped_by_the_watchdog_and_the_app_stays_responsive(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = alice_and_bob_in_a_dm(&rt, &tb, server, &dirs);

    alice.add_extension("spin", "Spin");
    alice.enable_extension("Spin");
    alice.grant_room("Spin", "messages.read", "bob");
    alice.wait_running("Spin");

    // Any message in the room sends Spin into its loop.
    bob.send_from_composer("hello alice");
    wait_both(
        &mut alice,
        &mut bob,
        "the watchdog stops Spin",
        |d| mentions(d, "Stopped: took longer than 100 ms"),
        |_| true,
    );
    assert!(has_node(&alice.sim.tree(), Role::Button, |n| n == "Restart Spin"));

    // The app answers right away: a click elsewhere takes effect within the frame budget.
    let before = Instant::now();
    alice.click("Direct messages");
    alice.wait_for("the DM list", |d| !mentions(d, "Stopped: took longer"));
    assert!(
        before.elapsed() < Duration::from_secs(5),
        "the UI took {:?} to answer after Spin was stopped",
        before.elapsed()
    );
    assert!(
        alice
            .handle
            .ui()
            .with_state(|s| s.selection == gacast_core::Selection::Dms)
    );
    drop(alice);
    drop(bob);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(
    the_spin_extension_is_stopped_by_the_watchdog_and_the_app_stays_responsive
);

// ---- calls ----

/// A tone for the microphone and a recording for the speakers.
struct Synthetic {
    hz: f32,
    heard: gacast_media::RecordingSink,
}

impl AudioBackend for Synthetic {
    fn inputs(&self) -> Vec<String> {
        vec![]
    }

    fn outputs(&self) -> Vec<String> {
        vec![]
    }

    fn source(&self, _device: Option<&str>) -> Result<Box<dyn gacast_media::AudioSource>, String> {
        Ok(Box::new(gacast_media::ToneSource::new(self.hz)))
    }

    fn sink(&self, _device: Option<&str>) -> Result<Box<dyn gacast_media::AudioSink>, String> {
        Ok(Box::new(self.heard.clone()))
    }
}

impl Session {
    /// Goes to the DM list and opens the room whose row name contains `peer`.
    fn open_dm_with(&mut self, peer: &str) {
        self.click("Direct messages");
        self.wait_for(&format!("a DM row for {peer}"), |d| {
            has_node(d, Role::Button, |n| {
                n != "Direct messages" && n.contains(peer)
            })
        });
        let row = self
            .sim
            .names(Role::Button)
            .into_iter()
            .find(|n| n != "Direct messages" && n.contains(peer))
            .expect("the DM row is there");
        self.click(&row);
        self.wait_for("the composer", |d| {
            has_node(d, Role::MultilineTextInput, |n| n == "Message")
        });
    }

    /// Settings, Audio and calls: types the call server and saves it.
    fn set_call_server(&mut self, url: &str) {
        self.open_settings("Audio and calls");
        self.type_into("Call server", url);
        self.click("Save call server");
        self.wait_state("the call server is kept", |s| {
            s.call_server.as_deref() == Some(url)
        });
    }

    /// The text items of the panel of an extension, if it has one.
    fn panel_texts(&self, extension: &str) -> Vec<String> {
        self.handle.ui().with_state(|s| {
            s.panels
                .iter()
                .find(|p| p.extension == extension)
                .map(|p| {
                    p.items
                        .iter()
                        .filter_map(|i| match i {
                            gacast_core::PanelItem::Text(t) => Some(t.clone()),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
    }

    fn wait_panel(&mut self, extension: &str, what: &str, line: &str) {
        let (extension, line) = (extension.to_owned(), line.to_owned());
        let start = Instant::now();
        loop {
            self.step();
            if self.panel_texts(&extension).contains(&line) {
                return;
            }
            assert!(
                start.elapsed() < TIMEOUT,
                "timeout waiting for {what}; the panel says {:?}",
                self.panel_texts(&extension)
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Alice and bob join the call of their DM through the UI, with synthetic audio. Each sees the
/// other in the participant list and bob hears alice's tone. Alice mutes and bob hears silence.
/// Alice leaves and bob's list drops her. Alice's `calls.read` extension sees the members change.
fn alice_and_bob_call_through_the_ui_and_a_calls_read_extension_watches(server: ServerKind) {
    const WATCH: &str = "org.gacast.call-watch";
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::rtc_server(server)))
        .unwrap();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (alice_heard, bob_heard) = (
        gacast_media::RecordingSink::new(),
        gacast_media::RecordingSink::new(),
    );
    let audio: (Arc<dyn AudioBackend>, Arc<dyn AudioBackend>) = (
        Arc::new(Synthetic {
            hz: 440.0,
            heard: alice_heard.clone(),
        }),
        Arc::new(Synthetic {
            hz: 880.0,
            heard: bob_heard.clone(),
        }),
    );
    let (mut alice, mut bob) =
        alice_and_bob_in_a_dm_with(&rt, &tb, server, &dirs, Some(audio), None);
    let (alice_id, bob_id) = (alice.user_id(), bob.user_id());

    // Both name the testbed's call server in Profile, Audio and calls.
    let call_server = tb.rtc().unwrap().jwt_url.to_string();
    alice.set_call_server(&call_server);
    bob.set_call_server(&call_server);

    // Alice adds Call watch and lets it see the calls of her DM with bob.
    alice.add_extension("call-watch", "Call watch");
    alice.enable_extension("Call watch");
    alice.grant_room("Call watch", "calls.read", "bob");
    alice.grant_capability("Call watch", "panel");
    alice.wait_running("Call watch");
    alice.wait_panel(WATCH, "the empty call", "Members: 0");

    // Both go back to the DM, where the header offers the call.
    alice.open_dm_with("bob");
    bob.open_dm_with("alice");
    for p in [&mut alice, &mut bob] {
        p.wait_for("Join call enabled", |d| {
            has_node(d, Role::Button, |n| n == "Join call")
        });
    }
    alice.click("Join call");
    // The call bar shows in the same frame.
    assert!(
        has_node(&alice.sim.tree(), Role::Button, |n| n == "Leave call"),
        "no call bar after Join call"
    );
    wait_both(
        &mut alice,
        &mut bob,
        "the call shows on bob's header",
        |_| true,
        |d| has_node(d, Role::Button, |n| n == "Join call (1)"),
    );
    bob.click("Join call (1)");

    // Each sees the other in the participant list, with one lock for the whole call beside the header's.
    let both_listed = |p: &Session, other: &str| {
        p.handle.ui().with_state(|s| {
            s.active_call.as_ref().is_some_and(|c| {
                c.state == gacast_core::CallPhase::Connected
                    && c.participants.len() == 2
                    && c.participants.iter().any(|x| x.user.as_str() == other)
            })
        })
    };
    let start = Instant::now();
    loop {
        alice.step();
        bob.step();
        if both_listed(&alice, &bob_id) && both_listed(&bob, &alice_id) {
            break;
        }
        assert!(
            start.elapsed() < TIMEOUT,
            "timeout waiting for both to see each other\nalice:\n{}\nbob:\n{}",
            dump_text(&alice.sim.tree()),
            dump_text(&bob.sim.tree())
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let listed = |d: &A11yTreeDump| {
        has_text(d, "Call participants")
            && count_text(d, "Encrypted") == 2
            && count_text(d, "Not encrypted") == 0
    };
    wait_both(
        &mut alice,
        &mut bob,
        "the participant lists",
        listed,
        listed,
    );

    // Bob hears alice's tone, and alice hears bob's.
    let start = Instant::now();
    while !(bob_heard.hears(440.0) && alice_heard.hears(880.0)) {
        alice.step();
        bob.step();
        assert!(
            start.elapsed() < TIMEOUT,
            "the tones never arrived: bob hears 440: {}, alice hears 880: {}",
            bob_heard.hears(440.0),
            alice_heard.hears(880.0)
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    // Alice mutes: her button flips, bob's list marks her, and bob's sink goes quiet.
    alice.click("Mute");
    assert!(has_node(&alice.sim.tree(), Role::Button, |n| n == "Unmute"));
    wait_both(
        &mut alice,
        &mut bob,
        "alice marked muted on both sides",
        // Alice's own controls also say Muted under her Unmute button.
        |d| count_text(d, "Muted") == 2,
        |d| count_text(d, "Muted") == 1,
    );
    let start = Instant::now();
    while !bob_heard.silent_for(500) {
        alice.step();
        bob.step();
        assert!(
            start.elapsed() < TIMEOUT,
            "bob still hears alice after she muted"
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    // Alice's Call watch saw both members arrive.
    alice.wait_panel(WATCH, "two members", "Members: 2");
    alice.wait_panel(WATCH, "two active", "Active: 2");
    assert!(
        alice
            .panel_texts(WATCH)
            .iter()
            .any(|t| t.contains(&bob_id) && t.contains(&alice_id)),
        "{:?}",
        alice.panel_texts(WATCH)
    );

    // Alice leaves: her bar goes at once, and bob's list drops her.
    alice.click("Leave call");
    assert!(!has_node(&alice.sim.tree(), Role::Button, |n| n == "Leave call"));
    wait_both(
        &mut alice,
        &mut bob,
        "bob's list has only bob",
        |_| true,
        |d| count_text(d, "Encrypted") == 2 && count_text(d, "Muted") == 0,
    );
    bob.wait_state("bob alone in the call", |s| {
        s.active_call
            .as_ref()
            .is_some_and(|c| c.participants.len() == 1)
    });
    // The extension saw the change: only bob is left.
    alice.wait_panel(WATCH, "one member", "Members: 1");
    alice.wait_panel(WATCH, "bob alone", &format!("Who: {bob_id}"));

    bob.click("Leave call");
    alice.wait_panel(WATCH, "the call is over", "Members: 0");
    drop(alice);
    drop(bob);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(
    alice_and_bob_call_through_the_ui_and_a_calls_read_extension_watches
);

/// What alice's synthetic microphone plays.
const MODE_NOISE: u8 = 0;
const MODE_SPEECH: u8 = 1;

/// Pink noise alone, or speech in the same noise, depending on `mode`. Both loops are as long as
/// the utterance, so a window of that length holds the same material wherever it starts.
struct NoisyMic {
    mode: Arc<std::sync::atomic::AtomicU8>,
    noise: Arc<Vec<i16>>,
    speech: Arc<Vec<i16>>,
    pos: usize,
}

impl gacast_media::AudioSource for NoisyMic {
    fn read(&mut self, frame: &mut [i16]) {
        let src = if self.mode.load(std::sync::atomic::Ordering::Relaxed) == MODE_SPEECH {
            &self.speech
        } else {
            &self.noise
        };
        for s in frame.iter_mut() {
            *s = src[self.pos % src.len()];
            self.pos += 1;
        }
    }
}

struct NoisyBackend {
    mode: Arc<std::sync::atomic::AtomicU8>,
    noise: Arc<Vec<i16>>,
    speech: Arc<Vec<i16>>,
    heard: gacast_media::RecordingSink,
}

impl AudioBackend for NoisyBackend {
    fn inputs(&self) -> Vec<String> {
        vec![]
    }

    fn outputs(&self) -> Vec<String> {
        vec![]
    }

    fn source(&self, _device: Option<&str>) -> Result<Box<dyn gacast_media::AudioSource>, String> {
        Ok(Box::new(NoisyMic {
            mode: self.mode.clone(),
            noise: self.noise.clone(),
            speech: self.speech.clone(),
            pos: 0,
        }))
    }

    fn sink(&self, _device: Option<&str>) -> Result<Box<dyn gacast_media::AudioSink>, String> {
        Ok(Box::new(self.heard.clone()))
    }
}

/// Steps both apps for `time`.
fn pump(alice: &mut Session, bob: &mut Session, time: Duration) {
    let start = Instant::now();
    while start.elapsed() < time {
        alice.step();
        bob.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `20 log10(a / b)`.
fn db_between(a: f32, b: f32) -> f32 {
    20.0 * (a.max(1e-9) / b.max(1e-9)).log10()
}

fn alice_speaks_in_noise_and_bob_hears_less_of_it_with_suppression(server: ServerKind) {
    use std::sync::atomic::Ordering;
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::rtc_server(server)))
        .unwrap();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());

    // The utterance at 48 kHz at -15 dBFS, in pink noise at -28 dBFS: 13 dB SNR. At 5 dB SNR
    // GTCRN takes about 9 dB off the speech too (measured, gain control off), which is the
    // model's limit and not the chain's, so the speech check uses an SNR where it holds.
    let (wav, rate) = gacast_denoise::signal::read_wav(include_bytes!(
        "../../gacast-denoise/testdata/speech.wav"
    ))
    .unwrap();
    assert_eq!(rate, 16_000);
    let speech = gacast_denoise::signal::upsample_16k_to_48k(&wav);
    let level = |x: &[f32], to: f32| -> Vec<f32> {
        let g = to / gacast_denoise::signal::rms(x);
        x.iter().map(|v| v * g).collect()
    };
    let noise = level(&gacast_denoise::signal::pink_noise(speech.len(), 7), 0.04);
    let speech = level(&speech, 0.178);
    let to_i16 = |x: &[f32]| -> Vec<i16> { x.iter().map(|v| (v * 32767.0) as i16).collect() };
    let mixed: Vec<f32> = speech.iter().zip(&noise).map(|(s, n)| s + n).collect();
    let window_ms = (speech.len() * 1000 / 48_000) as u64;
    let (noise, mixed) = (Arc::new(to_i16(&noise)), Arc::new(to_i16(&mixed)));

    let mode = Arc::new(std::sync::atomic::AtomicU8::new(MODE_NOISE));
    let (alice_heard, bob_heard) = (
        gacast_media::RecordingSink::new(),
        gacast_media::RecordingSink::new(),
    );
    let audio: (Arc<dyn AudioBackend>, Arc<dyn AudioBackend>) = (
        Arc::new(NoisyBackend {
            mode: mode.clone(),
            noise,
            speech: mixed,
            heard: alice_heard,
        }),
        Arc::new(Synthetic {
            hz: 880.0,
            heard: bob_heard.clone(),
        }),
    );
    let (mut alice, mut bob) =
        alice_and_bob_in_a_dm_with(&rt, &tb, server, &dirs, Some(audio), None);
    let call_server = tb.rtc().unwrap().jwt_url.to_string();
    alice.set_call_server(&call_server);
    bob.set_call_server(&call_server);
    // Profile says what runs the noise suppression, once it was probed.
    alice.wait_state("the denoise backend", |s| s.audio.denoise_backend.is_some());
    assert!(alice.handle.ui().with_state(|s| s.audio.noise_suppression));

    alice.open_dm_with("bob");
    bob.open_dm_with("alice");
    alice.wait_for("Join call enabled", |d| {
        has_node(d, Role::Button, |n| n == "Join call")
    });
    alice.click("Join call");
    wait_both(
        &mut alice,
        &mut bob,
        "the call shows on bob's header",
        |_| true,
        |d| has_node(d, Role::Button, |n| n == "Join call (1)"),
    );
    bob.click("Join call (1)");
    let connected = |p: &Session| {
        p.handle.ui().with_state(|s| {
            s.active_call.as_ref().is_some_and(|c| {
                c.state == gacast_core::CallPhase::Connected && c.participants.len() == 2
            })
        })
    };
    let start = Instant::now();
    while !(connected(&alice) && connected(&bob)) {
        alice.step();
        bob.step();
        assert!(start.elapsed() < TIMEOUT, "the call never connected");
        std::thread::sleep(Duration::from_millis(20));
    }

    // What bob's speakers play over one utterance length, in a mode, after a settling time.
    let measure = |alice: &mut Session, bob: &mut Session, m: u8| -> f32 {
        mode.store(m, Ordering::Relaxed);
        pump(alice, bob, Duration::from_millis(2500));
        bob_heard.clear();
        let start = Instant::now();
        while bob_heard.total_samples() < 48 * (window_ms + 200) {
            alice.step();
            bob.step();
            assert!(start.elapsed() < TIMEOUT, "bob's speakers got no audio");
            std::thread::sleep(Duration::from_millis(20));
        }
        bob_heard.rms_last(window_ms)
    };
    // The model loads in the background when the call starts. Give it time before judging.
    pump(&mut alice, &mut bob, Duration::from_secs(3));

    // Flips one of the switches in Profile, in the call, and checks the state followed.
    let flip = |alice: &mut Session,
                name: &str,
                on: bool,
                read: fn(&gacast_core::AudioSettings) -> bool| {
        alice.open_settings("Audio and calls");
        alice
            .sim
            .click(Role::Switch, Some(name))
            .unwrap_or_else(|e| panic!("{e}\n{}", dump_text(&alice.sim.tree())));
        alice.settle();
        assert_eq!(alice.handle.ui().with_state(|s| read(&s.audio)), on);
    };
    // Gain control would pull speech and noise windows to the same level whatever the
    // suppressor did, so the comparison runs with it off.
    flip(&mut alice, "Gain control", false, |a| a.gain_control);
    let noise_on = measure(&mut alice, &mut bob, MODE_NOISE);
    let speech_on = measure(&mut alice, &mut bob, MODE_SPEECH);

    // Alice turns suppression off in Profile, in the call.
    flip(&mut alice, "Noise suppression", false, |a| {
        a.noise_suppression
    });
    let noise_off = measure(&mut alice, &mut bob, MODE_NOISE);
    let speech_off = measure(&mut alice, &mut bob, MODE_SPEECH);
    // And on again: live, in the same call.
    flip(&mut alice, "Noise suppression", true, |a| {
        a.noise_suppression
    });
    let noise_on_again = measure(&mut alice, &mut bob, MODE_NOISE);
    let speech_on_again = measure(&mut alice, &mut bob, MODE_SPEECH);

    let (db_noise, db_speech) = (
        db_between(noise_on, noise_off),
        db_between(speech_on, speech_off),
    );
    println!(
        "bob hears, rms: noise {noise_off:.4} off, {noise_on:.4} on, {noise_on_again:.4} on again; \
         speech {speech_off:.4} off, {speech_on:.4} on ({db_noise:.1} dB, {db_speech:.1} dB)"
    );
    assert!(
        db_noise <= -10.0,
        "noise only: suppression gave {db_noise:.1} dB, want at most -10"
    );
    assert!(
        db_speech.abs() <= 6.0,
        "speech: suppression changed the level by {db_speech:.1} dB, want within 6"
    );
    assert!(
        db_between(noise_on_again, noise_off) <= -10.0,
        "switching back on during the call did not take effect"
    );
    assert!(
        db_between(speech_on_again, speech_off).abs() <= 6.0,
        "speech after switching back on changed by {:.1} dB, want within 6",
        db_between(speech_on_again, speech_off)
    );

    alice.click("Leave call");
    bob.click("Leave call");
    drop(alice);
    drop(bob);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_speaks_in_noise_and_bob_hears_less_of_it_with_suppression);

// ---- video ----

/// Where a UI drew the image named `name`: its size and RGBA pixels, read from the scene's
/// image atlas. `None` when there is no such image or it drew nothing yet.
fn image_pixels(session: &Session, name: &str) -> Option<(u32, u32, Vec<u8>)> {
    let scene = session.sim.app().scene();
    let id = session.sim.find(Role::Image, Some(name)).ok()?;
    let quad = scene.paint(id)?.primitives.iter().find_map(|p| match p {
        schnellui::scene::Primitive::ImageQuad { atlas_uv, .. } => Some(*atlas_uv),
        _ => None,
    })?;
    let atlas = scene.images();
    let (x, y, w, h) = (
        quad.x as usize,
        quad.y as usize,
        quad.width as usize,
        quad.height as usize,
    );
    let stride = atlas.width() as usize * 4;
    let mut out = Vec::with_capacity(w * h * 4);
    for row in y..y + h {
        let from = row * stride + x * 4;
        out.extend_from_slice(atlas.pixels().get(from..from + w * 4)?);
    }
    Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?, out))
}

/// The colour most pixels of an RGBA picture have, as RGB.
fn dominant(pixels: &[u8]) -> [u8; 3] {
    let mut counts = std::collections::HashMap::new();
    for px in pixels.chunks_exact(4) {
        // Video is lossy: group by the top bits of each channel.
        *counts
            .entry([px[0] >> 5, px[1] >> 5, px[2] >> 5])
            .or_insert(0usize) += 1;
    }
    let best = counts
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .map(|(c, _)| c)
        .unwrap_or_default();
    best.map(|c| (c << 5) | 0x10)
}

fn is_red(rgb: [u8; 3]) -> bool {
    rgb[0] > 180 && rgb[1] < 70 && rgb[2] < 70
}

fn is_blue(rgb: [u8; 3]) -> bool {
    rgb[2] > 180 && rgb[0] < 70 && rgb[1] < 70
}

/// The names of the images whose name ends with `suffix` and mentions `who`.
fn tiles(dump: &A11yTreeDump, who: &str, suffix: &str) -> Vec<String> {
    let mut out = Vec::new();
    walk(dump, |n| {
        if n.role == Role::Image.label()
            && let Some(name) = &n.name
            && name.ends_with(suffix)
            && name.contains(who)
        {
            out.push(name.clone());
        }
    });
    out
}

impl Session {
    /// The pixels of the one tile of `who` that ends with `suffix`, if it drew yet.
    fn tile_colour(&self, who: &str, suffix: &str) -> Option<[u8; 3]> {
        let names = tiles(&self.sim.tree(), who, suffix);
        let (_, _, pixels) = image_pixels(self, names.first()?)?;
        Some(dominant(&pixels))
    }
}

/// Alice shares a red synthetic camera and a blue synthetic screen in a DM call. Bob's UI shows
/// "<alice>'s camera" with red pixels and "<alice>'s screen" with blue ones, and the screen
/// tile goes when she stops sharing.
fn alice_shares_her_camera_and_screen_with_bob_through_the_ui(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::rtc_server(server)))
        .unwrap();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let synthetic = |camera, screen| -> Arc<dyn VideoBackend> {
        Arc::new(PlatformVideo::new(
            SyntheticCamera::new(camera),
            SyntheticScreen::new(screen),
        ))
    };
    let (mut alice, mut bob) = alice_and_bob_in_a_dm_with(
        &rt,
        &tb,
        server,
        &dirs,
        None,
        Some((synthetic(RED, BLUE), synthetic(GREY, GREY))),
    );
    let (alice_id, bob_id) = (alice.user_id(), bob.user_id());
    let call_server = tb.rtc().unwrap().jwt_url.to_string();
    alice.set_call_server(&call_server);
    bob.set_call_server(&call_server);
    alice.open_dm_with("bob");
    bob.open_dm_with("alice");
    for p in [&mut alice, &mut bob] {
        p.wait_for("Join call enabled", |d| {
            has_node(d, Role::Button, |n| n == "Join call")
        });
    }
    alice.click("Join call");
    wait_both(
        &mut alice,
        &mut bob,
        "the call shows on bob's header",
        |_| true,
        |d| has_node(d, Role::Button, |n| n == "Join call (1)"),
    );
    bob.click("Join call (1)");
    let both_listed = |p: &Session, other: &str| {
        p.handle.ui().with_state(|s| {
            s.active_call.as_ref().is_some_and(|c| {
                c.state == gacast_core::CallPhase::Connected
                    && c.participants.iter().any(|x| x.user.as_str() == other)
            })
        })
    };
    let start = Instant::now();
    while !(both_listed(&alice, &bob_id) && both_listed(&bob, &alice_id)) {
        alice.step();
        bob.step();
        assert!(start.elapsed() < TIMEOUT, "the call never connected");
        std::thread::sleep(Duration::from_millis(20));
    }
    // The tiles are named after the person: the display name, else the user id.
    let alice_name = alice_id
        .trim_start_matches('@')
        .split(':')
        .next()
        .unwrap()
        .to_owned();

    // No video yet: bob sees no tile.
    assert!(tiles(&bob.sim.tree(), &alice_name, "'s camera").is_empty());

    // Alice turns her camera on: her button flips, her own preview shows red, bob's tile is red.
    alice.click("Turn camera on");
    assert!(has_node(&alice.sim.tree(), Role::Button, |n| n == "Turn camera off"));
    let start = Instant::now();
    loop {
        alice.step();
        bob.step();
        let own = image_pixels(&alice, "Your camera").map(|(_, _, p)| dominant(&p));
        let seen = bob.tile_colour(&alice_name, "'s camera");
        if own.is_some_and(is_red) && seen.is_some_and(is_red) {
            break;
        }
        assert!(
            start.elapsed() < TIMEOUT,
            "the camera never showed red: alice's preview {own:?}, bob's tile {seen:?}\nbob:\n{}",
            dump_text(&bob.sim.tree())
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    // Alice shares a screen. The synthetic OS has no picker of its own to show.
    alice.click("Share screen");
    assert!(
        !has_dialog(&alice.sim.tree(), "Choose what to share"),
        "gacast's picker opened on a platform with its own"
    );
    alice.wait_for("Stop sharing", |d| {
        has_node(d, Role::Button, |n| n == "Stop sharing")
    });
    let start = Instant::now();
    loop {
        alice.step();
        bob.step();
        let screen = bob.tile_colour(&alice_name, "'s screen");
        if screen.is_some_and(is_blue) {
            break;
        }
        assert!(
            start.elapsed() < TIMEOUT,
            "the screen never showed blue: {screen:?}\nbob:\n{}",
            dump_text(&bob.sim.tree())
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // The camera tile is still red beside it.
    assert!(
        bob.tile_colour(&alice_name, "'s camera")
            .is_some_and(is_red)
    );

    // Alice stops sharing: the screen tile goes, the camera tile stays.
    alice.click("Stop sharing");
    bob.wait_for("the screen tile gone", |d| {
        tiles(d, &alice_name, "'s screen").is_empty()
    });
    assert!(!tiles(&bob.sim.tree(), &alice_name, "'s camera").is_empty());
    alice.wait_for("Share screen again", |d| {
        has_node(d, Role::Button, |n| n == "Share screen")
    });

    // And the camera.
    alice.click("Turn camera off");
    bob.wait_for("the camera tile gone", |d| {
        tiles(d, &alice_name, "'s camera").is_empty()
    });

    alice.click("Leave call");
    bob.click("Leave call");
    drop(alice);
    drop(bob);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_shares_her_camera_and_screen_with_bob_through_the_ui);

/// Alice on Synapse and bob on Conduit call each other, each through the call server of their
/// own homeserver, as two people on two servers do. Each publishes on their own SFU and listens
/// on the other's, so each is on both SFUs: a publisher on one and a listener on the other.
/// Each still lists the other once, hears the other's tone and sees the other's camera, and the
/// call keeps running. Like the test above, it needs both servers and has no variants.
#[test]
fn alice_on_synapse_and_bob_on_conduit_call_through_their_own_call_servers() {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Stack::FederationSplitRtc))
        .unwrap();
    let synapse = tb.homeserver(ServerKind::Synapse).unwrap();
    let conduit = tb.homeserver(ServerKind::Conduit).unwrap();
    rt.block_on(synapse.register_user("alice", "pw-alice-1"))
        .unwrap();
    rt.block_on(conduit.register_user("bob", "pw-bob-1"))
        .unwrap();
    let (alice_heard, bob_heard) = (
        gacast_media::RecordingSink::new(),
        gacast_media::RecordingSink::new(),
    );
    let video = |camera| -> Arc<dyn VideoBackend> {
        Arc::new(PlatformVideo::new(
            SyntheticCamera::new(camera),
            SyntheticScreen::new(GREY),
        ))
    };
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = open_full(
        dir_a.path(),
        memory_store(),
        None,
        None,
        Some(Arc::new(Synthetic {
            hz: 440.0,
            heard: alice_heard.clone(),
        })),
        Some(video(RED)),
    );
    let mut bob = open_full(
        dir_b.path(),
        memory_store(),
        None,
        None,
        Some(Arc::new(Synthetic {
            hz: 880.0,
            heard: bob_heard.clone(),
        })),
        Some(video(BLUE)),
    );
    alice.submit_login(
        synapse.homeserver_url().as_str(),
        "alice",
        "pw-alice-1",
        "Sign in",
    );
    bob.submit_login(
        conduit.homeserver_url().as_str(),
        "bob",
        "pw-bob-1",
        "Sign in",
    );
    wait_both(
        &mut alice,
        &mut bob,
        "both signed in",
        |d| has_node(d, Role::Button, |n| n == "Add"),
        |d| has_node(d, Role::Button, |n| n == "Add"),
    );
    let (alice_id, bob_id) = (alice.user_id(), bob.user_id());
    alice.click("Direct messages");
    alice.click("New message");
    alice.type_into(&en("create.dm.user"), &bob_id);
    alice.click("Start");
    alice.wait_for("the new room's composer", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == "Message")
    });
    bob.click("Direct messages");
    bob.wait_for("alice's invite", |d| mentions(d, "Invited by"));
    bob.click("Accept");
    bob.wait_for("the DM in bob's list", |d| {
        has_node(d, Role::Button, |n| {
            n != "Direct messages" && n.contains("alice")
        }) && !mentions(d, "Invited by")
    });

    // Each names the call server of their own homeserver.
    let own_server = |kind| tb.rtc_of(kind).unwrap().jwt_url.to_string();
    assert_ne!(
        own_server(ServerKind::Synapse),
        own_server(ServerKind::Conduit)
    );
    alice.set_call_server(&own_server(ServerKind::Synapse));
    bob.set_call_server(&own_server(ServerKind::Conduit));
    alice.open_dm_with("bob");
    bob.open_dm_with("alice");
    for p in [&mut alice, &mut bob] {
        p.wait_for("Join call enabled", |d| {
            has_node(d, Role::Button, |n| n == "Join call")
        });
    }
    alice.click("Join call");
    wait_both(
        &mut alice,
        &mut bob,
        "the call shows on bob's header",
        |_| true,
        |d| has_node(d, Role::Button, |n| n == "Join call (1)"),
    );
    bob.click("Join call (1)");

    // Each lists the other once, though each is on both SFUs.
    let listed_once = |p: &Session, other: &str| {
        p.handle.ui().with_state(|s| {
            s.active_call.as_ref().is_some_and(|c| {
                c.state == gacast_core::CallPhase::Connected
                    && c.participants.len() == 2
                    && c.participants
                        .iter()
                        .filter(|x| x.user.as_str() == other)
                        .count()
                        == 1
            })
        })
    };
    let participants = |p: &Session| {
        p.handle
            .ui()
            .with_state(|s| s.active_call.as_ref().map(|c| c.participants.clone()))
    };
    let start = Instant::now();
    while !(listed_once(&alice, &bob_id) && listed_once(&bob, &alice_id)) {
        alice.step();
        bob.step();
        assert!(
            start.elapsed() < TIMEOUT,
            "the call never listed both once\nalice: {:#?}\nbob: {:#?}",
            participants(&alice),
            participants(&bob)
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    // Bob hears alice's tone over her SFU, and alice hears bob's over his.
    let start = Instant::now();
    while !(bob_heard.hears(440.0) && alice_heard.hears(880.0)) {
        alice.step();
        bob.step();
        assert!(
            start.elapsed() < TIMEOUT,
            "the tones never arrived: bob hears 440: {}, alice hears 880: {}",
            bob_heard.hears(440.0),
            alice_heard.hears(880.0)
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    // Both turn their cameras on, and each sees the other's.
    let name = |id: &str| {
        id.trim_start_matches('@')
            .split(':')
            .next()
            .unwrap()
            .to_owned()
    };
    let (alice_name, bob_name) = (name(&alice_id), name(&bob_id));
    alice.click("Turn camera on");
    bob.click("Turn camera on");
    let start = Instant::now();
    loop {
        alice.step();
        bob.step();
        let bob_sees = bob.tile_colour(&alice_name, "'s camera");
        let alice_sees = alice.tile_colour(&bob_name, "'s camera");
        if bob_sees.is_some_and(is_red) && alice_sees.is_some_and(is_blue) {
            break;
        }
        assert!(
            start.elapsed() < TIMEOUT,
            "the cameras never showed: bob sees {bob_sees:?}, alice sees {alice_sees:?}\nalice:\n{}",
            dump_text(&alice.sim.tree())
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    // The call keeps running, and both still list each other once.
    pump(&mut alice, &mut bob, Duration::from_secs(20));
    assert!(
        listed_once(&alice, &bob_id) && listed_once(&bob, &alice_id),
        "alice: {:#?}\nbob: {:#?}",
        participants(&alice),
        participants(&bob)
    );

    alice.click("Leave call");
    bob.click("Leave call");
    drop(alice);
    drop(bob);
    rt.block_on(tb.shutdown()).unwrap();
}

/// A camera that shows whatever picture the test puts in `feed`.
struct FedCamera {
    feed: Arc<Mutex<Option<gacast_media::VideoFrame>>>,
}

struct FedSource(Arc<Mutex<Option<gacast_media::VideoFrame>>>);

impl gacast_media::VideoSource for FedSource {
    fn poll(&mut self) -> Option<gacast_media::VideoFrame> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

impl gacast_platform::CameraBackend for FedCamera {
    fn list(&self) -> Vec<gacast_platform::CameraInfo> {
        vec![gacast_platform::CameraInfo {
            id: "fed".to_owned(),
            name: "Fed camera".to_owned(),
        }]
    }

    fn open(
        &self,
        _id: &str,
    ) -> Result<Box<dyn gacast_media::VideoSource>, gacast_platform::CaptureError> {
        Ok(Box::new(FedSource(self.feed.clone())))
    }
}

/// Alice verifies her second session by QR through the UI. The second session's synthetic
/// camera shows the pixels of the first one's on-screen code, read from its scene.
fn alice_verifies_a_second_session_by_qr_code(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1"),
    )
    .unwrap();
    let (dir_1, dir_2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let feed = Arc::new(Mutex::new(None));
    let mut alice1 = open(dir_1.path(), memory_store(), None);
    let mut alice2 = open_with_video(
        dir_2.path(),
        memory_store(),
        Arc::new(PlatformVideo::new(
            FedCamera { feed: feed.clone() },
            SyntheticScreen::new(GREY),
        )),
    );
    let url = tb.homeserver_url();

    sign_in_as(&mut alice1, url.as_str(), "alice", "pw-alice-1");
    wait_verified_in_profile(&mut alice1);
    alice1.click("Direct messages");
    alice1.wait_for_button("New message");
    sign_in_as(&mut alice2, url.as_str(), "alice", "pw-alice-1");
    alice2.wait_for("the unverified banner", |d| {
        has_text(
            d,
            "This session is not verified. Verify it to read encrypted history.",
        )
    });
    alice2.open_settings("Security");
    alice2.wait_for("the other sessions", |d| {
        count_nodes(d, Role::Button, |n| n.starts_with("Sign out ")) >= 2
    });
    alice1.open_settings("Security");
    alice1.wait_for("alice1 lists both sessions", |d| {
        count_nodes(d, Role::Button, |n| n.starts_with("Sign out ")) >= 2
    });
    alice1.click("Direct messages");
    alice2.click("Verify with another session");
    accept_incoming_verification(&mut alice1);

    // Both sides choose. Alice1 shows her code.
    alice1.wait_for_button("Show QR code");
    alice1.click("Show QR code");
    alice1.wait_for("her code on screen", |d| {
        has_node(d, Role::Image, |n| n == "Verification QR code")
    });
    assert!(
        !mentions(&alice1.sim.tree(), "MATRIX"),
        "the code's bytes are in the a11y tree"
    );
    // The camera of alice2 shows exactly what alice1's window drew.
    let (w, h, pixels) = image_pixels(&alice1, "Verification QR code").expect("the code's pixels");
    *feed.lock().unwrap() = Some(gacast_media::VideoFrame::new(w, h, pixels).expect("a frame"));

    alice2.wait_for_button(&en("login.qr_scan_theirs"));
    alice2.click(&en("login.qr_scan_theirs"));
    alice2.wait_for("the camera view", |d| {
        has_node(d, Role::Image, |n| n == "Camera view")
    });
    // Alice1 hears that the other side scanned.
    wait_both(
        &mut alice1,
        &mut alice2,
        "alice1 asked to confirm, alice2 waiting",
        |d| has_node(d, Role::Button, |n| n == "Confirm") && mentions(d, "scanned your code"),
        |_| true,
    );
    alice1.click("Confirm");
    wait_both(
        &mut alice1,
        &mut alice2,
        "both sides verified",
        |d| has_verification_panel(d) && has_text(d, "Verified"),
        |d| has_verification_panel(d) && has_text(d, "Verified"),
    );
    alice1.click("Done");
    alice2.click("Done");
    alice1.open_settings("Security");
    alice1.wait_for("alice2 marked Verified", |d| {
        count_nodes(d, Role::Label, |n| n == "Verified") >= 2
    });
    alice2.click("Direct messages");
    alice2.wait_for("no unverified banner", |d| {
        !mentions(d, "This session is not verified")
    });
    alice2.open_settings("Security");
    alice2.wait_for("no unverified card", |d| {
        has_text(d, "Sessions") && !has_text(d, "This session is not verified")
    });
    // The scanner closed with the flow.
    assert!(alice2.handle.ui().with_state(|s| s.qr_scan.is_none()));

    drop(alice1);
    drop(alice2);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_verifies_a_second_session_by_qr_code);

// ---- account: password and data ----

/// Whether the homeserver takes `password` for `user`, asked by a client of its own.
async fn takes_password(tb: &Testbed, user: &str, password: &str) -> bool {
    let client = matrix_sdk::Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .unwrap();
    client
        .matrix_auth()
        .login_username(user, password)
        .send()
        .await
        .is_ok()
}

/// Alice signed in with a password: she changes it with the old one, and stays signed in. Then
/// she downloads her data, and the file holds what she wrote to bob in their encrypted DM and
/// nothing of what he wrote.
fn alice_changes_her_password_and_downloads_her_data(server: ServerKind) {
    use gacast_core::{DataExport, PasswordStep};
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = alice_and_bob_in_a_dm(&rt, &tb, server, &dirs);
    alice.send_from_composer("alice keeps a copy of this");
    bob.wait_for("alice's message", |d| {
        has_text(d, "alice keeps a copy of this")
    });
    bob.send_from_composer("bob's words are his own");
    alice.wait_for("bob's message", |d| has_text(d, "bob's words are his own"));

    alice.open_settings("Account");
    alice.wait_for("the password form", |d| {
        has_node(d, Role::PasswordInput, |n| n == "Current password")
    });
    // The wrong old password is refused, and what was typed stays for the next try.
    alice.type_into("Current password", "not-her-password");
    alice.type_into("New password", "pw-alice-2-new");
    alice.type_into("Repeat new password", "pw-alice-2-new");
    alice.click("Change password");
    alice.wait_for("the refusal", |d| mentions(d, "Wrong password"));
    assert!(!rt.block_on(takes_password(&tb, "alice", "pw-alice-2-new")));
    alice.type_into("Current password", "pw-alice-1");
    alice.click("Change password");
    alice.wait_for("the change", |d| {
        mentions(d, "Your password has been changed.")
    });
    alice.wait_state("core's view of the change", |s| {
        s.password == PasswordStep::Changed
    });
    assert!(rt.block_on(takes_password(&tb, "alice", "pw-alice-2-new")));
    assert!(!rt.block_on(takes_password(&tb, "alice", "pw-alice-1")));
    assert!(alice.ready(), "the change does not sign this session out");

    // The card warns before anything is written.
    alice.wait_for("the warning", |d| mentions(d, "The file is not encrypted."));
    alice.click("Download your data");
    alice.wait_for("the file", |d| mentions(d, "Your data has been saved to:"));
    let path = alice
        .handle
        .ui()
        .with_state(|s| match &s.export {
            DataExport::Done { path } => Some(path.clone()),
            _ => None,
        })
        .expect("a finished download");
    assert!(
        std::path::Path::new(&path).starts_with(dirs.0.path().join("exports")),
        "{path}"
    );
    assert!(
        mentions(&alice.sim.tree(), &path),
        "the card names the file"
    );
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"format\": \"gacast-export\""), "{text}");
    assert!(text.contains(&alice.user_id()));
    assert!(text.contains("alice keeps a copy of this"));
    assert!(!text.contains("bob's words are his own"));
    assert!(text.trim_end().ends_with('}'), "the document is closed");
    // A second download gets a file of its own.
    alice.click("Download again");
    alice.wait_state("the second file", |s| {
        matches!(&s.export, DataExport::Done { path: second } if *second != path)
            && s.pending.is_empty()
    });
    drop(alice);
    drop(bob);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_changes_her_password_and_downloads_her_data);

/// Alice changes her display name on the Account page. Her app shows it once the server took
/// it, and bob sees the new name on her next message in their DM.
fn alice_changes_her_display_name_and_bob_sees_it(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = alice_and_bob_in_a_dm(&rt, &tb, server, &dirs);

    alice.open_settings("Account");
    alice.wait_for("the name field", |d| {
        has_node(d, Role::TextInput, |n| n == "Your name")
    });
    alice.type_into("Your name", "Alice of Wonderland");
    alice.click("Save name");
    alice.wait_state("the confirmed name", |s| {
        s.pending.is_empty()
            && s.accounts
                .iter()
                .any(|a| a.display_name.as_deref() == Some("Alice of Wonderland"))
    });
    assert!(
        !mentions(&alice.sim.tree(), "Saving your name…"),
        "the card is back at rest"
    );

    alice.open_dm_with("bob");
    alice.send_from_composer("a message under my new name");
    bob.wait_for("alice's new name", |d| {
        has_text(d, "a message under my new name") && mentions(d, "Alice of Wonderland")
    });
    drop(alice);
    drop(bob);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_changes_her_display_name_and_bob_sees_it);

/// Alice exports her room keys from Settings, Security into a file the (fake) save dialog
/// names. A second session of hers, with no key backup and the first one gone, cannot read
/// her old message until it imports that file with the passphrase.
fn alice_moves_her_room_keys_by_key_export_and_import(server: ServerKind) {
    use gacast_core::{KeyStep, MessageTrust, TimelineBody, TimelineItem};
    fn items(s: &gacast_core::AppState) -> &[TimelineItem] {
        s.timeline
            .as_ref()
            .map(|(_, i)| i.as_slice())
            .unwrap_or(&[])
    }
    const OLD: &str = "only the key file opens this";
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1"),
    )
    .unwrap();
    let (dir_1, dir_2, files) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let file = files.path().join("alice-room-keys.txt");
    let file_text = file.display().to_string();
    let picker = Arc::new(gacast_platform::FakeFilePicker::picking(&file));
    let url = tb.homeserver_url();
    const PASS: &str = "correct horse battery staple";

    let mut alice1 = open_with_picker(dir_1.path(), memory_store(), picker.clone());
    sign_in_as(&mut alice1, url.as_str(), "alice", "pw-alice-1");
    alice1.click_starting_with("Rooms on ");
    alice1.wait_for_button("New room");
    alice1.click("New room");
    alice1.type_into("Room name", "Lobby");
    alice1.click("Create");
    alice1.wait_for("the Lobby's composer", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == "Message")
    });
    // Sent before the client knows the room is encrypted, the message would go out in
    // the clear and there would be no key to export.
    alice1.wait_state("encryption known", |s| {
        items(s).iter().any(
            |i| matches!(&i.body, TimelineBody::Notice(m) if m.id() == "timeline.notice.encrypted"),
        )
    });
    alice1.send_from_composer(OLD);
    alice1.wait_for("the message", |d| has_text(d, OLD));
    // The local echo already says encrypted while the send queue holds it. Only once the server
    // took the event is its room key in the store, and before that the export holds no key.
    alice1.wait_state("the message encrypted and sent", |s| {
        items(s).iter().any(|i| {
            i.body.text() == Some(OLD)
                && i.event_id.is_some()
                && matches!(
                    i.trust,
                    MessageTrust::Encrypted | MessageTrust::Unverified(_)
                )
        })
    });

    alice1.open_settings("Security");
    alice1.wait_for_button("Export room keys");
    alice1.click("Export room keys");
    alice1.click("Choose where to save…");
    alice1.wait_for("the picked file", |d| {
        has_text(d, &format!("Will be saved to {file_text}"))
    });
    assert_eq!(picker.saved(), vec!["gacast-room-keys.txt".to_owned()]);
    alice1.type_into("Passphrase", PASS);
    alice1.wait_for("the hint", |d| has_text(d, "Strong passphrase."));
    alice1.type_into("Confirm passphrase", PASS);
    alice1.click("Export");
    alice1.wait_for("the export", |d| {
        has_text(d, &format!("Room keys saved to {file_text}"))
    });
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("-----BEGIN MEGOLM SESSION DATA-----"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "the key file is the user's alone");
    }
    alice1.click("Done");
    drop(alice1);

    let mut alice2 = open_with_picker(dir_2.path(), memory_store(), picker.clone());
    sign_in_as(&mut alice2, url.as_str(), "alice", "pw-alice-1");
    // Without the file the old message cannot be read.
    alice2.click_starting_with("Rooms on ");
    alice2.wait_for_button("Lobby");
    alice2.click("Lobby");
    alice2.wait_state("the old message, undecryptable", |s| {
        items(s).iter().any(|i| i.body == TimelineBody::Encrypted)
            && !items(s).iter().any(|i| i.body.text() == Some(OLD))
    });
    alice2.open_settings("Security");
    alice2.wait_for_button("Import room keys");
    alice2.click("Import room keys");
    alice2.click("Choose file…");
    alice2.wait_for("the picked file", |d| has_text(d, &file_text));
    // A wrong passphrase is refused in the dialog.
    alice2.type_into("Passphrase", "not the passphrase");
    alice2.click("Import");
    alice2.wait_for("the refusal", |d| {
        has_text(
            d,
            "Incorrect passphrase. Enter the passphrase used when exporting this file.",
        )
    });
    alice2.type_into("Passphrase", PASS);
    alice2.click("Import");
    alice2.wait_state(
        "the import",
        |s| matches!(s.keys.step, KeyStep::Imported { imported, .. } if imported >= 1),
    );
    alice2.wait_for("the count", |d| mentions(d, "new room keys (out of"));
    alice2.click("Done");

    alice2.click_starting_with("Rooms on ");
    alice2.wait_for_button("Lobby");
    alice2.click("Lobby");
    alice2.wait_for("the old message, decrypted", |d| has_text(d, OLD));
    drop(alice2);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_moves_her_room_keys_by_key_export_and_import);

/// Grace sees that her account has no email, then deactivates it with her password and
/// Erase my messages. The app signs out, and the server takes the password no more.
fn grace_deactivates_her_account(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut app = open(dir.path(), memory_store(), None);
    app.submit_login(
        tb.homeserver_url().as_str(),
        "grace",
        "pw-grace-1",
        "Create account",
    );
    app.wait_for("the home screen", |d| {
        has_node(d, Role::Button, |n| n.starts_with("Homeserver "))
    });
    app.open_settings("Account");
    app.wait_for("the empty email list", |d| {
        mentions(d, "No email address or phone number is linked")
    });
    app.click("Deactivate account");
    app.wait_for("the dialog", |d| mentions(d, "This cannot be undone"));
    // The wrong password keeps the account.
    app.type_into("Password", "not-her-password");
    app.click("Deactivate");
    app.wait_for("the refusal", |d| mentions(d, "Wrong password"));
    assert!(app.ready());
    app.sim
        .click(Role::Switch, Some("Erase my messages"))
        .expect("the erase switch");
    app.settle();
    app.type_into("Password", "pw-grace-1");
    app.click("Deactivate");
    app.wait_state("the sign-out", |s| s.accounts.is_empty());
    assert!(!rt.block_on(takes_password(&tb, "grace", "pw-grace-1")));
    drop(app);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(grace_deactivates_her_account);

/// An account that came through Dex has no password on the homeserver. The form asks for no
/// old one, the browser confirms with Dex, and then the new password signs in.
fn an_sso_account_sets_a_password_after_confirming_with_dex(_server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt.block_on(Testbed::start(Stack::SynapseSso)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let browser = StubBrowser::new(
        &rt,
        tb.browser().unwrap().with_provider("Dex"),
        DEX_EMAIL,
        DEX_PASSWORD,
    );
    let mut app = open_with(dir.path(), memory_store(), None, Some(browser.clone()));
    app.pick_server(tb.homeserver_url().as_str());
    app.click("Continue with Dex");
    app.wait_for("the home screen", |d| {
        has_node(d, Role::Button, |n| n == "Add")
    });
    let user = gacast_testbed::stacks::DEX_USERNAME;
    assert!(!rt.block_on(takes_password(&tb, user, "a-first-password-1")));

    app.open_settings("Account");
    app.wait_for("the password form", |d| {
        has_node(d, Role::PasswordInput, |n| n == "New password")
    });
    assert!(
        app.sim
            .find(Role::PasswordInput, Some("Current password"))
            .is_err(),
        "there is no old password to ask for"
    );
    app.type_into("New password", "a-first-password-1");
    app.type_into("Repeat new password", "a-first-password-1");
    app.click("Change password");
    app.wait_for("the change", |d| {
        mentions(d, "Your password has been changed.")
    });
    assert_eq!(browser.opened(), 2, "the sign-in and the confirmation");
    let page = browser.last_opened().unwrap();
    assert!(
        page.path().ends_with("/auth/m.login.sso/fallback/web"),
        "{page}"
    );
    assert_eq!(*browser.outcomes.lock().unwrap(), vec![Ok(true), Ok(true)]);
    assert!(rt.block_on(takes_password(&tb, user, "a-first-password-1")));
    assert!(app.ready());
    drop(app);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(
    an_sso_account_sets_a_password_after_confirming_with_dex,
    needs = [Capability::SynapseSso]
);

/// MAS keeps the password of an OAuth account. gacast shows no password field for it and
/// opens MAS's account page.
fn an_oauth_account_opens_its_account_page_for_the_password(_server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt.block_on(Testbed::start(Stack::Mas)).unwrap();
    rt.block_on(tb.mas_register_user("mia", "Sup3r-secret-pw"))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let browser = StubBrowser::new(&rt, tb.browser().unwrap(), "mia", "Sup3r-secret-pw");
    let mut app = open_with(dir.path(), memory_store(), None, Some(browser.clone()));
    app.pick_server(tb.homeserver_url().as_str());
    app.click("Continue in browser");
    app.wait_for("the home screen", |d| {
        has_node(d, Role::Button, |n| n == "Add")
    });
    app.open_settings("Account");
    app.wait_for_button("Open account page");
    for field in ["Current password", "New password"] {
        assert!(
            app.sim.find(Role::PasswordInput, Some(field)).is_err(),
            "{field} must not show"
        );
    }
    app.click("Open account page");
    app.wait_for("the account page link", |d| {
        mentions(d, "Change your password there")
    });
    assert_eq!(browser.opened(), 2, "the sign-in and the account page");
    let page = browser.last_opened().unwrap();
    assert_eq!(page.origin(), tb.mas_url().unwrap().origin(), "{page}");
    assert!(mentions(&app.sim.tree(), page.as_str()));
    assert!(!mentions(
        &app.sim.tree(),
        "Your password has been changed."
    ));
    drop(app);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(
    an_oauth_account_opens_its_account_page_for_the_password,
    needs = [Capability::OAuth]
);

/// The exclusions in the top comment are the only ones.
#[test]
fn only_oauth_and_sso_are_synapse_only() {
    use ServerKind::{Conduit, Synapse};
    assert_eq!(
        an_oauth_account_opens_its_account_page_for_the_password_matrix::VARIANTS,
        &[Synapse]
    );
    assert_eq!(
        an_sso_account_sets_a_password_after_confirming_with_dex_matrix::VARIANTS,
        &[Synapse]
    );
    assert_eq!(
        alice_changes_her_password_and_downloads_her_data_matrix::VARIANTS,
        &[Synapse, Conduit]
    );
    assert_eq!(
        mas_oauth_login_through_the_ui_restores_without_a_browser_matrix::VARIANTS,
        &[Synapse]
    );
    assert_eq!(
        sso_through_synapse_and_dex_reaches_the_home_screen_matrix::VARIANTS,
        &[Synapse]
    );
    assert_eq!(
        alice_verifies_a_second_session_with_emoji_matrix::VARIANTS,
        &[Synapse, Conduit]
    );
    assert_eq!(
        create_account_shows_sidebar_with_home_server_matrix::VARIANTS,
        &[Synapse, Conduit]
    );
    // The extension tests need no capability a server could lack.
    assert_eq!(
        the_ping_extension_answers_in_a_granted_room_until_send_is_revoked_matrix::VARIANTS,
        &[Synapse, Conduit]
    );
    assert_eq!(
        the_panel_counter_keeps_its_count_across_an_app_restart_matrix::VARIANTS,
        &[Synapse, Conduit]
    );
    assert_eq!(
        the_spin_extension_is_stopped_by_the_watchdog_and_the_app_stays_responsive_matrix::VARIANTS,
        &[Synapse, Conduit]
    );
    for variants in [
        alice_shares_her_camera_and_screen_with_bob_through_the_ui_matrix::VARIANTS,
        alice_verifies_a_second_session_by_qr_code_matrix::VARIANTS,
    ] {
        assert_eq!(variants, &[Synapse, Conduit]);
    }
    // Calls run on both: Conduit gets its call server from the Call server field.
    assert_eq!(
        alice_and_bob_call_through_the_ui_and_a_calls_read_extension_watches_matrix::VARIANTS,
        &[Synapse, Conduit]
    );
}

/// Opens the app the way a user starts it: neither the language nor the layout is fixed by the
/// test, so the language is whatever the bootstrap store holds (`ui.language`), and the window
/// follows `system_locale` where nothing is stored. With `wizard`, the setup wizard follows the
/// stored step the way the binary does on a first run.
fn open_as_user(
    dir: &Path,
    secret_store: SecretStoreChoice,
    system_locale: &str,
    wizard: bool,
) -> Session {
    let mut config = AppConfig::new(dir);
    config.video = Arc::new(PlatformVideo::new(
        SyntheticCamera::new(GREY),
        SyntheticScreen::new(GREY),
    ));
    config.audio = Arc::new(gacast_app::testing::NoAudio::default());
    config.secret_store = secret_store;
    config.language = None;
    if wizard {
        config.layout = None;
        config.setup = gacast_app::SetupStart::Stored;
    }
    config.system_locale = Some(system_locale.to_owned());
    let (app, handle) = gacast_app::build(config);
    let mut s = Session {
        sim: Simulator::new(app),
        handle,
        forbid_dialogs: false,
    };
    s.step();
    s
}

/// The system speaks French: neither English nor German by default, so only the stored choice
/// can make the window German.
fn open_in_stored_language(dir: &Path, secret_store: SecretStoreChoice) -> Session {
    open_as_user(dir, secret_store, "fr_FR.UTF-8", false)
}

/// The app runs for `span`, so a command that went to the runtime has been handled.
fn run_for(app: &mut Session, span: Duration) {
    let start = Instant::now();
    while start.elapsed() < span {
        app.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn the_app_starts_in_german_and_switches_to_english_live_and_keeps_it(server: ServerKind) {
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
    gacast_store::Bootstrap::open(dir.path())
        .unwrap()
        .set_app_setting(gacast_app::SETTING_UI_LANGUAGE, "de")
        .unwrap();
    let stored = || {
        gacast_store::Bootstrap::open(dir.path())
            .unwrap()
            .app_setting(gacast_app::SETTING_UI_LANGUAGE)
            .unwrap()
    };
    // One store for both runs, as the OS keychain would be.
    let store = Arc::new(MemorySecretStore::default());
    let choice = || SecretStoreChoice::Fixed(store.clone());
    {
        let mut app = open_in_stored_language(dir.path(), choice());
        assert_eq!(app.handle.ui().language().code(), "de");
        // The first frame is German already.
        app.wait_for("the German sign-in", |d| mentions(d, "Bei gacast anmelden"));

        // Sign in: first with a wrong password, which the server refuses. The refusal is a typed
        // message that the window words in German.
        app.type_into("Homeserver", tb.homeserver_url().as_str());
        app.click("Weiter");
        app.wait_for_button("Server ändern");
        app.type_into("Benutzername", "ada");
        app.type_into("Passwort", "pw-ada-wrong");
        app.click("Anmelden");
        app.wait_for("the German refusal", |d| {
            has_text(d, "Benutzername oder Passwort ist falsch.")
        });
        app.type_into("Passwort", "pw-ada-1");
        app.click("Anmelden");
        app.wait_for("the German rail", |d| {
            has_node(d, Role::Button, |n| n == "Hinzufügen")
                && has_node(d, Role::Button, |n| n == "Direktnachrichten")
        });

        // The home page, in German.
        app.click_starting_with("Homeserver ");
        app.wait_for("the German home page", |d| {
            has_text(d, "Benachrichtigungen") && has_text(d, "Konten")
        });
        app.wait_for("no English on the home page", |d| {
            !has_text(d, "Notifications") && !has_text(d, "Accounts")
        });

        // Settings, in German: the tabs and the Language card with Deutsch in use.
        app.click("Profil");
        app.click_tab("Allgemein");
        app.wait_for("the German Language card", |d| {
            has_text(d, "Sprache") && has_node(d, Role::Radio, |n| n == "Deutsch")
        });
        app.click_tab("Konto");
        // Text that only the account page shows, in German, and not in English.
        app.wait_for("the German account page", |d| {
            has_text(d, "Dein Name")
                && has_text(d, "Diese Sitzung")
                && !has_text(d, "Your name")
                && !has_node(d, Role::Tab, |n| n == "Account")
        });
        app.click_tab("Allgemein");

        // English, live: every region is rebuilt, and nothing German is left in the rail.
        app.sim
            .click(Role::Radio, Some("English"))
            .unwrap_or_else(|e| panic!("click English: {e}\n{}", dump_text(&app.sim.tree())));
        app.settle();
        app.wait_for("the English window", |d| {
            has_node(d, Role::Button, |n| n == "Direct messages")
                && has_node(d, Role::Button, |n| n == "Add")
                && has_node(d, Role::Tab, |n| n == "General")
                && has_text(d, "Language")
        });
        app.wait_for("no German in the rail", |d| {
            !has_node(d, Role::Button, |n| n == "Direktnachrichten")
                && !has_node(d, Role::Tab, |n| n == "Allgemein")
        });
        assert_eq!(app.handle.ui().language().code(), "en");
        // The choice reaches the store. The write is the runtime's own work, so the app keeps
        // running until the store shows it, and is dropped after that.
        // The app keeps its store open, so the test asks the app to read it.
        wait_stored(&mut app, gacast_app::SETTING_UI_LANGUAGE, Some("en"));
    }
    assert_eq!(
        stored().as_deref(),
        Some("en"),
        "the stored choice is English"
    );

    // Restart: the stored choice is English now, the account comes back, and no German shows.
    let mut app = open_in_stored_language(dir.path(), choice());
    assert_eq!(app.handle.ui().language().code(), "en");
    app.wait_for("the English rail after the restart", |d| {
        has_node(d, Role::Button, |n| n == "Direct messages")
    });
    assert!(
        app.ready() || {
            app.wait_state("the account restored", |s| s.auth == AuthState::Ready);
            true
        }
    );
    app.wait_for("still no German", |d| {
        !has_node(d, Role::Button, |n| n == "Direktnachrichten")
    });
    drop(app);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(the_app_starts_in_german_and_switches_to_english_live_and_keeps_it);

/// Opens the app the way the binary does on a first run. The system speaks English.
fn open_wizard(dir: &Path, secret_store: SecretStoreChoice) -> Session {
    open_as_user(dir, secret_store, "en_US.UTF-8", true)
}

/// The app runs until the stored setting `key` reads `want` (`None` for removed).
fn wait_stored(app: &mut Session, key: &'static str, want: Option<&str>) {
    let until = Instant::now() + TIMEOUT;
    while app.handle.stored_setting(key).as_deref() != want && Instant::now() < until {
        run_for(app, Duration::from_millis(100));
    }
    assert_eq!(
        app.handle.stored_setting(key).as_deref(),
        want,
        "the stored {key}"
    );
}

fn click_radio(app: &mut Session, name: &str) {
    app.sim
        .click(Role::Radio, Some(name))
        .unwrap_or_else(|e| panic!("click {name:?}: {e}\n{}", dump_text(&app.sim.tree())));
    app.settle();
}

fn the_setup_wizard_runs_in_german_with_dark_and_a_password_sign_in_and_a_restart_skips_it(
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
    let store = Arc::new(MemorySecretStore::default());
    let choice = || SecretStoreChoice::Fixed(store.clone());
    {
        let mut app = open_wizard(dir.path(), choice());
        app.wait_for("the wizard in English", |d| mentions(d, "Step 1 of 4"));

        // Language: Deutsch, and the wizard reads German at once.
        click_radio(&mut app, "Deutsch");
        app.wait_for("the German wizard", |d| mentions(d, "Schritt 1 von 4"));
        assert_eq!(app.handle.ui().language().code(), "de");
        app.click("Weiter");

        // Appearance: Dark.
        app.wait_for("the German appearance step", |d| {
            mentions(d, "Schritt 2 von 4")
        });
        click_radio(&mut app, "Dunkel");
        assert_eq!(
            app.handle.ui().layout_choice(),
            gacast_ui::LayoutChoice::Builtin(gacast_ui::LayoutId::Dark)
        );
        app.click("Weiter");

        // Sign in, embedded: the password path.
        app.wait_for("the German sign-in step", |d| {
            mentions(d, "Schritt 3 von 4")
        });
        app.pick_server_de(tb.homeserver_url().as_str());
        app.type_into("Benutzername", "ada");
        app.type_into("Passwort", "pw-ada-1");
        app.click("Anmelden");
        app.wait_for("the Done step", |d| {
            mentions(d, "Schritt 4 von 4") && has_node(d, Role::Button, |n| n == "gacast öffnen")
        });
        app.click("gacast öffnen");
        app.wait_for("the German rail", |d| {
            has_node(d, Role::Button, |n| n == "Direktnachrichten")
                && !mentions(d, "Schritt 4 von 4")
        });
        assert!(app.handle.ui().with_state(|s| s.setup.is_none()));
        assert_eq!(app.sim.app().active_theme(), gacast_ui::theme::dark());

        wait_stored(&mut app, gacast_app::SETTING_UI_LANGUAGE, Some("de"));
        wait_stored(&mut app, gacast_app::SETTING_UI_LAYOUT, Some("dark"));
        wait_stored(&mut app, gacast_app::SETTING_SETUP_DONE, Some("true"));
        wait_stored(&mut app, gacast_app::SETTING_SETUP_STEP, None);
    }

    // Restart: no wizard, German, dark, and the account is back.
    let mut app = open_wizard(dir.path(), choice());
    assert_eq!(app.handle.ui().language().code(), "de");
    assert_eq!(
        app.handle.ui().layout_choice(),
        gacast_ui::LayoutChoice::Builtin(gacast_ui::LayoutId::Dark)
    );
    assert!(app.handle.ui().with_state(|s| s.setup.is_none()));
    app.wait_for("the German rail after the restart", |d| {
        has_node(d, Role::Button, |n| n == "Direktnachrichten")
    });
    app.wait_state("the account restored", |s| s.auth == AuthState::Ready);
    assert_eq!(app.sim.app().active_theme(), gacast_ui::theme::dark());
    app.wait_for("no wizard", |d| !mentions(d, "Schritt "));
    drop(app);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(
    the_setup_wizard_runs_in_german_with_dark_and_a_password_sign_in_and_a_restart_skips_it
);

fn quitting_the_setup_wizard_at_appearance_resumes_there(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(MemorySecretStore::default());
    let choice = || SecretStoreChoice::Fixed(store.clone());
    {
        let mut app = open_wizard(dir.path(), choice());
        app.wait_for("the wizard", |d| mentions(d, "Step 1 of 4"));
        click_radio(&mut app, "Deutsch");
        app.click("Weiter");
        app.wait_for("the German appearance step", |d| {
            mentions(d, "Schritt 2 von 4")
        });
        wait_stored(&mut app, gacast_app::SETTING_SETUP_STEP, Some("appearance"));
        wait_stored(&mut app, gacast_app::SETTING_UI_LANGUAGE, Some("de"));
    }
    {
        let mut app = open_wizard(dir.path(), choice());
        assert_eq!(app.handle.ui().language().code(), "de");
        app.wait_for("the wizard resumes at Appearance", |d| {
            mentions(d, "Schritt 2 von 4")
        });
        assert_eq!(
            app.handle.ui().with_state(|s| s.setup.map(|w| w.step)),
            Some(gacast_core::SetupStep::Appearance)
        );
        assert_eq!(
            app.handle.stored_setting(gacast_app::SETTING_SETUP_DONE),
            None
        );
    }
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(quitting_the_setup_wizard_at_appearance_resumes_there);

// ---- leave and invite ----

/// Alice makes a room, finds Bob in the user directory from the header's Invite, sees his
/// profile and sends the invite. Bob accepts. Alice leaves through the header: the dialog warns
/// that she is the last admin and that the room is not public, and once she confirms the room
/// leaves her list and the view goes back to the list's home.
fn alice_invites_bob_from_the_directory_and_leaves_the_room(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = alice_and_bob_in_a_dm(&rt, &tb, server, &dirs);

    alice.click_starting_with("Rooms on ");
    alice.wait_for_button("New room");
    alice.click("New room");
    alice.type_into("Room name", "Lobby");
    alice.click("Create");
    alice.wait_for("the Lobby's composer", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == "Message")
            && has_node(d, Role::Button, |n| n == "Lobby")
    });

    alice.wait_for_button(&en("invite.button"));
    alice.click(&en("invite.button"));
    let before: Vec<String> = alice.sim.names(Role::Button);
    alice.type_into(&en("invite.field"), "bob");
    let fresh = |d: &A11yTreeDump, before: &[String]| {
        let mut hit = None;
        walk(d, |n| {
            if n.role == Role::Button.label()
                && let Some(name) = n.name.as_deref()
                && name.to_lowercase().contains("bob")
                && !before.iter().any(|b| b == name)
            {
                hit = Some(name.to_owned());
            }
        });
        hit
    };
    alice.wait_for("bob in the directory", |d| fresh(d, &before).is_some());
    let row = fresh(&alice.sim.tree(), &before).expect("bob's row");
    alice.click(&row);
    alice.wait_for("bob's profile preview", |d| {
        has_node(d, Role::Group, |n| n == en("invite.preview"))
    });
    alice.click(&en("invite.send"));
    alice.wait_for("the invite dialog closed", |d| {
        !has_node(d, Role::Button, |n| n == en("invite.send"))
    });

    bob.click_starting_with("Rooms on ");
    bob.wait_for("alice's invite to the Lobby", |d| {
        mentions(d, "Invited by") && mentions(d, "Lobby")
    });
    bob.click("Accept");
    bob.wait_for("the Lobby in bob's list", |d| {
        has_node(d, Role::Button, |n| n == "Lobby") && !mentions(d, "Invited by")
    });

    alice.click(&en("report.room_menu"));
    alice.click_role(Role::MenuItem, &en("leave.button"));
    alice.wait_for("both warnings", |d| {
        has_text(d, &en("leave.last_admin")) && has_text(d, &en("leave.private"))
    });
    alice.click(&en("leave.confirm"));
    alice.wait_for("the Lobby gone and the list's home", |d| {
        !has_node(d, Role::Button, |n| n == "Lobby")
            && !has_node(d, Role::MultilineTextInput, |n| n == "Message")
            && has_node(d, Role::Button, |n| n == "New room")
    });
    alice.wait_state("the Lobby left core's rooms", |s| {
        !s.rooms.iter().any(|r| r.name == "Lobby")
    });
    drop((alice, bob));
    drop(tb);
}

gacast_testbed::server_matrix!(alice_invites_bob_from_the_directory_and_leaves_the_room);

// ---- voice messages ----

/// Alice records a voice message from a microphone that plays a 440 Hz tone and sends it from
/// the composer. Bob sees it as a voice message in their encrypted DM, presses Play, and his
/// speakers get the tone.
fn alice_records_a_voice_message_and_bob_hears_it(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let bob_heard = gacast_media::RecordingSink::new();
    let audio: (Arc<dyn AudioBackend>, Arc<dyn AudioBackend>) = (
        Arc::new(Synthetic {
            hz: 440.0,
            heard: gacast_media::RecordingSink::new(),
        }),
        Arc::new(Synthetic {
            hz: 880.0,
            heard: bob_heard.clone(),
        }),
    );
    let (mut alice, mut bob) =
        alice_and_bob_in_a_dm_with(&rt, &tb, server, &dirs, Some(audio), None);

    // The empty composer offers the microphone. A click starts recording at once.
    alice.click("Record a voice message");
    alice.wait_for("the recording bar", |d| {
        has_node(d, Role::Button, |n| n == "Cancel recording") && has_text(d, "Recording")
    });
    alice.wait_state("two seconds recorded", |s| {
        s.recording.as_ref().is_some_and(|r| r.elapsed_ms >= 2000)
    });
    alice.click("Send voice message");
    alice.wait_for("the composer is back", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == "Message")
    });
    // The recording is encoded and queued for the room.
    alice.wait_state("the voice message is queued", |s| {
        !s.pending.contains(&gacast_core::PendingOp::SendVoice)
    });
    assert_eq!(
        alice
            .handle
            .ui()
            .with_state(|s| s.errors.get(&gacast_core::PendingOp::SendVoice).cloned()),
        None
    );

    bob.wait_for("the voice message", |d| {
        has_text(d, "Voice message") && has_node(d, Role::Button, |n| n == "Play")
    });
    bob.click("Play");
    let start = Instant::now();
    while !bob_heard.hears(440.0) {
        alice.step();
        bob.step();
        assert!(
            start.elapsed() < TIMEOUT,
            "bob never heard the tone\n{}",
            dump_text(&bob.sim.tree())
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(alice);
    drop(bob);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_records_a_voice_message_and_bob_hears_it);

/// Alice mutes a room from its row menu: the server's push rules come back through sync and
/// the row shows the muted mark.
fn alice_mutes_a_room_from_its_menu(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1"),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut alice = open_full(dir.path(), memory_store(), None, None, None, None);
    alice.submit_login(
        tb.homeserver_url().as_str(),
        "alice",
        "pw-alice-1",
        "Sign in",
    );
    alice.wait_for("signed in", |d| has_node(d, Role::Button, |n| n == "Add"));

    alice.click_starting_with("Rooms on ");
    alice.wait_for_button("New room");
    alice.click("New room");
    alice.type_into("Room name", "Quiet");
    alice.click("Create");
    alice.wait_for("the Quiet room's row", |d| {
        has_node(d, Role::Button, |n| n == "Quiet")
    });

    let opened = alice
        .sim
        .action(
            schnellui::accesskit_action::Action::ShowContextMenu,
            Role::Button,
            Some("Quiet"),
            None,
        )
        .expect("the row's button is there");
    assert!(opened, "the row menu opens");
    alice.settle();
    alice.click_role(Role::MenuItem, &en("rooms.notify.mute"));
    alice.wait_state("the server muted the room", |s| {
        s.rooms
            .iter()
            .find(|r| r.name == "Quiet")
            .is_some_and(|r| gacast_core::is_muted(s, &r.id))
    });
    let muted = en("rooms.notify.muted_value");
    alice.wait_for("the muted mark on the row", |d| {
        let mut found = false;
        walk(d, |n| {
            found |= n.name.as_deref() == Some("Quiet")
                && n.value.as_deref().is_some_and(|v| v.starts_with(&muted));
        });
        found
    });
    drop(alice);
    drop(tb);
}

gacast_testbed::server_matrix!(alice_mutes_a_room_from_its_menu);

/// Bob writes to alice in their DM. While alice looks at the DM nothing shows. Once she is on
/// her DM list, one notification names bob and says his text, and a click on it opens the DM.
fn bob_messages_alice_and_her_notification_opens_the_dm(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let fake = Arc::new(gacast_platform::FakeNotifier::default());
    // Alice opens first, so she gets it.
    *NEXT_NOTIFIER.lock().unwrap() = Some(fake.clone());
    let (mut alice, mut bob) = alice_and_bob_in_a_dm(&rt, &tb, server, &dirs);

    bob.send_from_composer("while you look");
    alice.wait_for("bob's first message", |d| has_text(d, "while you look"));
    pump(&mut alice, &mut bob, Duration::from_secs(2));
    // Conduit greets its first user in an admin room; only the DM counts here.
    let dm = alice
        .handle
        .ui()
        .with_state(|s| match &s.selection {
            gacast_core::Selection::Room(r) => Some(r.clone()),
            _ => None,
        })
        .expect("alice is in the DM");
    let in_dm = || -> Vec<_> { fake.shown().into_iter().filter(|n| n.room == dm).collect() };
    assert!(
        in_dm().is_empty(),
        "the open room shows nothing: {:?}",
        in_dm()
    );

    alice.click("Direct messages");
    alice.wait_state("the DM list", |s| {
        matches!(s.selection, gacast_core::Selection::Dms)
    });
    bob.send_from_composer("hello alice");
    let start = Instant::now();
    while in_dm().is_empty() {
        assert!(start.elapsed() < TIMEOUT, "no notification came");
        alice.step();
        bob.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    pump(&mut alice, &mut bob, Duration::from_secs(2));
    let shown = in_dm();
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(shown[0].title.contains("bob"), "{shown:?}");
    assert_eq!(shown[0].body.as_deref(), Some("hello alice"));

    let focus_before = alice.sim.app().redraw_signal().focus_requests();
    let index = fake.shown().iter().position(|n| n.room == dm).unwrap();
    assert!(fake.click(index));
    let room = shown[0].room.clone();
    assert_eq!(
        alice.sim.app().redraw_signal().focus_requests(),
        focus_before + 1,
        "the click asks to bring the window forward"
    );
    alice.wait_state(
        "the DM is open again",
        |s| matches!(&s.selection, gacast_core::Selection::Room(r) if *r == room),
    );
    alice.wait_for("the DM's composer", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == "Message")
    });
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(bob_messages_alice_and_her_notification_opens_the_dm);
