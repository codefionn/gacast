//! Self-updates: looks for signed releases of gacast and installs them where this copy can
//! take one (the Windows per-user install, an AppImage). Everywhere else it tells the user.
//!
//! Everything here runs on the runtime, never on the UI thread: the first check about ten
//! seconds after start, then every twelve hours while "Check for updates automatically" is
//! on, and on Check now. One check or install runs at a time. Each step reaches core as an
//! [`Event::Update`].

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use gacast_core::{Event, Message, UpdateReport};
use gacast_update::{Channel, Manifest, Target};

use crate::LookStore;
use crate::bridge::{UiMsg, Wake};

/// The key of "Check for updates automatically" in the bootstrap's app settings. Stored only
/// when off: `false`.
pub const SETTING_UPDATE_CHECK: &str = "update.check";

/// The key of "Install updates automatically" in the bootstrap's app settings. Stored only
/// when off: `false`.
pub const SETTING_UPDATE_AUTO: &str = "update.auto";

/// The version of this build.
pub(crate) const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// How long after start the first check waits, so it does not compete with sign-in and sync.
const FIRST_CHECK: Duration = Duration::from_secs(10);
/// How long the next check waits after the last one.
const CHECK_EVERY: Duration = Duration::from_secs(12 * 60 * 60);

/// The two switches as stored on this device. Both are on unless stored off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UpdateSettings {
    pub check: bool,
    pub auto: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            check: true,
            auto: true,
        }
    }
}

/// A poisoned lock still holds a usable value: the updater keeps no invariant across a panic.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What a switch's stored value means: anything but `false` is the default, on.
fn read_switch(stored: Option<&str>) -> bool {
    stored != Some("false")
}

/// The stored value of a switch, or `None` when it is the default and the key goes.
pub(crate) fn stored_switch(on: bool) -> Option<&'static str> {
    (!on).then_some("false")
}

/// Reads both switches.
pub(crate) fn read_settings(boot: &mut impl LookStore) -> gacast_store::Result<UpdateSettings> {
    Ok(UpdateSettings {
        check: read_switch(boot.app_setting(SETTING_UPDATE_CHECK)?.as_deref()),
        auto: read_switch(boot.app_setting(SETTING_UPDATE_AUTO)?.as_deref()),
    })
}

/// Stores one switch: only off is written, on removes the key.
pub(crate) fn store_switch(
    boot: &mut impl LookStore,
    key: &str,
    on: bool,
) -> gacast_store::Result<()> {
    match stored_switch(on) {
        Some(value) => boot.set_app_setting(key, value),
        None => boot.remove_app_setting(key).map(|_| ()),
    }
}

/// Whether this build looks for releases: it has the `self-update` feature, trusts a release
/// key and gacast publishes releases for this platform.
pub(crate) fn supported() -> bool {
    cfg!(feature = "self-update")
        && gacast_update::release_key().is_some()
        && gacast_platform::RELEASE_PLATFORM.is_some()
}

/// Where this copy takes a release. Without `self-update` nothing touches the installed files,
/// not even leftovers: in an MSIX package they are read-only.
fn target() -> Target {
    if cfg!(feature = "self-update") {
        gacast_update::target(gacast_platform::RELEASE_REPLACES_OWN_FILES)
    } else {
        Target::Notify
    }
}

/// What follows a check.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// Tell core, and that is all.
    Report(UpdateReport),
    /// Install the release that was found.
    Install,
}

/// Decides what a check's result leads to. `found` is the newer release the check found,
/// `installed` the one this run installed already, `wanted` true when the user asked to
/// install it. Pure, so the choice is tested without a network.
pub(crate) fn decide(
    found: Option<&str>,
    installed: Option<&str>,
    target: &Target,
    auto: bool,
    wanted: bool,
    repo: &str,
) -> Next {
    let Some(version) = found else {
        return Next::Report(match installed {
            Some(v) => UpdateReport::Installed {
                version: v.to_owned(),
            },
            None => UpdateReport::UpToDate,
        });
    };
    // A release installed in this run is not offered or installed again, unless an even newer
    // one came out since.
    if let Some(done) = installed
        && !gacast_update::newer(version, done)
    {
        return Next::Report(UpdateReport::Installed {
            version: done.to_owned(),
        });
    }
    let installs = target.installs();
    if installs && (auto || wanted) {
        return Next::Install;
    }
    Next::Report(UpdateReport::Available {
        version: version.to_owned(),
        installs,
        page: gacast_update::release_page(repo, version),
    })
}

/// The app's updater.
pub(crate) struct Updater {
    wake: Wake,
    /// `None` when this build does not look for releases.
    channel: Option<Channel>,
    target: Target,
    check: AtomicBool,
    auto: AtomicBool,
    /// Held while a check or an install runs.
    turn: tokio::sync::Mutex<()>,
    /// The release this run installed, which runs from the next start.
    installed: Mutex<Option<String>>,
    /// Wakes the timer when "Check for updates automatically" changed.
    changed: tokio::sync::Notify,
}

impl Updater {
    /// The updater of this build. Reads where it runs from, which touches no network.
    pub(crate) fn new(wake: Wake, settings: UpdateSettings) -> Arc<Self> {
        let channel = supported()
            .then(|| {
                let key = gacast_update::release_key()?;
                let platform = gacast_platform::RELEASE_PLATFORM?;
                let sources = gacast_update::sources(gacast_update::release_repo());
                Channel::new(&sources, platform, key)
                    .inspect_err(|e| tracing::warn!("updates are off: {e}"))
                    .ok()
            })
            .flatten();
        Arc::new(Self {
            wake,
            channel,
            target: target(),
            check: AtomicBool::new(settings.check),
            auto: AtomicBool::new(settings.auto),
            turn: tokio::sync::Mutex::new(()),
            installed: Mutex::new(None),
            changed: tokio::sync::Notify::new(),
        })
    }

    fn report(&self, report: UpdateReport) {
        self.wake.send(UiMsg::Event(Event::Update(report)));
    }

    pub(crate) fn set_check(&self, on: bool) {
        self.check.store(on, Ordering::SeqCst);
        self.changed.notify_one();
    }

    pub(crate) fn set_auto(&self, on: bool) {
        self.auto.store(on, Ordering::SeqCst);
    }

    /// Removes what an earlier update left, then checks on the timer while the switch is on.
    /// Runs as long as the app does.
    pub(crate) async fn run(self: Arc<Self>) {
        let target = self.target.clone();
        let _ = tokio::task::spawn_blocking(move || gacast_update::remove_leftovers(&target)).await;
        if self.channel.is_none() {
            return;
        }
        let mut due = tokio::time::Instant::now() + FIRST_CHECK;
        loop {
            // A changed switch wakes the wait early; then the time decides.
            let _ = tokio::time::timeout_at(due, self.changed.notified()).await;
            if tokio::time::Instant::now() < due {
                continue;
            }
            if !self.check.load(Ordering::SeqCst) {
                // Off: nothing until the switch changes. The next check is due at once then.
                self.changed.notified().await;
                continue;
            }
            // A check the user started is running: this one is not needed.
            if let Ok(turn) = self.turn.try_lock() {
                self.check_and_install(false).await;
                drop(turn);
            }
            due = tokio::time::Instant::now() + CHECK_EVERY;
        }
    }

    /// Check now, or Install: waits for a check or install that runs, then does its own.
    pub(crate) async fn requested(&self, install: bool) {
        let _turn = self.turn.lock().await;
        self.check_and_install(install).await;
    }

    /// One check, and the install that follows when it should.
    async fn check_and_install(&self, wanted: bool) {
        let Some(channel) = &self.channel else {
            return;
        };
        self.report(UpdateReport::Checking);
        let found = match channel.check(CURRENT).await {
            Ok(found) => found,
            Err(e) => {
                tracing::warn!("could not check for updates: {e}");
                self.report(UpdateReport::Failed(Message::with_error(
                    "app.update_check_failed",
                    e,
                )));
                return;
            }
        };
        let installed = lock(&self.installed).clone();
        let next = decide(
            found.as_ref().map(|m| m.version.as_str()),
            installed.as_deref(),
            &self.target,
            // Automatic installs go with automatic checks: with those off, the user decides.
            self.auto.load(Ordering::SeqCst) && self.check.load(Ordering::SeqCst),
            wanted,
            gacast_update::release_repo(),
        );
        match (next, found) {
            (Next::Install, Some(manifest)) => self.install(channel, manifest).await,
            (Next::Report(report), _) => self.report(report),
            (Next::Install, None) => self.report(UpdateReport::UpToDate),
        }
    }

    async fn install(&self, channel: &Channel, manifest: Manifest) {
        let version = manifest.version.clone();
        self.report(UpdateReport::Installing {
            version: version.clone(),
        });
        match channel.install(&manifest, &self.target).await {
            Ok(()) => {
                tracing::info!("installed gacast {version}; it runs from the next start");
                *lock(&self.installed) = Some(version.clone());
                self.report(UpdateReport::Installed { version });
            }
            Err(e) => {
                tracing::warn!("could not install gacast {version}: {e}");
                self.report(UpdateReport::Failed(
                    Message::new("app.update_install_failed")
                        .with("version", version)
                        .with("error", e.to_string()),
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPO: &str = "codefionn/gacast";

    /// `cargo test -p gacast-app --no-default-features` runs this one.
    #[test]
    #[cfg(not(feature = "self-update"))]
    fn without_self_update_nothing_is_checked_or_replaced() {
        assert!(!supported());
        assert!(matches!(target(), Target::Notify));
    }

    /// The bootstrap store on disk, as the app opens it.
    fn bootstrap() -> (tempfile::TempDir, gacast_store::Bootstrap) {
        let dir = tempfile::tempdir().expect("temp dir");
        let boot = gacast_store::Bootstrap::open(dir.path()).expect("open the bootstrap store");
        (dir, boot)
    }

    #[test]
    fn both_switches_are_on_in_a_new_data_dir() {
        let (_dir, mut boot) = bootstrap();
        assert_eq!(read_settings(&mut boot).unwrap(), UpdateSettings::default());
    }

    #[test]
    fn the_switches_round_trip_and_only_off_is_stored() {
        let (_dir, mut boot) = bootstrap();
        store_switch(&mut boot, SETTING_UPDATE_CHECK, false).unwrap();
        assert_eq!(
            read_settings(&mut boot).unwrap(),
            UpdateSettings {
                check: false,
                auto: true
            }
        );
        assert_eq!(
            boot.app_setting(SETTING_UPDATE_CHECK).unwrap().as_deref(),
            Some("false")
        );
        store_switch(&mut boot, SETTING_UPDATE_AUTO, false).unwrap();
        assert_eq!(
            read_settings(&mut boot).unwrap(),
            UpdateSettings {
                check: false,
                auto: false
            }
        );
        // Back to the default: the key goes.
        store_switch(&mut boot, SETTING_UPDATE_CHECK, true).unwrap();
        store_switch(&mut boot, SETTING_UPDATE_AUTO, true).unwrap();
        assert_eq!(boot.app_setting(SETTING_UPDATE_CHECK).unwrap(), None);
        assert_eq!(boot.app_setting(SETTING_UPDATE_AUTO).unwrap(), None);
        assert_eq!(read_settings(&mut boot).unwrap(), UpdateSettings::default());
    }

    #[test]
    fn a_copy_that_does_not_update_itself_offers_the_release_page() {
        let next = decide(Some("0.2.0"), None, &Target::Notify, true, false, REPO);
        assert_eq!(
            next,
            Next::Report(UpdateReport::Available {
                version: "0.2.0".into(),
                installs: false,
                page: gacast_update::release_page(REPO, "0.2.0"),
            })
        );
        // Asking to install changes nothing: it cannot.
        assert_eq!(
            decide(Some("0.2.0"), None, &Target::Notify, true, true, REPO),
            next
        );
    }

    #[test]
    fn a_copy_that_updates_itself_installs_when_auto_is_on_or_asked() {
        let target = Target::AppImage("/opt/gacast.AppImage".into());
        assert_eq!(
            decide(Some("0.2.0"), None, &target, true, false, REPO),
            Next::Install
        );
        assert_eq!(
            decide(Some("0.2.0"), None, &target, false, true, REPO),
            Next::Install
        );
        assert_eq!(
            decide(Some("0.2.0"), None, &target, false, false, REPO),
            Next::Report(UpdateReport::Available {
                version: "0.2.0".into(),
                installs: true,
                page: gacast_update::release_page(REPO, "0.2.0"),
            })
        );
    }

    #[test]
    fn a_release_installed_in_this_run_is_not_offered_again() {
        let target = Target::Replace("/opt/gacast".into());
        let installed = Next::Report(UpdateReport::Installed {
            version: "0.2.0".into(),
        });
        assert_eq!(
            decide(Some("0.2.0"), Some("0.2.0"), &target, true, true, REPO),
            installed
        );
        assert_eq!(
            decide(None, Some("0.2.0"), &target, true, false, REPO),
            installed
        );
        // An even newer one is.
        assert_eq!(
            decide(Some("0.3.0"), Some("0.2.0"), &target, true, false, REPO),
            Next::Install
        );
    }

    #[test]
    fn nothing_newer_is_up_to_date() {
        assert_eq!(
            decide(None, None, &Target::Notify, true, false, REPO),
            Next::Report(UpdateReport::UpToDate)
        );
    }
}
