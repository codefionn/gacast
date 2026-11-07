//! Where "Copy" puts text.
//!
//! The app uses the system clipboard. Tests and scenarios use
//! [`MemoryClipboard`], so they never touch the desktop's clipboard.

use std::cell::RefCell;
use std::rc::Rc;

/// Writes plain text to a clipboard.
pub trait Clipboard {
    /// `Err` carries a message fit to show the user.
    fn write_text(&self, text: &str) -> Result<(), String>;
}

/// The desktop clipboard, opened on first use.
#[derive(Default)]
pub struct SystemClipboard {
    inner: RefCell<Option<schnellui::platform::SystemClipboard>>,
}

impl Clipboard for SystemClipboard {
    fn write_text(&self, text: &str) -> Result<(), String> {
        self.inner
            .borrow_mut()
            .get_or_insert_with(schnellui::platform::SystemClipboard::new)
            .write_text(text)
            .map_err(|e| format!("{e:?}"))
    }
}

/// A clipboard that keeps its text in memory. Clones share the text.
#[derive(Clone, Default)]
pub struct MemoryClipboard {
    text: Rc<RefCell<Option<String>>>,
    fail: Rc<RefCell<Option<String>>>,
}

impl MemoryClipboard {
    pub fn new() -> Self {
        Self::default()
    }

    /// The last text written.
    pub fn text(&self) -> Option<String> {
        self.text.borrow().clone()
    }

    /// Makes every later write fail with `message`.
    pub fn fail_with(&self, message: &str) {
        *self.fail.borrow_mut() = Some(message.to_owned());
    }
}

impl Clipboard for MemoryClipboard {
    fn write_text(&self, text: &str) -> Result<(), String> {
        if let Some(message) = self.fail.borrow().clone() {
            return Err(message);
        }
        *self.text.borrow_mut() = Some(text.to_owned());
        Ok(())
    }
}
