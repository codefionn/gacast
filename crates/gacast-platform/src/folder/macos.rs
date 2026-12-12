//! Showing a file on macOS: `open -R` reveals it in the Finder.

use std::path::Path;
use std::process::Command;

use super::FileManagerError;

pub(super) fn show(file: &Path) -> Result<(), FileManagerError> {
    let status = Command::new("open")
        .args(super::reveal_args(file))
        .status()
        .map_err(|e| FileManagerError::could_not_start("open", e))?;
    if status.success() {
        Ok(())
    } else {
        Err(FileManagerError::ended("open -R", status))
    }
}
