//! Showing a saved file in the system's file manager, with the file selected where the
//! platform allows it.
//!
//! On Linux the file manager's own D-Bus interface (`org.freedesktop.FileManager1`) opens the
//! folder with the file selected. Inside Flatpak or Snap that interface is out of reach, so the
//! xdg-desktop-portal's `OpenURI.OpenDirectory` gets the open file instead; it is also the
//! next try when no file manager answers. `xdg-open` on the folder is the last resort. macOS
//! runs `open -R` and Windows `explorer.exe /select,"<path>"`.

use std::fmt;
use std::path::Path;

use gacast_core::Message;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(target_os = "windows")]
use windows as system;

/// Why a file could not be shown, as a message the UI words in the window's language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileManagerError(Message);

impl FileManagerError {
    pub fn new(message: Message) -> Self {
        Self(message)
    }

    /// What the UI says after "Could not open the folder:".
    #[must_use]
    pub fn message(&self) -> &Message {
        &self.0
    }

    /// `program` did not start, for the OS's reason `error`.
    fn could_not_start(program: &str, error: impl fmt::Display) -> Self {
        Self(Message::with_error("folder.start_failed", error).with("program", program))
    }

    /// `program` started and ended with `status`, which is no success.
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    fn ended(program: &str, status: impl fmt::Display) -> Self {
        Self(
            Message::new("folder.program_failed")
                .with("program", program)
                .with("status", status.to_string()),
        )
    }
}

/// For the log: the message in English.
impl fmt::Display for FileManagerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.describe())
    }
}

impl std::error::Error for FileManagerError {}

/// Shows files in the user's file manager.
pub trait FileManager: Send + Sync {
    /// Opens the folder of `file` with `file` selected, or at least the folder. Blocks until
    /// the system took the request, so callers run it off the UI thread.
    fn show(&self, file: &Path) -> Result<(), FileManagerError>;
}

/// The file manager of the OS.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemFileManager;

impl FileManager for SystemFileManager {
    fn show(&self, file: &Path) -> Result<(), FileManagerError> {
        // A relative path would be read against wherever gacast was started.
        if !file.is_absolute() {
            return Err(FileManagerError::new(Message::new("folder.not_absolute")));
        }
        if !file.exists() {
            return Err(FileManagerError::new(Message::new("folder.gone")));
        }
        system::show(file)
    }
}

/// The `file:` address of `file`, as the file manager interface takes it. `None` for a
/// relative path.
// The test that reads it is unix-only.
#[cfg(any(all(test, unix), target_os = "linux"))]
fn file_uri(file: &Path) -> Option<String> {
    url::Url::from_file_path(file).ok().map(String::from)
}

/// The one argument after `explorer.exe` that opens the folder of `file` with it selected.
/// Explorer reads the path only inside quotes after the comma, so it goes to the command line
/// as it is (`raw_arg`), never quoted as a whole. A Windows path cannot hold a quote.
#[cfg(any(test, target_os = "windows"))]
fn select_arg(file: &Path) -> std::ffi::OsString {
    let mut arg = std::ffi::OsString::from("/select,\"");
    arg.push(file.as_os_str());
    arg.push("\"");
    arg
}

/// The arguments of `open` that reveal `file` in the Finder.
#[cfg(any(test, target_os = "macos"))]
fn reveal_args(file: &Path) -> [&std::ffi::OsStr; 2] {
    ["-R".as_ref(), file.as_os_str()]
}

#[cfg(any(test, feature = "testing"))]
type Answer = Box<dyn Fn(&Path) -> Result<(), FileManagerError> + Send + Sync>;

/// Test double: remembers the files it was asked to show and answers with an optional
/// callback instead of starting a file manager.
#[cfg(any(test, feature = "testing"))]
#[derive(Default)]
pub struct RecordingFileManager {
    shown: std::sync::Mutex<Vec<std::path::PathBuf>>,
    answer: Option<Answer>,
}

#[cfg(any(test, feature = "testing"))]
impl RecordingFileManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Answers every request with `f`, on the thread that shows the file.
    pub fn with_answer(
        f: impl Fn(&Path) -> Result<(), FileManagerError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            shown: Default::default(),
            answer: Some(Box::new(f)),
        }
    }

    pub fn shown(&self) -> Vec<std::path::PathBuf> {
        self.shown.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

#[cfg(any(test, feature = "testing"))]
impl FileManager for RecordingFileManager {
    fn show(&self, file: &Path) -> Result<(), FileManagerError> {
        self.shown
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(file.to_owned());
        self.answer.as_ref().map_or(Ok(()), |f| f(file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_or_missing_file_opens_nothing() {
        assert!(
            SystemFileManager
                .show(Path::new("release-notes.pdf"))
                .is_err()
        );
        let gone = std::env::temp_dir().join("gacast-no-such-file-7c1f.pdf");
        assert_eq!(
            SystemFileManager.show(&gone).map_err(|e| e.message().id()),
            Err("folder.gone")
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_file_address_escapes_spaces_and_other_letters() {
        assert_eq!(
            file_uri(Path::new("/home/alice/Downloads/release notes #2 ü.pdf")).as_deref(),
            Some("file:///home/alice/Downloads/release%20notes%20%232%20%C3%BC.pdf")
        );
        assert_eq!(file_uri(Path::new("Downloads/a.pdf")), None);
    }

    #[test]
    fn explorer_gets_the_path_in_quotes_after_the_comma() {
        assert_eq!(
            select_arg(Path::new(r"C:\Users\Alice\Downloads\release notes.pdf")),
            r#"/select,"C:\Users\Alice\Downloads\release notes.pdf""#
        );
    }

    #[test]
    fn open_reveals_the_file() {
        let file = Path::new("/Users/alice/Downloads/release notes.pdf");
        assert_eq!(reveal_args(file), ["-R".as_ref(), file.as_os_str()]);
    }

    #[test]
    fn the_test_double_records_and_answers() {
        let fm = RecordingFileManager::with_answer(|_| {
            Err(FileManagerError::new(Message::new("folder.gone")))
        });
        assert!(fm.show(Path::new("/a/b.pdf")).is_err());
        assert_eq!(fm.shown(), vec![std::path::PathBuf::from("/a/b.pdf")]);
    }
}
