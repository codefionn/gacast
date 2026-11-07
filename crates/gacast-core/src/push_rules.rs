//! Push rules as the user sees them.
//!
//! A room either follows the account default or has its own [`NotificationMode`]. The
//! account keeps one default for direct messages and one for group rooms, a keyword list,
//! and whether `@room` mentions notify. All of it lives on the server; the adapter reports
//! what the server holds and core keeps it in [`AppState::room_modes`] and
//! [`AppState::push_rules`].

use crate::{AppState, RoomId};

/// How a room notifies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NotificationMode {
    /// Every message notifies.
    AllMessages,
    /// Only mentions of the user, keywords and (when on) `@room` notify.
    MentionsAndKeywords,
    /// Nothing notifies.
    Mute,
}

/// The account-wide push settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushRules {
    /// The default for rooms with exactly two members.
    pub dm_default: NotificationMode,
    /// The default for every other room.
    pub group_default: NotificationMode,
    /// The keywords that notify, in the order the server keeps them.
    pub keywords: Vec<String>,
    /// Whether an `@room` mention notifies (`.m.rule.roomnotif`).
    pub room_mention: bool,
}

impl Default for PushRules {
    /// The spec's default rules: every DM message notifies, group rooms only on mentions.
    fn default() -> Self {
        Self {
            dm_default: NotificationMode::AllMessages,
            group_default: NotificationMode::MentionsAndKeywords,
            keywords: Vec::new(),
            room_mention: true,
        }
    }
}

/// The room's own mode, `None` when it follows the account default.
pub fn room_mode(s: &AppState, room: &RoomId) -> Option<NotificationMode> {
    s.room_modes.get(room).copied()
}

/// Whether the user muted `room`.
pub fn is_muted(s: &AppState, room: &RoomId) -> bool {
    room_mode(s, room) == Some(NotificationMode::Mute)
}

/// A keyword as the server would store it: trimmed, `None` when nothing is left.
pub fn clean_keyword(keyword: &str) -> Option<String> {
    let k = keyword.trim();
    (!k.is_empty()).then(|| k.to_owned())
}
