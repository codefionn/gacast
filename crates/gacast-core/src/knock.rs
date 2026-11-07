//! Knocking: the requests to join a knock room that its members answer, and the user's own
//! "Ask to join" on a room whose join rule is `knock`.

use crate::{Message, PublicRoom, RoomId, UserId};

/// Someone who knocked on a room and waits for an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnockRequest {
    pub user: UserId,
    /// Their display name in the knock event, if they gave one.
    pub name: Option<String>,
    /// Their avatar as an `mxc` URI, if they gave one.
    pub avatar: Option<String>,
    /// Why they want in, if they said.
    pub reason: Option<String>,
}

/// The requests to join one room, and what the user may answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnockRequests {
    pub room: RoomId,
    /// Sorted by name, then id.
    pub requests: Vec<KnockRequest>,
    /// The user may invite, so Approve shows.
    pub can_invite: bool,
    /// The user may kick, so Deny shows.
    pub can_kick: bool,
}

impl KnockRequests {
    /// The request of `user`, if they knocked.
    #[must_use]
    pub fn of(&self, user: &UserId) -> Option<&KnockRequest> {
        self.requests.iter().find(|r| r.user == *user)
    }
}

/// Where the Ask to join preview is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KnockState {
    /// The user can write a reason and ask.
    Editing,
    /// The knock is on its way.
    Sending,
    /// The server has the knock. A member has to let the user in.
    Pending,
    /// The knock did not go, and why.
    Failed(Message),
}

/// The Ask to join preview of a room whose join rule is `knock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnockDialog {
    pub room: PublicRoom,
    pub state: KnockState,
}

impl KnockDialog {
    /// The address the knock goes to: the alias when the room has one, else its id.
    #[must_use]
    pub fn address(&self) -> String {
        self.room
            .alias
            .clone()
            .unwrap_or_else(|| self.room.id.as_str().to_owned())
    }
}

/// A reason with its blanks trimmed, or none when nothing is left.
#[must_use]
pub fn reason(text: &str) -> Option<String> {
    let t = text.trim();
    (!t.is_empty()).then(|| t.to_owned())
}
