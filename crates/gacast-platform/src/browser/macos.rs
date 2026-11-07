//! Mail links on macOS: `NSWorkspace` hands them to the default mail app.

use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSString, NSURL};
use url::Url;

use super::BrowserError;

pub(super) fn open_uri(url: &Url) -> Result<(), BrowserError> {
    let address = NSString::from_str(url.as_str());
    let Some(target) = NSURL::URLWithString(&address) else {
        return Err(BrowserError::new("the address is not a valid URL"));
    };
    if NSWorkspace::sharedWorkspace().openURL(&target) {
        Ok(())
    } else {
        Err(BrowserError::new("no app opened the address"))
    }
}
