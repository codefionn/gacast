//! Forwarding a message to another room, and the pinned messages of the open room: the
//! Pin and Unpin actions, the pinned bar and the jump to a pinned message.

use gacast_core::{
    Command, EventId, ForwardState, PinnedMessage, TimelineBody, TimelineId, excerpt,
};

use super::{ForwardKey, ForwardRowsKey, PinsKey, Ui};

/// How long the pinned bar offers Undo after a pin left it, in milliseconds.
const UNPIN_UNDO_MS: u64 = 8_000;

impl Ui {
    /// Rebuilds every loaded message row, for a change each row may show.
    pub(crate) fn refresh_all_messages(&self) {
        let timeline = &self.inner.timeline;
        for key in timeline.keys() {
            timeline.refresh(&key);
        }
    }

    /// Opens the Forward dialog for the message `id`, with an empty filter.
    pub fn open_forward(&self, id: &TimelineId) {
        if let Some(room) = self.inner.timeline_room.borrow().clone() {
            self.inner.forward_filter.borrow_mut().clear();
            self.inner.sig.forward_pick.set(None);
            self.dispatch(Command::OpenForward {
                room,
                item: id.clone(),
            });
            let any = !self.forward_rows_key().rooms.is_empty();
            self.inner.sig.forward_matches.set(any);
        }
        self.close_message_actions();
    }

    /// Closes the Forward dialog. A copy already on its way still goes.
    pub fn close_forward(&self) {
        self.dispatch(Command::CloseForward);
    }

    /// Sends a copy of the message of the Forward dialog to `to`.
    pub fn forward_to(&self, to: &gacast_core::RoomId) {
        let Some(dialog) = self.with_state(|s| s.forward.clone()) else {
            return;
        };
        self.dispatch(Command::ForwardMessage {
            room: dialog.room,
            item: dialog.item,
            to: to.clone(),
        });
    }

    /// Picks the room of the Forward dialog that gets the copy. Nothing goes before Forward.
    pub fn pick_forward_room(&self, to: &gacast_core::RoomId) {
        self.inner.sig.forward_pick.set(Some(to.clone()));
    }

    /// Sends the copy to the room picked in the Forward dialog.
    pub fn forward_picked(&self) {
        if let Some(to) = self.inner.sig.forward_pick.peek(Clone::clone) {
            self.forward_to(&to);
        }
    }

    /// What the filter of the Forward dialog holds.
    #[must_use]
    pub fn forward_filter(&self) -> String {
        self.inner.forward_filter.borrow().clone()
    }

    /// Narrows the rooms of the Forward dialog to those whose name contains `text`, whatever
    /// the case. A filter that leaves one room picks it, so Enter forwards there.
    pub fn set_forward_filter(&self, text: &str) {
        text.clone_into(&mut self.inner.forward_filter.borrow_mut());
        let rows = self.forward_rows_key().rooms;
        if let [(only, ..)] = rows.as_slice() {
            let pick = self.inner.sig.forward_pick;
            if pick.peek(|p| p.as_ref() != Some(only)) {
                pick.set(Some(only.clone()));
            }
        }
        let matches = self.inner.sig.forward_matches;
        if matches.peek(|m| *m) == rows.is_empty() {
            matches.set(!rows.is_empty());
        }
    }

    /// Empties the Forward dialog's filter and its field, so every room shows again.
    pub fn clear_forward_filter(&self) {
        self.set_forward_filter("");
        let serial = &self.inner.forward_filter_serial;
        serial.set(serial.get() + 1);
    }

    /// The Forward dialog that shows.
    pub(crate) fn forward_key(&self) -> Option<ForwardKey> {
        let dialog = self.with_state(|s| s.forward.clone())?;
        let excerpt = self
            .message(&dialog.item)
            .map(|(_, i)| match &i.body {
                TimelineBody::Text(text) => excerpt(text),
                TimelineBody::Rich(rich) => excerpt(&rich.plain),
                TimelineBody::File(a) | TimelineBody::Image(a) => a.name.clone(),
                TimelineBody::Audio(a) => a.file.name.clone(),
                TimelineBody::Video(v) => v.file.name.clone(),
                _ => String::new(),
            })
            .unwrap_or_default();
        let sender = self.message(&dialog.item).map(|(_, i)| {
            let name = i
                .sender_name
                .clone()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| i.sender.as_str().to_owned());
            (name, i.sender.as_str().to_owned())
        });
        Some(ForwardKey {
            item: dialog.item,
            filter_serial: self.inner.forward_filter_serial.get(),
            excerpt,
            sender,
            state: dialog.state,
        })
    }

    /// The joined rooms the Forward dialog lists under its filter, in the room list's order.
    /// The room the message is in is not one of them: a copy into it is a slip.
    pub(crate) fn forward_rows_key(&self) -> ForwardRowsKey {
        let needle = self.forward_filter().trim().to_lowercase();
        let source = self.inner.timeline_room.borrow().clone();
        self.with_state(|s| ForwardRowsKey {
            rooms: {
                let mut rooms: Vec<_> = s
                    .rooms
                    .iter()
                    .filter(|r| !r.is_invited())
                    .filter(|r| source.as_ref() != Some(&r.id))
                    .filter(|r| needle.is_empty() || r.name.to_lowercase().contains(&needle))
                    .map(|r| {
                        let seed = r
                            .dm_peer
                            .as_ref()
                            .map_or_else(|| r.id.as_str().to_owned(), |p| p.as_str().to_owned());
                        (r.id.clone(), r.name.clone(), r.encrypted, r.is_dm, seed)
                    })
                    .collect();
                // Direct messages first, each group in the list's order.
                rooms.sort_by_key(|r| !r.3);
                rooms
            },
            busy: matches!(
                s.forward.as_ref().map(|f| &f.state),
                Some(ForwardState::Sending(_))
            ),
            picked: self.inner.sig.forward_pick.peek(Clone::clone),
        })
    }

    /// The user may pin and unpin messages of the open room.
    #[must_use]
    pub fn can_pin(&self) -> bool {
        let Some(room) = self.inner.timeline_room.borrow().clone() else {
            return false;
        };
        self.with_state(|s| s.rooms.iter().any(|r| r.id == room && r.can_pin))
    }

    /// The message with the event `event` is pinned in the open room.
    #[must_use]
    pub fn is_pinned(&self, event: &EventId) -> bool {
        self.with_state(|s| s.is_pinned(event))
    }

    /// Pins the message `id`, or unpins it when it is pinned.
    pub fn toggle_pin(&self, id: &TimelineId) {
        let room = self.inner.timeline_room.borrow().clone();
        let event = self.message(id).and_then(|(_, i)| i.event_id);
        if let (Some(room), Some(event)) = (room, event) {
            let command = if self.is_pinned(&event) {
                Command::UnpinMessage { room, event }
            } else {
                Command::PinMessage { room, event }
            };
            self.dispatch(command);
        }
        self.close_message_actions();
    }

    /// Shows every pin in the bar, or only the newest one again.
    /// Hides the pinned bar's failure line, `why` being the failure it shows.
    pub fn dismiss_pin_error(&self, why: gacast_core::Message) {
        *self.inner.pins_dismissed.borrow_mut() = Some(why);
    }

    pub fn toggle_pins_expanded(&self) {
        let shown = self.inner.pins_expanded.get();
        self.inner.pins_expanded.set(!shown);
    }

    /// Takes the pin off the message `event` of the open room. The bar offers Undo for a
    /// moment once the pin has left it: an unpin changes the room for everyone.
    pub fn unpin(&self, event: &EventId) {
        if let Some(room) = self.inner.timeline_room.borrow().clone() {
            *self.inner.pins_unpinned.borrow_mut() = Some((room.clone(), event.clone(), None));
            self.dispatch(Command::UnpinMessage {
                room,
                event: event.clone(),
            });
        }
    }

    /// Pins again the message the user took the pin off last, from the bar's Undo.
    pub fn undo_unpin(&self) {
        let taken = self.inner.pins_unpinned.borrow_mut().take();
        if let Some((room, event, _)) = taken
            && self.inner.timeline_room.borrow().as_ref() == Some(&room)
        {
            self.dispatch(Command::PinMessage { room, event });
        }
    }

    /// Whether the bar shows Undo for a pin taken off. The window host wakes the window while
    /// it does, so the line goes when its time is up without further input.
    #[must_use]
    pub fn pin_undo_pending(&self) -> bool {
        self.inner.pins_unpinned.borrow().is_some()
    }

    /// Whether the bar offers Undo for the pin taken off last: from when it left the list,
    /// for [`UNPIN_UNDO_MS`]. A failed unpin, or another room, ends the offer.
    fn unpin_undo(
        &self,
        room: Option<&gacast_core::RoomId>,
        pins: &[PinnedMessage],
        failed: bool,
    ) -> bool {
        let mut slot = self.inner.pins_unpinned.borrow_mut();
        let Some((of, event, gone)) = slot.as_mut() else {
            return false;
        };
        if failed || room != Some(&*of) {
            *slot = None;
            return false;
        }
        // Still in the list: the server has not taken it off yet.
        if pins.iter().any(|p| p.event == *event) {
            return false;
        }
        let now = (self.inner.clock.borrow())();
        let since = *gone.get_or_insert(now);
        if now.saturating_sub(since) < UNPIN_UNDO_MS {
            true
        } else {
            *slot = None;
            false
        }
    }

    /// What the pinned bar shows for `pin`.
    pub(crate) fn pin_row(&self, pin: &PinnedMessage) -> super::PinRow {
        let said = self.pin_said(pin);
        let line = match &pin.sender {
            Some(sender) => self.f("rooms.preview.line", &[("sender", sender), ("text", &said)]),
            None => said.clone(),
        };
        super::PinRow {
            target: pin.jump_target().clone(),
            event: pin.event.clone(),
            line,
            sender: pin.sender.clone(),
            seed: pin.sender_id.as_ref().map_or_else(
                || pin.sender.clone().unwrap_or_default(),
                |id| id.as_str().to_owned(),
            ),
            said,
            time: pin.timestamp_ms.map(|at| self.preview_time(at)),
        }
    }

    /// What the pinned message `pin` says, on one line.
    fn pin_said(&self, pin: &PinnedMessage) -> String {
        let Some(body) = &pin.body else {
            return self.t("pins.not_loaded");
        };
        let said = match body {
            TimelineBody::Text(text) => text.split_whitespace().collect::<Vec<_>>().join(" "),
            TimelineBody::Rich(rich) => rich.plain.split_whitespace().collect::<Vec<_>>().join(" "),
            TimelineBody::Encrypted => self.t("rooms.preview.encrypted"),
            TimelineBody::File(file) => self.f("rooms.preview.file", &[("name", &file.name)]),
            TimelineBody::Image(_) => self.t("rooms.preview.image"),
            TimelineBody::Sticker(file) => self.f("rooms.preview.sticker", &[("name", &file.name)]),
            TimelineBody::Location(location) => crate::views::location_words(self, location),
            TimelineBody::Poll(poll) => self.f("poll.line", &[("question", &poll.question)]),
            TimelineBody::Audio(audio) => self.audio_preview(audio),
            TimelineBody::Video(video) => {
                self.f("rooms.preview.video", &[("name", &video.file.name)])
            }
            TimelineBody::Notice(kind) | TimelineBody::Other(kind) => self.m(kind),
        };
        excerpt(&said)
    }

    /// How wide the chat column of the open room is, in whole pixels: the column at the
    /// right of a call in a wide window, else what the pane's gutter and padding leave.
    pub(crate) fn chat_column_width(&self) -> u32 {
        use crate::theme::{size, space};
        let column = match self.room_layout() {
            super::RoomLayout::Beside => self
                .call_panel_key()
                .call
                .map_or(size::chat_side(), |call| call.beside_chat as f32),
            super::RoomLayout::Stacked => {
                (self.main_pane_width() - size::GUTTER - 2.0 * space::l()).min(size::reading())
            }
            // The room list is gone: the pane has all the window right of the rail.
            super::RoomLayout::Theater { .. } | super::RoomLayout::Full => {
                self.main_pane_width() + self.list_taken() - size::GUTTER - 2.0 * space::l()
            }
        };
        column.max(space::none()).floor() as u32
    }

    /// The pinned bar of the open room.
    pub(crate) fn pins_key(&self) -> PinsKey {
        let room = self.inner.timeline_room.borrow().clone();
        let can_pin = self.can_pin();
        let (pins, loading, jumping, error, jump_failed, retry) = self.with_state(|s| {
            let pins = s.pins.as_ref().filter(|p| Some(&p.room) == room.as_ref());
            let list = pins.map(|p| p.list.clone()).unwrap_or_default();
            // The jump shows here when it goes to one of the pins.
            let jump = s.jump.as_ref().filter(|j| {
                Some(&j.room) == room.as_ref() && list.iter().any(|p| *p.jump_target() == j.event)
            });
            let pin_error = pins.and_then(|p| p.error.clone());
            (
                list,
                jump.is_some_and(|j| j.error.is_none()),
                jump.filter(|j| j.error.is_none()).map(|j| j.event.clone()),
                pin_error
                    .clone()
                    .or_else(|| jump.and_then(|j| j.error.clone())),
                pin_error.is_none() && jump.is_some_and(|j| j.error.is_some()),
                jump.filter(|j| j.error.is_some()).map(|j| j.event.clone()),
            )
        });
        let undo = self.unpin_undo(room.as_ref(), &pins, error.is_some() && !jump_failed);
        // A dismissed failure stays hidden while it lasts; the next one shows again.
        let error = {
            let mut dismissed = self.inner.pins_dismissed.borrow_mut();
            if error.is_none() {
                *dismissed = None;
            }
            error.filter(|e| dismissed.as_ref() != Some(e))
        };
        PinsKey {
            pins: pins.iter().map(|p| self.pin_row(p)).collect(),
            can_pin,
            width: self.chat_column_width(),
            retry: retry.filter(|_| jump_failed),
            expanded: self.inner.pins_expanded.get(),
            loading,
            jumping,
            window_h: self.inner.window.get().1.max(0.0) as u32,
            error,
            jump_failed,
            undo,
        }
    }
}
