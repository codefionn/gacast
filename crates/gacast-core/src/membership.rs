//! Leaving a room and inviting someone to it: the two dialogs, what the adapter reports about
//! the user's rights in a room, and the debounce of the user directory search.
//!
//! Core keeps the debounce as a pure state machine. The adapter owns the clock and the timer,
//! as for typing, and feeds both in as milliseconds.

use crate::id::{RoomId, UserId};
use crate::message::Message;
use crate::model::MediaRef;

/// How long the user directory search waits after the last keystroke.
pub const USER_SEARCH_DEBOUNCE_MS: u64 = 300;

/// How many people one user directory search asks for.
pub const USER_SEARCH_LIMIT: u64 = 10;

/// What the room's state says about the user and the room, for the leave warnings and the
/// Invite button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RoomRights {
    /// The power levels let the user invite.
    pub can_invite: bool,
    /// The user has power 100 and no other joined member has as much: once they leave, no one
    /// can change the room's settings.
    pub last_admin: bool,
    /// Anyone can join (join rule `public`). Otherwise coming back needs an invite.
    pub public: bool,
}

/// The Leave question about a joined room. Kept in `AppState::leave`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaveDialog {
    pub room: RoomId,
    /// The room's name when the dialog opened.
    pub name: String,
    /// It is a space: leaving it keeps the user in its rooms, and the dialog says so.
    pub space: bool,
    /// `None` until the adapter reports them; the dialog warns once it knows.
    pub rights: Option<RoomRights>,
    /// The leave is on its way.
    pub leaving: bool,
    /// Why the last leave failed.
    pub error: Option<Message>,
}

/// One person the Invite dialog offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserProfile {
    pub user: UserId,
    pub name: Option<String>,
    pub avatar: Option<MediaRef>,
}

impl UserProfile {
    /// The name to show: the display name, else the user id.
    #[must_use]
    pub fn shown_name(&self) -> &str {
        self.name
            .as_deref()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or(self.user.as_str())
    }
}

/// Where the user directory search of the Invite dialog is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserSearch {
    /// Nothing typed.
    Empty,
    /// The search for the typed text is waiting or running.
    Searching,
    /// The people the server found for the typed text.
    Found(Vec<UserProfile>),
    /// The search failed.
    Failed(Message),
}

/// The Invite dialog of a room. Kept in `AppState::invite`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteDialog {
    pub room: RoomId,
    /// What the user typed, trimmed.
    pub query: String,
    pub search: UserSearch,
    /// The person picked for the preview, before Send invite.
    pub picked: Option<UserProfile>,
    /// The invite is on its way.
    pub sending: bool,
    /// Why the last invite failed.
    pub error: Option<Message>,
}

/// Whether `text` is a whole Matrix user id, `@name:server`.
#[must_use]
pub fn is_user_id(text: &str) -> bool {
    let text = text.trim();
    text.starts_with('@')
        && !text.contains(char::is_whitespace)
        && text
            .split_once(':')
            .is_some_and(|(local, server)| local.len() > 1 && !server.is_empty())
}

/// Holds back the user directory search until the user stops typing for
/// [`USER_SEARCH_DEBOUNCE_MS`]. Each keystroke gets a ticket; only the newest ticket fires.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchDebounce {
    /// The newest ticket and when its keystroke came.
    latest: Option<(u64, u64)>,
    next: u64,
}

impl SearchDebounce {
    /// A keystroke at `now`. Returns its ticket and how long to wait before asking
    /// [`SearchDebounce::due`].
    pub fn input(&mut self, now: u64) -> (u64, u64) {
        self.next += 1;
        self.latest = Some((self.next, now));
        (self.next, USER_SEARCH_DEBOUNCE_MS)
    }

    /// The timer of `ticket` fired at `now`: true when no keystroke came after it and the quiet
    /// time has passed. A ticket fires once.
    pub fn due(&mut self, ticket: u64, now: u64) -> bool {
        match self.latest {
            Some((t, at)) if t == ticket && now.saturating_sub(at) >= USER_SEARCH_DEBOUNCE_MS => {
                self.latest = None;
                true
            }
            _ => false,
        }
    }
}
