//! The gacast binary: parse the config, set up logging, hand over to
//! `gacast-app`.

// Release builds are GUI programs on Windows: started from the Start menu they open no console
// window. Debug builds keep the console for their log lines.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::{path::PathBuf, process::ExitCode};

use clap::{Parser, ValueEnum};
use gacast_app::{AppConfig, SecretStoreChoice};
use schnellui::platform::InstanceClaim;
use tracing_subscriber::{
    EnvFilter, Layer as _, layer::SubscriberExt as _, util::SubscriberInitExt as _,
};

/// A native Matrix client.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// Where accounts, keys' databases and caches live. Defaults to the
    /// operating system's per-user data directory.
    #[arg(long, env = "GACAST_DATA_DIR", value_name = "DIR")]
    data_dir: Option<PathBuf>,

    /// Where account keys are kept. `auto` uses the OS secret store when it works and asks
    /// for a passphrase otherwise. `passphrase` never touches the OS secret store, which
    /// keeps throwaway test accounts out of your keyring.
    #[arg(long, env = "GACAST_SECRET_STORE", value_enum, default_value_t = KeyStore::Auto)]
    secret_store: KeyStore,

    /// Start in the tray without a window, as the autostart entry does. Closing the window
    /// later hides it to the tray again; Quit in the tray menu ends gacast. Where the desktop
    /// shows no tray icons the window opens as usual.
    #[arg(long)]
    background: bool,

    /// Ask gacast to do something: open, quit, toggle-mute, toggle-deafen, leave-call or
    /// join:<room id>. When gacast already runs, this start hands the action to it and ends;
    /// otherwise gacast starts and joins the room once it has loaded. The taskbar jump list
    /// and the desktop file's actions use it.
    #[arg(long, value_name = "ACTION", value_parser = parse_action)]
    action: Option<gacast_app::ShellAction>,
}

fn parse_action(id: &str) -> Result<gacast_app::ShellAction, String> {
    gacast_app::ShellAction::parse(id).ok_or_else(|| {
        "expected open, quit, toggle-mute, toggle-deafen, leave-call or join:<room id>".to_owned()
    })
}

/// Claims the single instance channel. A restarted gacast waits up to 15 s for the process
/// that restarted it to end and give the channel up.
fn claim_instance(
    name: &str,
    restarted: bool,
) -> Result<InstanceClaim, schnellui::platform::InstanceError> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        match schnellui::platform::claim_instance(name) {
            Ok(InstanceClaim::Secondary(_)) if restarted && std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            other => return other,
        }
    }
}

/// The name of the single instance channel for `data_dir`: one running gacast per data
/// folder, so a test copy on another folder runs beside the everyday one.
fn instance_name(data_dir: &std::path::Path) -> String {
    // FNV-1a: stable across builds and platforms, unlike the std hasher.
    let hash = data_dir
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{}.{hash:016x}", gacast_app::APP_ID)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum KeyStore {
    Auto,
    Passphrase,
}

impl Cli {
    /// The `--data-dir` value, else the OS default.
    fn resolve_data_dir(&self) -> Result<PathBuf, String> {
        match &self.data_dir {
            Some(dir) if !dir.as_os_str().is_empty() => Ok(dir.clone()),
            _ => directories::ProjectDirs::from("", "", "gacast")
                .map(|dirs| dirs.data_dir().to_path_buf())
                .ok_or_else(|| {
                    "no home directory found; pass --data-dir or set GACAST_DATA_DIR".to_owned()
                }),
        }
    }
}

/// What gets logged when `RUST_LOG` is not set. zbus warns about its proxy caching on every
/// portal call, which floods the terminal and says nothing a user can act on.
const DEFAULT_LOG_FILTER: &str = "info,zbus=error";

fn main() -> ExitCode {
    // A GUI program started from a terminal has no console: borrow the terminal's, so --help,
    // errors and log lines show there. Does nothing elsewhere.
    schnellui::platform::attach_parent_console();
    let cli = Cli::parse();
    let data_dir = match cli.resolve_data_dir() {
        // Absolute, so a jump list task finds the same folder from any working directory.
        Ok(dir) => std::path::absolute(&dir).unwrap_or(dir),
        Err(message) => {
            eprintln!("gacast: {message}");
            return ExitCode::FAILURE;
        }
    };
    // One gacast per data folder: a second start hands its action to the first and ends,
    // before it opens the log book or the store the first one holds.
    let restarted = std::env::var_os(gacast_app::RESTART_ENV).is_some();
    let instance = match claim_instance(&instance_name(&data_dir), restarted) {
        Ok(InstanceClaim::Primary(server)) => Ok(server),
        Ok(InstanceClaim::Secondary(running)) => {
            // An autostart while gacast already runs has nothing to say.
            if cli.background && cli.action.is_none() {
                return ExitCode::SUCCESS;
            }
            let message = gacast_app::ShellAction::message(cli.action.as_ref());
            return match running.send(&message) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("gacast: gacast already runs on this data folder, but {e}");
                    ExitCode::FAILURE
                }
            };
        }
        Err(e) => Err(e),
    };
    // The log book in the data dir keeps a week of lines for Settings > General to copy or
    // save. Without it the app runs the same and only the terminal has the lines.
    let logbook = match gacast_app::LogBook::open(&data_dir) {
        Ok(book) => Some(book),
        Err(e) => {
            eprintln!("gacast: no log is kept: {e}");
            None
        }
    };
    // The terminal follows RUST_LOG. The book has its own levels.
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| DEFAULT_LOG_FILTER.into()),
        ))
        .with(logbook.as_ref().map(|book| book.layer()))
        .init();
    // A panic goes to the book too: the default hook prints it to a terminal the user may
    // never see.
    gacast_app::log_panics(logbook.clone());
    tracing::info!(
        "gacast {} on {} {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    // Before anything else talks to the portal, which takes the id only as a first call, and
    // before hardening: once the process is not dumpable the portal cannot open
    // /proc/<pid>/root to identify it and refuses the id.
    gacast_app::register_app_id();
    // Release builds only: block ptrace//proc/mem, core dumps and swap before any secret is
    // read into memory. In debug builds this is a no-op so debuggers and tests keep working.
    let hardening = gacast_platform::harden_process();
    if hardening.active && !hardening.fully_applied() {
        tracing::warn!("memory hardening incomplete: {hardening}");
        for step in hardening.steps.iter().filter(|s| !s.ok) {
            tracing::warn!("{}: {}", step.name, step.detail);
        }
    } else {
        tracing::info!("memory hardening: {hardening}");
    }
    tracing::info!("data dir: {}", data_dir.display());
    let instance = instance
        .inspect_err(|e| tracing::warn!("later starts cannot reach this one: {e}"))
        .ok();
    let launch_args = if cli.data_dir.is_some() {
        vec!["--data-dir".into(), data_dir.to_string_lossy().into_owned()]
    } else {
        Vec::new()
    };
    let mut config = AppConfig::new(data_dir);
    config.logbook = logbook;
    // A data download goes where the user looks for downloads. Without such a folder it
    // stays in the data dir.
    if let Some(downloads) = directories::UserDirs::new()
        .and_then(|dirs| dirs.download_dir().map(std::path::Path::to_path_buf))
    {
        config.export_dir = downloads;
    }
    // The platform's own check for the app lock: Windows Hello, Touch ID or fprintd.
    config.verifier = gacast_platform::system_verifier();
    // Import layout opens the system's own open-file dialog.
    config.file_picker = std::sync::Arc::new(gacast_platform::SystemFilePicker);
    // New messages show as OS notifications: the portal or the notification daemon, the
    // notification center or toasts.
    config.notifier = gacast_platform::system_notifier(gacast_app::APP_ID);
    // The language and the layout are the ones stored on this device, or the system's until
    // the user picks one.
    config.language = None;
    config.layout = None;
    // The first run shows the setup wizard, and a start after quitting mid-way resumes it.
    config.setup = gacast_app::SetupStart::Stored;
    config.system_locale = gacast_platform::system_locale();
    // The tray icon with its menu, and with --background the start in it.
    config.tray = true;
    config.background = cli.background;
    // Settings > General can turn on the start at sign-in where this is an AppImage.
    config.autostart = gacast_app::appimage_autostart();
    // The taskbar jump list or the dock menu. A task starts gacast with --action, and the
    // data folder when it is not the default.
    config.jump_list = true;
    config.launch_args = launch_args;
    config.instance = instance;
    config.start_action = cli.action;
    if cli.secret_store == KeyStore::Passphrase {
        config.secret_store = SecretStoreChoice::None;
    }
    let (app, handle) = gacast_app::build(config);
    match handle.run_windowed(app, "gacast") {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gacast: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a subscriber with `filter` writes for a warning from each target.
    fn logged(filter: &str, targets: &[&str]) -> String {
        use std::sync::{Arc, Mutex};
        struct Out(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Out {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let buf = Arc::new(Mutex::new(Vec::new()));
        let b = buf.clone();
        let sub = tracing_subscriber::fmt()
            .with_env_filter(EnvFilter::new(filter))
            .with_writer(move || Out(b.clone()))
            .finish();
        tracing::subscriber::with_default(sub, || {
            for t in targets {
                match *t {
                    "zbus::proxy" => tracing::warn!(target: "zbus::proxy", "Request proxy caching"),
                    "zbus::info" => tracing::info!(target: "zbus::connection", "zbus chatter"),
                    _ => tracing::warn!(target: "gacast_app::video", "camera did not open"),
                }
            }
        });
        let out = buf.lock().unwrap().clone();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn the_default_log_filter_is_info_without_zbus_warnings() {
        assert_eq!(DEFAULT_LOG_FILTER, "info,zbus=error");
        let out = logged(DEFAULT_LOG_FILTER, &["zbus::proxy", "zbus::info", "gacast"]);
        assert!(out.contains("camera did not open"), "{out}");
        assert!(!out.contains("Request proxy caching"), "{out}");
        assert!(!out.contains("zbus chatter"), "{out}");
        // RUST_LOG still decides when it is set: a filter that wants zbus gets it.
        let out = logged("zbus=warn", &["zbus::proxy"]);
        assert!(out.contains("Request proxy caching"), "{out}");
    }

    #[test]
    fn flag_sets_the_data_dir() {
        let cli = Cli::try_parse_from(["gacast", "--data-dir", "/tmp/x"]).unwrap();
        assert_eq!(cli.resolve_data_dir().unwrap(), PathBuf::from("/tmp/x"));
    }

    #[test]
    fn the_secret_store_flag_picks_passphrase_or_auto() {
        let cli = Cli::try_parse_from(["gacast", "--secret-store", "passphrase"]).unwrap();
        assert_eq!(cli.secret_store, KeyStore::Passphrase);
        if std::env::var_os("GACAST_SECRET_STORE").is_none() {
            let cli = Cli::try_parse_from(["gacast"]).unwrap();
            assert_eq!(cli.secret_store, KeyStore::Auto);
        }
    }

    #[test]
    fn background_is_a_plain_switch() {
        assert!(
            Cli::try_parse_from(["gacast", "--background"])
                .unwrap()
                .background
        );
        assert!(!Cli::try_parse_from(["gacast"]).unwrap().background);
        // The autostart entry passes the same word.
        assert_eq!(gacast_platform::BACKGROUND_ARG, "--background");
    }

    #[test]
    fn actions_are_checked_on_the_command_line() {
        let cli = Cli::try_parse_from(["gacast", "--action", "toggle-mute"]).unwrap();
        assert_eq!(cli.action, Some(gacast_app::ShellAction::ToggleMute));
        let cli = Cli::try_parse_from(["gacast", "--action", "join:!a:example.org"]).unwrap();
        assert_eq!(cli.action.unwrap().id(), "join:!a:example.org");
        assert!(Cli::try_parse_from(["gacast", "--action", "dance"]).is_err());
    }

    #[test]
    fn each_data_folder_has_its_own_instance() {
        let a = instance_name(std::path::Path::new("/home/a/.local/share/gacast"));
        assert_eq!(
            a,
            instance_name(std::path::Path::new("/home/a/.local/share/gacast"))
        );
        assert_ne!(a, instance_name(std::path::Path::new("/tmp/test-gacast")));
        assert!(a.starts_with("eu.codefionn.gacast."));
        assert!(a.len() <= 64);
    }

    #[test]
    fn default_is_an_os_directory_named_gacast() {
        let cli = Cli::try_parse_from(["gacast"]).unwrap();
        if std::env::var_os("GACAST_DATA_DIR").is_none() {
            let dir = cli.resolve_data_dir().unwrap();
            assert!(dir.to_string_lossy().contains("gacast"));
        }
    }
}
