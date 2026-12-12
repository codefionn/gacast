//! Threads of the open room: open one in the side panel, the thread list, the thread's own
//! composer and its threaded read receipts.

use gacast_core::{Command, EventId, RoomId, SidePanel, TimelineId, TimelineItem};

use super::Ui;

/// The key of the thread composer's field in the kept references: the field keeps the
/// keyboard when the panel is built again after a send or a picked pill.
pub(crate) const THREAD_INPUT: &str = "thread-input";

impl Ui {
    /// Opens the thread that starts at `root` of the open room in the side panel.
    pub fn open_thread(&self, root: &EventId) {
        let Some(room) = self.inner.timeline_room.borrow().clone() else {
            return;
        };
        self.dispatch(Command::OpenThread {
            room,
            root: root.clone(),
        });
    }

    /// The thread list's "Load more" and "Try again": the next page of the open room's threads.
    pub fn load_more_threads(&self) {
        let Some(room) = self.inner.timeline_room.borrow().clone() else {
            return;
        };
        self.dispatch(Command::LoadMoreThreads { room });
    }

    /// Reply in thread on the message `id`: opens its thread, a new one when it has none.
    /// A message the server does not have yet starts nothing.
    pub fn reply_in_thread(&self, id: &TimelineId) {
        let event = self.with_state(|s| {
            s.timeline
                .as_ref()
                .and_then(|(_, items)| items.iter().find(|i| i.id == *id))
                .and_then(|i| i.event_id.clone())
        });
        if let Some(event) = event {
            let _ = self.close_message_actions();
            self.open_thread(&event);
        }
    }

    /// Opens the thread list of the open room, or closes it when it is open.
    pub fn toggle_threads(&self) {
        if self.with_state(|s| s.side_panel == Some(SidePanel::Threads)) {
            self.dispatch(Command::CloseSidePanel);
            return;
        }
        let Some(room) = self.inner.timeline_room.borrow().clone() else {
            return;
        };
        self.dispatch(Command::OpenThreads { room });
    }

    /// The messages of the open thread, the root first. Empty while they load.
    #[must_use]
    pub(crate) fn thread_items(&self) -> Vec<TimelineItem> {
        self.with_state(|s| match (&s.thread, &s.side_panel) {
            (Some(t), Some(SidePanel::Thread { root })) if t.root == *root => t.items.clone(),
            _ => Vec::new(),
        })
    }

    /// The draft in the thread composer.
    #[must_use]
    pub fn thread_draft(&self) -> String {
        self.inner.forms.borrow().thread_composer.clone()
    }

    /// The user typed in the thread composer.
    pub fn set_thread_draft(&self, text: &str) {
        text.clone_into(&mut self.inner.forms.borrow_mut().thread_composer);
        let empty = text.trim().is_empty();
        if self.inner.sig.thread_empty.peek(|was| *was != empty) {
            self.inner.sig.thread_empty.set(empty);
        }
        self.note_mention_trigger(super::MentionField::Thread, text);
    }

    /// The room and root of the thread that shows in the panel, once its messages are in. A
    /// thread still loading has no timeline in the adapter yet.
    pub(crate) fn open_thread_target(&self) -> Option<(RoomId, EventId)> {
        self.with_state(|s| {
            s.thread
                .as_ref()
                .filter(|t| matches!(&s.side_panel, Some(SidePanel::Thread { root }) if *root == t.root))
                .filter(|t| !t.items.is_empty())
                .map(|t| (t.room.clone(), t.root.clone()))
        })
    }

    /// The thread panel's rows are built again: something they show changed that their
    /// messages do not hold, such as a revealed spoiler, a loaded picture or an identity.
    pub(crate) fn refresh_thread_rows(&self) {
        let generation = &self.inner.thread_rows_gen;
        generation.set(generation.get() + 1);
    }

    /// What the thread panel's rows are built from: the messages and how often they were
    /// asked to rebuild.
    pub(crate) fn thread_rows_key(&self) -> (Vec<TimelineItem>, u64) {
        (self.thread_items(), self.inner.thread_rows_gen.get())
    }

    /// Whether a message of the open thread passes `test`.
    pub(crate) fn thread_shows(&self, test: impl Fn(&TimelineItem) -> bool) -> bool {
        self.with_state(|s| match (&s.thread, &s.side_panel) {
            (Some(t), Some(SidePanel::Thread { root })) if t.root == *root => {
                t.items.iter().any(test)
            }
            _ => false,
        })
    }

    /// Sends the thread composer's draft with its pills into the open thread and empties the
    /// composer. A thread still loading, or one in a replaced room, takes no send, and the
    /// draft stays for later.
    pub fn send_thread_reply(&self) {
        let body = self.thread_draft().trim_end().to_owned();
        if body.trim().is_empty() {
            return;
        }
        let Some((room, root)) = self.open_thread_target() else {
            return;
        };
        // A replaced room takes no messages; the draft stays.
        if self.with_state(|s| gacast_core::successor_of(s, &room).is_some()) {
            return;
        }
        let pills = {
            let mut forms = self.inner.forms.borrow_mut();
            forms.thread_composer.clear();
            forms.thread_serial += 1;
            self.inner.sig.thread_empty.set(true);
            std::mem::take(&mut forms.thread_pills)
        };
        self.close_mention();
        let mentions = gacast_core::locate_mentions(&body, &pills);
        let spoiler = self.inner.thread_spoiler.replace(false);
        self.dispatch(Command::SendThreadReply {
            room,
            root,
            body,
            mentions,
            spoiler,
        });
    }

    /// Sends the threaded receipt for the open thread while the window has the focus. The
    /// panel shows the whole thread, so its newest message is in view. Core drops a repeat,
    /// and holds it back until the receipt setting is loaded.
    pub(crate) fn mark_thread_read(&self) {
        if !self.inner.window_focused.get() {
            return;
        }
        // A thread still loading has nothing to read.
        let Some((room, root)) = self.open_thread_target() else {
            return;
        };
        self.dispatch(Command::MarkThreadRead {
            room,
            root,
            up_to: None,
            private: false,
        });
    }
}
