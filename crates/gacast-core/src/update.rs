//! Updates of gacast itself, as the Settings card and the home page see them.
//!
//! The state is per device, not account data: it survives sign-out and switching accounts.
//! The app looks for releases and installs them on its runtime and reports each step as an
//! event. Core keeps the last report, refuses what cannot work now (a second check while one
//! runs, an install of a release the app cannot install), and derives the notices.

use crate::message::Message;
use crate::notice::{self, NoticeKind};
use crate::state::{AppState, Change, Command};

/// Where the last check or install got to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum UpdateStatus {
    /// Nothing was checked in this run yet.
    #[default]
    Idle,
    Checking,
    /// The last check found no newer release.
    UpToDate,
    /// A newer release is out. `installs` says whether the app installs it itself; otherwise
    /// the user gets it from the release page or their package manager.
    Available {
        version: String,
        installs: bool,
    },
    Installing {
        version: String,
    },
    /// The release is installed and runs from the next start.
    Installed {
        version: String,
    },
    /// The last check or install failed.
    Failed {
        error: Message,
    },
}

/// Updates on this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateState {
    /// Whether this build looks for releases at all. A local build has no release key, and
    /// some platforms get no releases: then nothing else here matters.
    pub supported: bool,
    /// "Check for updates automatically". On by default.
    pub check: bool,
    /// "Install updates automatically", where the app can install them. On by default.
    pub auto: bool,
    pub status: UpdateStatus,
    /// The release page of the version the last check found.
    pub page: Option<String>,
    /// The version whose Installed notice was shown, so a check that finds it again does not
    /// show it twice.
    announced: Option<String>,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            supported: false,
            check: true,
            auto: true,
            status: UpdateStatus::Idle,
            page: None,
            announced: None,
        }
    }
}

impl UpdateState {
    /// Whether a check or an install runs, so Check now waits.
    #[must_use]
    pub fn busy(&self) -> bool {
        matches!(
            self.status,
            UpdateStatus::Checking | UpdateStatus::Installing { .. }
        )
    }

    /// The release the app can install now, if one was found.
    #[must_use]
    pub fn installable(&self) -> Option<&str> {
        match &self.status {
            UpdateStatus::Available {
                version,
                installs: true,
            } => Some(version),
            _ => None,
        }
    }

    /// The notice the state asks for while a release waits for the user.
    pub(crate) fn wanted(&self) -> Option<NoticeKind> {
        match &self.status {
            UpdateStatus::Available { version, installs } if self.supported => {
                Some(NoticeKind::UpdateAvailable {
                    version: version.clone(),
                    installs: *installs,
                })
            }
            _ => None,
        }
    }
}

/// The update commands. Returns what the app must still do.
pub(crate) fn dispatch(s: &mut AppState, cmd: Command) -> Option<Command> {
    let u = &mut s.update;
    match cmd {
        Command::CheckForUpdates => {
            if !u.supported || u.busy() {
                return None;
            }
            u.status = UpdateStatus::Checking;
            Some(cmd)
        }
        Command::InstallUpdate => {
            let version = u.installable()?.to_owned();
            u.status = UpdateStatus::Installing { version };
            Some(cmd)
        }
        Command::SetUpdateCheck(on) => {
            u.check = on;
            Some(cmd)
        }
        Command::SetAutoUpdate(on) => {
            u.auto = on;
            Some(cmd)
        }
        _ => None,
    }
}

/// What the app reports about updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateReport {
    /// At start: whether this build looks for releases, and the two switches as stored.
    Loaded {
        supported: bool,
        check: bool,
        auto: bool,
    },
    Checking,
    UpToDate,
    Available {
        version: String,
        installs: bool,
        /// The release page, for a release the user installs by hand.
        page: String,
    },
    Installing {
        version: String,
    },
    Installed {
        version: String,
    },
    Failed(Message),
}

/// Applies one report and says what changed.
pub(crate) fn apply(s: &mut AppState, report: UpdateReport, out: &mut Vec<Change>) {
    let before = s.update.clone();
    let u = &mut s.update;
    let mut announce = None;
    match report {
        UpdateReport::Loaded {
            supported,
            check,
            auto,
        } => {
            u.supported = supported;
            u.check = check;
            u.auto = auto;
        }
        UpdateReport::Checking => u.status = UpdateStatus::Checking,
        UpdateReport::UpToDate => {
            u.status = UpdateStatus::UpToDate;
            u.page = None;
        }
        UpdateReport::Available {
            version,
            installs,
            page,
        } => {
            u.status = UpdateStatus::Available { version, installs };
            u.page = Some(page);
        }
        UpdateReport::Installing { version } => u.status = UpdateStatus::Installing { version },
        UpdateReport::Installed { version } => {
            if u.announced.as_ref() != Some(&version) {
                u.announced = Some(version.clone());
                announce = Some(version.clone());
            }
            u.status = UpdateStatus::Installed { version };
        }
        UpdateReport::Failed(error) => u.status = UpdateStatus::Failed { error },
    }
    if s.update != before {
        out.push(Change::Update);
    }
    if let Some(version) = announce {
        notice::push(s, NoticeKind::UpdateInstalled { version });
        out.push(Change::Notices);
    }
}
