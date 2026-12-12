//! What the user does to one message of the open room: react, answer, edit, delete, copy,
//! save its attachment. Each call shows its state in the same frame: core keeps what is on
//! its way, and the row of the message is rebuilt from that.

use gacast_core::{
    Command, ItemOp, MediaId, MediaState, RoomId, SaveState, TimelineBody, TimelineId,
    TimelineItem, excerpt,
};

use super::{DeleteAsk, EditHistoryKey, EnlargedKey, Ui, person_name};

/// The spoiler index under which a message's picture or video is revealed. A message's text
/// spoilers count up from 0, so the media's one sits at the far end, where they never reach.
const MEDIA_SPOILER: u16 = u16::MAX;

impl Ui {
    /// The room whose timeline shows.
    pub(crate) fn open_room(&self) -> Option<RoomId> {
        self.inner.timeline_room.borrow().clone()
    }

    /// The list key and the item of the message `id`, when the open timeline has it.
    pub(super) fn message(&self, id: &TimelineId) -> Option<(u64, TimelineItem)> {
        let timeline = &self.inner.timeline;
        timeline
            .keys()
            .into_iter()
            .find_map(|key| timeline.get(&key).filter(|i| i.id == *id).map(|i| (key, i)))
    }

    /// Rebuilds the row of the message `id`, in the room or in the open thread.
    pub(crate) fn refresh_message(&self, id: &TimelineId) {
        if let Some((key, _)) = self.message(id) {
            self.inner.timeline.refresh(&key);
        }
        if self.thread_shows(|i| i.id == *id) {
            self.refresh_thread_rows();
        }
    }

    /// The spoiler `index` of the message `id` shows its words.
    #[must_use]
    pub fn spoiler_shown(&self, id: &TimelineId, index: u16) -> bool {
        self.inner
            .spoilers_shown
            .borrow()
            .contains(&(id.clone(), index))
    }

    /// Reveals the spoiler `index` of the message `id`. It stays revealed while the app runs.
    pub fn show_spoiler(&self, id: &TimelineId, index: u16) {
        let new = self
            .inner
            .spoilers_shown
            .borrow_mut()
            .insert((id.clone(), index));
        if new {
            self.refresh_message(id);
        }
    }

    /// The picture or the video of the message `id`, `file`, is a spoiler the user has not
    /// revealed: it shows covered, and does not open bigger.
    #[must_use]
    pub fn media_covered(&self, id: &TimelineId, file: &gacast_core::Attachment) -> bool {
        file.spoiler && !self.spoiler_shown(id, MEDIA_SPOILER)
    }

    /// Reveals the picture or the video of the message `id`, a spoiler. It stays revealed
    /// while the app runs, as a text spoiler does.
    pub fn show_media_spoiler(&self, id: &TimelineId) {
        self.show_spoiler(id, MEDIA_SPOILER);
    }

    /// Covers the picture or the video of the message `id` again.
    pub fn hide_media_spoiler(&self, id: &TimelineId) {
        self.hide_spoiler(id, MEDIA_SPOILER);
    }

    /// Covers the spoiler `index` of the message `id` again.
    pub fn hide_spoiler(&self, id: &TimelineId, index: u16) {
        let gone = self
            .inner
            .spoilers_shown
            .borrow_mut()
            .remove(&(id.clone(), index));
        if gone {
            self.refresh_message(id);
        }
    }

    /// Rebuilds every row that shows the picture `media`, in the room and in the open thread.
    pub(crate) fn refresh_media_rows(&self, media: &MediaId) {
        let shows = |i: &TimelineItem| match &i.body {
            TimelineBody::Image(a) | TimelineBody::Sticker(a) => a.media.as_ref() == Some(media),
            TimelineBody::Audio(a) => a.file.media.as_ref() == Some(media),
            TimelineBody::Video(v) => {
                v.file.media.as_ref() == Some(media) || v.thumbnail.as_ref() == Some(media)
            }
            _ => false,
        };
        let timeline = &self.inner.timeline;
        for key in timeline.keys() {
            if timeline.get(&key).is_some_and(|i| shows(&i)) {
                timeline.refresh(&key);
            }
        }
        if self.thread_shows(shows) {
            self.refresh_thread_rows();
        }
    }

    /// The actions of the message `id` show.
    #[must_use]
    pub fn message_actions_open(&self, id: &TimelineId) -> bool {
        self.inner.message_actions.borrow().as_ref() == Some(id)
    }

    /// Shows the actions of the message `id`, or hides them when they show. One message has
    /// them at a time.
    pub fn toggle_message_actions(&self, id: &TimelineId) {
        let before = self.inner.message_actions.borrow().clone();
        let now = (before.as_ref() != Some(id)).then(|| id.clone());
        // An opened menu takes the keyboard on its first entry, as a menu does.
        *self.inner.menu_focus.borrow_mut() = now.clone().map(|id| (id, true));
        *self.inner.message_actions.borrow_mut() = now;
        // The quick reactions belong to the actions they were opened from.
        let picker = self.inner.reaction_picker.borrow_mut().take();
        for stale in [before, picker].into_iter().flatten() {
            if stale != *id {
                self.refresh_message(&stale);
            }
        }
        self.refresh_message(id);
        self.refresh_hovered();
    }

    /// Rebuilds the row under the pointer: it shows its actions only while no other message
    /// has its own open.
    fn refresh_hovered(&self) {
        if let Some(key) = self.inner.hover_shown.get() {
            self.inner.timeline.refresh(&key);
        }
    }

    /// Whether a message other than `id` has its actions or its quick reactions open. One
    /// message shows them at a time, so the row under the pointer waits.
    #[must_use]
    pub fn actions_elsewhere(&self, id: &TimelineId) -> bool {
        let inner = &self.inner;
        let other = |open: &Option<TimelineId>| open.as_ref().is_some_and(|open| open != id);
        other(&inner.message_actions.borrow()) || other(&inner.reaction_picker.borrow())
    }

    /// The pointer came onto the row of the message with the list key `key`, or left it. The
    /// row under the pointer shows its actions.
    pub fn hover_message(&self, key: u64, inside: bool) {
        let inner = &self.inner;
        point(&inner.message_hover, key, inside);
        if inside {
            inner.keyboard_led.set(false);
        }
        // The pointer is on one row at a time. The actions of another message lie over the
        // rows they cover. Those rows count the pointer in the gaps of the actions too, between
        // the entries of the menu and between the menu and the bar, and the actions keep it:
        // the menu closed on the way from More down to an entry. Actions built again under
        // the pointer said nothing when it left them, and the row takes it then.
        if inside
            && inner.actions_hover.get().is_some_and(|at| at != key)
            && inner.actions_alive.borrow().upgrade().is_none()
        {
            inner.actions_hover.set(None);
        }
    }

    /// The actions of a message built again in their place, with the keyboard handed to the
    /// first entry of the menu that just opened, or back to More once Escape closed it. It
    /// waits until the row shows its actions: the keyboard can open the menu in the frame
    /// before its row knows the focus is in it.
    pub(crate) fn message_menu_focus(&self) -> Option<schnellui::SubtreeReplacement> {
        let (id, to_menu) = self.inner.menu_focus.borrow().clone()?;
        let Some((key, item)) = self.message(&id) else {
            self.inner.menu_focus.replace(None);
            return None;
        };
        if self.message_actions_open(&id) != to_menu {
            self.inner.menu_focus.replace(None);
            return None;
        }
        if !self.message_hovered(key) || self.inner.toolbar_built.get() != Some(key) {
            return None;
        }
        self.inner.menu_focus.replace(None);
        // Escape from outside the row closes the menu and leaves the keyboard where it is.
        if !to_menu && self.inner.message_focus.get() != Some(key) {
            return None;
        }
        let target = if to_menu {
            crate::views::timeline::MESSAGE_MENU_FIRST
        } else {
            crate::views::timeline::MESSAGE_MORE
        };
        Some(
            schnellui::SubtreeReplacement::new(
                self.kept_ref(crate::views::timeline::MESSAGE_TOOLBAR),
                crate::views::timeline::toolbar_slot(self, key, item),
                "gacast message actions",
            )
            .with_focus_after(self.kept_ref(target)),
        )
    }

    /// The keyboard focus came into the row of the message with the list key `key`, or left
    /// it. The focused row shows its tint and its actions, as the row under the pointer does,
    /// so a keyboard user sees which message is active and that it has actions.
    ///
    /// The row keeps them when the keyboard leaves it for a panel or a dialog it opened, such
    /// as the sender's panel from the name. Building the row again then would drop the control
    /// that panel hands the keyboard back to on Escape. The keyboard leaving for anything else,
    /// the composer or the header, takes the actions off: a bar left on a row the keyboard
    /// was no longer in read as the keyboard's place.
    pub fn focus_message(&self, key: u64, inside: bool) {
        let inner = &self.inner;
        let ring = inner.sig.message_ring;
        if inside {
            inner.message_focus.set(Some(key));
            inner.keyboard_led.set(true);
            *inner.message_scene.borrow_mut() = Some(self.message_scene());
            // A click on the name or a link focuses it with the pointer on the row: no ring
            // then, the pointer's fill says enough.
            let by_pointer = inner.message_hover.get() == Some(key);
            ring.set((!by_pointer).then_some(key));
            return;
        }
        if ring.peek(|r| *r == Some(key)) {
            ring.set(None);
        }
        if inner.message_focus.get() == Some(key) {
            let came = inner.message_scene.borrow_mut().take();
            if came.is_none_or(|came| came == self.message_scene()) {
                inner.message_focus.set(None);
            }
        }
    }

    /// The side panel, and whether a dialog is open: what a control in a message row can open
    /// and hand the keyboard to.
    fn message_scene(&self) -> (Option<gacast_core::SidePanel>, bool) {
        let closed = super::OverlayKey {
            locked: false,
            ..super::OverlayKey::locked()
        };
        let mut overlay = self.overlay_key();
        overlay.window = None;
        (self.with_state(|s| s.side_panel.clone()), overlay != closed)
    }

    /// The pointer came onto the floating actions of the message with the list key `key`,
    /// or left them. Those of a message that continues its sender's group lie mostly over
    /// the row before, outside their own row, and the message keeps them while the pointer
    /// is on them.
    ///
    /// `alive` lives as long as these actions are built.
    pub fn hover_message_actions(&self, key: u64, inside: bool, alive: &std::rc::Rc<()>) {
        if inside {
            *self.inner.actions_alive.borrow_mut() = std::rc::Rc::downgrade(alive);
        }
        point(&self.inner.actions_hover, key, inside);
    }

    /// Rebuilds the rows whose hover changed since the last frame. The pointer leaves a row
    /// and comes onto its actions in one move, and the two say so in no fixed order: the
    /// row settles once both have, so it is not rebuilt under a pointer that never left it.
    pub(crate) fn settle_message_hover(&self) {
        let inner = &self.inner;
        let before = inner.hover_shown.get();
        // The pointer's row, or the keyboard's when it moved last or the pointer is on none.
        let pointer = inner.actions_hover.get().or(inner.message_hover.get());
        let keyboard = inner.message_focus.get();
        let now = if inner.keyboard_led.get() {
            keyboard.or(pointer)
        } else {
            pointer.or(keyboard)
        };
        // Under a dialog opened with the pointer, the pointer is on the dialog's scrim, not on
        // a row: the tint and the actions of the row it rested on, or clicked in, stayed lit
        // behind the scrim. A row the keyboard is in (it has the focus bar) stays lit, so the
        // control the dialog hands the keyboard back to is there when it closes.
        let now = now.filter(|_| {
            inner.sig.message_ring.peek(|ring| ring.is_some()) || !self.message_scene().1
        });
        if now == before {
            return;
        }
        // The pointer came onto another row: the actions a message had open go, so two
        // messages never show theirs at once.
        if let Some(row) = now
            && !self.opened_on(row)
        {
            self.close_message_actions();
        }
        inner.hover_shown.set(now);
        for row in [before, now].into_iter().flatten() {
            inner.timeline.refresh(&row);
        }
    }

    /// Whether the message with the list key `row` has its menu or its quick reactions open.
    fn opened_on(&self, row: u64) -> bool {
        let inner = &self.inner;
        let on = |open: &Option<TimelineId>| {
            open.as_ref()
                .is_some_and(|id| self.message(id).is_some_and(|(key, _)| key == row))
        };
        on(&inner.message_actions.borrow()) || on(&inner.reaction_picker.borrow())
    }

    /// Whether the row with the list key `key` shows as under the pointer.
    #[must_use]
    pub fn message_hovered(&self, key: u64) -> bool {
        self.inner.hover_shown.get() == Some(key)
    }

    /// The quick reactions of the message `id` show in place of its actions.
    #[must_use]
    pub fn reaction_picker_open(&self, id: &TimelineId) -> bool {
        self.inner.reaction_picker.borrow().as_ref() == Some(id)
    }

    /// Shows the quick reactions of the message `id` where its actions are, or goes back to
    /// the actions when they show.
    pub fn toggle_reaction_picker(&self, id: &TimelineId) {
        let before = self.inner.reaction_picker.borrow().clone();
        let now = (before.as_ref() != Some(id)).then(|| id.clone());
        *self.inner.reaction_picker.borrow_mut() = now;
        // The actions of another message close: one message has them at a time.
        let other = {
            let mut actions = self.inner.message_actions.borrow_mut();
            if actions.as_ref().is_some_and(|open| open != id) {
                actions.take()
            } else {
                None
            }
        };
        for stale in [before, other].into_iter().flatten() {
            if stale != *id {
                self.refresh_message(&stale);
            }
        }
        self.refresh_message(id);
        self.refresh_hovered();
    }

    /// Adds the user's reaction `key` to the message `id`, or takes it back. The quick
    /// reactions and the actions of the message close.
    pub fn react(&self, id: &TimelineId, key: &str) {
        self.inner.reaction_picker.borrow_mut().take();
        if self.message_actions_open(id) {
            self.inner.message_actions.borrow_mut().take();
        }
        if let Some(room) = self.open_room() {
            self.dispatch(Command::ToggleReaction {
                room,
                item: id.clone(),
                key: key.to_owned(),
            });
        }
        self.refresh_message(id);
    }

    /// The composer answers the message `id` from now on. The composer's own module holds
    /// the mode and the draft.
    pub fn begin_reply(&self, id: &TimelineId) {
        self.composer_begin_reply(id);
        self.close_message_actions();
    }

    /// The composer holds the text of the own message `id` and changes it on send.
    pub fn begin_edit(&self, id: &TimelineId) {
        self.composer_begin_edit(id);
        self.close_message_actions();
    }

    /// The message the composer answers.
    #[must_use]
    pub fn composing_reply(&self) -> Option<TimelineId> {
        self.inner.composing_reply.borrow().clone()
    }

    /// The own message the composer changes.
    #[must_use]
    pub fn composing_edit(&self) -> Option<TimelineId> {
        self.inner.composing_edit.borrow().clone()
    }

    /// Hides the actions of whichever message shows them. Returns whether one did.
    pub fn close_message_actions(&self) -> bool {
        let actions = self.inner.message_actions.borrow_mut().take();
        let picker = self.inner.reaction_picker.borrow_mut().take();
        let any = actions.is_some() || picker.is_some();
        for id in [actions, picker].into_iter().flatten() {
            self.refresh_message(&id);
        }
        if any {
            self.refresh_hovered();
        }
        any
    }

    /// The list key of the loaded message with the event id `event`.
    fn key_of_event(&self, event: &gacast_core::EventId) -> Option<u64> {
        let timeline = &self.inner.timeline;
        timeline.keys().into_iter().find(|key| {
            timeline
                .get(key)
                .is_some_and(|i| i.event_id.as_ref() == Some(event))
        })
    }

    /// Whether the message with the event id `event` is among the loaded ones.
    #[must_use]
    pub fn message_loaded(&self, event: &gacast_core::EventId) -> bool {
        self.key_of_event(event).is_some()
    }

    /// Scrolls the timeline to the message with the event id `event`: the one a reply
    /// answers. Returns whether it is loaded.
    pub fn show_message(&self, event: &gacast_core::EventId) -> bool {
        self.key_of_event(event)
            .is_some_and(|key| self.inner.timeline.controller().scroll_to_key(&key))
    }

    /// Scrolls the timeline to `event`, a pin's or a search hit's jump target. A message that
    /// is not loaded yet is loaded first, older messages page by page, and the timeline
    /// scrolls there when core reports it with `Change::JumpTo`.
    pub fn jump_to(&self, event: &gacast_core::EventId) {
        let Some(room) = self.inner.timeline_room.borrow().clone() else {
            return;
        };
        // Core hears of a loaded one too: it ends an older jump and its error.
        self.show_message(event);
        self.dispatch(Command::JumpToEvent {
            room,
            event: event.clone(),
        });
    }

    /// The reason of the failed message `id` shows.
    #[must_use]
    pub fn send_details_open(&self, id: &TimelineId) -> bool {
        self.inner.send_details.borrow().as_ref() == Some(id)
    }

    /// Shows why the message `id` was not sent, or hides it when it shows.
    pub fn toggle_send_details(&self, id: &TimelineId) {
        let before = self.inner.send_details.borrow().clone();
        let now = (before.as_ref() != Some(id)).then(|| id.clone());
        *self.inner.send_details.borrow_mut() = now;
        if let Some(stale) = before.filter(|b| b != id) {
            self.refresh_message(&stale);
        }
        self.refresh_message(id);
    }

    /// A room was opened: remembers how many of its messages the user has not read, and
    /// forgets what belonged to the room before.
    pub(crate) fn room_opened(&self) {
        let inner = &self.inner;
        let room = inner.timeline_room.borrow().clone();
        let unread = room.map_or(0, |room| {
            self.with_state(|s| {
                s.rooms
                    .iter()
                    .find(|r| r.id == room)
                    .map_or(0, |r| r.unread)
            })
        });
        inner.unread_pending.set(unread);
        inner.unread_from.borrow_mut().take();
        inner.marker_resolved.set(false);
        inner.send_details.borrow_mut().take();
        inner.message_actions.borrow_mut().take();
        inner.reaction_picker.borrow_mut().take();
        inner.message_hover.set(None);
        inner.message_focus.set(None);
        // The pinned bar of the new room starts with only its newest pin.
        inner.pins_expanded.set(false);
        inner.actions_hover.set(None);
        inner.actions_alive.replace(std::rc::Weak::new());
        inner.hover_shown.set(None);
        inner.message_scene.borrow_mut().take();
        inner.sig.message_ring.set(None);
    }

    /// Finds the first unread message once the open room has its messages: the one as many
    /// from the end as were unread when the room was opened. It keeps the line above it
    /// while newer messages arrive. A room that has fewer messages loaded than were unread
    /// gets no line, because the first unread one is not among them.
    pub(crate) fn place_unread(&self) {
        if self.place_at_marker() {
            return;
        }
        let inner = &self.inner;
        let unread = inner.unread_pending.get() as usize;
        let keys = inner.timeline.keys();
        if unread == 0 || keys.is_empty() {
            return;
        }
        inner.unread_pending.set(0);
        // The line above the very first message would say nothing.
        let Some(at) = keys.len().checked_sub(unread).filter(|at| *at > 0) else {
            return;
        };
        if let Some(item) = keys.get(at).and_then(|key| inner.timeline.get(key)) {
            *inner.unread_from.borrow_mut() = Some(item.id);
            inner.timeline.refresh(&keys[at]);
        }
    }

    /// Puts the line under the message the fully-read marker names, as it was when the room
    /// was opened: above the first message after it that someone else sent. False when the
    /// marker is not known or its message is not loaded, so the count decides.
    fn place_at_marker(&self) -> bool {
        let inner = &self.inner;
        if inner.marker_resolved.get() {
            return true;
        }
        let room = inner.timeline_room.borrow().clone();
        let Some(marker) = self.with_state(|s| match (&s.fully_read, &room) {
            (Some((r, Some(ev))), Some(open)) if r == open => Some(ev.clone()),
            _ => None,
        }) else {
            return false;
        };
        let keys = inner.timeline.keys();
        let items: Vec<_> = keys.iter().filter_map(|k| inner.timeline.get(k)).collect();
        let Some(at) = items
            .iter()
            .position(|i| i.event_id.as_ref() == Some(&marker))
        else {
            return false;
        };
        inner.unread_pending.set(0);
        inner.marker_resolved.set(true);
        let first = items[at + 1..]
            .iter()
            .position(|i| !i.own)
            .map(|n| at + 1 + n);
        let before = inner.unread_from.borrow().clone();
        let now = first.map(|n| items[n].id.clone());
        if before == now {
            return true;
        }
        *inner.unread_from.borrow_mut() = now;
        for (n, item) in items.iter().enumerate() {
            if Some(&item.id) == before.as_ref() || first == Some(n) {
                inner.timeline.refresh(&keys[n]);
            }
        }
        true
    }

    /// The window gained or lost the focus. Read receipts go out only while it has it.
    pub fn set_window_focused(&self, focused: bool) {
        self.inner.window_focused.set(focused);
        if focused {
            self.mark_read_if_seen();
            self.mark_thread_read();
        }
    }

    /// Whether the window has the focus, as the window host last reported it.
    #[must_use]
    pub fn window_focused(&self) -> bool {
        self.inner.window_focused.get()
    }

    /// The timeline's bottom came into view or left it, as the list reports it.
    pub fn set_timeline_at_end(&self, at_end: bool) {
        self.inner.timeline_at_end.set(at_end);
        if at_end {
            self.mark_read_if_seen();
        }
    }

    /// Sends the read receipt for the open room when the user can see its newest message:
    /// the window has the focus and the bottom of the timeline shows. Core drops a repeat.
    pub(crate) fn mark_read_if_seen(&self) {
        let inner = &self.inner;
        if !inner.window_focused.get() || !inner.timeline_at_end.get() || inner.marking.get() {
            return;
        }
        let Some(room) = inner.timeline_room.borrow().clone() else {
            return;
        };
        inner.marking.set(true);
        self.dispatch(gacast_core::Command::MarkRead {
            room,
            up_to: None,
            private: false,
        });
        inner.marking.set(false);
    }

    /// Whether the message `id` is the first that was unread when the room was opened.
    #[must_use]
    pub fn unread_starts_at(&self, id: &TimelineId) -> bool {
        self.inner.unread_from.borrow().as_ref() == Some(id)
    }

    /// Puts the text of the message `id` on the clipboard.
    pub fn copy_message(&self, id: &TimelineId) {
        let text = self.message(id).and_then(|(_, i)| match i.body {
            TimelineBody::Text(text) => Some(text),
            TimelineBody::Rich(rich) => Some(rich.plain),
            TimelineBody::File(a) | TimelineBody::Image(a) => Some(a.caption.unwrap_or(a.name)),
            TimelineBody::Sticker(a) => Some(a.name),
            TimelineBody::Location(l) => Some(crate::views::location_words(self, &l)),
            TimelineBody::Encrypted
            | TimelineBody::Notice(_)
            | TimelineBody::Poll(_)
            | TimelineBody::Other(_) => None,
            TimelineBody::Audio(a) => Some(a.file.caption.unwrap_or(a.file.name)),
            TimelineBody::Video(v) => Some(v.file.caption.unwrap_or(v.file.name)),
        });
        if let Some(text) = text {
            // A clipboard that refuses leaves the text where it was: nothing to tell.
            let _ = self.inner.clipboard.borrow().write_text(&text);
        }
        self.close_message_actions();
    }

    /// Opens the Delete question for the own message `id`.
    pub fn ask_delete_message(&self, id: &TimelineId) {
        if self.message(id).is_some_and(|(_, i)| i.own) {
            *self.inner.delete_ask.borrow_mut() = Some(id.clone());
        }
        self.close_message_actions();
    }

    /// Closes the Delete question and deletes nothing.
    pub fn close_delete_message(&self) {
        self.inner.delete_ask.borrow_mut().take();
    }

    /// Deletes the message the question is about.
    pub fn confirm_delete_message(&self) {
        let Some(id) = self.inner.delete_ask.borrow_mut().take() else {
            return;
        };
        if let Some(room) = self.open_room() {
            self.dispatch(Command::DeleteMessage {
                room,
                item: id.clone(),
            });
        }
        self.refresh_message(&id);
    }

    /// The message `id` of the timeline, or of the open thread.
    fn timeline_or_thread_item(&self, id: &TimelineId) -> Option<TimelineItem> {
        self.message(id).map(|(_, item)| item).or_else(|| {
            self.with_state(|s| match (&s.thread, &s.side_panel) {
                (Some(t), Some(gacast_core::SidePanel::Thread { root })) if t.root == *root => {
                    t.items.iter().find(|i| i.id == *id).cloned()
                }
                _ => None,
            })
        })
    }

    /// Opens the picture or the video of the message `id` bigger, in a dialog over the app.
    /// One still on its way to the server has nothing to show yet.
    pub fn enlarge_media(&self, id: &TimelineId) {
        // A covered spoiler shows nothing bigger: the click on its cover reveals it first.
        let shows = self
            .timeline_or_thread_item(id)
            .is_some_and(|item| match &item.body {
                TimelineBody::Image(file) => file.media.is_some() && !self.media_covered(id, file),
                TimelineBody::Video(video) => {
                    video.file.media.is_some() && !self.media_covered(id, &video.file)
                }
                _ => false,
            });
        if shows {
            *self.inner.enlarged.borrow_mut() = Some(id.clone());
        }
        self.close_message_actions();
    }

    /// Closes the viewer. A video in it plays on in its row.
    pub fn close_enlarged(&self) {
        self.inner.enlarged.borrow_mut().take();
    }

    /// The viewer that shows: the message, and how far what it shows came.
    pub(crate) fn enlarged_key(&self) -> Option<EnlargedKey> {
        let id = self.inner.enlarged.borrow().clone()?;
        let Some(item) = self.timeline_or_thread_item(&id) else {
            // The message left the timeline, or another room opened: the viewer goes with it,
            // and does not come back when the room does.
            self.inner.enlarged.borrow_mut().take();
            return None;
        };
        let pixels = |media: Option<&MediaId>| {
            let media = media?;
            self.with_state(|s| s.media.get(media).map(std::mem::discriminant))
        };
        let key = match &item.body {
            TimelineBody::Image(file) => EnlargedKey {
                pixels: pixels(file.media.as_ref()),
                clip: None,
                failed: false,
                muted: false,
                item: item.clone(),
            },
            TimelineBody::Video(video) => EnlargedKey {
                pixels: pixels(video.thumbnail.as_ref()),
                clip: self.audio_clip(&id).map(|c| (c.phase, c.duration_ms)),
                failed: video
                    .file
                    .media
                    .as_ref()
                    .is_some_and(|m| self.audio_failed(m).is_some()),
                muted: self.video_muted(),
                item: item.clone(),
            },
            _ => {
                self.inner.enlarged.borrow_mut().take();
                return None;
            }
        };
        Some(key)
    }

    /// Opens the edit history of the edited message `id`. Its versions load in the background.
    pub fn open_edit_history(&self, id: &TimelineId) {
        let (Some(room), Some((_, item))) = (self.open_room(), self.message(id)) else {
            return;
        };
        if let Some(event) = item.event_id {
            self.dispatch(Command::OpenEditHistory {
                room,
                item: id.clone(),
                event,
            });
        }
        self.close_message_actions();
    }

    /// The message `id` as it read in `version`, under an id of its own so that its spoilers
    /// open apart from the row's. `None` once the message left the timeline.
    pub(crate) fn edit_version_item(
        &self,
        id: &TimelineId,
        index: usize,
        version: &gacast_core::EditVersion,
    ) -> Option<TimelineItem> {
        let (_, mut item) = self.message(id)?;
        item.id = TimelineId::new(format!("{id}#version-{index}"));
        item.body = version.body.clone();
        item.timestamp_ms = version.timestamp_ms;
        item.mentions = Box::default();
        item.reactions.clear();
        item.reply_to = None;
        Some(item)
    }

    /// Closes the edit history dialog.
    pub fn close_edit_history(&self) {
        self.dispatch(Command::CloseEditHistory);
    }

    /// The edit history dialog that shows: whose message, and how far its versions loaded.
    pub(crate) fn edit_history_key(&self) -> Option<EditHistoryKey> {
        let history = self.with_state(|s| s.edit_history.clone())?;
        let sender = self
            .message(&history.item)
            .map(|(_, i)| {
                i.sender_name
                    .unwrap_or_else(|| i.sender.as_str().to_owned())
            })
            .unwrap_or_default();
        let shown = self
            .inner
            .spoilers_shown
            .borrow()
            .iter()
            .filter(|(id, _)| id.as_str().starts_with(history.item.as_str()))
            .count();
        Some(EditHistoryKey {
            item: history.item,
            sender,
            state: history.state,
            spoilers_shown: shown,
        })
    }

    /// The Delete question that shows: the message and the start of what it says.
    pub(crate) fn delete_ask_key(&self) -> Option<DeleteAsk> {
        let id = self.inner.delete_ask.borrow().clone()?;
        let (_, item) = self.message(&id)?;
        let excerpt = match &item.body {
            TimelineBody::Text(text) => excerpt(text),
            TimelineBody::Rich(rich) => excerpt(&rich.plain),
            TimelineBody::File(a) | TimelineBody::Image(a) | TimelineBody::Sticker(a) => {
                a.name.clone()
            }
            TimelineBody::Location(l) => crate::views::location_words(self, l),
            TimelineBody::Poll(poll) => excerpt(&poll.question),
            TimelineBody::Audio(a) => a.file.name.clone(),
            TimelineBody::Video(v) => v.file.name.clone(),
            TimelineBody::Encrypted | TimelineBody::Notice(_) | TimelineBody::Other(_) => {
                String::new()
            }
        };
        Some(DeleteAsk { item: id, excerpt })
    }

    /// The edit, delete or reaction on the message `id` that is on its way or failed.
    #[must_use]
    pub fn item_op(&self, id: &TimelineId) -> Option<ItemOp> {
        self.with_state(|s| s.item_ops.get(id).cloned())
    }

    /// Drops the error of a failed edit, delete or reaction on the message `id`.
    pub fn dismiss_item_error(&self, id: &TimelineId) {
        self.dispatch(Command::DismissItemError { item: id.clone() });
        self.refresh_message(id);
    }

    /// Where saving the attachment of the message `id` is.
    #[must_use]
    pub fn save_state(&self, id: &TimelineId) -> Option<SaveState> {
        self.with_state(|s| s.saves.get(id).cloned())
    }

    /// Sets the function that shows a saved file in the system's file manager. It must return
    /// at once: the file manager is asked on another thread, and a failure comes back through
    /// [`Ui::show_in_folder_failed`].
    pub fn set_folder_opener(&self, opener: impl Fn(&str) + 'static) {
        *self.inner.folder_opener.borrow_mut() = Box::new(opener);
    }

    /// Show in folder beside a saved file's path: the file manager opens its folder with the
    /// file selected. The note under the path is dropped, so a failure that comes back is
    /// the only one there.
    pub(crate) fn show_in_folder(&self, path: &str) {
        self.inner.sig.copy_note.set(None);
        (self.inner.folder_opener.borrow())(path);
    }

    /// The file manager could not show the saved file: why stands under the path, where Copy
    /// says "Copied." or why the clipboard refused.
    pub fn show_in_folder_failed(&self, why: gacast_core::Message) {
        self.inner.sig.copy_note.set(Some(
            gacast_core::Message::new("message.show_failed").with("error", why),
        ));
    }

    /// Writes the attachment of the message `id` to the Downloads folder.
    pub fn save_attachment(&self, id: &TimelineId) {
        if let Some(room) = self.open_room() {
            self.dispatch(Command::SaveAttachment {
                room,
                item: id.clone(),
            });
        }
        self.refresh_message(id);
    }

    /// Where the pixels of the picture `media` are.
    #[must_use]
    pub fn media_state(&self, media: &MediaId) -> Option<MediaState> {
        self.with_state(|s| s.media.get(media).cloned())
    }

    /// A row that shows the picture `media` asks for its pixels. The row is being built, so
    /// the command waits for the next frame, which the row asks the window for: the window
    /// sleeps between events, and a picture that arrived in a new row stayed a grey box until
    /// the pointer moved or another event came.
    pub(crate) fn want_media(&self, media: &MediaId) {
        let mut wanted = self.inner.media_wanted.borrow_mut();
        if !wanted.contains(media) {
            wanted.push(media.clone());
            drop(wanted);
            self.wake_frame();
        }
    }

    /// Calls `wake` whenever a view being built wants another frame, to send what it asked for.
    /// `mount` sets the window's redraw signal.
    pub fn set_frame_wake(&self, wake: impl Fn() + 'static) {
        *self.inner.frame_wake.borrow_mut() = Some(std::rc::Rc::new(wake));
    }

    /// Asks the window for another frame.
    pub(crate) fn wake_frame(&self) {
        let wake = self.inner.frame_wake.borrow().clone();
        if let Some(wake) = wake {
            wake();
        }
    }

    /// The row of the first loaded message is being built: it is in view, or close to it, as
    /// the list builds only the rows near what shows. The messages before it are asked for
    /// with the next frame. A list too short to fill the pane builds it too, so the history
    /// pages in until the pane is full or the room's first event is in.
    pub(crate) fn want_older(&self) {
        if !self.inner.older_wanted.replace(true) {
            self.wake_frame();
        }
    }

    /// Asks for the page of older messages the first row wanted, while the room may have
    /// older ones and no page is on its way.
    pub(crate) fn flush_older_wanted(&self) {
        if !self.inner.older_wanted.replace(false) {
            return;
        }
        let Some(room) = self.open_room() else { return };
        if self.with_state(|s| s.history == gacast_core::HistoryPaging::Idle) {
            self.dispatch(Command::LoadOlder { room });
        }
    }

    /// Asks again for the page of older messages that failed.
    pub fn retry_older(&self) {
        if let Some(room) = self.open_room() {
            self.dispatch(Command::LoadOlder { room });
        }
    }

    /// Builds the first loaded message again: the line over it follows the history's paging.
    /// Still in view after a page that brought nothing to show, it asks for the next one.
    pub(crate) fn refresh_first_message(&self) {
        let timeline = &self.inner.timeline;
        if let Some(first) = timeline.keys().first() {
            timeline.refresh(first);
        }
    }

    /// Asks core for the pictures the rows wanted. Core drops a picture it is loading or has.
    pub(crate) fn flush_media_wanted(&self) {
        let wanted = std::mem::take(&mut *self.inner.media_wanted.borrow_mut());
        if wanted.is_empty() {
            return;
        }
        let Some(room) = self.open_room() else { return };
        for media in wanted {
            if self.media_state(&media).is_none() {
                self.dispatch(Command::LoadMedia {
                    room: room.clone(),
                    media: media.clone(),
                });
                self.refresh_media_rows(&media);
            }
        }
    }

    /// A row that shows the link `url` asks for its preview in the next frame.
    pub(crate) fn want_preview(&self, url: &str) {
        let mut wanted = self.inner.previews_wanted.borrow_mut();
        if !wanted.iter().any(|w| w == url) {
            wanted.push(url.to_owned());
            drop(wanted);
            self.wake_frame();
        }
    }

    /// Asks core for the previews the rows wanted. Core drops one it has, and every one
    /// while the setting is off or the room is encrypted.
    pub(crate) fn flush_previews_wanted(&self) {
        let wanted = std::mem::take(&mut *self.inner.previews_wanted.borrow_mut());
        let Some(room) = self.open_room() else { return };
        for url in wanted {
            self.dispatch(Command::LoadPreview {
                room: room.clone(),
                url,
            });
        }
    }

    /// Rebuilds every row whose first link is `url`, or every row with a link.
    pub(crate) fn refresh_preview_rows(&self, url: Option<&String>) {
        let timeline = &self.inner.timeline;
        for key in timeline.keys() {
            let shows = timeline.get(&key).is_some_and(|i| {
                gacast_core::first_link(&i.body).is_some_and(|l| url.is_none_or(|u| *u == l))
            });
            if shows {
                timeline.refresh(&key);
            }
        }
    }

    /// Asks again for a picture that could not be fetched.
    pub fn retry_media(&self, media: &MediaId) {
        if let Some(room) = self.open_room() {
            self.dispatch(Command::LoadMedia {
                room,
                media: media.clone(),
            });
        }
        self.refresh_media_rows(media);
    }

    /// The names of the people who reacted, for the name of a reaction.
    #[must_use]
    pub fn reactor_names(&self, senders: &[gacast_core::UserId]) -> String {
        self.with_state(|s| {
            senders
                .iter()
                .map(|user| person_name(s, user))
                .collect::<Vec<_>>()
                .join(", ")
        })
    }

    /// A file size in the language of the window: `812 B`, `1.4 MB`, in German `1,4 MB`.
    #[must_use]
    pub fn file_size(&self, bytes: u64) -> String {
        const STEP: f32 = 1024.0;
        let mut value = bytes as f32;
        let mut unit = 0;
        while value >= STEP && unit < 3 {
            value /= STEP;
            unit += 1;
        }
        let id = ["size.bytes", "size.kb", "size.mb", "size.gb"][unit];
        let amount = if unit == 0 {
            bytes.to_string()
        } else {
            self.decimal(value)
        };
        self.f(id, &[("n", &amount)])
    }
}

/// `path` with its middle left out when it has more than `most` letters. The start of the
/// folder and the end with the file's name stay, so the line still says where the file is
/// and what it is called. A file name longer than its share is cut at the front.
pub(crate) fn short_path(path: &str, most: usize) -> String {
    let letters: Vec<char> = path.chars().collect();
    if letters.len() <= most {
        return path.to_owned();
    }
    let keep = most.saturating_sub(1);
    let head = keep / 3;
    let tail = keep - head;
    // Both pieces end at a folder where they can, so no folder's name is cut in two.
    let start = &letters[..head];
    let start = start
        .iter()
        .rposition(|c| *c == '/')
        .map_or(start, |at| &start[..=at]);
    let end = &letters[letters.len() - tail..];
    let end = end
        .iter()
        .position(|c| *c == '/')
        .map_or(end, |at| &end[at..]);
    let (start, end): (String, String) = (start.iter().collect(), end.iter().collect());
    format!("{start}\u{2026}{end}")
}

/// The pointer came into the area of the message with the list key `key`, or left it.
/// Leaving an area the pointer is no longer counted in changes nothing.
fn point(at: &std::cell::Cell<Option<u64>>, key: u64, inside: bool) {
    if inside {
        at.set(Some(key));
    } else if at.get() == Some(key) {
        at.set(None);
    }
}
