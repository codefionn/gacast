//! Showing a file on Linux: the file manager's D-Bus interface, then the xdg-desktop-portal,
//! then `xdg-open` on the folder.

use std::collections::HashMap;
use std::os::fd::AsFd;
use std::path::Path;
use std::process::Command;

use zbus::zvariant::{Fd, OwnedObjectPath, Value};
use zbus::{Connection, Proxy};

use super::FileManagerError;

const FILE_MANAGER_DEST: &str = "org.freedesktop.FileManager1";
const FILE_MANAGER_PATH: &str = "/org/freedesktop/FileManager1";
const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const OPEN_URI_IFACE: &str = "org.freedesktop.portal.OpenURI";
const XDG_OPEN: &str = "xdg-open";

/// Shows `file` in its folder. Outside a sandbox the file manager selects it; inside one only
/// the portal is reachable. Blocks until the system took the request.
pub(super) fn show(file: &Path) -> Result<(), FileManagerError> {
    if let Some(uri) = super::file_uri(file)
        && !ashpd::is_sandboxed()
    {
        match async_io::block_on(show_items(&uri)) {
            Ok(()) => return Ok(()),
            Err(e) => log::debug!("no file manager showed the file: {e}"),
        }
    }
    match async_io::block_on(open_directory(file)) {
        Ok(()) => return Ok(()),
        Err(e) => log::debug!("the OpenURI portal did not open the folder: {e}"),
    }
    xdg_open_folder(file)
}

/// `ShowItems` of the file manager interface that Nautilus, Dolphin, Nemo, Thunar and others
/// offer, which D-Bus starts on demand. It opens the folder with the file selected.
async fn show_items(uri: &str) -> zbus::Result<()> {
    let conn = Connection::session().await?;
    let proxy = Proxy::new(
        &conn,
        FILE_MANAGER_DEST,
        FILE_MANAGER_PATH,
        FILE_MANAGER_DEST,
    )
    .await?;
    // No startup id: the file manager raises its window as it would for a click.
    proxy.call_method("ShowItems", &(vec![uri], "")).await?;
    Ok(())
}

/// `OpenDirectory` of the portal, which takes the open file, so it works from inside a sandbox
/// where the path means nothing to the host. The portal answers later on a request object;
/// a call it accepted counts as shown.
async fn open_directory(file: &Path) -> zbus::Result<()> {
    let opened = std::fs::File::open(file)?;
    let conn = Connection::session().await?;
    let proxy = Proxy::new(&conn, PORTAL_DEST, PORTAL_PATH, OPEN_URI_IFACE).await?;
    let options: HashMap<&str, Value<'_>> = HashMap::new();
    let _request: OwnedObjectPath = proxy
        .call("OpenDirectory", &("", Fd::from(opened.as_fd()), options))
        .await?;
    Ok(())
}

/// Opens the folder of `file` in whatever handles folders. The file is not selected.
fn xdg_open_folder(file: &Path) -> Result<(), FileManagerError> {
    let folder = file
        .parent()
        .ok_or_else(|| FileManagerError::new(gacast_core::Message::new("folder.no_folder")))?;
    // The folder is one argument, never a shell line.
    let status = Command::new(XDG_OPEN)
        .arg(folder)
        .status()
        .map_err(|e| FileManagerError::could_not_start(XDG_OPEN, e))?;
    if status.success() {
        Ok(())
    } else {
        Err(FileManagerError::ended(XDG_OPEN, status))
    }
}
