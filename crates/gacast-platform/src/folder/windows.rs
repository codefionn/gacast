//! Showing a file on Windows: Explorer opens its folder with the file selected.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

use super::FileManagerError;

pub(super) fn show(file: &Path) -> Result<(), FileManagerError> {
    // Explorer's exit code says nothing (it is 1 after a good start), so only a failed start
    // counts. Explorer hands the request to the running shell and exits by itself.
    Command::new("explorer.exe")
        .raw_arg(super::select_arg(file))
        .spawn()
        .map(drop)
        .map_err(|e| FileManagerError::could_not_start("Explorer", e))
}
