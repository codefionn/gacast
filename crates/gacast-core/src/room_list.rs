//! Room tags and room upgrades as the room list sees them.
//!
//! [`RoomTag`] is the one notable tag a room carries (`m.favourite` or `m.lowpriority`), and
//! [`Replacement`] links a room to the room that replaced it and to the room it replaced.
//! [`arrange`] puts a list of rooms in the order the list shows them: favourites first, low
//! priority last, the rest in between, each group in the order it came in. A room that was
//! replaced by a room the user has joined leaves the list but stays in core's state, so its
//! history can still open from the new room's link.

use std::collections::BTreeMap;

use crate::{AppState, Membership, RoomId, RoomSummary};

/// The tag of a room that moves it in the room list. The two exclude each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RoomTag {
    /// `m.favourite`: the room sorts to the top of its list.
    Favourite,
    /// `m.lowpriority`: the room sorts to the bottom of its list.
    LowPriority,
}

/// How a room is tied to a room upgrade.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Replacement {
    /// The room that replaced this one, from its `m.room.tombstone`. `Some` means the room is
    /// closed: its composer is off and a banner points to the new room.
    pub successor: Option<RoomId>,
    /// The room this one replaced, from the `predecessor` of its `m.room.create`.
    pub predecessor: Option<RoomId>,
    /// Servers that can help the user's homeserver join the successor, such as the server of
    /// whoever sent the tombstone. Empty when the room was not replaced or the user is in
    /// the successor already. The adapter reads them again when it joins.
    pub via: Vec<String>,
}

impl Replacement {
    /// Neither link is set.
    pub fn is_empty(&self) -> bool {
        self.successor.is_none() && self.predecessor.is_none()
    }
}

/// The tag of `room`, if it has one.
pub fn tag_of(s: &AppState, room: &RoomId) -> Option<RoomTag> {
    s.room_tags.get(room).copied()
}

/// The room that replaced `room`, if it was replaced.
pub fn successor_of<'a>(s: &'a AppState, room: &RoomId) -> Option<&'a RoomId> {
    s.replacements.get(room)?.successor.as_ref()
}

/// The room `room` replaced, if it is the new room of an upgrade.
pub fn predecessor_of<'a>(s: &'a AppState, room: &RoomId) -> Option<&'a RoomId> {
    s.replacements.get(room)?.predecessor.as_ref()
}

/// Whether the user is a joined member of `room`.
pub fn is_joined(s: &AppState, room: &RoomId) -> bool {
    s.rooms
        .iter()
        .any(|r| &r.id == room && r.membership == Membership::Joined)
}

/// Whether `room` was replaced by a room the user has joined, so the list leaves it out.
pub fn replaced_and_joined(s: &AppState, room: &RoomId) -> bool {
    successor_of(s, room).is_some_and(|next| is_joined(s, next))
}

/// `rooms` in the order the list shows them, without the replaced rooms whose new room the
/// user has joined.
pub fn arrange(s: &AppState, rooms: Vec<RoomSummary>) -> Vec<RoomSummary> {
    arrange_with(&s.room_tags, rooms, |r| replaced_and_joined(s, &r.id))
}

fn arrange_with(
    tags: &BTreeMap<RoomId, RoomTag>,
    rooms: Vec<RoomSummary>,
    hidden: impl Fn(&RoomSummary) -> bool,
) -> Vec<RoomSummary> {
    let mut rooms: Vec<RoomSummary> = rooms.into_iter().filter(|r| !hidden(r)).collect();
    // `sort_by_key` is stable, so each group keeps the order it came in.
    rooms.sort_by_key(|r| match tags.get(&r.id) {
        Some(RoomTag::Favourite) => 0,
        None => 1,
        Some(RoomTag::LowPriority) => 2,
    });
    rooms
}
