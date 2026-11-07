//! The search in the open room: the panel, the field and the next page. A hit jumps with
//! [`Ui::jump_to`].
//! Every step is a command; nothing here waits for the server.

use gacast_core::{Command, SidePanel};

use super::Ui;

impl Ui {
    /// Opens the search of the open room, or closes it when it is open.
    pub fn toggle_room_search(&self) {
        if self.with_state(|s| s.side_panel == Some(SidePanel::Search)) {
            self.dispatch(Command::CloseSidePanel);
            return;
        }
        let Some(room) = self.inner.timeline_room.borrow().clone() else {
            return;
        };
        // The field starts with what the panel searched for last.
        let term = self.with_state(|s| {
            s.room_search
                .as_ref()
                .filter(|x| x.room == room)
                .map(|x| x.term.clone())
                .unwrap_or_default()
        });
        self.set_room_search_draft(&term);
        self.dispatch(Command::OpenRoomSearch { room });
    }

    /// What the search field holds.
    #[must_use]
    pub fn room_search_draft(&self) -> String {
        self.inner.forms.borrow().room_search.clone()
    }

    /// The user typed in the search field.
    pub fn set_room_search_draft(&self, text: &str) {
        text.clone_into(&mut self.inner.forms.borrow_mut().room_search);
        let typed = !text.trim().is_empty();
        if self.inner.sig.search_typed.peek(|was| *was != typed) {
            self.inner.sig.search_typed.set(typed);
        }
    }

    /// Searches the open room for what the field holds.
    pub fn search_room(&self) {
        let Some(room) = self.inner.timeline_room.borrow().clone() else {
            return;
        };
        let term = self.room_search_draft().trim().to_owned();
        self.dispatch(Command::SearchRoom {
            room,
            term,
            from: None,
        });
    }

    /// Asks for the next page of hits.
    pub fn search_room_more(&self) {
        let Some(room) = self.inner.timeline_room.borrow().clone() else {
            return;
        };
        self.dispatch(Command::SearchRoomMore { room });
    }
}
