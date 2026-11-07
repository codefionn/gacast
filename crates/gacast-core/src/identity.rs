//! Identities of other users: whether they are verified, whether their
//! identity changed, and their devices. The side panels and the sender marks
//! read these.

use std::collections::BTreeMap;

use crate::id::UserId;
use crate::state::AppState;

/// One device of another user, as this session sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceTrust {
    pub device_id: String,
    pub display_name: Option<String>,
    /// This session trusts the device, directly or through the user's verified identity.
    pub verified: bool,
}

/// What this session knows about one user's cross-signing identity.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Identity {
    /// The user's current identity is verified by this account.
    pub verified: bool,
    /// The user was verified once. With `verified` false this is a verification violation:
    /// the identity changed after the user verified it.
    pub was_verified: bool,
    /// The identity changed and the user did not accept the new one yet (pin violation). Core
    /// fills this from the room warnings, the adapter sends `false`.
    pub needs_approval: bool,
    /// Sorted by device id.
    pub devices: Vec<DeviceTrust>,
}

impl Identity {
    /// A verification violation: verified before, not now.
    pub fn verification_violation(&self) -> bool {
        self.was_verified && !self.verified
    }
}

/// A member of a room, for the member list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub user: UserId,
    pub name: Option<String>,
    /// The `mxc://` uri of the member's picture in the room.
    pub avatar: Option<String>,
}

/// The users of one room whose identity changed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RoomViolations {
    pub users: Vec<UserId>,
    /// The part of `users` that was verified before the change.
    pub was_verified: Vec<UserId>,
}

impl AppState {
    /// Whether `user`'s identity changed in any joined encrypted room: `Some(true)` when they
    /// were verified before (verification violation), `Some(false)` for a pin violation.
    pub fn identity_violation(&self, user: &UserId) -> Option<bool> {
        let mut found = None;
        for v in self.violations.values() {
            if v.users.contains(user) {
                if v.was_verified.contains(user) {
                    return Some(true);
                }
                found = Some(false);
            }
        }
        found
    }

    /// The identity change of `user` from the room warnings or, before those report, from the
    /// loaded identity itself. Same values as `identity_violation`.
    pub fn user_violation(&self, user: &UserId) -> Option<bool> {
        self.identity_violation(user).or_else(|| {
            self.identity(user).and_then(|i| {
                if i.verification_violation() {
                    Some(true)
                } else if i.needs_approval {
                    Some(false)
                } else {
                    None
                }
            })
        })
    }

    /// Every user with an identity change in any joined encrypted room, in id order, with
    /// whether they were verified before.
    pub fn violating_users(&self) -> Vec<(UserId, bool)> {
        let mut all: BTreeMap<UserId, bool> = BTreeMap::new();
        for v in self.violations.values() {
            for u in &v.users {
                let was = v.was_verified.contains(u);
                let slot = all.entry(u.clone()).or_insert(false);
                *slot |= was;
            }
        }
        all.into_iter().collect()
    }

    /// The members of the open room, once the adapter listed them.
    pub fn open_members(&self) -> Option<&[Member]> {
        match (&self.timeline, &self.members) {
            (Some((open, _)), Some((room, list))) if open == room => Some(list),
            _ => None,
        }
    }

    /// The identity of `user`, if loaded.
    pub fn identity(&self, user: &UserId) -> Option<&Identity> {
        self.identities.get(user)
    }
}

/// Copies the warnings of the open room into the banner fields. Returns whether they changed.
pub(crate) fn project_open_room(s: &mut AppState) -> bool {
    let (users, was) = match &s.timeline {
        Some((open, _)) => s
            .violations
            .get(open)
            .map(|v| (v.users.clone(), v.was_verified.clone()))
            .unwrap_or_default(),
        None => Default::default(),
    };
    let changed = s.trust.identity_warnings != users || s.trust.identity_was_verified != was;
    s.trust.identity_warnings = users;
    s.trust.identity_was_verified = was;
    changed
}

/// Sets `needs_approval` of every loaded identity from the room warnings. Returns the users
/// whose identity changed.
pub(crate) fn refresh_approval(s: &mut AppState) -> Vec<UserId> {
    let mut changed = Vec::new();
    let flags: Vec<(UserId, bool)> = s
        .identities
        .keys()
        .map(|u| (u.clone(), s.identity_violation(u) == Some(false)))
        .collect();
    for (user, need) in flags {
        if let Some(i) = s.identities.get_mut(&user)
            && i.needs_approval != need
        {
            i.needs_approval = need;
            changed.push(user);
        }
    }
    changed
}
