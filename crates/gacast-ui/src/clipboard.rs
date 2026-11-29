//! Where "Copy" puts text.
//!
//! The app uses the system clipboard. Tests and scenarios use
//! [`MemoryClipboard`], so they never touch the desktop's clipboard.

use std::cell::RefCell;
use std::rc::Rc;

/// A picture the clipboard holds: `width * height` RGBA pixels, row by row.
#[derive(Clone, PartialEq, Eq)]
pub struct ClipboardPicture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for ClipboardPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipboardPicture")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// Writes plain text to a clipboard, and reads a picture from it.
pub trait Clipboard {
    /// `Err` carries a message fit to show the user.
    fn write_text(&self, text: &str) -> Result<(), String>;

    /// The picture the clipboard holds, when it holds no text: a paste of text stays a paste
    /// of text. `None` for a clipboard with text, nothing or nothing readable.
    fn read_picture(&self) -> Option<ClipboardPicture> {
        None
    }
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

    fn read_picture(&self) -> Option<ClipboardPicture> {
        let mut inner = self.inner.borrow_mut();
        let clipboard = inner.get_or_insert_with(schnellui::platform::SystemClipboard::new);
        if clipboard.read_text().is_ok_and(|text| !text.is_empty()) {
            return None;
        }
        let image = clipboard.read_image().ok()?;
        Some(ClipboardPicture {
            width: u32::try_from(image.width).ok()?,
            height: u32::try_from(image.height).ok()?,
            rgba: image.rgba,
        })
    }
}

/// A clipboard that keeps its text in memory. Clones share the text.
#[derive(Clone, Default)]
pub struct MemoryClipboard {
    text: Rc<RefCell<Option<String>>>,
    fail: Rc<RefCell<Option<String>>>,
    picture: Rc<RefCell<Option<ClipboardPicture>>>,
}

impl MemoryClipboard {
    pub fn new() -> Self {
        Self::default()
    }

    /// The last text written.
    pub fn text(&self) -> Option<String> {
        self.text.borrow().clone()
    }

    /// Puts `picture` on the clipboard, in place of any text, as a screenshot tool does.
    pub fn set_picture(&self, picture: ClipboardPicture) {
        *self.text.borrow_mut() = None;
        *self.picture.borrow_mut() = Some(picture);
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
        *self.picture.borrow_mut() = None;
        Ok(())
    }

    fn read_picture(&self) -> Option<ClipboardPicture> {
        if self.text.borrow().as_ref().is_some_and(|t| !t.is_empty()) {
            return None;
        }
        self.picture.borrow().clone()
    }
}
