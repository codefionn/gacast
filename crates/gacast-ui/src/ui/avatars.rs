//! The pictures of people and rooms: the room list, the senders of messages, read receipts
//! and the person panel.
//!
//! A view that shows a person or a room with a picture asks for its thumbnail while it is
//! built, and draws the initials until the thumbnail is in `AppState::avatars`. The asks are
//! sent with the next frame, as the pictures of messages are. When one arrives, the rows that
//! show it are built again.

use std::collections::BTreeSet;

use gacast_core::{AppState, Command, MediaState, Thumbnail, TimelineItem, UserId};

use super::Ui;

impl Ui {
    /// The thumbnail of the picture `mxc`, once loaded. A picture not asked for yet is asked
    /// for with the next frame.
    pub(crate) fn avatar_pixels(&self, mxc: Option<&str>) -> Option<Thumbnail> {
        let mxc = mxc?;
        let state = self.with_state(|s| s.avatars.get(mxc).cloned());
        match state {
            Some(MediaState::Ready(pixels)) => usable(pixels),
            Some(MediaState::Loading | MediaState::Failed(_)) => None,
            None => {
                self.want_avatar(mxc);
                None
            }
        }
    }

    /// The thumbnail of `user`'s picture, once loaded. See [`person_avatar`].
    pub(crate) fn person_pixels(&self, user: &UserId) -> Option<Thumbnail> {
        let mxc = self.with_state(|s| person_avatar(s, user));
        self.avatar_pixels(mxc.as_deref())
    }

    /// A view being built shows the picture `mxc`: it is asked for with the next frame.
    pub(crate) fn want_avatar(&self, mxc: &str) {
        let mut wanted = self.inner.avatars_wanted.borrow_mut();
        if !wanted.iter().any(|w| w == mxc) {
            wanted.push(mxc.to_owned());
            drop(wanted);
            // Core drops what is no `mxc://` uri, so a view built again asks again: only a
            // picture that can load wakes the window.
            if mxc.starts_with("mxc://") {
                self.wake_frame();
            }
        }
    }

    /// Asks core for the pictures the views wanted. Core drops one it has or is loading.
    pub(crate) fn flush_avatars_wanted(&self) {
        let wanted = std::mem::take(&mut *self.inner.avatars_wanted.borrow_mut());
        for mxc in wanted {
            self.dispatch(Command::LoadAvatar { mxc });
        }
    }

    /// The picture `mxc` arrived: builds again the room rows, messages and thread rows that
    /// show it, as a mark, a sender or a reader. The person panel's key carries its picture.
    pub(crate) fn avatar_loaded(&self, mxc: &str) {
        let inner = &self.inner;
        let rooms: Vec<_> = inner
            .rooms
            .values()
            .into_iter()
            .filter(|r| r.avatar.as_deref() == Some(mxc))
            .map(|r| r.id.clone())
            .collect();
        for room in rooms {
            inner.rooms.refresh(&room);
        }
        let people: BTreeSet<UserId> = self.with_state(|s| {
            let mut people = BTreeSet::new();
            if let Some((_, items)) = &s.timeline {
                for item in items {
                    if item.sender_avatar.as_deref() == Some(mxc) {
                        people.insert(item.sender.clone());
                    }
                }
            }
            for member in s.open_members().into_iter().flatten() {
                if member.avatar.as_deref() == Some(mxc) {
                    people.insert(member.user.clone());
                }
            }
            people
        });
        let shows = |item: &TimelineItem| {
            item.sender_avatar.as_deref() == Some(mxc)
                || item.read_by.iter().any(|r| people.contains(&r.user))
        };
        let timeline = &inner.timeline;
        for key in timeline.keys() {
            if timeline.get(&key).is_some_and(|item| shows(&item)) {
                timeline.refresh(&key);
            }
        }
        if self.thread_shows(shows) {
            self.refresh_thread_rows();
        }
    }
}

/// The `mxc://` uri of `user`'s picture: from their messages in the open room, else the
/// member list, else their direct message.
pub(crate) fn person_avatar(s: &AppState, user: &UserId) -> Option<String> {
    let from_timeline = s.timeline.as_ref().and_then(|(_, items)| {
        items
            .iter()
            .rev()
            .find(|i| &i.sender == user && i.sender_avatar.is_some())
            .and_then(|i| i.sender_avatar.clone())
    });
    let from_members = || {
        s.open_members()?
            .iter()
            .find(|m| &m.user == user)
            .and_then(|m| m.avatar.clone())
    };
    let from_dm = || {
        s.rooms
            .iter()
            .find(|r| r.is_dm && r.dm_peer.as_ref() == Some(user))
            .and_then(|r| r.avatar.clone())
    };
    from_timeline.or_else(from_members).or_else(from_dm)
}

/// The thumbnail when its pixels fill it, else nothing: a bad one shows the initials.
fn usable(pixels: Thumbnail) -> Option<Thumbnail> {
    (pixels.width > 0
        && pixels.height > 0
        && pixels.rgba.len() as u64 == u64::from(pixels.width) * u64::from(pixels.height) * 4)
        .then_some(pixels)
}

/// The pixels of `thumb` drawn round, `edge` logical pixels across: the middle square of the
/// picture with its corners cut. Returns the pixels with their width and height.
pub(crate) fn round_face(thumb: &Thumbnail, edge: f32) -> (Vec<u8>, u32, u32) {
    let (w, h) = (thumb.width as usize, thumb.height as usize);
    let side = w.min(h);
    let (left, top) = ((w - side) / 2, (h - side) / 2);
    let square: Vec<u8> = if w == h {
        thumb.rgba.clone()
    } else {
        let mut out = Vec::with_capacity(side * side * 4);
        for row in top..top + side {
            let start = (row * w + left) * 4;
            out.extend_from_slice(&thumb.rgba[start..start + side * 4]);
        }
        out
    };
    let side = side as u32;
    crate::pictures::rounded(
        &square,
        (side, side),
        (edge, edge),
        edge * crate::server::PERSON_CORNER,
    )
}

#[cfg(test)]
mod tests {
    use gacast_core::Thumbnail;

    use super::round_face;

    #[test]
    fn a_wide_picture_keeps_its_middle_square() {
        // Three columns: red, green, blue. The middle square of a 3x1 picture is green.
        let thumb = Thumbnail {
            rgba: vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255],
            width: 3,
            height: 1,
        };
        let (rgba, width, height) = round_face(&thumb, 1.0);
        assert_eq!(width, height);
        // The centre pixel is the green one, whatever the scale.
        let mid = ((height / 2) * width + width / 2) as usize * 4;
        assert_eq!(&rgba[mid..mid + 3], &[0, 255, 0]);
    }
}
