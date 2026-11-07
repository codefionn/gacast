//! Power levels (`m.room.power_levels`): roles, the levels each action needs, and the checks
//! the editor runs before a change goes out.
//!
//! The one place that names levels and roles. Moderation and the member list use them too.

use std::collections::{BTreeMap, BTreeSet};

use crate::{Message, RoomId, UserId};

/// The level of the Admin role.
pub const ADMIN_LEVEL: i64 = 100;
/// The level of the Moderator role.
pub const MODERATOR_LEVEL: i64 = 50;
/// The level of the Default role.
pub const DEFAULT_LEVEL: i64 = 0;
/// The largest level the spec allows (a canonical JSON integer).
pub const MAX_LEVEL: i64 = (1 << 53) - 1;
/// The level of a room creator from room version 12 on, whose power has no limit. It is above
/// every level a power levels event can hold, so no one reaches a creator.
pub const CREATOR_LEVEL: i64 = i64::MAX;

/// A named role for a level. A creator has its own role but counts as an admin for permissions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// A room creator (room version 12 on), whose power has no limit.
    Creator,
    /// Level 100.
    Admin,
    /// Level 50.
    Moderator,
    /// Level 0.
    Default,
    /// Any other level.
    Custom(i64),
}

impl Role {
    #[must_use]
    pub fn of(level: i64) -> Self {
        match level {
            CREATOR_LEVEL => Self::Creator,
            ADMIN_LEVEL => Self::Admin,
            MODERATOR_LEVEL => Self::Moderator,
            DEFAULT_LEVEL => Self::Default,
            l => Self::Custom(l),
        }
    }

    /// The role the member list shows beside a member at `level`, in a room whose default
    /// user level is `users_default`. `None` at that default, unless it is Creator, Admin or Moderator.
    #[must_use]
    pub fn badge(level: i64, users_default: i64) -> Option<Self> {
        let role = Self::of(level);
        let named = matches!(role, Self::Creator | Self::Admin | Self::Moderator);
        (named || level != users_default).then_some(role)
    }

    /// The level of the role.
    #[must_use]
    pub fn level(self) -> i64 {
        match self {
            Self::Creator => CREATOR_LEVEL,
            Self::Admin => ADMIN_LEVEL,
            Self::Moderator => MODERATOR_LEVEL,
            Self::Default => DEFAULT_LEVEL,
            Self::Custom(l) => l,
        }
    }

    #[must_use]
    pub fn is_custom(self) -> bool {
        matches!(self, Self::Custom(_))
    }
}

/// A value the editor changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PowerField {
    /// The level of the member the editor was opened for.
    Member,
    /// Sending messages (`events_default`).
    Messages,
    Invite,
    Kick,
    Ban,
    /// Redacting other people's messages.
    Redact,
    /// Changing settings (`state_default`).
    Settings,
    /// Notifying the whole room (`notifications.room`).
    NotifyRoom,
}

/// The requirements the editor shows, in order.
pub const REQUIREMENTS: [PowerField; 7] = [
    PowerField::Messages,
    PowerField::Invite,
    PowerField::Kick,
    PowerField::Ban,
    PowerField::Redact,
    PowerField::Settings,
    PowerField::NotifyRoom,
];

/// The power levels of a room, as far as the editor uses them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerLevels {
    /// Users with a level of their own.
    pub users: BTreeMap<UserId, i64>,
    /// The creators of a room version 12 or later. Their level is [`CREATOR_LEVEL`], no
    /// event can change it, and they are not in `users`.
    pub creators: BTreeSet<UserId>,
    pub users_default: i64,
    pub messages: i64,
    pub invite: i64,
    pub kick: i64,
    pub ban: i64,
    pub redact: i64,
    pub settings: i64,
    pub notify_room: i64,
}

impl Default for PowerLevels {
    /// The spec's defaults for a room without `m.room.power_levels`.
    fn default() -> Self {
        Self {
            users: BTreeMap::new(),
            creators: BTreeSet::new(),
            users_default: 0,
            messages: 0,
            invite: 0,
            kick: 50,
            ban: 50,
            redact: 50,
            settings: 50,
            notify_room: 50,
        }
    }
}

impl PowerLevels {
    /// The level of `user`: [`CREATOR_LEVEL`] for a creator.
    #[must_use]
    pub fn level_of(&self, user: &UserId) -> i64 {
        if self.creators.contains(user) {
            return CREATOR_LEVEL;
        }
        self.users.get(user).copied().unwrap_or(self.users_default)
    }

    #[must_use]
    pub fn is_creator(&self, user: &UserId) -> bool {
        self.creators.contains(user)
    }

    /// Whether `own` may change the level of `member`: not a creator's, and nobody else's at
    /// or above their own level.
    #[must_use]
    pub fn may_set_member(&self, own: &UserId, member: &UserId) -> bool {
        !self.is_creator(member) && (member == own || self.level_of(member) < self.level_of(own))
    }

    /// Whether `own` may change the level `field` needs: only one at or below their own.
    #[must_use]
    pub fn may_set_requirement(&self, own: &UserId, field: PowerField) -> bool {
        self.requirement(field) <= self.level_of(own)
    }

    /// The level a requirement needs. `Member` has none and gives `users_default`.
    #[must_use]
    pub fn requirement(&self, field: PowerField) -> i64 {
        match field {
            PowerField::Member => self.users_default,
            PowerField::Messages => self.messages,
            PowerField::Invite => self.invite,
            PowerField::Kick => self.kick,
            PowerField::Ban => self.ban,
            PowerField::Redact => self.redact,
            PowerField::Settings => self.settings,
            PowerField::NotifyRoom => self.notify_room,
        }
    }

    pub fn set_requirement(&mut self, field: PowerField, level: i64) {
        let slot = match field {
            PowerField::Member => return,
            PowerField::Messages => &mut self.messages,
            PowerField::Invite => &mut self.invite,
            PowerField::Kick => &mut self.kick,
            PowerField::Ban => &mut self.ban,
            PowerField::Redact => &mut self.redact,
            PowerField::Settings => &mut self.settings,
            PowerField::NotifyRoom => &mut self.notify_room,
        };
        *slot = level;
    }

    /// How many users hold the Admin level or more, creators included.
    fn admins(&self) -> usize {
        let named = self
            .users
            .iter()
            .filter(|(u, l)| **l >= ADMIN_LEVEL && !self.creators.contains(*u))
            .count();
        named + self.creators.len()
    }

    /// These levels with `change` applied.
    #[must_use]
    pub fn with(&self, change: &PowerChange) -> Self {
        let mut next = self.clone();
        if let Some((user, level)) = &change.member {
            if *level == next.users_default {
                next.users.remove(user);
            } else {
                next.users.insert(user.clone(), *level);
            }
        }
        for (field, level) in &change.requirements {
            next.set_requirement(*field, *level);
        }
        next
    }
}

/// What the editor's form holds, as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerDraft {
    /// The member and the level typed for them.
    pub member: Option<(UserId, String)>,
    /// Each requirement and the level typed for it.
    pub requirements: Vec<(PowerField, String)>,
}

/// The values that change, as they go out. Only these are written over the room's current
/// power levels, so a change someone else made meanwhile stays.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PowerChange {
    pub member: Option<(UserId, i64)>,
    pub requirements: Vec<(PowerField, i64)>,
}

impl PowerChange {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.member.is_none() && self.requirements.is_empty()
    }
}

/// Why a draft cannot go out, and which field it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerProblem {
    pub field: PowerField,
    pub message: Message,
}

/// A change the user confirms before it goes out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerWarning {
    /// The user lowers their own level and may not get it back.
    LowerSelf,
    /// The change leaves the room with no admin.
    LastAdmin,
}

fn parse(field: PowerField, text: &str) -> Result<i64, PowerProblem> {
    let problem = |id| PowerProblem {
        field,
        message: Message::new(id),
    };
    let level: i64 = text
        .trim()
        .parse()
        .map_err(|_| problem("power.err.number"))?;
    if !(-MAX_LEVEL..=MAX_LEVEL).contains(&level) {
        return Err(problem("power.err.range"));
    }
    Ok(level)
}

/// Checks `draft` against `levels` for the user `own`, and gives what changes.
///
/// The user may only change values at or below their own level, to values at or below it,
/// and may not change another member who is at or above their level, nor a creator.
///
/// # Errors
/// The first field that is not a number, out of range or beyond the user's power.
pub fn check(
    levels: &PowerLevels,
    own: &UserId,
    draft: &PowerDraft,
) -> Result<PowerChange, PowerProblem> {
    let mine = levels.level_of(own);
    let above = |field| PowerProblem {
        field,
        message: Message::new("power.err.above_own").with("level", mine.to_string()),
    };
    let mut change = PowerChange::default();
    if let Some((user, text)) = &draft.member {
        let old = levels.level_of(user);
        if levels.is_creator(user) {
            // A creator's level is beyond any number the field takes: unchanged is fine.
            if text.trim() != old.to_string() {
                return Err(PowerProblem {
                    field: PowerField::Member,
                    message: Message::new("power.err.creator"),
                });
            }
        } else {
            let level = parse(PowerField::Member, text)?;
            if level != old {
                if !levels.may_set_member(own, user) {
                    return Err(PowerProblem {
                        field: PowerField::Member,
                        message: Message::new("power.err.peer"),
                    });
                }
                if level > mine {
                    return Err(above(PowerField::Member));
                }
                change.member = Some((user.clone(), level));
            }
        }
    }
    for (field, text) in &draft.requirements {
        let level = parse(*field, text)?;
        let old = levels.requirement(*field);
        if level != old {
            if level > mine || !levels.may_set_requirement(own, *field) {
                return Err(above(*field));
            }
            change.requirements.push((*field, level));
        }
    }
    Ok(change)
}

/// The warning `change` needs before it goes out, if any. The last admin wins over lowering
/// oneself, as it is the one that cannot be undone by anyone.
#[must_use]
pub fn warning(levels: &PowerLevels, own: &UserId, change: &PowerChange) -> Option<PowerWarning> {
    let next = levels.with(change);
    if levels.admins() > 0 && next.admins() == 0 {
        return Some(PowerWarning::LastAdmin);
    }
    (next.level_of(own) < levels.level_of(own)).then_some(PowerWarning::LowerSelf)
}

/// Where the editor is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PowerDialogState {
    /// The room's levels are on their way.
    Loading,
    /// They could not be read.
    LoadFailed(Message),
    /// The user edits. `problem` is what stopped the last save.
    Editing { problem: Option<PowerProblem> },
    /// The save waits for the user to confirm this warning.
    Confirm(PowerWarning),
    /// The change is on its way.
    Saving,
    /// The server refused the change.
    Failed(Message),
}

/// The levels as the adapter read them, with who the user is and whether they may change them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedPowers {
    pub levels: PowerLevels,
    pub own: UserId,
    /// The user may send `m.room.power_levels`.
    pub editable: bool,
}

/// The power levels editor of a room, opened for a member or for the room alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerDialog {
    pub room: RoomId,
    pub member: Option<UserId>,
    pub loaded: Option<LoadedPowers>,
    pub state: PowerDialogState,
}

impl PowerDialog {
    /// The controls take input: the levels are there, the user may change them and no save
    /// is on its way.
    #[must_use]
    pub fn editable(&self) -> bool {
        self.loaded.as_ref().is_some_and(|l| l.editable)
            && matches!(
                self.state,
                PowerDialogState::Editing { .. } | PowerDialogState::Failed(_)
            )
    }
}
