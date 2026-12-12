//! The log book out of the app: its last minutes as text for the clipboard, as a file in
//! the export folder, or as lines for the log viewer of Settings.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use gacast_core::{Event, LogExport, Message};

/// The most lines the log viewer holds: the newest of the span. A week of a talkative day
/// can hold far more, and those stay for Copy and Save on the Logs card.
const VIEW_MOST: usize = 20_000;

use super::{Engine, Item, blocking};

impl Engine {
    /// Reads the lines of the last `minutes` and tells the UI their text, or writes them to a
    /// file readable by the user alone and tells the UI its path. The lines name rooms and
    /// people, so the file is never made with the default permissions.
    pub(crate) async fn export_logs(self: &Arc<Self>, minutes: u32, to_file: bool) {
        let book = self.logbook.clone();
        let dir = self.export_dir.clone();
        let made = blocking(move || {
            let book = book.ok_or_else(|| Message::new("logs.off"))?;
            let text = book
                .text(minutes)
                .map_err(|e| Message::with_error("logs.read_failed", e))?
                .ok_or_else(|| Message::new("logs.empty"))?;
            if !to_file {
                return Ok(LogExport::Text(text));
            }
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            match write_log_file(&dir, secs, &text) {
                Ok(path) => Ok(LogExport::File(path.display().to_string())),
                Err(e) => Err(Message::new("app.export_file")
                    .with("dir", dir.display().to_string())
                    .with("error", e.to_string())),
            }
        })
        .await;
        let result = match made {
            Ok(result) => result,
            Err(e) => Err(e),
        };
        let _ = self.queue.send(Item::Event(Event::LogsExported(result)));
    }

    /// Reads the newest lines of the last `minutes` for the log viewer and tells the UI.
    pub(crate) async fn load_logs(self: &Arc<Self>, minutes: u32) {
        let book = self.logbook.clone();
        let read = blocking(move || {
            let book = book.ok_or_else(|| Message::new("logs.off"))?;
            book.entries(minutes, VIEW_MOST)
                .map_err(|e| Message::with_error("logs.read_failed", e))?
                .ok_or_else(|| Message::new("logs.empty"))
        })
        .await;
        let result = match read {
            Ok(result) => result,
            Err(e) => Err(e),
        };
        let _ = self.queue.send(Item::Event(Event::LogsLoaded(result)));
    }
}

/// Writes `gacast-log-<secs>.txt` in `dir`, or `gacast-log-<secs>-2.txt` and so on when that
/// name is taken.
fn write_log_file(dir: &Path, secs: u64, text: &str) -> std::io::Result<PathBuf> {
    use std::io::Write as _;
    std::fs::create_dir_all(dir)?;
    for n in 1..100 {
        let path = if n == 1 {
            dir.join(format!("gacast-log-{secs}.txt"))
        } else {
            dir.join(format!("gacast-log-{secs}-{n}.txt"))
        };
        match gacast_platform::create_private(&path) {
            Ok(mut file) => {
                file.write_all(text.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_file_is_private_and_a_taken_name_gets_a_number() {
        let dir = tempfile::tempdir().unwrap();
        let first = write_log_file(dir.path(), 7, "one").unwrap();
        let second = write_log_file(dir.path(), 7, "two").unwrap();
        assert_eq!(first.file_name().unwrap(), "gacast-log-7.txt");
        assert_eq!(second.file_name().unwrap(), "gacast-log-7-2.txt");
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "one");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&first).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}
