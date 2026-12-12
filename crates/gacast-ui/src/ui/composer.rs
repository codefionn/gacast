//! What the composer is doing besides plain typing: answering a message, changing one, and
//! the emoji picker above the field.

use gacast_core::{
    Command, MentionSuggestion, MentionTarget, Selection, TimelineBody, TimelineId, TimelineItem,
    excerpt,
};
use schnellui::UiKey;

use super::{Ui, set_if};
use crate::emoji::{self, Emoji};

/// The key of the composer's field in the kept references: the field takes the keyboard back
/// when its region is rebuilt.
pub(crate) const COMPOSER_INPUT: &str = "composer-input";
/// The key of the picker's search field in the kept references.
pub(crate) const EMOJI_SEARCH: &str = "emoji-search";

/// What the bar above the field says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ComposerMode {
    Plain,
    /// The next message answers this one: whose it is and its first words.
    Reply {
        name: String,
        excerpt: String,
    },
    /// The field holds a sent message, and Save replaces its text.
    Edit,
}

/// Everything the composer's region is built from. A change of any part rebuilds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ComposerKey {
    /// A send, a picked emoji or a mode change bumps it, so the field is built again with
    /// the text the form holds.
    pub serial: u64,
    /// Why the composer cannot send. Empty when it can.
    pub block: String,
    pub mode: ComposerMode,
    pub emoji: bool,
    /// The pane is so narrow that Emoji waits in the "+" menu.
    pub narrow: bool,
    /// The voice message being recorded, its time in whole seconds: the bar shows it in the
    /// field's place.
    pub recording: Option<gacast_core::VoiceRecording>,
    /// Why the last voice message was not sent.
    pub voice_error: Option<gacast_core::Message>,
    /// The next message or file goes as a spoiler.
    pub spoiler: bool,
}

/// What the picker's grid is built from: the search words, the cell the arrow keys are on,
/// the group that shows and how often the keys have moved the view.
pub(crate) type EmojiGridKey = (String, Option<usize>, usize, u64);

/// What the mention list above the field is built from: the suggestions, the row the arrow
/// keys are on and whether the room's members are still on their way. `None` while it is
/// closed.
pub(crate) type MentionKey = Option<(Vec<MentionSuggestion>, usize, bool)>;

impl Ui {
    pub(crate) fn composer_key(&self) -> ComposerKey {
        let inner = &self.inner;
        // The Send button follows this without a rebuild.
        set_if(
            inner.sig.composer_empty,
            inner.forms.borrow().composer.trim().is_empty(),
        );
        ComposerKey {
            serial: inner.composer_serial.get(),
            block: inner.sig.composer_block.get(),
            mode: self.composer_mode(),
            // A picker opened from the thread composer shows over that field instead.
            emoji: inner.emoji_open.get() && !inner.emoji_thread.get(),
            narrow: self.composer_narrow(),
            recording: self.open_recording(),
            voice_error: self
                .with_state(|s| s.errors.get(&gacast_core::PendingOp::SendVoice).cloned()),
            spoiler: inner.composer_spoiler.get(),
        }
    }

    /// The composer's tools: whether the pane is narrow, as beside a docked panel, so Attach,
    /// Location and Poll fold into one menu and the text keeps room for a sentence; and
    /// whether a message is being edited, which takes none of them. A region of its own: a
    /// panel that opens or closes changes it, and must not build the field again.
    /// The third: whether the pane is narrower still, as in the smallest window, so Emoji
    /// joins the menu too and the text keeps room for more than a word.
    pub(crate) fn composer_tools_key(&self) -> (bool, bool, bool) {
        (
            self.main_pane_width() < crate::theme::size::composer_fold(),
            matches!(self.composer_mode(), ComposerMode::Edit),
            self.composer_narrow(),
        )
    }

    /// Whether the room's pane is so narrow that the composer's Emoji button waits in the
    /// "+" menu.
    pub(crate) fn composer_narrow(&self) -> bool {
        self.main_pane_width() < crate::theme::size::header_fold()
    }

    /// The words of the typing line: who else types in the open room, or empty.
    pub(crate) fn typing_key(&self) -> String {
        self.with_state(gacast_core::open_room_typing)
            .map(|m| self.m(&m))
            .unwrap_or_default()
    }

    /// The composer's text changed: tells the adapter, which throttles it into typing
    /// notices. Returns at once.
    pub(crate) fn composer_typed(&self, text: &str) {
        let Some(room) = self.sendable_room() else {
            return;
        };
        if self.inner.composing_edit.borrow().is_some() {
            return;
        }
        self.dispatch(Command::ComposerTyping {
            room,
            empty: text.trim().is_empty(),
        });
    }

    /// What the action at the field's end is built from: whether there is something to send,
    /// whether a send saves an edit, whether the last recording found no microphone, and
    /// whether the room takes no messages.
    pub(crate) fn send_key(&self) -> (bool, bool, bool, bool) {
        let inner = &self.inner;
        let blocked = !inner.sig.composer_block.get().is_empty();
        let ready = !blocked && !inner.forms.borrow().composer.trim().is_empty();
        let mic_off = self
            .open_recording()
            .is_some_and(|r| matches!(r.phase, gacast_core::RecordPhase::Failed(_)));
        (
            ready,
            inner.composing_edit.borrow().is_some(),
            mic_off,
            blocked,
        )
    }

    pub(crate) fn emoji_grid_key(&self) -> EmojiGridKey {
        let inner = &self.inner;
        (
            inner.emoji_query.borrow().clone(),
            inner.emoji_cursor.get(),
            inner.emoji_group.get(),
            inner.emoji_scroll_serial.get(),
        )
    }

    /// The key under which the grid's viewport keeps its place. It changes when the arrow
    /// keys move the view or another group shows, so the viewport starts where it was told.
    pub(crate) fn emoji_scroll_key(&self) -> String {
        let inner = &self.inner;
        format!(
            "emoji-{}-{}",
            inner.emoji_group.get(),
            inner.emoji_scroll_serial.get()
        )
    }

    /// Starts the grid's view at `offset` the next time it is built.
    fn scroll_emoji_to(&self, offset: f32) {
        let inner = &self.inner;
        inner.emoji_scroll.set(offset);
        inner
            .emoji_scroll_serial
            .set(inner.emoji_scroll_serial.get() + 1);
    }

    /// Moves the grid's view as little as it takes to show the row of the cell `at`.
    fn reveal_emoji(&self, at: usize, cells: usize) {
        use crate::theme::size;
        let rows = cells.div_ceil(size::EMOJI_COLUMNS);
        let (top, edge) = (
            (at / size::EMOJI_COLUMNS) as f32 * size::EMOJI_PICK,
            size::EMOJI_PICK,
        );
        let view = size::emoji_grid_h(rows);
        let now = self.inner.emoji_scroll.get();
        if top < now {
            self.scroll_emoji_to(top);
        } else if top + edge > now + view {
            self.scroll_emoji_to(top + edge - view);
        }
    }

    /// Shows the group `at` of the picker from its top.
    pub fn show_emoji_group(&self, at: usize) {
        let inner = &self.inner;
        if at >= emoji::GROUPS.len() || inner.emoji_group.get() == at {
            return;
        }
        inner.emoji_group.set(at);
        inner.emoji_cursor.set(None);
        self.scroll_emoji_to(0.0);
    }

    /// The group of the picker that shows.
    #[must_use]
    pub fn emoji_group(&self) -> usize {
        self.inner.emoji_group.get()
    }

    /// The emoji picked last, newest first.
    #[must_use]
    pub fn emoji_recent(&self) -> Vec<Emoji> {
        self.inner
            .emoji_recent
            .borrow()
            .iter()
            .filter_map(|glyph| emoji::find(glyph))
            .collect()
    }

    /// The cells of the grid now: the matches of the search, or the group that shows.
    pub(crate) fn emoji_shown(&self) -> Vec<Emoji> {
        if self.inner.emoji_query.borrow().trim().is_empty() {
            emoji::GROUPS
                .get(self.inner.emoji_group.get())
                .map(|group| group.emoji.to_vec())
                .unwrap_or_default()
        } else {
            self.emoji_matches()
        }
    }

    /// The message `id` of the open timeline.
    fn timeline_item(&self, id: &TimelineId) -> Option<TimelineItem> {
        self.with_state(|s| {
            s.timeline
                .as_ref()
                .and_then(|(_, items)| items.iter().find(|i| &i.id == id).cloned())
        })
    }

    fn composer_mode(&self) -> ComposerMode {
        let inner = &self.inner;
        if inner.composing_edit.borrow().is_some() {
            return ComposerMode::Edit;
        }
        let Some(item) = inner
            .composing_reply
            .borrow()
            .as_ref()
            .and_then(|id| self.timeline_item(id))
        else {
            return ComposerMode::Plain;
        };
        let name = item
            .sender_name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| item.sender.as_str().to_owned());
        let words = match &item.body {
            TimelineBody::Rich(rich) if rich.kind == gacast_core::TextKind::Emote => {
                self.emote_line(&name, &excerpt(&rich.plain))
            }
            body => self.body_words(body),
        };
        ComposerMode::Reply {
            name,
            excerpt: words,
        }
    }

    /// An emote as one line that names who acts: "* Alice waves".
    pub(crate) fn emote_line(&self, name: &str, words: &str) -> String {
        format!("{} {words}", self.f("message.emote", &[("name", &name)]))
    }

    /// A message's content as one short line.
    pub(crate) fn body_words(&self, body: &TimelineBody) -> String {
        match body {
            TimelineBody::Text(text) => excerpt(text),
            TimelineBody::Rich(rich) => excerpt(&rich.plain),
            TimelineBody::Encrypted => self.t("timeline.undecryptable"),
            TimelineBody::Notice(words) | TimelineBody::Other(words) => self.m(words),
            TimelineBody::File(file) | TimelineBody::Image(file) | TimelineBody::Sticker(file) => {
                file.name.clone()
            }
            TimelineBody::Location(location) => crate::views::location_words(self, location),
            TimelineBody::Poll(poll) => {
                excerpt(&self.f("poll.line", &[("question", &poll.question)]))
            }
            TimelineBody::Audio(audio) => audio.file.name.clone(),
            TimelineBody::Video(video) => video.file.name.clone(),
        }
    }

    /// Builds the field again with the text the form holds, and gives it the keyboard.
    fn rebuild_composer(&self) {
        let serial = &self.inner.composer_serial;
        serial.set(serial.get() + 1);
        // The row the composer answers or edits has a tint: the row it had before loses it.
        let now = self.composer_target();
        let before = self.inner.composer_target_shown.replace(now.clone());
        if before != now {
            for id in [before, now].into_iter().flatten() {
                self.refresh_message(&id);
            }
        }
    }

    /// The message the composer answers or edits, if any.
    #[must_use]
    pub(crate) fn composer_target(&self) -> Option<TimelineId> {
        let inner = &self.inner;
        inner
            .composing_edit
            .borrow()
            .clone()
            .or_else(|| inner.composing_reply.borrow().clone())
    }

    /// Puts the draft from before an edit back into the field.
    fn leave_edit(&self) {
        let inner = &self.inner;
        if inner.composing_edit.borrow_mut().take().is_some() {
            let draft = inner.edit_stash.borrow_mut().take().unwrap_or_default();
            inner.forms.borrow_mut().composer = draft;
        }
    }

    /// The next message the user sends answers `id`. Only a message the server has can be
    /// answered. An edit in progress is dropped and its draft comes back.
    pub(crate) fn composer_begin_reply(&self, id: &TimelineId) {
        if !self.timeline_item(id).is_some_and(|i| i.is_remote()) {
            return;
        }
        self.leave_edit();
        *self.inner.composing_reply.borrow_mut() = Some(id.clone());
        self.rebuild_composer();
    }

    /// Loads the text of the user's own message `id` into the field. Save replaces the
    /// message's text, and Escape or the X brings back what the user was typing.
    pub(crate) fn composer_begin_edit(&self, id: &TimelineId) {
        let inner = &self.inner;
        let Some(item) = self.timeline_item(id).filter(|i| i.can_edit) else {
            return;
        };
        // A formatted message is edited from the words it was sent with: Markdown from gacast.
        let Some(text) = item.body.text().map(str::to_owned) else {
            return;
        };
        // A second edit keeps the draft the first one put away.
        if inner.composing_edit.borrow().is_none() {
            let draft = std::mem::take(&mut inner.forms.borrow_mut().composer);
            *inner.edit_stash.borrow_mut() = Some(draft);
        }
        inner.composing_reply.borrow_mut().take();
        *inner.composing_edit.borrow_mut() = Some(id.clone());
        inner.forms.borrow_mut().composer = text;
        self.rebuild_composer();
    }

    /// Leaves reply or edit mode. Returns whether the composer was in one.
    pub fn cancel_composing(&self) -> bool {
        let inner = &self.inner;
        let reply = inner.composing_reply.borrow_mut().take().is_some();
        let edit = inner.composing_edit.borrow().is_some();
        self.leave_edit();
        if reply || edit {
            self.rebuild_composer();
        }
        reply || edit
    }

    /// Forgets the modes and the picker without touching the draft: the room changed or the
    /// user signed out.
    pub(crate) fn reset_composing(&self) {
        let inner = &self.inner;
        inner.composing_reply.borrow_mut().take();
        inner.composing_edit.borrow_mut().take();
        inner.edit_stash.borrow_mut().take();
        self.close_emoji();
        self.close_mention();
        inner.mention_pills.borrow_mut().clear();
        // A spoiler mark is for a message in the room it was set in.
        inner.composer_spoiler.set(false);
        inner.thread_spoiler.set(false);
    }

    /// The room whose timeline is open, when the composer can send to it.
    fn sendable_room(&self) -> Option<gacast_core::RoomId> {
        if !self.inner.sig.composer_block.get().is_empty() {
            return None;
        }
        self.with_state(|s| match (&s.selection, &s.timeline) {
            (Selection::Room(id), Some((open, _))) if id == open => Some(id.clone()),
            _ => None,
        })
    }

    /// Sends what the composer holds to the open room and empties it: as an answer in reply
    /// mode, as the new text of the message in edit mode. Does nothing for blank text or
    /// when no room timeline is open yet, so a draft is never lost.
    pub fn send_composer(&self) {
        let inner = &self.inner;
        let Some(room) = self.sendable_room() else {
            return;
        };
        let body = inner.forms.borrow().composer.trim_end().to_owned();
        if body.trim().is_empty() {
            return;
        }
        let edit = inner.composing_edit.borrow().clone();
        let reply = inner.composing_reply.borrow().clone();
        if let Some(item) = edit {
            // The same text is no edit: the field stays as it is.
            let same = self
                .timeline_item(&item)
                .is_some_and(|i| i.body.text().is_some_and(|t| t.trim_end() == body));
            if same {
                return;
            }
            self.leave_edit();
            self.rebuild_composer();
            self.dispatch(Command::EditMessage { room, item, body });
            return;
        }
        inner.forms.borrow_mut().composer.clear();
        self.rebuild_composer();
        self.dispatch(Command::StopTyping);
        let to = reply
            .and_then(|id| self.timeline_item(&id))
            .and_then(|item| item.event_id);
        inner.composing_reply.borrow_mut().take();
        self.close_mention();
        let pills = std::mem::take(&mut *inner.mention_pills.borrow_mut());
        let mentions = gacast_core::locate_mentions(&body, &pills);
        // The spoiler mark is for this one message.
        let spoiler = inner.composer_spoiler.replace(false);
        if !mentions.is_empty() || spoiler {
            self.dispatch(Command::SendMentions {
                room,
                body,
                mentions,
                reply_to: to,
                spoiler,
            });
            return;
        }
        match to {
            Some(to) => self.dispatch(Command::SendReply { room, to, body }),
            None => self.dispatch(Command::SendText { room, body }),
        }
    }

    /// Asks for a file through the system's dialog and sends it to the open room. The app
    /// opens the dialog off the UI thread.
    pub fn attach_file(&self) {
        let Some(room) = self.sendable_room() else {
            return;
        };
        let spoiler = self.inner.composer_spoiler.replace(false);
        self.dispatch(Command::AttachFile {
            room,
            title: self.t("composer.attach_title"),
            thread: None,
            spoiler,
        });
    }

    /// Asks for a file through the system's dialog and sends it into the open thread. A thread
    /// still loading, or one in a replaced room, takes no file.
    pub fn attach_thread_file(&self) {
        let Some((room, root)) = self.sendable_thread() else {
            return;
        };
        let spoiler = self.inner.thread_spoiler.replace(false);
        self.dispatch(Command::AttachFile {
            room,
            title: self.t("composer.attach_title"),
            thread: Some(root),
            spoiler,
        });
    }

    /// The open thread and its room while the thread takes replies.
    fn sendable_thread(&self) -> Option<(gacast_core::RoomId, gacast_core::EventId)> {
        let (room, root) = self.open_thread_target()?;
        let replaced = self.with_state(|s| gacast_core::successor_of(s, &room).is_some());
        (!replaced).then_some((room, root))
    }

    /// The recording of the open room, with its time cut to whole seconds so the composer is
    /// built again once a second and not with each report.
    pub(crate) fn open_recording(&self) -> Option<gacast_core::VoiceRecording> {
        let room = self.open_room()?;
        self.with_state(|s| s.recording.clone())
            .filter(|r| r.room == room && r.thread.is_none())
            .map(|mut r| {
                r.elapsed_ms = r.elapsed_ms / 1000 * 1000;
                r
            })
    }

    /// The recording of the thread composer of the open thread `root`, its time cut to whole
    /// seconds as the room composer's.
    pub(crate) fn thread_recording(
        &self,
        root: &gacast_core::EventId,
    ) -> Option<gacast_core::VoiceRecording> {
        let room = self.open_room()?;
        self.with_state(|s| s.recording.clone())
            .filter(|r| r.room == room && r.thread.as_ref() == Some(root))
            .map(|mut r| {
                r.elapsed_ms = r.elapsed_ms / 1000 * 1000;
                r
            })
    }

    /// Starts recording a voice message for the open room. The app opens the microphone off
    /// the UI thread.
    pub fn start_recording(&self) {
        let Some(room) = self.sendable_room() else {
            return;
        };
        self.dispatch(Command::StartRecording { room, thread: None });
    }

    /// Starts recording a voice message for the open thread.
    pub fn start_thread_recording(&self) {
        let Some((room, root)) = self.sendable_thread() else {
            return;
        };
        self.dispatch(Command::StartRecording {
            room,
            thread: Some(root),
        });
    }

    /// What the thread composer's square at the field's end is built from: whether the room
    /// was replaced, whether the draft is empty, and whether the thread's last recording
    /// found no microphone.
    pub(crate) fn thread_send_key(&self, replaced: bool) -> (bool, bool, bool) {
        let empty = self.inner.sig.thread_empty.peek(|empty| *empty);
        let mic_off = self
            .open_thread_target()
            .and_then(|(_, root)| self.thread_recording(&root))
            .is_some_and(|r| matches!(r.phase, gacast_core::RecordPhase::Failed(_)));
        (replaced, empty, mic_off)
    }

    /// Throws the recording away, or dismisses a microphone that did not open.
    pub fn cancel_recording(&self) {
        self.dispatch(Command::CancelRecording);
    }

    /// Stops the recording and sends it to the open room.
    pub fn send_recording(&self) {
        self.dispatch(Command::SendRecording);
    }

    // ---- the emoji picker ----

    /// Whether the picker shows above the field.
    #[must_use]
    /// The room's composer sends its next message or file as a spoiler.
    pub fn composer_spoiler(&self) -> bool {
        self.inner.composer_spoiler.get()
    }

    /// Mark as spoiler in the room's composer: the next message, picture or video it sends
    /// is hidden until someone clicks it, or no longer.
    pub fn toggle_spoiler(&self) {
        let spoiler = &self.inner.composer_spoiler;
        spoiler.set(!spoiler.get());
    }

    /// The thread's composer sends its next reply or file as a spoiler.
    pub fn thread_spoiler(&self) -> bool {
        self.inner.thread_spoiler.get()
    }

    /// Mark as spoiler in the thread's composer, as [`Ui::toggle_spoiler`] in the room's.
    pub fn toggle_thread_spoiler(&self) {
        let spoiler = &self.inner.thread_spoiler;
        spoiler.set(!spoiler.get());
    }

    pub fn emoji_open(&self) -> bool {
        self.inner.emoji_open.get()
    }

    pub fn toggle_emoji(&self) {
        if self.emoji_open() {
            self.close_emoji();
        } else {
            let inner = &self.inner;
            inner.emoji_query.borrow_mut().clear();
            inner.emoji_cursor.set(None);
            inner.emoji_thread.set(false);
            self.scroll_emoji_to(0.0);
            inner.emoji_open.set(true);
            self.refresh_rows_under_picker();
        }
    }

    /// Opens the picker over the thread composer, whose draft its emoji goes into, or closes
    /// it. A picker open over the room's composer moves to the thread's.
    pub fn toggle_thread_emoji(&self) {
        let was_thread = self.emoji_open() && self.inner.emoji_thread.get();
        // The room's composer gives its picker up: it is built again without it.
        if self.close_emoji() && !was_thread {
            self.rebuild_composer();
        }
        if !was_thread {
            self.toggle_emoji();
            self.inner.emoji_thread.set(true);
        }
    }

    /// The picker lies on the timeline's rows, which keep no hidden actions button under it.
    /// The rows are built again when it opens or closes.
    fn refresh_rows_under_picker(&self) {
        let timeline = &self.inner.timeline;
        for key in timeline.keys() {
            timeline.refresh(&key);
        }
    }

    /// Opens the picker for a reaction to the message `id`: the emoji picked next goes to
    /// that message and not into the draft. The quick reactions it was opened from close.
    pub fn pick_reaction(&self, id: &gacast_core::TimelineId) {
        self.close_message_actions();
        if !self.emoji_open() {
            self.toggle_emoji();
        }
        *self.inner.emoji_for.borrow_mut() = Some(id.clone());
        self.rebuild_composer();
    }

    /// The message the picker's next emoji is a reaction to.
    #[must_use]
    pub fn emoji_reacts_to(&self) -> Option<gacast_core::TimelineId> {
        self.inner.emoji_for.borrow().clone()
    }

    /// Closes the picker. Returns whether it was open.
    pub fn close_emoji(&self) -> bool {
        let inner = &self.inner;
        inner.emoji_for.borrow_mut().take();
        inner.emoji_query.borrow_mut().clear();
        inner.emoji_cursor.set(None);
        inner.emoji_thread.set(false);
        let was_open = inner.emoji_open.replace(false);
        if was_open {
            self.refresh_rows_under_picker();
        }
        was_open
    }

    /// The search words changed: the grid shows the matches, with no cell picked out.
    pub(crate) fn set_emoji_query(&self, query: &str) {
        let inner = &self.inner;
        if *inner.emoji_query.borrow() != query {
            query.clone_into(&mut inner.emoji_query.borrow_mut());
            inner.emoji_cursor.set(None);
            self.scroll_emoji_to(0.0);
        }
    }

    /// The emoji the grid shows now.
    pub(crate) fn emoji_matches(&self) -> Vec<Emoji> {
        emoji::search(&self.inner.emoji_query.borrow())
    }

    /// Remembers where the caret of the composer's field is, while the picker is closed. The
    /// field is built again when the picker opens and when an emoji is picked, and a field
    /// that is new has its caret at the start.
    pub(crate) fn note_composer_caret(&self, app: &schnellui::App) {
        if self.emoji_open() {
            return;
        }
        let caret = app
            .text_caret(self.kept_ref(COMPOSER_INPUT))
            .map(|c| (c.range().start, c.range().end));
        self.inner.composer_caret.set(caret);
        let caret = app
            .text_caret(self.kept_ref(super::THREAD_INPUT))
            .map(|c| (c.range().start, c.range().end));
        self.inner.thread_caret.set(caret);
    }

    /// Puts `glyph` where the caret of the field was, in place of what was selected there,
    /// closes the picker and hands the keyboard back to the field. With no caret known it
    /// goes to the end of the draft. The picker shows it among the emoji used last from
    /// then on.
    pub fn pick_emoji(&self, glyph: &str) {
        // Opened from a message's quick reactions, the picker reacts and leaves the draft
        // alone.
        let reacts_to = self.inner.emoji_for.borrow_mut().take();
        let into_thread = self.inner.emoji_thread.get();
        if let Some(id) = &reacts_to {
            self.react(id, glyph);
        } else if into_thread {
            // Opened from the thread composer: into the thread's draft, and the panel builds
            // its field again with the keyboard in it.
            let mut forms = self.inner.forms.borrow_mut();
            let draft = &mut forms.thread_composer;
            let at = self.inner.thread_caret.get().filter(|(start, end)| {
                start <= end && draft.is_char_boundary(*start) && draft.is_char_boundary(*end)
            });
            match at {
                Some((start, end)) => {
                    draft.replace_range(start..end, glyph);
                    let after = start + glyph.len();
                    self.inner.thread_caret.set(Some((after, after)));
                }
                None => draft.push_str(glyph),
            }
            forms.thread_serial += 1;
            self.inner.sig.thread_empty.set(false);
        } else {
            let draft = &mut self.inner.forms.borrow_mut().composer;
            let at = self.inner.composer_caret.get().filter(|(start, end)| {
                start <= end && draft.is_char_boundary(*start) && draft.is_char_boundary(*end)
            });
            match at {
                Some((start, end)) => {
                    draft.replace_range(start..end, glyph);
                    // The next emoji goes after this one.
                    let after = start + glyph.len();
                    self.inner.composer_caret.set(Some((after, after)));
                }
                None => draft.push_str(glyph),
            }
        }
        {
            let mut recent = self.inner.emoji_recent.borrow_mut();
            recent.retain(|g| g != glyph);
            recent.insert(0, glyph.to_owned());
            recent.truncate(crate::theme::size::EMOJI_RECENT);
        }
        self.close_emoji();
        // The thread's panel builds its own field again, with the keyboard in it.
        if !into_thread {
            self.rebuild_composer();
        }
    }

    /// A key pressed in the picker's search field. The arrows move over the grid while the
    /// keyboard stays in the field, Enter takes the cell they are on, or the first match.
    /// Left and Right belong to the text until Down has entered the grid. Down and Up move
    /// by a row and keep the column. Past the last row of a group they go on in the next
    /// group, and before the first row in the one before. Up from the top of the first group
    /// goes back to the text.
    pub(crate) fn emoji_key(&self, key: &UiKey<'_>) -> bool {
        if !self.emoji_open() {
            return false;
        }
        let inner = &self.inner;
        let shown = self.emoji_shown();
        let columns = crate::theme::size::EMOJI_COLUMNS;
        let searching = !inner.emoji_query.borrow().trim().is_empty();
        let group = inner.emoji_group.get();
        let cursor = inner.emoji_cursor.get();
        let Some(last) = shown.len().checked_sub(1) else {
            // Nothing matches: Enter does nothing, the other keys are the text's.
            return matches!(key, UiKey::Enter);
        };
        let moved = match (key, cursor) {
            (UiKey::Enter, at) => {
                if let Some(emoji) = shown.get(at.unwrap_or(0)) {
                    self.pick_emoji(emoji.glyph);
                }
                return true;
            }
            (UiKey::Down { .. }, None) => 0,
            (UiKey::Down { .. }, Some(at)) if at / columns < last / columns => {
                (at + columns).min(last)
            }
            // The last row: on to the next group, in the same column.
            (UiKey::Down { .. }, Some(at)) => {
                let next = emoji::GROUPS.get(group + 1).filter(|_| !searching);
                let Some(next) = next else { return true };
                inner.emoji_group.set(group + 1);
                inner
                    .emoji_cursor
                    .set(Some((at % columns).min(next.emoji.len().saturating_sub(1))));
                self.scroll_emoji_to(0.0);
                return true;
            }
            (UiKey::Up { .. }, Some(at)) if at >= columns => at - columns,
            // The first row: back into the group before, or to the text.
            (UiKey::Up { .. }, Some(at)) => {
                let before = group
                    .checked_sub(1)
                    .filter(|_| !searching)
                    .and_then(|g| emoji::GROUPS.get(g));
                let Some(before) = before else {
                    inner.emoji_cursor.set(None);
                    return true;
                };
                let end = before.emoji.len().saturating_sub(1);
                let place = (end / columns * columns + at % columns).min(end);
                inner.emoji_group.set(group - 1);
                inner.emoji_cursor.set(Some(place));
                self.scroll_emoji_to(0.0);
                self.reveal_emoji(place, before.emoji.len());
                return true;
            }
            (UiKey::Right { .. }, Some(at)) => (at + 1).min(last),
            (UiKey::Left { .. }, Some(at)) => at.saturating_sub(1),
            _ => return false,
        };
        inner.emoji_cursor.set(Some(moved));
        self.reveal_emoji(moved, shown.len());
        true
    }
}

// ---- mentions: `@` and `#` in the draft ----

/// The composer the mention list belongs to: the room's, or the open thread's. One list shows
/// at a time, above the field it was opened from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MentionField {
    #[default]
    Room,
    Thread,
}

/// What a key does to the mention list.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MentionStep {
    Down,
    Up,
    Pick,
}

/// Puts `label` and a space in place of the word at the end of `draft`. Returns where the
/// caret goes: after the space.
fn put_pill(draft: &mut String, label: &str) -> usize {
    let cut = draft.rfind(char::is_whitespace).map_or(0, |i| {
        i + draft[i..].chars().next().map_or(1, char::len_utf8)
    });
    draft.truncate(cut);
    draft.push_str(label);
    draft.push(' ');
    draft.len()
}

impl Ui {
    /// The room a pill typed in `field` goes to: the open room while its composer can send,
    /// or the room of the open thread.
    fn mention_room(&self, field: MentionField) -> Option<gacast_core::RoomId> {
        match field {
            MentionField::Room => self.sendable_room(),
            MentionField::Thread => self.open_thread_target().map(|(room, _)| room),
        }
    }

    /// The draft of `field` changed: a word at its end that starts with `@` or `#` opens the
    /// mention list for it, anything else closes the list. `@` loads the room's members once.
    pub(crate) fn note_mention_trigger(&self, field: MentionField, text: &str) {
        let inner = &self.inner;
        if field == MentionField::Room && inner.composing_edit.borrow().is_some() {
            self.close_mention();
            return;
        }
        let word = text.rsplit(char::is_whitespace).next().unwrap_or_default();
        let trigger = match word.chars().next() {
            Some('@') => Some((false, word[1..].to_owned())),
            Some('#') => Some((true, word[1..].to_owned())),
            _ => None,
        };
        let Some((rooms, query)) = trigger else {
            self.close_mention();
            return;
        };
        let Some(room) = self.mention_room(field) else {
            return;
        };
        // The list moves to the field typed in last.
        let moved = inner.mention_field.replace(field) != field;
        let opened = moved || inner.mention_query.borrow().is_none();
        if opened && !rooms {
            self.dispatch(Command::ListMembers { room });
        }
        let new = Some((rooms, query));
        if moved || *inner.mention_query.borrow() != new {
            *inner.mention_query.borrow_mut() = new;
            inner.mention_cursor.set(0);
        }
    }

    /// The suggestions for the word being typed, empty while the list is closed.
    pub(crate) fn mention_suggestions(&self) -> Vec<MentionSuggestion> {
        let Some((rooms, query)) = self.inner.mention_query.borrow().clone() else {
            return Vec::new();
        };
        let Some(room) = self.mention_room(self.inner.mention_field.get()) else {
            return Vec::new();
        };
        self.with_state(|s| gacast_core::mention_suggestions(s, &room, &query, rooms))
    }

    /// The rows of the mention list and the one the arrow keys are on, above whichever field
    /// it belongs to; `None` while closed. While an @ or # word matches nobody the rows are
    /// empty and the list says so: a list that stayed away read as broken. The keys pass
    /// through to the field then.
    #[must_use]
    pub fn mention_key(&self) -> Option<(Vec<MentionSuggestion>, usize)> {
        let shown = self.mention_suggestions();
        if shown.is_empty() {
            let typing = self.inner.mention_query.borrow().is_some()
                && self.mention_room(self.inner.mention_field.get()).is_some();
            return typing.then(|| (Vec::new(), 0));
        }
        let at = self.inner.mention_cursor.get().min(shown.len() - 1);
        Some((shown, at))
    }

    /// The mention list above `field`: `None` while it is closed or above the other field.
    pub(crate) fn mention_key_in(&self, field: MentionField) -> MentionKey {
        if self.inner.mention_field.get() != field {
            return None;
        }
        let (shown, at) = self.mention_key()?;
        Some((shown, at, self.mention_members_loading()))
    }

    /// Whether an `@` list waits on the room's member list: until it comes, only the people
    /// who wrote in the loaded messages are offered, and "No matching people" would be wrong.
    fn mention_members_loading(&self) -> bool {
        let rooms = self
            .inner
            .mention_query
            .borrow()
            .as_ref()
            .is_none_or(|(rooms, _)| *rooms);
        let Some(room) = self.mention_room(self.inner.mention_field.get()) else {
            return false;
        };
        !rooms && self.with_state(|s| !matches!(&s.members, Some((open, _)) if *open == room))
    }

    /// Whether the mention list shows above a field.
    #[must_use]
    pub fn mention_open(&self) -> bool {
        !self.mention_suggestions().is_empty()
    }

    /// Closes the mention list. Returns whether it showed.
    pub fn close_mention(&self) -> bool {
        let was = self.mention_open();
        self.inner.mention_query.borrow_mut().take();
        self.inner.mention_cursor.set(0);
        was
    }

    /// Puts the suggestion `index` in place of the word being typed, as a pill followed by a
    /// space, and closes the list. The field it was typed in is built again with it.
    pub fn pick_mention(&self, index: usize) {
        let Some(pick) = self.mention_suggestions().into_iter().nth(index) else {
            return;
        };
        let inner = &self.inner;
        let field = inner.mention_field.get();
        match field {
            MentionField::Room => {
                let after = put_pill(&mut inner.forms.borrow_mut().composer, &pick.label);
                inner.composer_caret.set(Some((after, after)));
                inner
                    .mention_pills
                    .borrow_mut()
                    .push((pick.label, pick.target));
            }
            MentionField::Thread => {
                let mut forms = inner.forms.borrow_mut();
                put_pill(&mut forms.thread_composer, &pick.label);
                forms.thread_pills.push((pick.label, pick.target));
                forms.thread_serial += 1;
            }
        }
        self.close_mention();
        if field == MentionField::Room {
            self.rebuild_composer();
        }
    }

    /// The pills the room composer's draft holds, in the order they were picked.
    #[must_use]
    pub fn mention_pills(&self) -> Vec<(String, MentionTarget)> {
        self.inner.mention_pills.borrow().clone()
    }

    /// Moves over the mention list above `field`, or takes the row the keys are on. Returns
    /// false while no list shows there.
    fn mention_step(&self, field: MentionField, step: MentionStep) -> bool {
        let Some((shown, at, _)) = self.mention_key_in(field).filter(|(s, ..)| !s.is_empty())
        else {
            return false;
        };
        match step {
            MentionStep::Down => self.inner.mention_cursor.set((at + 1) % shown.len()),
            MentionStep::Up => self
                .inner
                .mention_cursor
                .set(at.checked_sub(1).unwrap_or(shown.len() - 1)),
            MentionStep::Pick => self.pick_mention(at),
        }
        true
    }

    /// A key in the room composer while its mention list shows: Up and Down move over the
    /// rows, Enter and Tab take the row they are on. Returns false for every other key, and
    /// for every key while the list is closed.
    pub(crate) fn mention_key_pressed(
        &self,
        field: MentionField,
        key: &schnellui::RawKeyEvent,
    ) -> bool {
        use schnellui::raw_keyboard::{Key, NamedKey};
        if self
            .mention_key_in(field)
            .is_none_or(|(shown, ..)| shown.is_empty())
        {
            return false;
        }
        let m = &key.modifiers;
        if m.shift || m.control || m.alt || m.super_key {
            return false;
        }
        let Key::Named(named) = key.logical_key else {
            return false;
        };
        let step = match named {
            NamedKey::ArrowDown => MentionStep::Down,
            NamedKey::ArrowUp => MentionStep::Up,
            NamedKey::Enter | NamedKey::Tab => MentionStep::Pick,
            _ => return false,
        };
        // The arrows repeat while held; a held Enter takes one row.
        let pressed = key.state == schnellui::RawInputState::Pressed;
        if pressed && !(step == MentionStep::Pick && key.repeat) {
            self.mention_step(field, step);
        }
        true
    }

    /// A key in the thread composer while its mention list shows, as the room composer takes
    /// it. Returns false for every other key, and for every key while the list is closed.
    pub(crate) fn thread_mention_key(&self, key: &UiKey<'_>) -> bool {
        let step = match key {
            UiKey::Down { shift: false } => MentionStep::Down,
            UiKey::Up { shift: false } => MentionStep::Up,
            UiKey::Enter | UiKey::Tab { shift: false } => MentionStep::Pick,
            _ => return false,
        };
        self.mention_step(MentionField::Thread, step)
    }
}
