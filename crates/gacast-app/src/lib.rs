//! Wires gacast together: the core and UI on the UI thread, the Matrix
//! adapter, the account databases and the secret stores on a tokio runtime.
//!
//! The UI thread owns `Core` through [`gacast_ui::Ui`]. It never awaits and
//! never calls the store or a secret store (SOUL §3 rule 1). Clicks go
//! through `Core::dispatch`, and the command it returns crosses a channel to
//! the runtime. Adapter events cross back on another channel. The host calls
//! [`AppHandle::pump`] (or [`AppHandle::sync`] in tests) once per frame to
//! apply them, and the runtime wakes the window when something is waiting.
//!
//! Account keys: a new account gets a random 256 bit key. With a secret store
//! the key and the session live there under `account-key/<user id>` and
//! `session/<user id>`. Without one the user types a passphrase, the key is
//! derived with Argon2id, and the session sits in the sealed account
//! database. Signing out removes the databases, the secret entries and the
//! bootstrap row.

mod bridge;
mod calls;
mod chimes;
mod countdown;
mod denoise;
mod echo;
mod engine;
#[cfg(feature = "extensions")]
mod extensions;
// Built without the `extensions` feature: the same calls, and nothing runs.
mod actions;
#[cfg(not(feature = "extensions"))]
#[path = "extensions_off.rs"]
mod extensions;
mod film;
mod guard;
mod jump_list;
mod logbook;
mod player;
mod recorder;
#[cfg(feature = "testing")]
pub mod testing;
mod tray;
mod update;
mod video;

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use gacast_core::{AuthState, Command, Core, Event, QrPurpose, SetupStep};
use gacast_matrix::MatrixService;
use gacast_platform::{
    Browser, NoVerifier, PassphrasePrompt, SecretStore, SystemBrowser, UserVerifier,
};
use gacast_ui::{Language, LayoutId, Ui};
use schnellui::{App, WindowUpdate};
use tokio::runtime::Runtime;

pub use actions::{ACTION_ARG, ShellAction};
use bridge::{Forward, Sink, UiMsg, UiPrompt, Wake};
use calls::VideoCmd;
pub use calls::{AudioBackend, DefaultsChanged, SystemAudio};
use engine::Engine;
pub use guard::{assert_off_ui_thread, is_ui_thread};
pub use logbook::{LogBook, log_panics};
pub use update::{SETTING_UPDATE_AUTO, SETTING_UPDATE_CHECK};
pub use video::{PlatformVideo, VideoBackend, VideoFrames, VideoKind};

/// What the desktop knows gacast by: the Wayland app id, and the id portals keep its
/// camera permission under.
pub const APP_ID: &str = "eu.codefionn.gacast";

/// Names gacast to the desktop. Call it first in `main`, before anything uses a portal:
/// the portal takes the id only as the first call on its connection. Unregistered,
/// gacast shares the empty id with every unsandboxed app, and a "no" stored for any of
/// them refuses gacast's camera without a dialog.
pub fn register_app_id() {
    // Windows: the taskbar groups the windows under the installer's shortcut.
    gacast_platform::set_process_app_id(APP_ID);
    if let Err(e) = schnellui::platform::set_app_id(APP_ID) {
        tracing::warn!(
            "{e}; camera permission is shared with every unsandboxed app. \
             The portal needs {APP_ID}.desktop installed (scripts/desktop-file.sh install)"
        );
    }
    if let Some(id) = schnellui::platform::portal_app_id() {
        tracing::info!("portal permissions are kept under {id}");
        gacast_platform::set_portal_app_id(id);
    }
}

/// How long a start with `--action join:<room>` waits for the room to load.
const START_JOIN_PATIENCE: Duration = Duration::from_secs(120);

/// What a later start of gacast asked for. Joining a call also brings up the window, so the
/// user sees the call they started.
fn on_instance_message(ui: &Ui, redraw: &schnellui::RedrawSignal, message: &[String]) {
    let Some(action) = ShellAction::from_message(message) else {
        tracing::warn!(
            "a later start sent {} arguments gacast does not know",
            message.len()
        );
        return;
    };
    if matches!(action, ShellAction::Join(_)) {
        actions::perform(ui, redraw, &ShellAction::Open);
    }
    actions::perform(ui, redraw, &action);
}

/// The "start when I sign in" setting of Settings > General for this process: an XDG
/// autostart entry when gacast runs from an AppImage on Linux, else `None`. An entry gacast
/// wrote for an AppImage that has moved since is pointed at the new path.
#[must_use]
pub fn appimage_autostart() -> Option<Rc<dyn gacast_ui::Autostart>> {
    let entry = gacast_platform::XdgAutostart::for_appimage(APP_ID)?;
    if let Err(e) = entry.refresh() {
        tracing::warn!("could not update the autostart entry: {e}");
    }
    Some(Rc::new(XdgEntry(entry)))
}

struct XdgEntry(gacast_platform::XdgAutostart);

impl gacast_ui::Autostart for XdgEntry {
    fn enabled(&self) -> bool {
        self.0.enabled()
    }

    fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        self.0.set_enabled(enabled).map_err(|e| {
            tracing::warn!("could not change {}: {e}", self.0.file().display());
            e.to_string()
        })
    }
}

/// Where account keys go.
#[derive(Clone)]
pub enum SecretStoreChoice {
    /// Use the OS secret store if a probe shows it works.
    Probe,
    /// Use this store.
    Fixed(Arc<dyn SecretStore>),
    /// No secret store: protect keys with a passphrase.
    None,
}

/// The window size the UI is laid out for first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowSize {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

impl Default for WindowSize {
    fn default() -> Self {
        Self {
            width: 1100,
            height: 700,
            scale: 1.0,
        }
    }
}

pub struct AppConfig {
    pub data_dir: PathBuf,
    /// Where "Download your data" writes its file. [`AppConfig::new`] uses `exports` in the
    /// data dir; the binary sets the user's Downloads folder.
    pub export_dir: PathBuf,
    /// Asks for passphrases. `None` asks in the window with the UI's
    /// passphrase dialog.
    pub passphrase_prompt: Option<Arc<dyn PassphrasePrompt>>,
    pub secret_store: SecretStoreChoice,
    pub window: WindowSize,
    /// Opens the pages of browser sign-in flows.
    pub browser: Arc<dyn Browser>,
    /// Shows a saved attachment in its folder. Tests plug in `RecordingFileManager`.
    pub file_manager: Arc<dyn gacast_platform::FileManager>,
    /// The microphone and speakers of calls. Tests plug in synthetic ones.
    pub audio: Arc<dyn AudioBackend>,
    /// The cameras and screens of calls and the QR scanner. Tests plug in synthetic ones.
    pub video: Arc<dyn VideoBackend>,
    /// The platform's check that the person at the keyboard owns the device, for the app lock.
    /// [`AppConfig::new`] uses one with no method, so a test never reaches the system bus or
    /// a real fingerprint reader. The binary sets `gacast_platform::system_verifier()`.
    pub verifier: Arc<dyn UserVerifier>,
    /// The open-file dialog of Import layout. [`AppConfig::new`] uses one that shows nothing, so
    /// a test never opens a real dialog. The binary sets `gacast_platform::SystemFilePicker`.
    pub file_picker: Arc<dyn gacast_platform::FilePicker>,
    /// The log book that Settings > General copies and saves. [`AppConfig::new`] has none. The
    /// binary opens one in the data dir and adds its layer to the `tracing` subscriber.
    pub logbook: Option<Arc<LogBook>>,
    /// Shows OS notifications for new messages. [`AppConfig::new`] uses one that shows nothing,
    /// so a test never reaches the desktop; tests plug in `FakeNotifier`. The binary sets
    /// `gacast_platform::system_notifier(APP_ID)`.
    pub notifier: Arc<dyn gacast_platform::Notifier>,
    /// How long the next lock passphrase try waits after five wrong ones. 30 s; tests shorten it.
    pub lock_wait: Duration,
    /// How long one minute of the idle lock setting lasts. A minute; tests shorten it.
    pub idle_minute: Duration,
    /// The language of the window. `Some` fixes it: [`AppConfig::new`] uses English, so a test
    /// finds its widgets by their English names whatever the machine speaks. `None` reads the
    /// choice stored under `ui.language` before the first frame, which is `System` until the
    /// user picks another.
    pub language: Option<Language>,
    /// The operating system's language as it writes it (`de_DE.UTF-8`), which `Language::System`
    /// follows. The binary sets `gacast_platform::system_locale()`. `None` means English.
    pub system_locale: Option<String>,
    /// The layout of the window. `Some` fixes it: [`AppConfig::new`] uses `System`, which is
    /// Light in a headless window. `None` reads the choice stored under `ui.layout` before the
    /// first frame.
    pub layout: Option<LayoutId>,
    /// Whether the first-run setup wizard may show. [`AppConfig::new`] turns it off, so a test
    /// with an empty data dir meets the sign-in screen. The binary sets [`SetupStart::Stored`].
    pub setup: SetupStart,
    /// Start in the tray without a window, and hide the window to the tray when it closes.
    /// The binary sets it from `--background`, which the autostart entry passes. Where the
    /// system shows no tray icon the window opens as usual.
    pub background: bool,
    /// Writes the "start when I sign in" setting of Settings > General. `None` hides the
    /// card. The binary sets an XDG autostart entry when it runs from an AppImage on Linux.
    pub autostart: Option<Rc<dyn gacast_ui::Autostart>>,
    /// Whether the app shows a tray icon where the system has a tray. [`AppConfig::new`]
    /// turns it off, so a test never puts an icon on the desktop. The binary turns it on.
    pub tray: bool,
    /// Whether the app fills the jump list of its taskbar button (Windows) or its dock menu
    /// (macOS). Off in [`AppConfig::new`], on in the binary.
    pub jump_list: bool,
    /// What a jump list task passes before `--action <id>` when it starts gacast, such as
    /// `--data-dir` for a data folder that is not the default.
    pub launch_args: Vec<String>,
    /// The single instance channel this process holds: later starts of gacast send their
    /// action here and end. `None` runs without one.
    pub instance: Option<schnellui::platform::InstanceServer>,
    /// The `--action` this start was given. Joining a voice room waits until the room has
    /// loaded, two minutes at most; actions on a call have none to act on yet.
    pub start_action: Option<ShellAction>,
}

/// Whether the app decides at start to show the first-run setup wizard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupStart {
    /// Never: the window opens as it did before the wizard.
    Off,
    /// By what the data dir holds: the wizard shows when `setup.done` is not set and there is
    /// no account, and resumes at the stored `setup.step`. A dir with accounts and no marker
    /// gets the marker.
    Stored,
}

impl AppConfig {
    /// Probes the OS secret store and asks in the window.
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        let data_dir = data_dir.into();
        Self {
            export_dir: data_dir.join("exports"),
            data_dir,
            passphrase_prompt: None,
            secret_store: SecretStoreChoice::Probe,
            window: WindowSize::default(),
            browser: Arc::new(SystemBrowser),
            file_manager: Arc::new(gacast_platform::SystemFileManager),
            audio: Arc::new(SystemAudio),
            video: Arc::new(PlatformVideo::system()),
            verifier: Arc::new(NoVerifier),
            file_picker: Arc::new(gacast_platform::NoFilePicker),
            logbook: None,
            notifier: Arc::new(gacast_platform::NoNotifier),
            lock_wait: engine::LOCK_WAIT,
            idle_minute: Duration::from_secs(60),
            language: Some(Language::En),
            system_locale: None,
            layout: Some(LayoutId::System),
            setup: SetupStart::Off,
            background: false,
            autostart: None,
            tray: false,
            jump_list: false,
            launch_args: Vec::new(),
            instance: None,
            start_action: None,
        }
    }
}

/// The key of the interface language in the bootstrap's app settings.
pub const SETTING_UI_LANGUAGE: &str = "ui.language";

/// The key of the layout in the bootstrap's app settings: `system` or a built-in id.
pub const SETTING_UI_LAYOUT: &str = "ui.layout";

/// The key of the user's own layouts in the bootstrap's app settings: a JSON list.
pub const SETTING_UI_LAYOUTS: &str = "ui.layouts";

/// The key that says the setup wizard was finished (or not needed): `true`.
pub const SETTING_SETUP_DONE: &str = "setup.done";

/// The key of the step the wizard resumes at: `language`, `appearance`, `sign-in` or `done`.
pub const SETTING_SETUP_STEP: &str = "setup.step";

/// What a device stores about how its window looks.
#[derive(Default)]
struct StoredLook {
    language: Language,
    /// The id under `ui.layout`: `system`, a built-in id or `custom:<uuid>`.
    layout: String,
    /// The user's layouts, as stored.
    layouts: String,
    /// The step the wizard starts at, or `None` when it does not show.
    setup: Option<SetupStep>,
    /// "Check for updates automatically" and "Install updates automatically".
    update: update::UpdateSettings,
    /// Accounts are stored, so the start opens them and the sign-in waits.
    accounts: bool,
}

/// The language and the layout stored on this device. A missing or unreadable choice is the
/// default: `System`. The store opens on a thread of its own: the UI thread touches no
/// database. The open store comes back too, so the engine does not open it a second time.
fn stored_look(
    data_dir: &std::path::Path,
    setup: SetupStart,
) -> (StoredLook, Option<gacast_store::Bootstrap>) {
    let dir = data_dir.to_owned();
    let stored = std::thread::spawn(move || {
        assert_off_ui_thread("GlueSQL");
        let mut boot = gacast_store::Bootstrap::open(&dir)?;
        read_look(&mut boot, setup).map(|look| (look, boot))
    })
    .join();
    match stored {
        Ok(Ok((look, boot))) => (look, Some(boot)),
        Ok(Err(e)) => {
            tracing::warn!("could not read the language and layout: {e}");
            (StoredLook::default(), None)
        }
        Err(_) => (StoredLook::default(), None),
    }
}

/// What [`read_look`] needs of the bootstrap store, so a test can fail its writes.
trait LookStore {
    fn app_setting(&mut self, key: &str) -> gacast_store::Result<Option<String>>;
    fn set_app_setting(&mut self, key: &str, value: &str) -> gacast_store::Result<()>;
    fn remove_app_setting(&mut self, key: &str) -> gacast_store::Result<bool>;
    fn has_accounts(&mut self) -> gacast_store::Result<bool>;
}

impl LookStore for gacast_store::Bootstrap {
    fn app_setting(&mut self, key: &str) -> gacast_store::Result<Option<String>> {
        gacast_store::Bootstrap::app_setting(self, key)
    }
    fn set_app_setting(&mut self, key: &str, value: &str) -> gacast_store::Result<()> {
        gacast_store::Bootstrap::set_app_setting(self, key, value)
    }
    fn remove_app_setting(&mut self, key: &str) -> gacast_store::Result<bool> {
        gacast_store::Bootstrap::remove_app_setting(self, key)
    }
    fn has_accounts(&mut self) -> gacast_store::Result<bool> {
        Ok(!self.list()?.is_empty())
    }
}

/// The language, the layouts and, for [`SetupStart::Stored`], the wizard's start step.
fn read_look(boot: &mut impl LookStore, setup: SetupStart) -> gacast_store::Result<StoredLook> {
    let language = boot.app_setting(SETTING_UI_LANGUAGE)?;
    let layout = boot.app_setting(SETTING_UI_LAYOUT)?;
    let layouts = boot.app_setting(SETTING_UI_LAYOUTS)?;
    // Apart from the look: a marker that cannot be read or written must not cost the
    // language and the layout. Then the wizard does not show.
    let setup = if setup == SetupStart::Stored {
        start_step_or_none(boot)
    } else {
        None
    };
    // Apart from the look too: switches that cannot be read are the defaults.
    let update = update::read_settings(boot).unwrap_or_else(|e| {
        tracing::warn!("could not read the update settings: {e}");
        update::UpdateSettings::default()
    });
    // Apart from the look too: unreadable, the sign-in shows while the restore tries anyway.
    let accounts = boot.has_accounts().unwrap_or_else(|e| {
        tracing::warn!("could not read whether accounts are stored: {e}");
        false
    });
    Ok(StoredLook {
        setup,
        update,
        accounts,
        language: language
            .and_then(|code| Language::from_code(&code))
            .unwrap_or_default(),
        layout: layout.unwrap_or_default(),
        layouts: layouts.unwrap_or_default(),
    })
}

/// [`start_step`], with a failure logged and answered as "no wizard".
fn start_step_or_none(boot: &mut impl LookStore) -> Option<SetupStep> {
    start_step(boot).unwrap_or_else(|e| {
        tracing::warn!("could not decide whether the setup wizard shows: {e}");
        None
    })
}

/// Decides whether the setup wizard shows, and where. It shows with no marker and no account.
/// A dir with accounts and no marker is an upgrade: it never shows the wizard and gets the
/// marker.
fn start_step(boot: &mut impl LookStore) -> gacast_store::Result<Option<SetupStep>> {
    if boot.app_setting(SETTING_SETUP_DONE)?.as_deref() == Some("true") {
        return Ok(None);
    }
    if boot.has_accounts()? {
        boot.set_app_setting(SETTING_SETUP_DONE, "true")?;
        boot.remove_app_setting(SETTING_SETUP_STEP)?;
        return Ok(None);
    }
    let step = boot
        .app_setting(SETTING_SETUP_STEP)?
        .and_then(|code| SetupStep::from_code(&code))
        .unwrap_or(SetupStep::Language);
    Ok(Some(step))
}

/// Noise suppression, echo cancellation and gain control, in that order.
#[doc(hidden)]
pub type Switches = (bool, bool, bool);

/// The UI thread's side of a running app. Not `Send`: keep it on the thread
/// that called [`build`]. Dropping it stops the runtime.
pub struct AppHandle {
    ui: Ui,
    events: mpsc::Receiver<UiMsg>,
    runtime: Option<Runtime>,
    /// True while the device code screen shows, so the ticker wakes the window.
    ticking: Arc<AtomicBool>,
    /// True while a live picture shows, so the window draws at the camera's pace.
    video_ticking: Arc<AtomicBool>,
    /// True while a call's microphone is open, so the window draws its level.
    level_ticking: Arc<AtomicBool>,
    /// True while the window has not followed a slider of the layout in use yet, so it wakes
    /// once the slider has rested.
    slider_ticking: Arc<AtomicBool>,
    /// Leaves the call when the app exits.
    engine: Option<Arc<Engine>>,
    /// Whether Profile was showing when the state was last read, so opening it is noticed once.
    on_profile: AtomicBool,
    /// True while the idle lock is armed, so the ticker wakes the window to check the time.
    idle_ticking: Arc<AtomicBool>,
    /// How long one minute of the idle setting lasts.
    idle_minute: Duration,
    /// When the window last saw input, or the lock was last not waiting for it.
    last_input: Rc<IdleClock>,
    /// Whether the last idle check found the user in a call, so the check after it knows the
    /// call has just ended.
    was_in_call: Cell<bool>,
    /// Goes away by itself when locked or idle.
    away: Rc<RefCell<gacast_core::AutoAway>>,
    /// The users whose presence the adapter was last told to watch.
    watched: RefCell<Vec<gacast_core::UserId>>,
    /// The tray icon, where the system has a tray and the config asked for one.
    tray: Option<tray::TrayMenu>,
    /// The jump list or dock menu, where the system has one and the config asked for it.
    jump_list: Option<jump_list::JumpMenu>,
    /// A voice room this start was asked to join, and until when to wait for it to load.
    pending_join: RefCell<Option<(gacast_core::RoomId, Instant)>>,
    /// Shows the OS notifications that [`gacast_core::notification_for`] allows.
    notifier: Arc<dyn gacast_platform::Notifier>,
    /// The user's call as the last drain left it, for [`gacast_core::call_sound`].
    last_call: RefCell<Option<gacast_core::ActiveCall>>,
}

/// What a click on a link in the UI does: hands the address to `browser` on a thread of its
/// own, since opening a browser or a mail app can block. The browser decides which schemes
/// open.
fn url_opener(browser: Arc<dyn Browser>) -> impl Fn(&str) + 'static {
    move |address| {
        let (Ok(url), browser) = (url::Url::parse(address), browser.clone()) else {
            return;
        };
        std::thread::spawn(move || {
            if let Err(e) = browser.open(&url) {
                tracing::warn!("could not open the browser: {e}");
            }
        });
    }
}

/// What Show in folder beside a saved file does: hands the path to `files` on a thread of its
/// own, since a file manager can take a while to start, and sends a failure back to the UI.
fn folder_opener(files: Arc<dyn gacast_platform::FileManager>, wake: Wake) -> impl Fn(&str) {
    move |path| {
        let (path, files, wake) = (PathBuf::from(path), files.clone(), wake.clone());
        std::thread::spawn(move || {
            if let Err(e) = files.show(&path) {
                tracing::warn!("could not show {} in its folder: {e}", path.display());
                wake.send(UiMsg::ShowFailed(e.message().clone()));
            }
        });
    }
}

/// Builds the app: starts the runtime and the adapter, restores stored
/// accounts in the background, and mounts the UI. The calling thread becomes
/// the UI thread. Run the returned [`App`] with [`AppHandle::run_windowed`],
/// or drive it with schnellui's `Simulator` and [`AppHandle::sync`].
///
/// # Panics
///
/// If the OS refuses to start the runtime's threads.
pub fn build(mut config: AppConfig) -> (App, AppHandle) {
    guard::mark_ui_thread();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("gacast-runtime")
        .enable_all()
        .build()
        .expect("start the tokio runtime");

    let (command_tx, mut command_rx) = tokio::sync::mpsc::unbounded_channel();
    // Before the first frame, so the window never shows in a language it then leaves.
    // The stored layouts are read even when the config fixes both choices: the first Save or
    // Import writes the whole list, so a list that started empty would drop the stored one.
    let (stored, bootstrap) = stored_look(&config.data_dir, config.setup);
    let mut core = Core::new();
    // Before the first frame too, so Settings never shows switches it then flips.
    core.apply(Event::Update(gacast_core::UpdateReport::Loaded {
        supported: update::supported(),
        check: stored.update.check,
        auto: stored.update.auto,
    }));
    if let Some(step) = stored.setup {
        // The step is already stored: what the call returns is for the app to save.
        core.dispatch(Command::StartSetup { step, again: false });
    }
    // Before the first frame too: with an account stored, the window waits for it instead of
    // showing the sign-in until the restore answers.
    if stored.accounts {
        core.apply(Event::Restoring(true));
    }
    let ui = Ui::new(core, Forward(command_tx));
    ui.set_zone(local_offset_ms);
    ui.set_extensions_available(cfg!(feature = "extensions"));
    ui.set_custom_layouts(gacast_ui::layouts::list_from_json(&stored.layouts));
    if config.layout.is_none() {
        ui.set_layout_code(&stored.layout);
    }
    let language = config.language.unwrap_or(stored.language);
    let layout = config.layout;
    ui.set_language(language, config.system_locale.as_deref());
    if let Some(layout) = layout {
        ui.set_layout(layout);
    }
    let system_locale = config.system_locale.clone();
    {
        // Open again on the waiting screen goes to the same browser.
        ui.set_url_opener(url_opener(config.browser.clone()));
    }
    let w = config.window;
    let mut app = ui.mount(w.width, w.height, w.scale);
    // The window host tells when the person last touched the window, for the idle lock.
    let last_input = Rc::new(IdleClock::new());
    // Five idle minutes, in the scale the idle setting runs at.
    let away_after = u64::try_from((config.idle_minute * 5).as_millis()).unwrap_or(u64::MAX);
    let away = Rc::new(RefCell::new(gacast_core::AutoAway::with_limit(
        wall_ms(),
        away_after,
    )));
    app.set_input_observer({
        let last_input = last_input.clone();
        let away = away.clone();
        move || {
            last_input.input();
            away.borrow_mut().input(wall_ms());
        }
    });
    // Windows Hello needs the window that owns its dialog. Other systems never call this.
    app.set_native_window_observer(gacast_platform::set_verify_window);

    let (event_tx, events) = mpsc::channel();
    let redraw = app.redraw_signal();
    let ticking = Arc::new(AtomicBool::new(false));
    runtime.spawn(countdown::tick(ticking.clone(), countdown::PERIOD, {
        let redraw = redraw.clone();
        move || redraw.request_redraw()
    }));
    let video_ticking = Arc::new(AtomicBool::new(false));
    runtime.spawn(countdown::tick(
        video_ticking.clone(),
        countdown::VIDEO_PERIOD,
        {
            let redraw = redraw.clone();
            move || redraw.request_redraw()
        },
    ));
    let level_ticking = Arc::new(AtomicBool::new(false));
    runtime.spawn(countdown::tick(
        level_ticking.clone(),
        countdown::LEVEL_PERIOD,
        {
            let redraw = redraw.clone();
            move || redraw.request_redraw()
        },
    ));
    let slider_ticking = Arc::new(AtomicBool::new(false));
    runtime.spawn(countdown::tick(
        slider_ticking.clone(),
        countdown::SLIDER_PERIOD,
        {
            let redraw = redraw.clone();
            move || redraw.request_redraw()
        },
    ));
    let idle_ticking = Arc::new(AtomicBool::new(false));
    runtime.spawn(countdown::tick(
        idle_ticking.clone(),
        (config.idle_minute / 4).clamp(Duration::from_millis(10), Duration::from_secs(5)),
        {
            let redraw = redraw.clone();
            move || redraw.request_redraw()
        },
    ));
    // Wakes the window now and then so auto-away notices the idle time.
    runtime.spawn(countdown::tick(
        Arc::new(AtomicBool::new(true)),
        (config.idle_minute / 2).clamp(Duration::from_millis(10), Duration::from_secs(30)),
        {
            let redraw = redraw.clone();
            move || redraw.request_redraw()
        },
    ));
    let wake = Wake::new(event_tx, redraw);
    ui.set_folder_opener(folder_opener(config.file_manager.clone(), wake.clone()));
    // A click on a notification brings the window forward and opens its room. Neither the
    // notification daemon nor a toast raises the app by itself. The UI thread opens the room
    // like any other command.
    let notifier = config.notifier.clone();
    notifier.on_click({
        let wake = wake.clone();
        Arc::new(move |room| {
            wake.focus_window();
            wake.send(UiMsg::Command(Command::SelectRoom(room)));
        })
    });
    let prompt = config
        .passphrase_prompt
        .unwrap_or_else(|| Arc::new(UiPrompt(wake.clone())));

    let (queue_tx, queue_rx) = tokio::sync::mpsc::unbounded_channel();
    let link = Arc::new(std::sync::OnceLock::new());
    let matrix = MatrixService::spawn_with(
        runtime.handle().clone(),
        config.data_dir.clone(),
        Arc::new(Sink(queue_tx.clone(), link.clone())),
        // Attachments are saved where a data download goes.
        gacast_matrix::MatrixConfig::default().downloads(config.export_dir.clone()),
    );
    let engine = Engine::new(
        engine::Dirs {
            data: config.data_dir,
            export: config.export_dir,
        },
        matrix.clone(),
        queue_tx,
        config.secret_store,
        prompt,
        config.browser,
        engine::Media {
            audio: config.audio,
            video: config.video,
            verifier: config.verifier,
            file_picker: config.file_picker,
            lock_wait: config.lock_wait,
            logbook: config.logbook,
        },
    );
    engine.set_language(language, system_locale);
    if let Some(boot) = bootstrap {
        engine.adopt_bootstrap(boot);
    }
    let _ = link.set(Arc::downgrade(&engine));
    ui.set_pictures(engine.calls.video().frames().clone());

    let engine_for_drop = engine.clone();
    let updater = update::Updater::new(wake.clone(), stored.update);
    runtime.spawn(updater.clone().run());
    runtime.spawn(engine::pump(engine.clone(), queue_rx, wake));
    runtime.spawn(engine.calls.clone().run_video());
    runtime.spawn(engine.clone().watch_audio_defaults());
    runtime.spawn({
        let engine = engine.clone();
        async move {
            while let Some(command) = command_rx.recv().await {
                match command {
                    Command::Login { .. }
                    | Command::Register { .. }
                    | Command::LoginOAuth { .. }
                    | Command::LoginSso { .. }
                    | Command::LoginDeviceGrant { .. }
                    | Command::LoginQr { .. }
                    | Command::LoginQrScanned { .. } => {
                        // Own task: the passphrase prompt can wait on the user.
                        let engine = engine.clone();
                        tokio::spawn(async move { engine.sign_in(command).await });
                    }
                    Command::CancelLogin => {
                        engine.cancel_sign_in();
                        matrix.send(Command::CancelLogin);
                    }
                    Command::DiscoverServer { .. } => {
                        // Core ended any pending flow; the key it was
                        // preparing and the browser it would open go too.
                        engine.cancel_sign_in();
                        matrix.send(command);
                    }
                    Command::AddExtension { .. }
                    | Command::RemoveExtension { .. }
                    | Command::EnableExtension { .. }
                    | Command::DisableExtension { .. }
                    | Command::GrantCapability { .. }
                    | Command::RevokeCapability { .. }
                    | Command::RestartExtension { .. }
                    | Command::PanelButton { .. } => engine.extension_command(command),
                    Command::JoinCall { room } => {
                        let generation = engine.calls.begin_join();
                        let engine = engine.clone();
                        tokio::spawn(async move { engine.calls.join(room, generation).await });
                    }
                    Command::LeaveCall => {
                        let generation = engine.calls.begin_leave();
                        let engine = engine.clone();
                        tokio::spawn(async move {
                            engine.calls.finish_leave_within_timeout(generation).await
                        });
                    }
                    Command::SetMuted(muted) => engine.calls.set_muted(muted).await,
                    Command::SetDeafened(deafened) => engine.calls.set_deafened(deafened).await,
                    Command::SetCallVolume {
                        user,
                        audio,
                        volume,
                    } => {
                        engine.calls.set_volume(user.clone(), audio, volume).await;
                        engine.save_call_volume(user, audio, volume).await;
                    }
                    Command::SelectAudioInput(name) => {
                        engine.calls.set_input(Some(name.clone()));
                        engine.recorder.set_input(Some(&name));
                        engine
                            .save_setting(engine::SETTING_AUDIO_INPUT, Some(name))
                            .await;
                    }
                    Command::SetPresence(kind) => {
                        engine
                            .save_setting(engine::SETTING_PRESENCE, Some(kind.as_str().to_owned()))
                            .await;
                        matrix.send(command);
                    }
                    Command::SetSendTyping(on) => {
                        engine
                            .save_setting(engine::SETTING_SEND_TYPING, Some(on.to_string()))
                            .await;
                        matrix.send(command);
                    }
                    Command::SetNoiseSuppression(on) => {
                        engine.calls.set_noise_suppression(on).await;
                        engine
                            .save_setting(engine::SETTING_NOISE_SUPPRESSION, Some(on.to_string()))
                            .await;
                    }
                    Command::SetLinkPreviews(on) => {
                        engine
                            .save_setting(engine::SETTING_LINK_PREVIEWS, Some(on.to_string()))
                            .await;
                    }
                    Command::SetRoomGroups(groups) => {
                        engine
                            .save_setting(engine::SETTING_ROOM_GROUPS, groups.encode())
                            .await;
                    }
                    // Each is stored only while it differs from its default.
                    Command::SetRailSettings(rail) => {
                        let default = gacast_core::RailSettings::default();
                        engine
                            .save_setting(
                                engine::SETTING_RAIL_SUB_SPACES,
                                (rail.sub_spaces != default.sub_spaces)
                                    .then(|| rail.sub_spaces.to_string()),
                            )
                            .await;
                        engine
                            .save_setting(
                                engine::SETTING_RAIL_EMPTY_SERVERS,
                                (rail.empty_servers != default.empty_servers)
                                    .then(|| rail.empty_servers.to_string()),
                            )
                            .await;
                    }
                    // Off is the default and is not stored.
                    Command::SetRoomChanges(on) => {
                        engine
                            .save_setting(engine::SETTING_ROOM_CHANGES, on.then(|| on.to_string()))
                            .await;
                    }
                    Command::SetPeerVerification(on) => {
                        engine
                            .save_setting(
                                engine::SETTING_PEER_VERIFICATION,
                                on.then(|| on.to_string()),
                            )
                            .await;
                    }
                    Command::SetNotifications(on) => {
                        engine
                            .save_setting(engine::SETTING_NOTIFICATIONS, Some(on.to_string()))
                            .await;
                    }
                    Command::SetNotificationContent(on) => {
                        engine
                            .save_setting(
                                engine::SETTING_NOTIFICATION_CONTENT,
                                Some(on.to_string()),
                            )
                            .await;
                    }
                    // On is the default and is not stored.
                    Command::SetCallNotifications(on) => {
                        engine
                            .save_setting(
                                engine::SETTING_CALL_NOTIFICATIONS,
                                (!on).then(|| on.to_string()),
                            )
                            .await;
                    }
                    Command::SetSpacePinned { all, .. } => {
                        // Nothing pinned is the default, and a default is not stored.
                        let stored = (!all.is_empty()).then(|| {
                            all.iter()
                                .map(|id| id.as_str())
                                .collect::<Vec<_>>()
                                .join("\n")
                        });
                        engine
                            .save_setting(engine::SETTING_PINNED_SPACES, stored)
                            .await;
                    }
                    Command::SetSendReadReceipts(on) => {
                        engine
                            .save_setting(engine::SETTING_SEND_READ_RECEIPTS, Some(on.to_string()))
                            .await;
                    }
                    Command::SetEchoCancellation(on) => {
                        engine.calls.set_echo_cancellation(on).await;
                        engine
                            .save_setting(engine::SETTING_ECHO_CANCELLATION, Some(on.to_string()))
                            .await;
                    }
                    Command::SetGainControl(on) => {
                        engine.calls.set_gain_control(on).await;
                        engine
                            .save_setting(engine::SETTING_GAIN_CONTROL, Some(on.to_string()))
                            .await;
                    }
                    Command::SetVoiceGate(gate) => {
                        engine.calls.set_voice_gate(gate).await;
                        engine
                            .save_setting(
                                engine::SETTING_VOICE_GATE,
                                Some(calls::encode_gate(gate)),
                            )
                            .await;
                    }
                    Command::SetInputLevel(percent) => {
                        engine.calls.set_input_level(percent).await;
                        engine.recorder.set_level(percent);
                        engine
                            .save_setting(engine::SETTING_INPUT_LEVEL, Some(percent.to_string()))
                            .await;
                    }
                    Command::SetOutputLevel(percent) => {
                        engine.calls.set_output_level(percent);
                        engine.player.set_level(percent);
                        engine
                            .save_setting(engine::SETTING_OUTPUT_LEVEL, Some(percent.to_string()))
                            .await;
                    }
                    Command::SetDenoiseDevice(device) => {
                        engine.calls.set_denoise_device(&device).await;
                        engine
                            .save_setting(
                                engine::SETTING_DENOISE_DEVICE,
                                Some(denoise::encode(&device)),
                            )
                            .await;
                    }
                    Command::SelectAudioOutput(name) => {
                        engine.calls.set_output(Some(name.clone()));
                        engine.player.set_output(Some(&name));
                        engine
                            .save_setting(engine::SETTING_AUDIO_OUTPUT, Some(name))
                            .await;
                    }
                    Command::StartAudio {
                        room,
                        media,
                        from_ms,
                    } => {
                        let output = engine.calls.output();
                        if let Some(load) =
                            engine
                                .player
                                .start(room, media, from_ms, output.as_deref(), false)
                        {
                            matrix.send(load);
                        }
                    }
                    Command::StartVideo {
                        room,
                        media,
                        from_ms,
                    } => {
                        let output = engine.calls.output();
                        if let Some(load) =
                            engine
                                .player
                                .start(room, media, from_ms, output.as_deref(), true)
                        {
                            matrix.send(load);
                        }
                    }
                    Command::PauseAudio => engine.player.pause(),
                    Command::SeekAudio { position_ms, .. } => engine.player.seek(position_ms),
                    Command::StopAudio => engine.player.stop(),
                    Command::SetVideoMuted(on) => engine.player.set_video_muted(on),
                    // Core sends `StartAudio` for these.
                    Command::PlayAudio { .. } => {}
                    Command::StartRecording { room, thread } => {
                        let input = engine.calls.input();
                        engine.recorder.start_in(room, thread, input.as_deref());
                    }
                    Command::CancelRecording => engine.recorder.cancel(),
                    Command::SendRecording => engine.recorder.finish(),
                    Command::SetCamera(on) => {
                        if on {
                            engine.calls.video().refresh();
                        }
                        engine.calls.video_command(VideoCmd::Camera(on));
                    }
                    Command::StartScreenShare(choice) => {
                        engine.calls.video_command(VideoCmd::Screen(choice));
                    }
                    Command::StopScreenShare => engine.calls.video_command(VideoCmd::StopScreen),
                    Command::SelectCamera(name) => {
                        engine.calls.video().set_camera_choice(Some(name.clone()));
                        engine
                            .save_setting(engine::SETTING_CAMERA, Some(name))
                            .await;
                        // A camera that is on switches over to the new one.
                        engine.calls.restart_camera();
                        // So does a preview that is on.
                        let video = engine.calls.video().clone();
                        if video.preview_wanted() {
                            let generation = video.begin_preview();
                            let video = video.clone();
                            tokio::spawn(async move { video.start_preview(generation).await });
                        }
                        // So does a scanner that is looking.
                        if let Some(purpose) = video.scan_purpose() {
                            let generation = video.begin_scan(purpose);
                            tokio::spawn(async move { video.start_scan(generation).await });
                        }
                    }
                    Command::StartQrScan(purpose) => {
                        let video = engine.calls.video().clone();
                        video.refresh();
                        let generation = video.begin_scan(purpose);
                        tokio::spawn(async move { video.start_scan(generation).await });
                    }
                    Command::StopQrScan => engine.calls.video().stop_scan(),
                    Command::TestMicrophone(on) => engine.calls.test_microphone(on),
                    Command::RunEchoSetup {
                        input,
                        output,
                        open_input,
                        open_output,
                    } => {
                        let engine = engine.clone();
                        tokio::spawn(async move {
                            engine
                                .run_echo_setup((input, output), (open_input, open_output))
                                .await;
                        });
                    }
                    Command::CancelEchoSetup => engine.calls.cancel_echo_setup(),
                    Command::RemoveEchoProfile { input, output } => {
                        engine.calls.remove_echo_profile(&input, &output);
                        engine.save_echo_profile(None, &input, &output).await;
                    }
                    Command::PreviewCamera(on) => {
                        let video = engine.calls.video().clone();
                        if on {
                            let generation = video.begin_preview();
                            tokio::spawn(async move { video.start_preview(generation).await });
                        } else {
                            video.stop_preview();
                        }
                    }
                    Command::SetCallServer(server) => {
                        engine.calls.set_call_server(server.clone());
                        engine
                            .save_setting(engine::SETTING_CALL_SERVER, server)
                            .await;
                    }
                    Command::Unlock => {
                        let engine = engine.clone();
                        tokio::spawn(async move { engine.unlock().await });
                    }
                    Command::UnlockWithPassphrase(passphrase) => {
                        let engine = engine.clone();
                        tokio::spawn(
                            async move { engine.unlock_with_passphrase(passphrase).await },
                        );
                    }
                    Command::SetLock {
                        enabled,
                        idle_minutes,
                    } => {
                        let e = engine.clone();
                        engine.after_settings(async move {
                            e.set_lock(enabled, idle_minutes).await;
                        });
                    }
                    Command::SetLanguage(code) => {
                        if let Some(language) = Language::from_code(&code) {
                            let system = engine.language_system();
                            engine.set_language(language, system);
                        }
                        engine.save_app_setting(SETTING_UI_LANGUAGE, code).await;
                    }
                    Command::SaveSetupStep(step) => {
                        engine
                            .save_app_setting(SETTING_SETUP_STEP, step.code().to_owned())
                            .await;
                    }
                    Command::FinishSetup => {
                        engine
                            .save_app_setting(SETTING_SETUP_DONE, "true".to_owned())
                            .await;
                        engine.forget_app_setting(SETTING_SETUP_STEP).await;
                    }
                    Command::SetLayout(code) => {
                        engine.save_app_setting(SETTING_UI_LAYOUT, code).await;
                    }
                    Command::CheckForUpdates | Command::InstallUpdate => {
                        let install = command == Command::InstallUpdate;
                        let updater = updater.clone();
                        tokio::spawn(async move { updater.requested(install).await });
                    }
                    Command::SetUpdateCheck(on) => {
                        updater.set_check(on);
                        engine
                            .save_app_switch(update::SETTING_UPDATE_CHECK, on)
                            .await;
                    }
                    Command::SetAutoUpdate(on) => {
                        updater.set_auto(on);
                        engine
                            .save_app_switch(update::SETTING_UPDATE_AUTO, on)
                            .await;
                    }
                    Command::SetLayouts(json) => {
                        engine.save_app_setting(SETTING_UI_LAYOUTS, json).await;
                    }
                    Command::ExportLayout { name, json } => {
                        let engine = engine.clone();
                        tokio::spawn(async move { engine.export_layout(name, json).await });
                    }
                    Command::ImportLayout { title, filter } => {
                        let engine = engine.clone();
                        let request = gacast_platform::PickRequest {
                            title,
                            filter,
                            extensions: vec!["json".to_owned()],
                        };
                        tokio::spawn(async move { engine.import_layout(request).await });
                    }
                    Command::PickAvatar { title, filter } => {
                        let engine = engine.clone();
                        tokio::spawn(async move { engine.pick_avatar(title, filter).await });
                    }
                    Command::PickKeyFile {
                        direction,
                        title,
                        filter,
                        name,
                    } => {
                        let engine = engine.clone();
                        let request = gacast_platform::PickRequest {
                            title,
                            filter,
                            extensions: vec!["txt".to_owned()],
                        };
                        tokio::spawn(async move {
                            engine.pick_key_file(direction, request, name).await;
                        });
                    }
                    Command::ExportLogs { minutes, to_file } => {
                        let engine = engine.clone();
                        tokio::spawn(async move { engine.export_logs(minutes, to_file).await });
                    }
                    Command::LoadLogs { minutes } => {
                        let engine = engine.clone();
                        tokio::spawn(async move { engine.load_logs(minutes).await });
                    }
                    Command::ExportRoomKeys { .. } => {
                        let engine = engine.clone();
                        tokio::spawn(async move { engine.export_room_keys(command).await });
                    }
                    Command::AttachFile {
                        room,
                        title,
                        thread,
                        spoiler,
                    } => {
                        let engine = engine.clone();
                        tokio::spawn(async move {
                            engine.attach_file(room, title, thread, spoiler).await;
                        });
                    }
                    Command::PickRoomAvatar { room, title } => {
                        let engine = engine.clone();
                        tokio::spawn(async move { engine.pick_room_avatar(room, title).await });
                    }
                    Command::SetStoragePassphrase(new) => {
                        let e = engine.clone();
                        engine.after_settings(async move {
                            e.set_storage_passphrase(new.into()).await;
                        });
                    }
                    Command::ChangeStoragePassphrase { current, new } => {
                        let e = engine.clone();
                        engine.after_settings(async move {
                            e.change_storage_passphrase(current.into(), new.into())
                                .await;
                        });
                    }
                    Command::RemoveStoragePassphrase { current } => {
                        let e = engine.clone();
                        engine.after_settings(async move {
                            e.remove_storage_passphrase(current.into()).await;
                        });
                    }
                    Command::SetLockPassphrase(passphrase) => {
                        let e = engine.clone();
                        engine.after_settings(async move {
                            e.set_lock_passphrase(passphrase).await;
                        });
                    }
                    Command::Lock => {
                        // Stop active local media capture/playback and tear down loopback video
                        // servers when locking the app.
                        engine.player.clear_for_lock();
                        engine.recorder.cancel();
                        engine.calls.test_microphone(false);
                        engine.calls.cancel_echo_setup();
                        engine.calls.video().stop_scan();
                        engine.calls.video().stop_preview();
                    }
                    Command::SwitchAccount(ref id) => {
                        // The call belongs to the account that goes away.
                        engine.calls.leave_within_timeout().await;
                        // Stop the outgoing account's extensions before switching so its queued
                        // commands cannot race into the incoming account's Matrix session.
                        if let Some(prev) = engine.active_account()
                            && prev != *id
                        {
                            engine.deactivate_extensions(&prev).await;
                        }
                        let next = id.clone();
                        matrix.send(command);
                        // Extensions are per account: follow the switch.
                        engine.activate_extensions(&next);
                        engine.load_call_settings(&next);
                    }
                    Command::ExportData => {
                        let engine = engine.clone();
                        tokio::spawn(async move { engine.export_data().await });
                    }
                    Command::SignOut => {
                        // The leave event needs the session that signing out ends.
                        engine.calls.leave_within_timeout().await;
                        matrix.send(command);
                    }
                    other => matrix.send(other),
                }
            }
        }
    });
    // With the lock on, the start waits for an unlock before it restores any account.
    runtime.spawn(async move { engine.start().await });
    ui.set_autostart(config.autostart.clone());
    // The tray icon, and with --background the start in it.
    let tray = if config.tray {
        tray::TrayMenu::install(&mut app, &ui, config.background)
    } else {
        None
    };
    // The jump list of the taskbar button, or the dock menu.
    let jump_list = if config.jump_list {
        jump_list::JumpMenu::install(&mut app, &ui, config.launch_args.clone())
    } else {
        None
    };
    // A later start of gacast hands its action over and ends.
    if let Some(server) = config.instance.take() {
        let (ui, redraw) = (ui.clone(), app.redraw_signal());
        app.serve_instance(server, move |message| {
            on_instance_message(&ui, &redraw, &message);
        });
    }
    let pending_join = match config.start_action.take() {
        Some(ShellAction::Join(room)) => Some((room, Instant::now() + START_JOIN_PATIENCE)),
        Some(other) => {
            tracing::info!("nothing to do for {} at the start", other.id());
            None
        }
        None => None,
    };

    (
        app,
        AppHandle {
            tray,
            jump_list,
            pending_join: RefCell::new(pending_join),
            level_ticking,
            slider_ticking,
            ui,
            events,
            runtime: Some(runtime),
            ticking,
            video_ticking,
            engine: Some(engine_for_drop),
            on_profile: AtomicBool::new(false),
            idle_ticking,
            idle_minute: config.idle_minute,
            last_input,
            was_in_call: Cell::new(false),
            away,
            watched: RefCell::new(Vec::new()),
            notifier,
            last_call: RefCell::new(None),
        },
    )
}

/// Commands from background tasks or OS callbacks that are safe to process while the app is
/// locked. Everything else (for example notification clicks or late file-picker results) is
/// dropped so it cannot act on the unlocked session behind the lock screen.
fn allowed_while_locked(cmd: &Command) -> bool {
    matches!(
        cmd,
        Command::Unlock
            | Command::UnlockWithPassphrase(_)
            | Command::Lock
            | Command::StopQrScan
            | Command::PreviewCamera(false)
            | Command::TestMicrophone(false)
            | Command::AutoAway(_)
            | Command::WatchPresence(_)
    )
}

impl AppHandle {
    pub fn ui(&self) -> &Ui {
        &self.ui
    }

    /// What the device settings in the store hold for `key` right now. The app keeps its store
    /// open, so a test cannot open it a second time while the app runs; this reads through the
    /// app's own handle instead. `None` for a key that was never saved.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn stored_setting(&self, key: &'static str) -> Option<String> {
        let (runtime, engine) = (self.runtime.as_ref()?, self.engine.as_ref()?);
        runtime.block_on(engine.app_setting(key))
    }

    /// Applies what the runtime has sent: events to core and the UI, passphrase
    /// requests to the dialog. Returns how many it applied.
    pub fn drain(&self) -> usize {
        let mut n = 0;
        while let Ok(msg) = self.events.try_recv() {
            n += 1;
            match msg {
                UiMsg::Event(event) => self.apply(event),
                UiMsg::Scanned(code) => self.scanned(code),
                UiMsg::ShowFailed(why) => self.ui.show_in_folder_failed(why),
                UiMsg::Command(command) => {
                    if !self.ui.with_state(|s| s.lock.locked) || allowed_while_locked(&command) {
                        self.ui.dispatch(command);
                    }
                }
                UiMsg::Prompt { request, reply } => {
                    self.ui.prompt_passphrase(request, move |answer| {
                        let _ = reply.send(answer);
                    });
                }
            }
        }
        self.sound_call_changes();
        self.list_cameras_for_profile();
        self.lock_when_idle();
        self.away_when_idle();
        self.watch_presence();
        n
    }

    /// Goes away while the app is locked or idle, and comes back on input. Never during a
    /// call. The adapter keeps a chosen away or offline as it is.
    fn away_when_idle(&self) {
        let (locked, in_call) = self.ui.with_state(|s| (s.lock.locked, in_call(s)));
        let change = self.away.borrow_mut().tick(wall_ms(), locked, in_call);
        if let Some(away) = change {
            self.ui.dispatch(Command::AutoAway(away));
        }
    }

    /// Tells the adapter whose presence the user can see, when that changed.
    fn watch_presence(&self) {
        let now = self.ui.with_state(gacast_core::watched);
        if *self.watched.borrow() != now {
            self.watched.replace(now.clone());
            self.ui.dispatch(Command::WatchPresence(now));
        }
    }

    /// For tests: the window saw input, as the native host reports it.
    #[doc(hidden)]
    pub fn note_input(&self) {
        self.last_input.input();
        self.away.borrow_mut().input(wall_ms());
    }

    /// Locks after `idle_minutes` without input. Never during a call: the timer starts again
    /// when the call ends. Core refuses the lock when nothing can unlock the app.
    fn lock_when_idle(&self) {
        let (armed, minutes, in_call) = self.ui.with_state(|s| {
            (
                s.lock.enabled && !s.lock.locked,
                s.lock.idle_minutes,
                in_call(s),
            )
        });
        let armed = armed && minutes > 0;
        self.idle_ticking.store(armed, Ordering::Relaxed);
        let was_in_call = self.was_in_call.replace(armed && in_call);
        if !armed || in_call {
            self.last_input.reset(None);
            return;
        }
        if was_in_call {
            // The call ended since the last check, which may be a while ago when frames are
            // slow. The idle time counts from now, not from that last check.
            self.last_input.reset(None);
        }
        let limit = self.idle_minute * minutes;
        self.last_input.limit.set(Some(limit));
        if self.last_input.expired.get() || self.last_input.idle() >= limit {
            self.last_input.reset(None);
            self.ui.dispatch(Command::Lock);
        }
    }

    /// The pictures of the running app: other people's cameras and screens, our own preview and
    /// the QR scanner's camera. Each is a slot that only keeps the newest frame.
    pub fn video_frames(&self) -> VideoFrames {
        self.engine
            .as_ref()
            .map(|e| e.calls.video().frames().clone())
            .unwrap_or_default()
    }

    /// For tests: runs `f` on a runtime thread when a join has connected and has not yet
    /// installed the live call, the window in which a click finds no call to tell.
    #[doc(hidden)]
    pub fn on_join_connected(&self, f: impl Fn() + Send + Sync + 'static) {
        if let Some(e) = &self.engine {
            e.calls.set_join_hook(Arc::new(f));
        }
    }

    /// For tests: the noise suppression, echo cancellation and gain control switches of the
    /// live call's microphone chain (none without a call), and of the settings the next call
    /// reads.
    #[doc(hidden)]
    pub fn mic_switches(&self) -> (Option<Switches>, Switches) {
        match &self.engine {
            Some(e) => (e.calls.live_mic_flags(), e.calls.settings_mic_flags()),
            None => (None, (true, true, true)),
        }
    }

    /// For tests: the voice gate of the live call's microphone chain, none without a call.
    #[doc(hidden)]
    pub fn mic_gate(&self) -> Option<gacast_media::GateSettings> {
        self.engine.as_ref()?.calls.live_voice_gate()
    }

    /// The scanner read a code. What the camera view is for (core's `qr_scan`) decides which
    /// command the bytes become.
    fn scanned(&self, code: Vec<u8>) {
        let (locked, purpose, server) = self.ui.with_state(|s| {
            (
                s.lock.locked,
                s.qr_scan,
                s.login_methods.as_ref().map(|(server, _)| server.clone()),
            )
        });
        if locked {
            return;
        }
        match purpose {
            // The camera stays open until the flow moves on, so a wrong code can be retried.
            Some(QrPurpose::Verification) => {
                self.ui.dispatch(Command::ScanVerificationQr(code));
            }
            Some(QrPurpose::Login) => {
                if let Some(server) = server {
                    // A scan replaces the code this screen was showing.
                    self.ui.dispatch(Command::CancelLogin);
                    self.ui.dispatch(Command::LoginQrScanned {
                        server,
                        flow: 0,
                        data: code,
                    });
                    self.ui.dispatch(Command::StopQrScan);
                }
            }
            Some(QrPurpose::LinkDevice) => {
                self.ui.dispatch(Command::CancelLinkDevice);
                self.ui.dispatch(Command::LinkDeviceScanned {
                    flow: 0,
                    data: code,
                });
                self.ui.dispatch(Command::StopQrScan);
            }
            None => {}
        }
    }

    /// Profile's video section shows the cameras, so they are listed when Profile opens and not
    /// at sign-in. Listing never asks for camera permission, so this only saves the work.
    /// Opening Profile is local to core, so the app notices it here, once per opening.
    fn list_cameras_for_profile(&self) {
        let on_profile = self
            .ui
            .with_state(|s| s.selection == gacast_core::Selection::Profile);
        let was = self.on_profile.swap(on_profile, Ordering::Relaxed);
        if on_profile
            && !was
            && let (Some(runtime), Some(engine)) = (&self.runtime, &self.engine)
        {
            let video = engine.calls.video().clone();
            runtime.spawn(async move { video.publish_cameras().await });
        }
    }

    /// Applies one event.
    fn apply(&self, event: Event) {
        if let Event::NotifyCandidate(candidate) = &event {
            self.notify(candidate);
        }
        // Before core applies it: core remembers the room, so the call rings once.
        if let Event::CallStarted { room, caller } = &event {
            self.ring(room, caller);
        }
        let signed_out = matches!(event, Event::SignedOut(_));
        self.ui.apply_event(event);
        if signed_out {
            // Core leaves the choice of the next account to the app.
            let next = self.ui.with_state(|s| {
                if s.active_account.is_none() {
                    s.accounts.first().map(|a| a.id.clone())
                } else {
                    None
                }
            });
            if let Some(id) = next {
                self.ui.dispatch(Command::SwitchAccount(id));
            }
        }
    }

    /// Shows the notification for `candidate`, if core's rules allow one.
    fn notify(&self, candidate: &gacast_core::NotifyCandidate) {
        let focused = self.ui.window_focused();
        let Some(n) = self
            .ui
            .with_state(|s| gacast_core::notification_for(s, candidate, focused))
        else {
            return;
        };
        let shown = gacast_platform::DesktopNotification {
            room: n.room,
            title: gacast_ui::i18n::render(&self.ui.locale(), &n.title),
            body: n.body,
        };
        self.show_notification(shown);
    }

    /// Rings for the call `caller` started in `room` and shows its notification, as far as
    /// core's rules allow.
    fn ring(&self, room: &gacast_core::RoomId, caller: &gacast_core::CallMember) {
        let focused = self.ui.window_focused();
        let Some((alert, output)) = self.ui.with_state(|s| {
            gacast_core::call_alert_for(s, room, caller, focused)
                .map(|alert| (alert, s.audio.output.clone()))
        }) else {
            return;
        };
        self.chime(gacast_core::CallSound::Ring, output);
        if let Some(title) = alert.title {
            self.show_notification(gacast_platform::DesktopNotification {
                room: alert.room,
                title: gacast_ui::i18n::render(&self.ui.locale(), &title),
                body: None,
            });
        }
    }

    /// Plays the sound a change of the user's call is due: someone came or went, or the user
    /// left. Compares with the call the last drain saw.
    fn sound_call_changes(&self) {
        let (sound, output) = {
            let mut last = self.last_call.borrow_mut();
            let Some((now, output)) = self.ui.with_state(|s| {
                (s.active_call != *last).then(|| (s.active_call.clone(), s.audio.output.clone()))
            }) else {
                return;
            };
            let sound = gacast_core::call_sound(last.as_ref(), now.as_ref());
            *last = now;
            (sound, output)
        };
        if let Some(sound) = sound {
            self.chime(sound, output);
        }
    }

    /// Plays `sound` once through the speakers `output`.
    fn chime(&self, sound: gacast_core::CallSound, output: Option<String>) {
        if let Some(engine) = &self.engine {
            engine.player.chime(sound, output);
        }
    }

    /// Shows `shown`. The notifier talks to a system service, so it runs on a blocking thread
    /// of the runtime.
    fn show_notification(&self, shown: gacast_platform::DesktopNotification) {
        let notifier = self.notifier.clone();
        let Some(runtime) = self.runtime.as_ref() else {
            return;
        };
        runtime.spawn_blocking(move || {
            if let Err(e) = notifier.show(&shown) {
                tracing::debug!("no notification: {e}");
            }
        });
    }

    /// The window host's per-frame hook: drain, then the region updates.
    pub fn pump(&self) -> Option<WindowUpdate> {
        self.drain();
        self.sync_ticker();
        self.sync_level();
        let update = self.ui.updates();
        // After the updates, which apply a slider edit once it has rested.
        self.sync_slider_ticker();
        // The tray menu follows the call and the favourites. Only a change reaches the system.
        if let Some(tray) = &self.tray {
            tray.refresh(&self.ui);
        }
        if let Some(jump_list) = &self.jump_list {
            jump_list.refresh(&self.ui);
        }
        self.join_when_loaded();
        update
    }

    /// Joins the voice room the start was asked to join, once it has loaded and the app is
    /// unlocked. Gives up after [`START_JOIN_PATIENCE`].
    fn join_when_loaded(&self) {
        let Some((room, until)) = self.pending_join.borrow().clone() else {
            return;
        };
        if Instant::now() > until {
            tracing::info!("{room} did not load in time to join its call");
            self.pending_join.replace(None);
            return;
        }
        if self
            .ui
            .with_state(|s| !s.lock.locked && actions::joinable(s, &room))
        {
            self.pending_join.replace(None);
            self.ui.dispatch(Command::JoinCall { room });
        }
    }

    /// Tells the ticker whether a slider edit still waits to reach the whole window.
    fn sync_slider_ticker(&self) {
        self.slider_ticking
            .store(self.ui.slider_edit_pending(), Ordering::Relaxed);
    }

    /// Tells the ticker whether the device code screen needs a frame a second.
    fn sync_ticker(&self) {
        let device = self
            .ui
            .with_state(|s| matches!(s.auth, AuthState::DeviceGrant { .. }));
        // A call counts its seconds, so it needs the same frame a second. An unpin's Undo
        // line also needs it, so it goes on time without further input.
        self.ticking.store(
            device || self.ui.shows_call_clock() || self.ui.pin_undo_pending(),
            Ordering::Relaxed,
        );
        self.video_ticking
            .store(self.ui.shows_video(), Ordering::Relaxed);
        self.level_ticking.store(
            self.ui.shows_mic_level() || self.ui.shows_mic_meter(),
            Ordering::Relaxed,
        );
    }

    /// Hands the microphone's level to the call bar, and its meter to Settings.
    fn sync_level(&self) {
        let (percent, speaking) = self
            .engine
            .as_ref()
            .map_or((0, false), |e| e.calls.mic_level());
        self.ui.set_mic_level(percent, speaking);
        let recording = self.engine.as_ref().and_then(|e| e.recorder.level());
        self.ui.set_record_level(recording.unwrap_or(0));
        let meter = self
            .engine
            .as_ref()
            .and_then(|e| e.calls.mic_meter())
            .unwrap_or_default();
        self.ui.set_mic_meter(meter);
    }

    /// The same for a simulator: drain, then apply the updates to `app`.
    pub fn sync(&self, app: &mut App) {
        self.drain();
        self.sync_level();
        self.ui.sync(app);
    }

    /// Opens the window and runs until it closes.
    ///
    /// # Errors
    ///
    /// If the window host fails.
    pub fn run_windowed(mut self, app: App, title: &str) -> Result<(), Box<dyn std::error::Error>> {
        app.run_windowed_with_viewport_updates(title, move |size| {
            // The call's layout follows the window.
            self.ui.set_window_size(size.width, size.height);
            // Restart now, after an update was installed: stop as a closed window does, then
            // start this program again.
            if self.ui.take_restart_request() {
                self.relaunch();
            }
            self.pump()
        })
    }

    /// Stops the app as dropping it does, starts this program again and ends this process.
    fn relaunch(&mut self) -> ! {
        let (program, args) = restart_command(
            std::env::var_os("APPIMAGE"),
            std::env::current_exe().unwrap_or_default(),
            std::env::args_os().skip(1).collect(),
        );
        self.stop();
        // This process holds the single instance channel until it exits: the new one waits
        // for it instead of handing itself over.
        if let Err(e) = std::process::Command::new(&program)
            .args(&args)
            .env(RESTART_ENV, std::process::id().to_string())
            .spawn()
        {
            tracing::warn!("could not start {} again: {e}", program.display());
        }
        std::process::exit(0)
    }
}

/// Set for a process that [`AppHandle::relaunch`] started, to the id of the process that
/// started it. The new process waits for the old one to give up the single instance channel.
pub const RESTART_ENV: &str = "GACAST_RESTARTED_FROM";

/// How long dropping the app waits for the Matrix adapter to stop its sync.
const MATRIX_SHUTDOWN_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// What starts this program again: the AppImage when it runs from one (the executable inside
/// it is gone once the image is replaced), else the executable itself, with the same arguments.
fn restart_command(
    appimage: Option<std::ffi::OsString>,
    exe: std::path::PathBuf,
    args: Vec<std::ffi::OsString>,
) -> (std::path::PathBuf, Vec<std::ffi::OsString>) {
    // A restart is asked for in the window, so the new process opens one too, and does not
    // do the start's action a second time.
    let mut kept = Vec::with_capacity(args.len());
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg.as_os_str() == gacast_platform::BACKGROUND_ARG {
            continue;
        }
        if arg.as_os_str() == ACTION_ARG {
            args.next();
            continue;
        }
        if arg
            .to_str()
            .is_some_and(|a| a.starts_with(&format!("{ACTION_ARG}=")))
        {
            continue;
        }
        kept.push(arg);
    }
    let args = kept;
    match appimage.filter(|p| !p.is_empty()) {
        Some(image) => (image.into(), args),
        None => (exe, args),
    }
}

impl Drop for AppHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

impl AppHandle {
    /// The shutdown of dropping the app: calls, sync and runtime end in order.
    fn stop(&mut self) {
        // Answer an open passphrase prompt, so the blocked runtime thread
        // returns and shutdown does not wait for its timeout.
        self.ui.cancel_passphrase();
        // Leave the call before the runtime stops, so the others see us go. A channel rather
        // than `block_on`: the handle may be dropped inside another runtime.
        if let (Some(runtime), Some(engine)) = (&self.runtime, &self.engine) {
            let (done, wait) = mpsc::channel();
            let engine = engine.clone();
            runtime.spawn(async move {
                engine.calls.leave_within_timeout().await;
                let _ = done.send(());
            });
            let _ = wait.recv_timeout(calls::LEAVE_TIMEOUT + std::time::Duration::from_secs(1));
        }
        // Stop the sync and the account's tasks while the runtime still takes work. Left to
        // the runtime's shutdown, the sync stops on a runtime that no longer takes blocking
        // work, and the SDK's state store panics on a write it could not run.
        if let Some(engine) = &self.engine
            && !engine.stop_matrix(MATRIX_SHUTDOWN_WAIT)
        {
            tracing::warn!("the Matrix adapter did not stop in {MATRIX_SHUTDOWN_WAIT:?}");
        }
        // Close the channel: a prompt not yet shown ends too.
        self.events = mpsc::channel().1;
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(std::time::Duration::from_secs(5));
        }
    }
}

/// The wall clock in milliseconds since the Unix epoch.
fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// How far the machine's time zone is ahead of UTC at `timestamp_ms`, in milliseconds. It
/// asks per timestamp, so a message from summer reads in summer time in winter too. Zero when
/// the zone can't be read.
fn local_offset_ms(timestamp_ms: u64) -> i64 {
    use chrono::{Local, Offset, TimeZone};
    i64::try_from(timestamp_ms)
        .ok()
        .and_then(|ms| Local.timestamp_millis_opt(ms).single())
        .map_or(0, |at| {
            i64::from(at.offset().fix().local_minus_utc()) * 1_000
        })
}

/// Whether the user is in a call. A failed call stays in the state until it is dismissed. It
/// is not joined.
fn in_call(s: &gacast_core::AppState) -> bool {
    s.active_call
        .as_ref()
        .is_some_and(|c| !matches!(c.state, gacast_core::CallPhase::Failed(..)))
}

/// Time since the last input. It reads the wall clock, which keeps counting while the machine
/// sleeps (a monotonic Instant does not on Linux and macOS). A clock that moves backwards counts
/// as no idle time. Input that arrives after the deadline does not postpone the lock: it sets
/// `expired`, and the next idle check locks.
struct IdleClock {
    last: Cell<std::time::SystemTime>,
    limit: Cell<Option<Duration>>,
    expired: Cell<bool>,
}

impl IdleClock {
    fn new() -> Self {
        Self {
            last: Cell::new(std::time::SystemTime::now()),
            limit: Cell::new(None),
            expired: Cell::new(false),
        }
    }

    fn idle(&self) -> Duration {
        self.last.get().elapsed().unwrap_or_default()
    }

    /// The window saw input.
    fn input(&self) {
        if self.limit.get().is_some_and(|l| self.idle() >= l) {
            self.expired.set(true);
        } else {
            self.last.set(std::time::SystemTime::now());
        }
    }

    /// Starts counting again from now and forgets the limit.
    fn reset(&self, limit: Option<Duration>) {
        self.limit.set(limit);
        self.expired.set(false);
        self.last.set(std::time::SystemTime::now());
    }
}

#[cfg(test)]
mod tests {
    use gacast_core::LoginMethod;

    use super::*;

    /// A mail link clicked in a message reaches the browser, which hands it to the system.
    #[test]
    fn a_mail_link_reaches_the_browser() {
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let browser = Arc::new(gacast_platform::RecordingBrowser::with_handler(move |u| {
            let _ = tx.lock().unwrap().send(u.to_string());
        }));
        let open = url_opener(browser.clone());
        open("mailto:alice@example.org");
        let got = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the opener asked the browser");
        assert_eq!(got, "mailto:alice@example.org");
        // Not an address at all: nothing opens.
        open("not a url");
        assert!(
            rx.recv_timeout(std::time::Duration::from_millis(200))
                .is_err()
        );
    }

    /// Show in folder hands the saved path to the file manager, and its failure goes back to
    /// the UI thread.
    #[test]
    fn show_in_folder_reaches_the_file_manager_and_a_failure_the_ui() {
        let files = Arc::new(gacast_platform::RecordingFileManager::with_answer(|_| {
            Err(gacast_platform::FileManagerError::new(
                gacast_core::Message::new("folder.gone"),
            ))
        }));
        let (tx, rx) = std::sync::mpsc::channel();
        let open = folder_opener(
            files.clone(),
            Wake::new(tx, schnellui::RedrawSignal::default()),
        );
        open("/home/alice/Downloads/release-notes.pdf");
        match rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(UiMsg::ShowFailed(why)) => assert_eq!(why.id(), "folder.gone"),
            Ok(_) => panic!("another message than the failure"),
            Err(e) => panic!("no failure came back: {e}"),
        }
        assert_eq!(
            files.shown(),
            vec![PathBuf::from("/home/alice/Downloads/release-notes.pdf")]
        );
    }

    /// A bootstrap store in memory whose writes fail, like a full or read-only disk.
    struct ReadOnlyLook {
        settings: std::collections::HashMap<&'static str, &'static str>,
        accounts: bool,
    }

    impl LookStore for ReadOnlyLook {
        fn app_setting(&mut self, key: &str) -> gacast_store::Result<Option<String>> {
            Ok(self.settings.get(key).map(|v| (*v).to_owned()))
        }
        fn set_app_setting(&mut self, _: &str, _: &str) -> gacast_store::Result<()> {
            Err(std::io::Error::from(std::io::ErrorKind::ReadOnlyFilesystem).into())
        }
        fn remove_app_setting(&mut self, _: &str) -> gacast_store::Result<bool> {
            Err(std::io::Error::from(std::io::ErrorKind::ReadOnlyFilesystem).into())
        }
        fn has_accounts(&mut self) -> gacast_store::Result<bool> {
            Ok(self.accounts)
        }
    }

    /// An upgraded dir (accounts, no marker) whose marker cannot be written keeps its language
    /// and layouts, and the wizard does not show.
    #[test]
    fn a_marker_that_cannot_be_written_keeps_the_stored_language_and_layout() {
        let mut boot = ReadOnlyLook {
            settings: [
                (SETTING_UI_LANGUAGE, "de"),
                (SETTING_UI_LAYOUT, "night"),
                (SETTING_UI_LAYOUTS, "[]"),
            ]
            .into(),
            accounts: true,
        };
        assert!(start_step(&mut boot).is_err(), "the marker write fails");
        let look = read_look(&mut boot, SetupStart::Stored).expect("the look reads");
        assert_eq!(look.language, Language::De);
        assert_eq!(look.layout, "night");
        assert_eq!(look.layouts, "[]");
        assert_eq!(look.setup, None);
        assert!(look.accounts, "the start waits for the stored account");
    }

    fn handle_in(core: Core) -> AppHandle {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        handle_sending(core, tx)
    }

    fn handle_sending(core: Core, tx: tokio::sync::mpsc::UnboundedSender<Command>) -> AppHandle {
        let ui = Ui::new(core, Forward(tx));
        ui.set_language(Language::En, None);
        AppHandle {
            ui,
            events: mpsc::channel().1,
            runtime: None,
            ticking: Arc::new(AtomicBool::new(false)),
            video_ticking: Arc::new(AtomicBool::new(false)),
            level_ticking: Arc::new(AtomicBool::new(false)),
            slider_ticking: Arc::new(AtomicBool::new(false)),
            engine: None,
            on_profile: AtomicBool::new(false),
            idle_ticking: Arc::new(AtomicBool::new(false)),
            idle_minute: Duration::from_secs(60),
            last_input: Rc::new(IdleClock::new()),
            was_in_call: Cell::new(false),
            away: Rc::new(RefCell::new(gacast_core::AutoAway::new(0))),
            watched: RefCell::new(Vec::new()),
            notifier: Arc::new(gacast_platform::NoNotifier),
            tray: None,
            jump_list: None,
            pending_join: RefCell::new(None),
            last_call: RefCell::new(None),
        }
    }

    #[test]
    fn the_ticker_follows_the_device_screen() {
        let mut core = Core::new();
        core.dispatch(Command::DiscoverServer {
            server: "h.test".into(),
        });
        core.apply(Event::ServerDiscovered {
            server: "h.test".into(),
            methods: vec![LoginMethod::DeviceGrant],
        });
        let handle = handle_in(core);
        handle.sync_ticker();
        assert!(!handle.ticking.load(Ordering::Relaxed));
        handle.ui.dispatch(Command::LoginDeviceGrant {
            flow: 0,
            server: "h.test".into(),
        });
        handle.ui.apply_event(Event::LoginDeviceCode {
            flow: 1,
            server: "h.test".into(),
            user_code: "ABCD".into(),
            verification_uri: "https://a.test/link".into(),
            expires_at: 90_000,
        });
        handle.sync_ticker();
        assert!(handle.ticking.load(Ordering::Relaxed));
        handle.ui.dispatch(Command::CancelLogin);
        handle.sync_ticker();
        assert!(!handle.ticking.load(Ordering::Relaxed));
    }

    /// A slider of the layout in use waits for the drag to rest. The ticker wakes the window
    /// until then, so the window follows without further input, and stops once it has.
    #[test]
    fn the_window_wakes_until_a_resting_slider_of_the_layout_in_use_is_applied() {
        use gacast_ui::layouts::Group;

        let handle = handle_in(Core::new());
        handle.ui.customize(false);
        handle.ui.editor_save();
        let id = handle.ui.custom_layouts()[0].id.clone();
        handle.ui.choose_custom(&id);
        handle.ui.edit_custom(&id);
        handle.pump();
        assert!(!handle.slider_ticking.load(Ordering::Relaxed));
        // One step of a slider, as one arrow key would make.
        handle.ui.editor_set_number(Group::Radius, "roundness", 4.0);
        assert!(handle.ui.slider_edit_pending());
        handle.pump();
        assert!(handle.slider_ticking.load(Ordering::Relaxed));
        std::thread::sleep(Duration::from_millis(450));
        // The wake the ticker asks for: the window follows, and the ticker stops.
        handle.pump();
        assert!(!handle.ui.slider_edit_pending());
        assert!(!handle.slider_ticking.load(Ordering::Relaxed));
    }

    #[test]
    fn the_window_draws_at_the_cameras_pace_only_while_a_picture_shows() {
        use gacast_core::{Account, AccountId, Protection};

        let mut core = Core::new();
        core.apply(Event::SignedIn(Account {
            id: AccountId::new("@a:x").unwrap(),
            homeserver: "http://h".into(),
            display_name: None,
            protection: Protection::Passphrase,
            sign_in: gacast_core::SignIn::Password,
        }));
        let handle = handle_in(core);
        handle.sync_ticker();
        assert!(!handle.video_ticking.load(Ordering::Relaxed));
        // The preview is on the Audio and calls tab of Settings.
        handle.ui.select_settings_tab(gacast_ui::SettingsTab::Audio);
        handle.ui.dispatch(Command::OpenProfile);
        handle.ui.dispatch(Command::PreviewCamera(true));
        handle.sync_ticker();
        assert!(handle.video_ticking.load(Ordering::Relaxed));
        // Leaving the tab ends the preview, and the frames stop with it.
        handle
            .ui
            .select_settings_tab(gacast_ui::SettingsTab::Account);
        handle.sync_ticker();
        assert!(!handle.video_ticking.load(Ordering::Relaxed));
        // Leaving Settings ends it too.
        handle.ui.select_settings_tab(gacast_ui::SettingsTab::Audio);
        handle.ui.dispatch(Command::PreviewCamera(true));
        handle.sync_ticker();
        assert!(handle.video_ticking.load(Ordering::Relaxed));
        handle.ui.dispatch(Command::SelectDms);
        handle.sync_ticker();
        assert!(!handle.video_ticking.load(Ordering::Relaxed));
    }

    /// A core with the lock on, one minute idle time and a call in the given phase.
    fn locked_core_with_call(state: gacast_core::CallPhase) -> Core {
        let mut core = Core::new();
        core.apply(Event::LockSettings(gacast_core::LockSettings {
            enabled: true,
            idle_minutes: 1,
            method: Some("Fingerprint".into()),
            has_passphrase: true,
        }));
        core.state.active_call = Some(gacast_core::ActiveCall {
            room: gacast_core::RoomId::new("!r:x").unwrap(),
            state,
            muted: false,
            deafened: false,
            camera_on: false,
            screen_sharing: false,
            participants: Vec::new(),
        });
        core
    }

    #[test]
    fn a_failed_call_does_not_hold_the_idle_lock_back() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let handle = handle_sending(
            locked_core_with_call(gacast_core::CallPhase::Failed(
                "gone".into(),
                gacast_core::CallFailure::Other,
            )),
            tx,
        );
        handle
            .last_input
            .last
            .set(std::time::SystemTime::now() - Duration::from_secs(61));
        handle.lock_when_idle();
        assert!(matches!(rx.try_recv(), Ok(Command::Lock)));
    }

    #[test]
    fn a_joined_call_holds_the_idle_lock_back() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let handle = handle_sending(locked_core_with_call(gacast_core::CallPhase::Connected), tx);
        handle
            .last_input
            .last
            .set(std::time::SystemTime::now() - Duration::from_secs(61));
        handle.lock_when_idle();
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn the_idle_time_after_a_call_counts_from_the_check_that_sees_it_end() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let handle = handle_sending(locked_core_with_call(gacast_core::CallPhase::Connected), tx);
        handle.lock_when_idle();
        // Frames were slow: the last check in the call is long ago when the call ends.
        handle
            .last_input
            .last
            .set(std::time::SystemTime::now() - Duration::from_secs(61));
        handle.ui.dispatch(Command::LeaveCall);
        assert!(matches!(rx.try_recv(), Ok(Command::LeaveCall)));
        handle.lock_when_idle();
        assert!(
            rx.try_recv().is_err(),
            "locked at the moment the call ended"
        );
        // A minute after that, it locks.
        handle
            .last_input
            .last
            .set(std::time::SystemTime::now() - Duration::from_secs(61));
        handle.lock_when_idle();
        assert!(matches!(rx.try_recv(), Ok(Command::Lock)));
    }

    #[test]
    fn input_after_the_deadline_does_not_cancel_the_lock() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut core = locked_core_with_call(gacast_core::CallPhase::Connected);
        core.state.active_call = None;
        let handle = handle_sending(core, tx);
        // One check arms the limit, as the ticker does while the lock is armed.
        handle.lock_when_idle();
        assert!(rx.try_recv().is_err());
        // The machine slept past the deadline, then the person touched the mouse.
        handle
            .last_input
            .last
            .set(std::time::SystemTime::now() - Duration::from_secs(3600));
        handle.note_input();
        handle.lock_when_idle();
        assert!(matches!(rx.try_recv(), Ok(Command::Lock)));
    }
}

#[cfg(test)]
mod zone_tests {
    #[test]
    fn the_machine_zone_is_within_a_day_of_utc() {
        // Zones run from 12 hours behind UTC to 14 ahead.
        let offset = super::local_offset_ms(1_794_319_500_000);
        assert!(
            (-12 * 3_600_000..=14 * 3_600_000).contains(&offset),
            "{offset}"
        );
        assert_eq!(offset % 60_000, 0, "zones go by whole minutes: {offset}");
    }
}

#[cfg(test)]
mod restart_tests {
    use super::restart_command;
    use std::ffi::OsString;
    use std::path::PathBuf;

    #[test]
    fn an_appimage_restarts_through_the_image_and_else_through_the_executable() {
        let args = vec![OsString::from("--flag")];
        let (program, same) = restart_command(
            Some(OsString::from("/apps/gacast.AppImage")),
            PathBuf::from("/tmp/.mount_x/usr/bin/gacast"),
            args.clone(),
        );
        assert_eq!(program, PathBuf::from("/apps/gacast.AppImage"));
        assert_eq!(same, args);
        let (program, _) = restart_command(None, PathBuf::from("/usr/bin/gacast"), args.clone());
        assert_eq!(program, PathBuf::from("/usr/bin/gacast"));
        let (program, _) = restart_command(
            Some(OsString::new()),
            PathBuf::from("/usr/bin/gacast"),
            args,
        );
        assert_eq!(program, PathBuf::from("/usr/bin/gacast"));
    }

    #[test]
    fn a_restart_opens_a_window_even_after_a_start_in_the_tray() {
        let args = vec![
            OsString::from("--action"),
            OsString::from("toggle-mute"),
            OsString::from("--action=leave-call"),
            OsString::from("--background"),
            OsString::from("--data-dir"),
            OsString::from("/d"),
        ];
        let (_, kept) = restart_command(None, PathBuf::from("/usr/bin/gacast"), args);
        assert_eq!(
            kept,
            vec![OsString::from("--data-dir"), OsString::from("/d")]
        );
    }
}
