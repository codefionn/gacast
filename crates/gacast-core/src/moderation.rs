//! Moderation: roles from the power levels, kick, ban and unban with a reason, and reports of
//! a message or a room (the spec'd report endpoints).
//!
//! Core decides what the user may do from the room's power levels, which the adapter reports
//! with [`crate::Event::ModerationChanged`]. Levels and roles come from [`crate::power`]; a
//! room version 12 creator is at [`crate::CREATOR_LEVEL`]. The server decides again; core only keeps the
//! menu from offering what the server would refuse.

use std::collections::HashMap;

use crate::{EventId, Member, Message, Role, RoomId, UserId};

/// A moderation step against one member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModerationAction {
    Kick,
    Ban,
    Unban,
}

/// The power levels and banned members of one room, as the adapter read them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moderation {
    pub room: RoomId,
    /// The user's own level.
    pub own: i64,
    /// The level the room needs to kick.
    pub kick: i64,
    /// The level the room needs to ban. Unbanning needs this and `kick`.
    pub ban: i64,
    /// The level of a user the power levels do not name.
    pub users_default: i64,
    /// Every user the power levels name, with their level.
    pub levels: HashMap<UserId, i64>,
    /// The banned members, sorted like the member list.
    pub banned: Vec<Member>,
}

impl Moderation {
    /// The level of `user`.
    #[must_use]
    pub fn level(&self, user: &UserId) -> i64 {
        self.levels.get(user).copied().unwrap_or(self.users_default)
    }

    /// The role of `user`, or `None` at the default level.
    #[must_use]
    pub fn role(&self, user: &UserId) -> Option<Role> {
        Role::badge(self.level(user), self.users_default)
    }

    /// Whether `user` is banned.
    #[must_use]
    pub fn is_banned(&self, user: &UserId) -> bool {
        self.banned.iter().any(|m| m.user == *user)
    }

    /// Whether the user may do `action` to `target`: the user's level reaches the room's
    /// level for it and the target's level is lower than the user's. Kick and ban are for
    /// members who are not banned, unban only for banned ones. An unban moves the member
    /// from ban to leave, which the auth rules let through only at both the ban and the kick
    /// level.
    #[must_use]
    pub fn allows(&self, action: ModerationAction, target: &UserId) -> bool {
        let needed = match action {
            ModerationAction::Kick => self.kick,
            ModerationAction::Ban => self.ban,
            ModerationAction::Unban => self.ban.max(self.kick),
        };
        let banned = self.is_banned(target);
        let fits = match action {
            ModerationAction::Kick | ModerationAction::Ban => !banned,
            ModerationAction::Unban => banned,
        };
        fits && self.own >= needed && self.level(target) < self.own
    }

    /// The actions the user may take against `target`, in menu order.
    #[must_use]
    pub fn actions(&self, target: &UserId) -> Vec<ModerationAction> {
        [
            ModerationAction::Kick,
            ModerationAction::Ban,
            ModerationAction::Unban,
        ]
        .into_iter()
        .filter(|a| self.allows(*a, target))
        .collect()
    }
}

/// Where a moderation or report dialog is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogState {
    /// The user types a reason.
    Editing,
    /// The request is on its way.
    Sending,
    /// The server refused. The user may try again.
    Failed(Message),
}

/// The open Kick, Ban or Unban dialog. Kept in `AppState::moderation_dialog`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModerationDialog {
    pub room: RoomId,
    pub user: UserId,
    /// The member's display name, if they set one.
    pub name: Option<String>,
    pub action: ModerationAction,
    pub state: DialogState,
}

/// What a report is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportTarget {
    /// The whole room (`/rooms/{roomId}/report`, Matrix 1.13).
    Room,
    /// One event (`/rooms/{roomId}/report/{eventId}`).
    Event(EventId),
}

/// The open Report dialog. Kept in `AppState::report`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportDialog {
    pub room: RoomId,
    pub target: ReportTarget,
    pub state: DialogState,
}
