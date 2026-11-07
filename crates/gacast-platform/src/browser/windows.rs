//! Mail links on Windows: `ShellExecuteW` hands them to the default mail app.

use url::Url;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

use super::BrowserError;

pub(super) fn open_uri(url: &Url) -> Result<(), BrowserError> {
    let address = HSTRING::from(url.as_str());
    // SAFETY: every string is a valid, NUL-terminated wide string that outlives the call, and
    // a null window handle is allowed.
    #[allow(unsafe_code)]
    let result = unsafe { ShellExecuteW(None, w!("open"), &address, None, None, SW_SHOWNORMAL) };
    // A value above 32 means the shell took the address.
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err(BrowserError::new(format!(
            "the shell could not open the address ({})",
            result.0 as isize
        )))
    }
}
