//! Room key export and import: the app opens the save or open dialog and makes the export
//! file, the Matrix adapter writes or reads the keys.

use std::{path::Path, sync::Arc};

use gacast_core::{Command, Event, KeyDirection, Message, PendingOp};

use super::{Engine, Item, blocking};

impl Engine {
    /// Opens the system's save dialog (export) or open dialog (import) for a key file and
    /// tells core the path. A closed dialog says nothing.
    pub(crate) async fn pick_key_file(
        self: &Arc<Self>,
        direction: KeyDirection,
        request: gacast_platform::PickRequest,
        name: String,
    ) {
        let picker = self.file_picker.clone();
        let picked = blocking(move || match direction {
            KeyDirection::Export => picker.save_file(&request, &name),
            KeyDirection::Import => picker.pick_file(&request),
        })
        .await;
        let result = match picked {
            Ok(Ok(Some(path))) => Ok(path),
            Ok(Ok(None)) => return,
            Ok(Err(e)) => Err(Message::new("app.layout_pick").with("error", e.to_string())),
            Err(e) => Err(e),
        };
        let _ = self.queue.send(Item::Event(Event::KeyFilePicked {
            direction,
            picked: result,
        }));
    }

    /// Makes the export file readable by the user alone, replacing what the save dialog
    /// agreed to replace, then hands the export to the adapter. The SDK would make the file
    /// with the default permissions, and the file holds every room key.
    pub(crate) async fn export_room_keys(self: &Arc<Self>, command: Command) {
        let Command::ExportRoomKeys { path, .. } = &command else {
            return;
        };
        let file = path.clone();
        let made = blocking(move || private_file(&file)).await;
        match made {
            Ok(Ok(())) => self.matrix.send(command),
            Ok(Err(e)) => self
                .key_export_failed(Message::new("keys.export_failed").with("error", e.to_string())),
            Err(e) => self.key_export_failed(e),
        }
    }

    fn key_export_failed(&self, error: Message) {
        let _ = self.queue.send(Item::Event(Event::OpFinished {
            op: PendingOp::ExportRoomKeys,
            error: Some(error),
        }));
    }
}

/// Makes an empty file at `path` that only the user can read. An existing file goes first:
/// the user agreed to replace it, and its permissions may be wider.
fn private_file(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    gacast_platform::create_private(path).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_export_file_replaces_an_old_one_and_is_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("export-file");
        std::fs::write(&path, "old").unwrap();
        private_file(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // A folder that does not exist says so.
        assert!(private_file(&dir.path().join("no/export-file")).is_err());
    }
}
