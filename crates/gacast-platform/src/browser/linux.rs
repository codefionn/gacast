//! Mail links on Linux: the xdg-desktop-portal OpenURI interface, which works inside a
//! sandbox, then `xdg-open` when the portal is missing or refuses.

use std::collections::HashMap;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use futures_lite::StreamExt;
use url::Url;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, Proxy};

use super::BrowserError;

const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_IFACE: &str = "org.freedesktop.portal.OpenURI";
const REQUEST_IFACE: &str = "org.freedesktop.portal.Request";

/// How long the portal may take to answer. Its app chooser can stay open while the user
/// picks, so a portal still silent after this is taken to be handling the link, and
/// `xdg-open` does not open it a second time.
const RESPONSE_WAIT: Duration = Duration::from_secs(120);

/// Makes each request's handle token unique within the process.
static NEXT_TOKEN: AtomicU32 = AtomicU32::new(0);

/// Opens `url` through the portal, or `xdg-open` when the portal is missing or fails. If the
/// user explicitly cancelled the portal's chooser, nothing else is launched. Blocks until the
/// portal answers, so callers run it off the UI thread.
pub(super) fn open_uri(url: &Url) -> Result<(), BrowserError> {
    match async_io::block_on(portal(url)) {
        Ok(()) | Err(PortalFail::Cancelled) => Ok(()),
        Err(e) => {
            log::debug!("the OpenURI portal did not open the link: {e}");
            xdg_open(url)
        }
    }
}

/// Why the portal did not open a link.
#[derive(Debug)]
enum PortalFail {
    Bus(zbus::Error),
    /// The session bus gave us no unique name, so the request path is unknown.
    NoBusName,
    /// The request object went away without an answer.
    Gone,
    /// The user cancelled the portal's chooser.
    Cancelled,
    /// The portal answered with this failure code.
    Failed(u32),
}

/// For the log only: a bus error's own words, else the variant and its code.
impl std::fmt::Display for PortalFail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bus(e) => write!(f, "{e}"),
            Self::Failed(code) => write!(f, "Failed({code})"),
            other => write!(f, "{other:?}"),
        }
    }
}

impl From<zbus::Error> for PortalFail {
    fn from(e: zbus::Error) -> Self {
        Self::Bus(e)
    }
}

impl From<zbus::zvariant::Error> for PortalFail {
    fn from(e: zbus::zvariant::Error) -> Self {
        Self::Bus(e.into())
    }
}

async fn portal(url: &Url) -> Result<(), PortalFail> {
    let conn = Connection::session().await?;
    // The portal answers on a request object whose path follows from our bus name and a
    // token we choose. Listening there before the call means the answer cannot slip by.
    let token = format!(
        "gacast_{}_{}",
        std::process::id(),
        NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
    );
    let sender = conn
        .unique_name()
        .ok_or(PortalFail::NoBusName)?
        .trim_start_matches(':')
        .replace('.', "_");
    let expected = OwnedObjectPath::try_from(format!(
        "/org/freedesktop/portal/desktop/request/{sender}/{token}"
    ))?;
    let request = Proxy::new(&conn, PORTAL_DEST, expected.clone(), REQUEST_IFACE).await?;
    let mut responses = request.receive_signal("Response").await?;
    let proxy = Proxy::new(&conn, PORTAL_DEST, PORTAL_PATH, PORTAL_IFACE).await?;
    let mut options: HashMap<&str, Value<'_>> = HashMap::new();
    options.insert("handle_token", Value::from(token.as_str()));
    // No parent window: the portal shows its chooser on its own, if it asks at all.
    let handle: OwnedObjectPath = proxy.call("OpenURI", &("", url.as_str(), options)).await?;
    // An old portal ignores the token and answers on a path of its own.
    let other;
    if handle != expected {
        other = Proxy::new(&conn, PORTAL_DEST, handle, REQUEST_IFACE).await?;
        responses = other.receive_signal("Response").await?;
    }
    let answer = futures_lite::future::or(async { Some(responses.next().await) }, async {
        async_io::Timer::after(RESPONSE_WAIT).await;
        None
    })
    .await;
    let Some(answer) = answer else {
        log::debug!("the OpenURI portal did not answer in time; leaving the link to it");
        return Ok(());
    };
    let message = answer.ok_or(PortalFail::Gone)?;
    let (code, _results): (u32, HashMap<String, OwnedValue>) = message.body().deserialize()?;
    response_result(code)
}

/// What the portal's response code means: 0 opened the link, 1 the user cancelled, any other
/// the portal failed.
fn response_result(code: u32) -> Result<(), PortalFail> {
    match code {
        0 => Ok(()),
        1 => Err(PortalFail::Cancelled),
        n => Err(PortalFail::Failed(n)),
    }
}

fn xdg_open(url: &Url) -> Result<(), BrowserError> {
    // The address is one argument, never a shell line.
    let status = Command::new("xdg-open")
        .arg(url.as_str())
        .status()
        .map_err(|e| BrowserError::new(format!("could not start xdg-open: {e}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(BrowserError::new(format!("xdg-open failed: {status}")))
    }
}

#[cfg(test)]
mod tests {
    use super::response_result;

    #[test]
    fn only_a_zero_response_counts_as_opened() {
        assert!(response_result(0).is_ok());
        assert!(response_result(1).is_err());
        assert!(response_result(2).is_err());
    }
}
