//! Starting gacast when the user signs in to the desktop, through an XDG autostart entry:
//! a `.desktop` file in `$XDG_CONFIG_HOME/autostart` (`~/.config/autostart`). KDE Plasma,
//! GNOME, Xfce, Cinnamon, MATE, LXQt, Budgie and the session managers of most other desktops
//! read that folder at sign-in.
//!
//! Only an AppImage gets the entry: its path stays put across self-updates, while a build run
//! from a checkout or a package has its own way to start. The entry starts the AppImage with
//! [`BACKGROUND_ARG`], so gacast comes up in the tray.

use std::io;
use std::path::{Path, PathBuf};

/// The argument that starts gacast in the tray, without a window.
pub const BACKGROUND_ARG: &str = "--background";

/// Marks an entry gacast wrote, so a later start can find and fix its path.
const MARKER: &str = "X-Gacast-Autostart=true";

/// An autostart entry for one program, in one folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XdgAutostart {
    /// The `.desktop` file in the autostart folder.
    file: PathBuf,
    /// The program the entry starts.
    program: PathBuf,
    /// The icon name of the entry, the app id.
    icon: String,
}

impl XdgAutostart {
    /// The entry for the AppImage this process runs from, named after `app_id`. `None` when
    /// this is not Linux, gacast does not run from an AppImage, or there is no home folder.
    pub fn for_appimage(app_id: &str) -> Option<Self> {
        if !cfg!(target_os = "linux") {
            return None;
        }
        let image = PathBuf::from(std::env::var_os("APPIMAGE").filter(|p| !p.is_empty())?);
        if !image.is_absolute() || !image.is_file() {
            return None;
        }
        Some(Self::new(&config_home()?.join("autostart"), app_id, image))
    }

    /// The entry `<dir>/<app_id>.desktop` that starts `program`.
    pub fn new(dir: &Path, app_id: &str, program: impl Into<PathBuf>) -> Self {
        Self {
            file: dir.join(format!("{app_id}.desktop")),
            program: program.into(),
            icon: app_id.to_owned(),
        }
    }

    /// The `.desktop` file of the entry.
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Whether the desktop starts gacast at sign-in: the entry exists and is not switched off
    /// (`Hidden=true`, or `X-GNOME-Autostart-enabled=false` from GNOME's own settings).
    pub fn enabled(&self) -> bool {
        let Ok(text) = std::fs::read_to_string(&self.file) else {
            return false;
        };
        !text.lines().map(str::trim).any(|line| {
            line.eq_ignore_ascii_case("Hidden=true")
                || line.eq_ignore_ascii_case("X-GNOME-Autostart-enabled=false")
        })
    }

    /// Writes the entry, or removes it.
    ///
    /// # Errors
    ///
    /// If the folder or the file cannot be written or removed.
    pub fn set_enabled(&self, enabled: bool) -> io::Result<()> {
        if !enabled {
            return match std::fs::remove_file(&self.file) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                other => other,
            };
        }
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Write a sibling and rename it over, so a desktop reading the folder at that moment
        // never sees half an entry.
        let partial = self.file.with_extension("desktop.partial");
        std::fs::write(&partial, self.entry())?;
        std::fs::rename(&partial, &self.file)
    }

    /// Writes the entry again when gacast wrote it and it starts another path: the AppImage
    /// was moved or renamed. Returns whether it did.
    ///
    /// # Errors
    ///
    /// If the entry cannot be rewritten.
    pub fn refresh(&self) -> io::Result<bool> {
        let Ok(text) = std::fs::read_to_string(&self.file) else {
            return Ok(false);
        };
        if !text.lines().any(|line| line.trim() == MARKER) || text == self.entry() {
            return Ok(false);
        }
        if !self.enabled() {
            return Ok(false);
        }
        self.set_enabled(true)?;
        Ok(true)
    }

    /// The text of the entry.
    pub fn entry(&self) -> String {
        format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=gacast\n\
             Comment=Matrix chat and calls\n\
             Exec={} {BACKGROUND_ARG}\n\
             Icon={}\n\
             Terminal=false\n\
             X-GNOME-Autostart-enabled=true\n\
             X-GNOME-Autostart-Delay=3\n\
             X-KDE-autostart-after=panel\n\
             {MARKER}\n",
            exec_quote(&self.program.to_string_lossy()),
            self.icon,
        )
    }
}

/// `$XDG_CONFIG_HOME`, else `~/.config`.
fn config_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|home| home.join(".config"))
        })
}

/// One argument of an `Exec` line: in double quotes, with `"`, `` ` ``, `$` and `\` escaped by a
/// backslash as the Desktop Entry spec asks, then each backslash doubled again because the
/// value is a string, and `%` doubled so it is not read as a field code.
fn exec_quote(arg: &str) -> String {
    let mut quoted = String::from("\"");
    for c in arg.chars() {
        match c {
            '"' | '`' | '$' => {
                quoted.push_str("\\\\");
                quoted.push(c);
            }
            '\\' => quoted.push_str("\\\\\\\\"),
            '%' => quoted.push_str("%%"),
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(dir: &Path, program: &str) -> XdgAutostart {
        XdgAutostart::new(dir, "eu.codefionn.gacast", program)
    }

    #[test]
    fn the_entry_starts_the_appimage_in_the_tray() {
        let auto = entry(Path::new("/x/autostart"), "/home/a/Apps/gacast.AppImage");
        assert_eq!(
            auto.file(),
            Path::new("/x/autostart/eu.codefionn.gacast.desktop")
        );
        let text = auto.entry();
        assert!(
            text.starts_with("[Desktop Entry]\nType=Application\n"),
            "{text}"
        );
        assert!(
            text.contains("\nExec=\"/home/a/Apps/gacast.AppImage\" --background\n"),
            "{text}"
        );
        assert!(text.contains("\nIcon=eu.codefionn.gacast\n"), "{text}");
        assert!(
            text.contains("\nX-GNOME-Autostart-enabled=true\n"),
            "{text}"
        );
    }

    #[test]
    fn exec_paths_with_odd_characters_are_quoted() {
        assert_eq!(exec_quote("/a b/c"), "\"/a b/c\"");
        assert_eq!(exec_quote("/a\"$`"), "\"/a\\\\\"\\\\$\\\\`\"");
        assert_eq!(exec_quote("/a\\b"), "\"/a\\\\\\\\b\"");
        assert_eq!(exec_quote("/100%"), "\"/100%%\"");
    }

    #[test]
    fn switching_on_and_off_writes_and_removes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let auto = entry(&dir.path().join("autostart"), "/opt/gacast.AppImage");
        assert!(!auto.enabled());
        auto.set_enabled(true).unwrap();
        assert!(auto.enabled());
        assert_eq!(std::fs::read_to_string(auto.file()).unwrap(), auto.entry());
        auto.set_enabled(false).unwrap();
        assert!(!auto.enabled());
        assert!(!auto.file().exists());
        // Off twice is fine.
        auto.set_enabled(false).unwrap();
    }

    #[test]
    fn an_entry_switched_off_by_the_desktop_reads_as_off() {
        let dir = tempfile::tempdir().unwrap();
        let auto = entry(dir.path(), "/opt/gacast.AppImage");
        std::fs::write(
            auto.file(),
            "[Desktop Entry]\nExec=gacast\nX-GNOME-Autostart-enabled=false\n",
        )
        .unwrap();
        assert!(!auto.enabled());
        std::fs::write(auto.file(), "[Desktop Entry]\nExec=gacast\nHidden=true\n").unwrap();
        assert!(!auto.enabled());
    }

    #[test]
    fn refresh_follows_a_moved_appimage_but_leaves_other_entries() {
        let dir = tempfile::tempdir().unwrap();
        let old = entry(dir.path(), "/old/gacast.AppImage");
        old.set_enabled(true).unwrap();
        let moved = entry(dir.path(), "/new/gacast.AppImage");
        assert!(moved.refresh().unwrap());
        assert_eq!(
            std::fs::read_to_string(moved.file()).unwrap(),
            moved.entry()
        );
        assert!(!moved.refresh().unwrap(), "already current");
        // An entry the user made by hand is theirs.
        std::fs::write(moved.file(), "[Desktop Entry]\nExec=gacast %U\n").unwrap();
        assert!(!moved.refresh().unwrap());
        assert_eq!(
            std::fs::read_to_string(moved.file()).unwrap(),
            "[Desktop Entry]\nExec=gacast %U\n"
        );
    }
}
