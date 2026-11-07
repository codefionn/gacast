//! The options of a new room or space, their defaults and their validation.
//!
//! The New room dialog builds a [`NewRoom`] and sends it as `Command::CreateRoom`. Core checks it
//! before anything is pending and keeps the first problem as a [`RoomProblem`] that names the
//! field to show it next to.

use crate::{Message, RoomId, UserId};

/// What the new thing is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomKind {
    Room,
    Space,
}

/// Who can join.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Invite only.
    Private,
    /// Anyone in the parent space can join (a restricted join rule).
    SpaceMembers,
    /// People can ask, and members let them in (a knock join rule).
    Knock,
    /// Anyone can find and join it. It is published to the room directory.
    Public,
}

/// The options for one room or space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRoom {
    pub kind: RoomKind,
    pub name: String,
    pub topic: Option<String>,
    pub access: Access,
    /// The local part of the public address, with no `#` and no server. Only used for
    /// [`Access::Public`].
    pub alias: Option<String>,
    pub encrypted: bool,
    /// Whether people on other servers can join. Off sets `m.federate: false`.
    pub federate: bool,
    /// Extra creators with full control, besides the user. Setting any asks for room version 12.
    pub founders: Vec<UserId>,
    /// The space the room goes in.
    pub parent: Option<RoomId>,
}

/// The form field a problem belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomField {
    Name,
    Access,
    Alias,
    Founders,
    Encryption,
}

/// The first problem with a [`NewRoom`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomProblem {
    pub field: RoomField,
    pub message: Message,
}

/// The longest local part of an address the form accepts.
pub const MAX_ALIAS: usize = 80;

/// The access a new room starts with: the parent's members when there is a parent, else private.
#[must_use]
pub fn default_access(parent: Option<&RoomId>) -> Access {
    if parent.is_some() {
        Access::SpaceMembers
    } else {
        Access::Private
    }
}

/// Encryption is on, except for spaces and public rooms.
#[must_use]
pub fn default_encrypted(kind: RoomKind, access: Access) -> bool {
    kind == RoomKind::Room && access != Access::Public
}

impl NewRoom {
    /// A room with the defaults for `parent`.
    #[must_use]
    pub fn room(name: impl Into<String>, parent: Option<RoomId>) -> Self {
        Self::new(RoomKind::Room, name, parent)
    }

    /// A space with the defaults. It starts at the top level, in no space.
    #[must_use]
    pub fn space(name: impl Into<String>) -> Self {
        Self::new(RoomKind::Space, name, None)
    }

    fn new(kind: RoomKind, name: impl Into<String>, parent: Option<RoomId>) -> Self {
        let access = default_access(parent.as_ref());
        Self {
            kind,
            name: name.into(),
            topic: None,
            access,
            alias: None,
            encrypted: default_encrypted(kind, access),
            federate: true,
            founders: Vec::new(),
            parent,
        }
    }

    /// The same options with another access and the encryption default that goes with it.
    #[must_use]
    pub fn with_access(mut self, access: Access) -> Self {
        self.access = access;
        self.encrypted = default_encrypted(self.kind, access);
        self
    }

    /// Whether the request must ask for room version 12.
    #[must_use]
    pub fn needs_founders(&self) -> bool {
        !self.founders.is_empty()
    }

    /// The first problem, or `None` when the options can be sent. `me` is the signed-in user.
    /// `knock_offered` is whether the server's room versions have the knock join rule.
    #[must_use]
    pub fn problem(&self, me: Option<&UserId>, knock_offered: bool) -> Option<RoomProblem> {
        let fail = |field, id: &'static str| {
            Some(RoomProblem {
                field,
                message: id.into(),
            })
        };
        if self.name.trim().is_empty() {
            return fail(RoomField::Name, "room.err.name");
        }
        if self.access == Access::SpaceMembers && self.parent.is_none() {
            return fail(RoomField::Access, "room.err.needs_space");
        }
        if self.access == Access::Knock && !knock_offered {
            return fail(RoomField::Access, "room.err.no_knock");
        }
        if self.access == Access::Public {
            let alias = self.alias.as_deref().map_or("", str::trim);
            if alias.is_empty() {
                return fail(RoomField::Alias, "room.err.alias_required");
            }
            if !alias_is_well_formed(alias) {
                return Some(RoomProblem {
                    field: RoomField::Alias,
                    message: Message::new("room.err.alias_chars").with("max", MAX_ALIAS),
                });
            }
        }
        for (i, founder) in self.founders.iter().enumerate() {
            if Some(founder) == me {
                return fail(RoomField::Founders, "room.err.founder_is_you");
            }
            if self.founders[..i].contains(founder) {
                return Some(RoomProblem {
                    field: RoomField::Founders,
                    message: Message::new("room.err.founder_twice").with("user", founder.as_str()),
                });
            }
        }
        if self.kind == RoomKind::Space && self.encrypted {
            return fail(RoomField::Encryption, "room.err.space_encrypted");
        }
        None
    }
}

/// Lowercase letters, digits and `. _ - =`, at most [`MAX_ALIAS`] long.
#[must_use]
pub fn alias_is_well_formed(alias: &str) -> bool {
    !alias.is_empty()
        && alias.len() <= MAX_ALIAS
        && alias.chars().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-' | '=')
        })
}
