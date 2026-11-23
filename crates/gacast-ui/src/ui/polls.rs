//! Polls: the create dialog's form and the vote and end clicks on a poll in the timeline.

use gacast_core::{Command, NewPoll, PollKind, TimelineId};

use super::{PollKey, Ui};

impl Ui {
    /// Opens the create-poll dialog for the open room, with an empty question and two empty
    /// answers.
    pub fn open_poll_dialog(&self) {
        let Some(room) = self.open_room() else {
            return;
        };
        {
            let mut forms = self.inner.forms.borrow_mut();
            let empty = NewPoll::empty();
            forms.poll_question = empty.question;
            forms.poll_answers = empty.answers;
            forms.poll_undisclosed = false;
        }
        self.dispatch(Command::OpenPollDialog { room });
    }

    pub fn close_poll_dialog(&self) {
        self.dispatch(Command::ClosePollDialog);
    }

    /// Adds an empty answer row, up to the most a poll may have.
    pub fn add_poll_answer(&self) {
        let mut forms = self.inner.forms.borrow_mut();
        if forms.poll_answers.len() < gacast_core::MAX_POLL_ANSWERS {
            forms.poll_answers.push(String::new());
        }
    }

    /// Takes out the answer row `index`, down to the fewest a poll may have.
    pub fn remove_poll_answer(&self, index: usize) {
        let mut forms = self.inner.forms.borrow_mut();
        if forms.poll_answers.len() > gacast_core::MIN_POLL_ANSWERS
            && index < forms.poll_answers.len()
        {
            forms.poll_answers.remove(index);
        }
    }

    pub fn set_poll_kind(&self, kind: PollKind) {
        self.inner.forms.borrow_mut().poll_undisclosed = kind == PollKind::Undisclosed;
    }

    /// The poll the form holds.
    pub(crate) fn poll_draft(&self) -> NewPoll {
        let forms = self.inner.forms.borrow();
        NewPoll {
            question: forms.poll_question.clone(),
            answers: forms.poll_answers.clone(),
            kind: if forms.poll_undisclosed {
                PollKind::Undisclosed
            } else {
                PollKind::Disclosed
            },
        }
    }

    /// Sends the poll of the form. Core checks it and keeps a problem in the dialog.
    pub fn submit_poll(&self) {
        let Some(room) = self.open_room() else {
            return;
        };
        self.dispatch(Command::CreatePoll {
            room,
            poll: self.poll_draft(),
        });
    }

    /// Votes for `answer` on the poll `id` of the room or its open thread, or moves the
    /// user's vote there. The poll's row says the vote is on its way in the same frame.
    pub fn vote_poll(&self, id: &TimelineId, answer: &str) {
        if let Some(room) = self.open_room() {
            self.dispatch(Command::VotePoll {
                room,
                item: id.clone(),
                answer: answer.to_owned(),
            });
        }
        self.refresh_message(id);
    }

    /// Whether End poll of the poll `id` asks whether to end it.
    #[must_use]
    pub fn poll_end_asked(&self, id: &TimelineId) -> bool {
        self.inner.poll_end_ask.borrow().as_ref() == Some(id)
    }

    /// Asks whether to end the poll `id` (`true`), or drops the question. One poll asks at a
    /// time.
    pub fn ask_end_poll(&self, id: &TimelineId, ask: bool) {
        let before = self.inner.poll_end_ask.replace(ask.then(|| id.clone()));
        if let Some(stale) = before.filter(|b| b != id) {
            self.refresh_message(&stale);
        }
        self.refresh_message(id);
    }

    /// Ends the poll `id` of the room or its open thread.
    pub fn end_poll(&self, id: &TimelineId) {
        self.inner.poll_end_ask.replace(None);
        if let Some(room) = self.open_room() {
            self.dispatch(Command::EndPoll {
                room,
                item: id.clone(),
            });
        }
        self.refresh_message(id);
    }

    /// The create-poll dialog that shows.
    pub(crate) fn poll_key(&self) -> Option<PollKey> {
        let state = self.with_state(|s| s.poll_dialog.as_ref().map(|d| d.state.clone()))?;
        let draft = self.poll_draft();
        Some(PollKey {
            state,
            answers: draft.answers.len(),
            kind: draft.kind,
        })
    }
}
