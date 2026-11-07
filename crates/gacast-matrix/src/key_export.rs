//! Room key export and import in the spec'd megolm session export format, protected by a
//! passphrase. The SDK does the cryptography; this module only maps its errors to messages
//! a person can act on.

use std::path::Path;

use matrix_sdk::{
    Client,
    encryption::{KeyExportError, RoomKeyImportError},
};
use zeroize::Zeroizing;

use crate::error::{Error, Result};

/// Writes every room key the session holds to `path`, encrypted with `passphrase`. The caller
/// removes the file when the export fails, so no half-written export stays behind.
pub(crate) async fn export(
    client: &Client,
    path: &Path,
    passphrase: &Zeroizing<String>,
) -> Result<()> {
    let r = client
        .encryption()
        .export_room_keys(path.to_path_buf(), passphrase.as_str(), |_| true)
        .await;
    if let Err(e) = r {
        return Err(Error::other(
            gacast_core::Message::new("keys.export_failed").with("error", e.to_string()),
        ));
    }
    Ok(())
}

/// Reads the room keys of the export at `path`, encrypted with `passphrase`, into the
/// session. Returns how many were new and how many the file held.
///
/// There is no progress while it runs: matrix-sdk 0.19.1's `Encryption::import_room_keys`
/// takes no progress listener (the crypto crate's `import_room_keys` has one, but the SDK
/// passes `|_, _| {}`), so the dialog shows a spinner until the counts arrive.
pub(crate) async fn import(
    client: &Client,
    path: &Path,
    passphrase: &Zeroizing<String>,
) -> Result<(u64, u64)> {
    let r = client
        .encryption()
        .import_room_keys(path.to_path_buf(), passphrase.as_str())
        .await
        .map_err(|e| Error::other(import_message(&e)))?;
    Ok((
        u64::try_from(r.imported_count).unwrap_or(u64::MAX),
        u64::try_from(r.total_count).unwrap_or(u64::MAX),
    ))
}

/// What a failed import tells the user: a wrong passphrase, a file that is no key export, or
/// a file that could not be read.
fn import_message(e: &RoomKeyImportError) -> gacast_core::Message {
    use gacast_core::Message;
    match e {
        RoomKeyImportError::Export(KeyExportError::InvalidMac) => {
            Message::new("keys.wrong_passphrase")
        }
        RoomKeyImportError::Export(KeyExportError::Io(e)) | RoomKeyImportError::Io(e) => {
            Message::new("keys.unreadable").with("error", e.to_string())
        }
        RoomKeyImportError::Export(_) | RoomKeyImportError::SerdeJson(_) => {
            Message::new("keys.bad_file")
        }
        other => Message::with_error("err.external", other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_passphrase_and_a_bad_file_get_their_own_messages() {
        let wrong = RoomKeyImportError::Export(KeyExportError::InvalidMac);
        assert_eq!(
            import_message(&wrong),
            gacast_core::Message::new("keys.wrong_passphrase")
        );
        let bad = RoomKeyImportError::Export(KeyExportError::InvalidHeaders);
        assert_eq!(
            import_message(&bad),
            gacast_core::Message::new("keys.bad_file")
        );
        let gone = RoomKeyImportError::Io(std::io::Error::from(std::io::ErrorKind::NotFound));
        assert_eq!(import_message(&gone).id(), "keys.unreadable");
    }
}
