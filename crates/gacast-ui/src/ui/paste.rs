//! A picture pasted into a composer. Ctrl+V (Cmd+V) with a picture and no text on the
//! clipboard, as a screenshot tool leaves it, asks before the picture goes: a dialog shows it
//! small with the room it goes to, and Enter sends it. A paste of text stays a paste of text.

use std::rc::Rc;

use gacast_core::{Command, EventId, RoomId};

use super::Ui;
use crate::clipboard::ClipboardPicture;

/// The component key of the dialog's Send button, which takes the keyboard when it opens.
pub(crate) const PASTE_SEND: &str = "paste-send";

/// The name the pasted picture's file has in the room.
const PASTE_NAME: &str = "picture.png";

/// A pasted picture waiting for Send.
pub(crate) struct Pasting {
    room: RoomId,
    thread: Option<EventId>,
    picture: ClipboardPicture,
    serial: u64,
    /// Mark as spoiler is ticked. It starts as the composer's toggle stands.
    spoiler: bool,
}

/// What the Send picture dialog is built from: which paste, and the picture's size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PasteKey {
    pub serial: u64,
    pub width: u32,
    pub height: u32,
    /// The name of the room it goes to.
    pub room: String,
}

/// `picture` made small enough to fit `max_w` by `max_h` pixels, by keeping every so many
/// pixels: a preview, read once when the dialog is built. A picture that fits stays as it is.
pub(crate) fn shrink(picture: &ClipboardPicture, max_w: u32, max_h: u32) -> (u32, u32, Rc<[u8]>) {
    let (w, h) = (picture.width.max(1), picture.height.max(1));
    let scale = (f64::from(max_w.max(1)) / f64::from(w))
        .min(f64::from(max_h.max(1)) / f64::from(h))
        .min(1.0);
    let out_w = ((f64::from(w) * scale).round() as u32).max(1);
    let out_h = ((f64::from(h) * scale).round() as u32).max(1);
    let mut out = Vec::with_capacity(out_w as usize * out_h as usize * 4);
    for y in 0..out_h {
        let from_y = (u64::from(y) * u64::from(h) / u64::from(out_h)) as usize;
        for x in 0..out_w {
            let from_x = (u64::from(x) * u64::from(w) / u64::from(out_w)) as usize;
            let at = (from_y * w as usize + from_x) * 4;
            out.extend_from_slice(picture.rgba.get(at..at + 4).unwrap_or(&[0, 0, 0, 0]));
        }
    }
    (out_w, out_h, out.into())
}

impl Ui {
    /// Ctrl+V in the room composer, or in the thread's with `thread`: a picture on the
    /// clipboard asks to be sent there. Returns false, leaving the paste to the field, when the
    /// clipboard holds text or no picture.
    pub(crate) fn paste_picture(&self, thread: bool) -> bool {
        let picture = self.inner.clipboard.borrow().read_picture();
        let Some(picture) = picture else {
            return false;
        };
        self.offer_picture(picture, thread)
    }

    /// Opens the Send picture dialog for `picture`, to go to the open room or, with `thread`,
    /// to its open thread. Returns false when there is nowhere for it to go.
    pub(crate) fn offer_picture(&self, picture: ClipboardPicture, thread: bool) -> bool {
        let target = if thread {
            self.open_thread_target()
                .map(|(room, root)| (room, Some(root)))
        } else {
            self.open_room().map(|room| (room, None))
        };
        let Some((room, thread)) = target else {
            return false;
        };
        let rgba_len = picture.width as usize * picture.height as usize * 4;
        if picture.width == 0 || picture.height == 0 || picture.rgba.len() != rgba_len {
            return false;
        }
        let serial = self.inner.paste_serial.get() + 1;
        self.inner.paste_serial.set(serial);
        let spoiler = if thread.is_some() {
            self.inner.thread_spoiler.get()
        } else {
            self.inner.composer_spoiler.get()
        };
        *self.inner.pasting.borrow_mut() = Some(Pasting {
            room,
            thread,
            picture,
            serial,
            spoiler,
        });
        self.inner.room_focus.set(Some(PASTE_SEND));
        true
    }

    /// Send in the Send picture dialog: the picture goes, and the dialog closes. The room shows
    /// it on its way as a file sent from the disk does. It is a send, so the composer's spoiler
    /// toggle goes off as after any other.
    pub fn send_pasted(&self) {
        let Some(pasting) = self.inner.pasting.borrow_mut().take() else {
            return;
        };
        let Pasting {
            room,
            thread,
            picture,
            spoiler,
            ..
        } = pasting;
        if thread.is_some() {
            self.inner.thread_spoiler.set(false);
        } else {
            self.inner.composer_spoiler.set(false);
        }
        self.dispatch(Command::SendPicture {
            room,
            name: PASTE_NAME.to_owned(),
            width: picture.width,
            height: picture.height,
            rgba: picture.rgba,
            thread,
            spoiler,
        });
    }

    /// Mark as spoiler in the Send picture dialog, ticked or not.
    pub fn set_paste_spoiler(&self, on: bool) {
        if let Some(p) = self.inner.pasting.borrow_mut().as_mut() {
            p.spoiler = on;
        }
    }

    /// Whether the picture of the Send picture dialog goes as a spoiler.
    pub fn paste_spoiler(&self) -> bool {
        self.inner
            .pasting
            .borrow()
            .as_ref()
            .is_some_and(|p| p.spoiler)
    }

    /// Cancel in the Send picture dialog: nothing goes.
    pub fn cancel_paste(&self) {
        self.inner.pasting.borrow_mut().take();
    }

    /// The Send picture dialog that shows. A paste for a room that is no longer open is
    /// dropped.
    pub(crate) fn paste_key(&self) -> Option<PasteKey> {
        let open = self.open_room();
        let mut pasting = self.inner.pasting.borrow_mut();
        if pasting
            .as_ref()
            .is_some_and(|p| open.as_ref() != Some(&p.room))
        {
            *pasting = None;
        }
        let p = pasting.as_ref()?;
        let room = self.with_state(|s| super::room_name_of(s, &p.room));
        Some(PasteKey {
            serial: p.serial,
            width: p.picture.width,
            height: p.picture.height,
            room,
        })
    }

    /// The pasted picture made small to fit `max_w` by `max_h` pixels, for the dialog.
    pub(crate) fn paste_preview(&self, max_w: u32, max_h: u32) -> Option<(u32, u32, Rc<[u8]>)> {
        self.inner
            .pasting
            .borrow()
            .as_ref()
            .map(|p| shrink(&p.picture, max_w, max_h))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(width: u32, height: u32) -> ClipboardPicture {
        let rgba = (0..width * height)
            .flat_map(|i| [(i % 256) as u8, 0, 0, 255])
            .collect();
        ClipboardPicture {
            width,
            height,
            rgba,
        }
    }

    #[test]
    fn a_large_picture_shrinks_to_fit_and_keeps_its_shape() {
        let (w, h, rgba) = shrink(&picture(400, 200), 100, 100);
        assert_eq!((w, h), (100, 50));
        assert_eq!(rgba.len(), 100 * 50 * 4);
    }

    #[test]
    fn a_small_picture_stays_as_it_is() {
        let small = picture(3, 2);
        let (w, h, rgba) = shrink(&small, 100, 100);
        assert_eq!((w, h), (3, 2));
        assert_eq!(&*rgba, small.rgba.as_slice());
    }
}
