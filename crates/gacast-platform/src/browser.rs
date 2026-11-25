//! Opening a URL in the system browser.
//!
//! Sign-in flows that need a web page (OAuth, SSO) open the user's own
//! browser and catch the redirect on a loopback port. gacast never embeds a
//! webview to collect credentials.
//!
//! Links in messages open here too. A mail link (`mailto:`) goes to the system's handler for
//! it: the xdg-desktop-portal OpenURI interface with `xdg-open` as the fallback on Linux,
//! `NSWorkspace` on macOS, `ShellExecuteW` on Windows. Nothing but web pages and mail links
//! opens: never `file:` or `javascript:`, whatever a server sends.

use std::fmt;

use url::Url;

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

/// Whether `url` is a web page (http or https). Sign-in pages must be one.
#[must_use]
pub fn is_web_page(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
}

/// Whether `url` is a safe `mailto:` link: only standard header query parameters are allowed,
/// blocking mail-client extensions such as `attach=` / `attachment=` that attach local files.
fn is_safe_mailto(url: &Url) -> bool {
    if url.scheme() != "mailto" {
        return false;
    }
    url.query_pairs().all(|(k, _)| {
        matches!(
            k.to_ascii_lowercase().as_str(),
            "to" | "cc" | "bcc" | "subject" | "body"
        )
    })
}

/// Whether [`SystemBrowser`] may open `url`: a web page or a safe mail link.
#[must_use]
pub fn may_open(url: &Url) -> bool {
    is_web_page(url) || is_safe_mailto(url)
}

/// Why a URL could not be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserError(String);

impl BrowserError {
    pub fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

impl fmt::Display for BrowserError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BrowserError {}

/// Opens web pages for the user.
pub trait Browser: Send + Sync {
    /// Opens `url` in the user's browser. Returns once the browser was asked,
    /// not when the page is done.
    fn open(&self, url: &Url) -> Result<(), BrowserError>;
}

/// The OS default browser.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemBrowser;

impl Browser for SystemBrowser {
    fn open(&self, url: &Url) -> Result<(), BrowserError> {
        // Only web pages and mail links: the URL comes from a server or a message.
        if !may_open(url) {
            return Err(BrowserError::new(
                "only http, https and mailto addresses can be opened",
            ));
        }
        if is_web_page(url) {
            webbrowser::open(url.as_str()).map_err(|e| BrowserError::new(e.to_string()))
        } else {
            system::open_uri(url)
        }
    }
}

#[cfg(any(test, feature = "testing"))]
type OnOpen = Box<dyn Fn(&Url) + Send + Sync>;

/// Test double: remembers the URLs it was asked to open and hands each to an
/// optional callback instead of starting a browser.
#[cfg(any(test, feature = "testing"))]
#[derive(Default)]
pub struct RecordingBrowser {
    opened: std::sync::Mutex<Vec<Url>>,
    on_open: Option<OnOpen>,
}

#[cfg(any(test, feature = "testing"))]
impl RecordingBrowser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Calls `f` with every URL, on the thread that opens it.
    pub fn with_handler(f: impl Fn(&Url) + Send + Sync + 'static) -> Self {
        Self {
            opened: Default::default(),
            on_open: Some(Box::new(f)),
        }
    }

    pub fn opened(&self) -> Vec<Url> {
        self.opened
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

#[cfg(any(test, feature = "testing"))]
impl Browser for RecordingBrowser {
    fn open(&self, url: &Url) -> Result<(), BrowserError> {
        self.opened
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(url.clone());
        if let Some(f) = &self.on_open {
            f(url);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn only_web_pages_and_mail_links_may_open() {
        assert!(may_open(&url("https://example.org/")));
        assert!(may_open(&url("http://example.org/")));
        assert!(may_open(&url("mailto:alice@example.org")));
        assert!(!may_open(&url("file:///etc/passwd")));
        assert!(!may_open(&url("javascript:alert(1)")));
        assert!(!may_open(&url("data:text/html,hi")));
        assert!(!may_open(&url("matrix:u/alice:example.org")));
    }

    #[test]
    fn a_mail_link_is_no_web_page() {
        assert!(is_web_page(&url("https://example.org/")));
        assert!(!is_web_page(&url("mailto:alice@example.org")));
    }

    #[test]
    fn mailto_blocks_attachment_and_unknown_headers() {
        assert!(may_open(&url(
            "mailto:alice@example.org?subject=Hi&body=Hello"
        )));
        assert!(!may_open(&url(
            "mailto:alice@example.org?attach=/etc/passwd"
        )));
        assert!(!may_open(&url(
            "mailto:alice@example.org?attachment=C:/secret.txt"
        )));
        assert!(!may_open(&url("mailto:alice@example.org?x-custom=1")));
    }
}
