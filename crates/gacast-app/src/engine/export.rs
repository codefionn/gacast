//! "Download your data": the app makes the file, the Matrix adapter fills it.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use gacast_core::{Event, Message, PendingOp};

use super::{Engine, Item, blocking, lock};

impl Engine {
    /// Makes the file of a data download in the export folder, readable by the user alone, and
    /// hands it to the adapter. The file holds messages in plain text, so it is never made
    /// with the default permissions.
    pub(crate) async fn export_data(self: &Arc<Self>) {
        let Some(account) = lock(&self.active).clone() else {
            self.export_failed(Message::new("err.not_signed_in"));
            return;
        };
        let dir = self.export_dir.clone();
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let name = file_stem(account.as_str(), secs);
        let made = blocking({
            let dir = dir.clone();
            move || new_file(&dir, &name)
        })
        .await;
        match made {
            Ok(Ok(path)) => self.matrix.export_data(path),
            Ok(Err(e)) => {
                let dir = dir.display().to_string();
                self.export_failed(match e {
                    NewFileError::Io(e) => Message::new("app.export_file")
                        .with("dir", dir)
                        .with("error", e.to_string()),
                    NewFileError::TooMany => Message::new("app.export_too_many").with("dir", dir),
                });
            }
            Err(e) => self.export_failed(e),
        }
    }

    /// Writes a layout file, `<name>.gacast-layout.json`, to the export folder with the user's
    /// normal permissions: it holds colors and sizes, nothing private. A name that is taken gets
    /// `-2`, `-3` and so on. Tells the UI the path, or why not.
    pub(crate) async fn export_layout(self: &Arc<Self>, name: String, json: String) {
        let dir = self.export_dir.clone();
        let made = blocking({
            let dir = dir.clone();
            move || write_layout_file(&dir, &name, &json)
        })
        .await;
        let result = match made {
            Ok(Ok(path)) => Ok(path.display().to_string()),
            Ok(Err(e)) => {
                let dir = dir.display().to_string();
                Err(match e {
                    NewFileError::Io(e) => Message::new("app.export_file")
                        .with("dir", dir)
                        .with("error", e.to_string()),
                    NewFileError::TooMany => Message::new("app.export_too_many").with("dir", dir),
                })
            }
            Err(e) => Err(e),
        };
        let _ = self.queue.send(Item::Event(Event::LayoutExported(result)));
    }

    /// Opens the system's open-file dialog, reads the layout file the user picks and gives its
    /// text to the UI, which checks it. A closed dialog says nothing.
    pub(crate) async fn import_layout(self: &Arc<Self>, request: gacast_platform::PickRequest) {
        let picker = self.file_picker.clone();
        let picked = blocking(move || {
            let Some(path) = picker
                .pick_file(&request)
                .map_err(|e| Message::new("app.layout_pick").with("error", e.to_string()))?
            else {
                return Ok(None);
            };
            read_layout_file(&path).map(Some)
        })
        .await;
        let result = match picked {
            Ok(Ok(Some(text))) => Ok(text),
            Ok(Ok(None)) => return,
            Ok(Err(e)) | Err(e) => Err(e),
        };
        let _ = self
            .queue
            .send(Item::Event(Event::LayoutFilePicked(result)));
    }

    /// Opens the system's open-file dialog for any file and sends the one the user picks to
    /// `room`. A closed dialog says nothing. A dialog that cannot open shows as the error of
    /// the send. `spoiler` goes on with the file.
    pub(crate) async fn attach_file(
        self: &Arc<Self>,
        room: gacast_core::RoomId,
        title: String,
        thread: Option<gacast_core::EventId>,
        spoiler: bool,
    ) {
        let picker = self.file_picker.clone();
        let request = gacast_platform::PickRequest {
            title,
            filter: String::new(),
            extensions: Vec::new(),
        };
        let picked = blocking(move || {
            picker
                .pick_file(&request)
                .map_err(|e| Message::new("app.attach_pick").with("error", e.to_string()))
        })
        .await;
        match picked {
            Ok(Ok(Some(path))) => {
                let _ = self
                    .queue
                    .send(Item::Command(gacast_core::Command::SendFile {
                        room,
                        path,
                        thread,
                        spoiler,
                    }));
            }
            Ok(Ok(None)) => {}
            Ok(Err(error)) | Err(error) => {
                let _ = self.queue.send(Item::Event(Event::OpFinished {
                    op: PendingOp::SendFile,
                    error: Some(error),
                }));
            }
        }
    }

    /// Opens the system's open-file dialog for a picture and sends the one the user picks as
    /// the new picture of `room`. A closed dialog says nothing. A dialog that cannot open
    /// shows as the error of the picture's field.
    pub(crate) async fn pick_room_avatar(
        self: &Arc<Self>,
        room: gacast_core::RoomId,
        title: String,
    ) {
        let picker = self.file_picker.clone();
        let request = gacast_platform::PickRequest {
            title,
            filter: String::new(),
            extensions: Vec::new(),
        };
        let picked = blocking(move || {
            picker
                .pick_file(&request)
                .map_err(|e| Message::new("app.attach_pick").with("error", e.to_string()))
        })
        .await;
        match picked {
            Ok(Ok(Some(path))) => {
                let _ = self
                    .queue
                    .send(Item::Command(gacast_core::Command::ChangeRoomSetting {
                        room,
                        change: gacast_core::SettingChange::Avatar(Some(path)),
                    }));
            }
            Ok(Ok(None)) => {}
            Ok(Err(error)) | Err(error) => {
                let _ = self.queue.send(Item::Event(Event::RoomSettingSaved {
                    room,
                    field: gacast_core::SettingsField::Avatar,
                    error: Some(error),
                }));
            }
        }
    }

    fn export_failed(&self, error: Message) {
        let _ = self.queue.send(Item::Event(Event::OpFinished {
            op: PendingOp::ExportData,
            error: Some(error),
        }));
    }
}

/// Why no file could be made.
#[derive(Debug)]
enum NewFileError {
    /// The system refused: its own text goes into the message.
    Io(std::io::Error),
    /// Every name up to the limit is taken.
    TooMany,
}

impl From<std::io::Error> for NewFileError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// Makes `<stem>.json` in `dir`, or `<stem>-2.json` and so on when that name is taken.
fn new_file(dir: &Path, stem: &str) -> Result<PathBuf, NewFileError> {
    std::fs::create_dir_all(dir)?;
    for n in 1..100 {
        let path = if n == 1 {
            dir.join(format!("{stem}.json"))
        } else {
            dir.join(format!("{stem}-{n}.json"))
        };
        match gacast_platform::create_private(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(NewFileError::TooMany)
}

/// The most a layout file may hold. The UI refuses a larger one too, so nothing larger is read.
const MAX_LAYOUT_FILE: u64 = 256 * 1024;

/// Writes `<name>.gacast-layout.json` in `dir`, or `<name>-2.gacast-layout.json` and so on when
/// that name is taken.
fn write_layout_file(dir: &Path, name: &str, json: &str) -> Result<PathBuf, NewFileError> {
    use std::io::Write as _;
    let safe_name: String = name
        .chars()
        .map(|c| {
            if matches!(
                c,
                '/' | '\\' | '\0' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
            ) || c.is_control()
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let safe_name = safe_name.trim().trim_matches('.').to_owned();
    let safe_name = if safe_name.is_empty() {
        "layout".to_owned()
    } else {
        safe_name
    };
    std::fs::create_dir_all(dir)?;
    for n in 1..100 {
        let file = if n == 1 {
            format!("{safe_name}.gacast-layout.json")
        } else {
            format!("{safe_name}-{n}.gacast-layout.json")
        };
        let path = dir.join(file);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                f.write_all(json.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(NewFileError::TooMany)
}

/// The text of the layout file at `path`, if it is a readable file of a sane size.
fn read_layout_file(path: &Path) -> Result<String, Message> {
    use std::io::Read as _;
    let shown = path.display().to_string();
    let read_error = |e: std::io::Error| {
        Message::new("app.layout_read")
            .with("path", shown.clone())
            .with("error", e.to_string())
    };
    let file = std::fs::File::open(path).map_err(read_error)?;
    let meta = file.metadata().map_err(read_error)?;
    if !meta.is_file() {
        return Err(Message::new("app.layout_read")
            .with("path", shown)
            .with("error", "not a regular file"));
    }
    if meta.len() > MAX_LAYOUT_FILE {
        return Err(Message::new("app.layout_too_big").with("path", shown));
    }
    let mut bytes = Vec::new();
    file.take(MAX_LAYOUT_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(read_error)?;
    if bytes.len() as u64 > MAX_LAYOUT_FILE {
        return Err(Message::new("app.layout_too_big").with("path", shown));
    }
    String::from_utf8(bytes).map_err(|e| {
        Message::new("app.layout_read")
            .with("path", shown)
            .with("error", e.to_string())
    })
}

/// `gacast-alice-example.org-20261111-162300` for `@alice:example.org`. Anything a file name
/// may not hold becomes `_`.
fn file_stem(user_id: &str, unix_secs: u64) -> String {
    let user: String = user_id
        .trim_start_matches('@')
        .chars()
        .map(|c| match c {
            ':' => '-',
            c if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') => c,
            _ => '_',
        })
        .collect();
    format!("gacast-{user}-{}", utc_stamp(unix_secs))
}

/// `YYYYMMDD-HHMMSS` in UTC.
fn utc_stamp(unix_secs: u64) -> String {
    let days = unix_secs / 86_400;
    let rest = unix_secs % 86_400;
    // Days since 1970-01-01 to a civil date (Howard Hinnant's `civil_from_days`).
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stamp_is_the_utc_date_and_time() {
        assert_eq!(utc_stamp(0), "19700101-000000");
        // 2026-11-11 16:23:00 UTC.
        assert_eq!(utc_stamp(1_794_414_180), "20261111-162300");
        // A leap day and the last second of a year.
        assert_eq!(utc_stamp(1_709_164_800), "20240229-000000");
        assert_eq!(utc_stamp(1_735_689_599), "20241231-235959");
    }

    #[test]
    fn the_file_is_named_after_the_account_without_odd_characters() {
        assert_eq!(
            file_stem("@alice:example.org", 0),
            "gacast-alice-example.org-19700101-000000"
        );
        assert_eq!(
            file_stem("@a/b:host:8448", 0),
            "gacast-a_b-host-8448-19700101-000000"
        );
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("exports");
        let first = new_file(&folder, "gacast-a").unwrap();
        let second = new_file(&folder, "gacast-a").unwrap();
        assert_eq!(first, folder.join("gacast-a.json"));
        assert_eq!(second, folder.join("gacast-a-2.json"));
    }

    #[test]
    fn every_name_taken_is_a_typed_error_not_a_sentence() {
        let dir = tempfile::tempdir().unwrap();
        for _ in 1..100 {
            new_file(dir.path(), "gacast-a").unwrap();
        }
        assert!(matches!(
            new_file(dir.path(), "gacast-a"),
            Err(NewFileError::TooMany)
        ));
    }

    #[test]
    fn a_layout_file_is_named_after_the_layout_and_numbered_when_taken() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("downloads");
        let first = write_layout_file(&folder, "Moss", "{}").unwrap();
        let second = write_layout_file(&folder, "Moss", "{\"a\":1}").unwrap();
        assert_eq!(first, folder.join("Moss.gacast-layout.json"));
        assert_eq!(second, folder.join("Moss-2.gacast-layout.json"));
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "{\"a\":1}");
    }

    #[test]
    fn a_layout_file_that_is_missing_or_too_large_is_a_typed_error() {
        let dir = tempfile::tempdir().unwrap();
        let missing = read_layout_file(&dir.path().join("none.json")).unwrap_err();
        assert_eq!(missing.id(), "app.layout_read");
        let big = dir.path().join("big.json");
        std::fs::write(&big, vec![b' '; MAX_LAYOUT_FILE as usize + 1]).unwrap();
        assert_eq!(
            read_layout_file(&big).unwrap_err().id(),
            "app.layout_too_big"
        );
        let ok = dir.path().join("ok.json");
        std::fs::write(&ok, "{}").unwrap();
        assert_eq!(read_layout_file(&ok).unwrap(), "{}");
    }
}
