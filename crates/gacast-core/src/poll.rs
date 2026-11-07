//! Polls (MSC3381): a poll as the timeline shows it, the options of a new poll and their
//! validation, and the state of the create dialog.
//!
//! The create dialog builds a [`NewPoll`] and sends it as `Command::CreatePoll`. Core checks it
//! first and keeps the first problem as a [`PollProblem`] that names the field to show it next
//! to.

use crate::Message;

/// The fewest answers a poll may have.
pub const MIN_POLL_ANSWERS: usize = 2;
/// The most answers a poll may have (MSC3381 allows 20).
pub const MAX_POLL_ANSWERS: usize = 20;

/// Whether voters see the counts while the poll is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollKind {
    /// Counts show while the poll is open.
    Disclosed,
    /// Only the number of votes shows until the poll ends.
    Undisclosed,
}

/// One answer of a poll in the timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollAnswer {
    /// The answer's id in the poll start event, which a vote names.
    pub id: String,
    pub text: String,
    /// The votes for it. Always 0 for an undisclosed poll that is still open: the adapter
    /// leaves the counts out until the poll ends.
    pub votes: u32,
    /// The user's own vote is on this answer. `mark_own` in the adapter sets it.
    pub own: bool,
    /// The users who voted for it, so the adapter can mark the user's vote. The adapter
    /// empties it for an undisclosed poll that is still open once the own vote is marked.
    pub voters: Vec<crate::UserId>,
}

/// A poll as the timeline shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Poll {
    pub question: String,
    pub kind: PollKind,
    pub answers: Vec<PollAnswer>,
    /// Everyone who voted, once each.
    pub total_votes: u32,
    /// The poll ended: no more votes, results are final.
    pub ended: bool,
}

impl Poll {
    /// The counts per answer show: a disclosed poll, or any poll that ended.
    #[must_use]
    pub fn shows_counts(&self) -> bool {
        self.ended || self.kind == PollKind::Disclosed
    }

    /// The answers with the most votes, once the poll ended. Empty while it is open or when
    /// nobody voted.
    #[must_use]
    pub fn winners(&self) -> Vec<&str> {
        if !self.ended {
            return Vec::new();
        }
        let top = self.answers.iter().map(|a| a.votes).max().unwrap_or(0);
        if top == 0 {
            return Vec::new();
        }
        self.answers
            .iter()
            .filter(|a| a.votes == top)
            .map(|a| a.id.as_str())
            .collect()
    }

    /// The share of the votes on `answer`, in whole percent.
    #[must_use]
    pub fn percent(&self, answer: &PollAnswer) -> u32 {
        if self.total_votes == 0 {
            return 0;
        }
        let share = u64::from(answer.votes) * 100 / u64::from(self.total_votes);
        u32::try_from(share).unwrap_or(100)
    }

    /// The answer the user voted for.
    #[must_use]
    pub fn own_vote(&self) -> Option<&str> {
        self.answers.iter().find(|a| a.own).map(|a| a.id.as_str())
    }
}

/// The options of a new poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPoll {
    pub question: String,
    pub answers: Vec<String>,
    pub kind: PollKind,
}

/// The form field a problem belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollField {
    Question,
    /// The answer row at this index.
    Answer(usize),
    /// The list of answers as a whole: too few or too many.
    Answers,
}

/// The first problem with a [`NewPoll`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollProblem {
    pub field: PollField,
    pub message: Message,
}

impl NewPoll {
    /// A disclosed poll with two empty answers, as the dialog opens.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            question: String::new(),
            answers: vec![String::new(); MIN_POLL_ANSWERS],
            kind: PollKind::Disclosed,
        }
    }

    /// The first problem, or `None` when the poll can be sent.
    #[must_use]
    pub fn problem(&self) -> Option<PollProblem> {
        self.problems().into_iter().next()
    }

    /// Every problem, in the order of the form: the question, the count of answers, then each
    /// empty answer. A form marks them all at once, so one click shows everything to fix.
    #[must_use]
    pub fn problems(&self) -> Vec<PollProblem> {
        let mut found = Vec::new();
        if self.question.trim().is_empty() {
            found.push(PollProblem {
                field: PollField::Question,
                message: "poll.err.question".into(),
            });
        }
        if !(MIN_POLL_ANSWERS..=MAX_POLL_ANSWERS).contains(&self.answers.len()) {
            found.push(PollProblem {
                field: PollField::Answers,
                message: Message::new("poll.err.answer_count")
                    .with("min", MIN_POLL_ANSWERS)
                    .with("max", MAX_POLL_ANSWERS),
            });
        }
        for (i, answer) in self.answers.iter().enumerate() {
            if answer.trim().is_empty() {
                found.push(PollProblem {
                    field: PollField::Answer(i),
                    message: "poll.err.answer_empty".into(),
                });
            }
        }
        found
    }

    /// The same poll with words trimmed, as it goes out.
    #[must_use]
    pub fn trimmed(&self) -> Self {
        Self {
            question: self.question.trim().to_owned(),
            answers: self.answers.iter().map(|a| a.trim().to_owned()).collect(),
            kind: self.kind,
        }
    }
}

/// Where the create dialog is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollDialogState {
    /// The user fills it in. `problem` is what stopped the last try to send it.
    Editing { problem: Option<PollProblem> },
    /// The poll is on its way to the send queue.
    Sending,
    /// The send queue refused it.
    Failed(Message),
}

/// The create-poll dialog of the open room. Closed when another room opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollDialog {
    pub room: crate::RoomId,
    pub state: PollDialogState,
}
