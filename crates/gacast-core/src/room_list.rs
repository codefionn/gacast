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

/// How the room list shows its two groups of rooms: the rooms for calls ("Voice rooms") and
/// the rooms for chat. Saved for the account, as a device setting, while it is not the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomGroups {
    /// The voice rooms come before the rooms for chat. On by default.
    pub voice_first: bool,
    /// The voice rooms are folded under their caption.
    pub voice_folded: bool,
    /// The rooms for chat are folded under their caption. Only a list that has voice rooms
    /// too has that caption.
    pub chats_folded: bool,
}

impl Default for RoomGroups {
    fn default() -> Self {
        Self {
            voice_first: true,
            voice_folded: false,
            chats_folded: false,
        }
    }
}

impl RoomGroups {
    const CHATS_FIRST: &'static str = "chats_first";
    const VOICE_FOLDED: &'static str = "voice_folded";
    const CHATS_FOLDED: &'static str = "chats_folded";

    /// The stored form: the words for what differs from the default, comma separated. `None`
    /// for the default, which is not stored.
    #[must_use]
    pub fn encode(self) -> Option<String> {
        let words: Vec<&str> = [
            (!self.voice_first).then_some(Self::CHATS_FIRST),
            self.voice_folded.then_some(Self::VOICE_FOLDED),
            self.chats_folded.then_some(Self::CHATS_FOLDED),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!words.is_empty()).then(|| words.join(","))
    }

    /// Reads what [`Self::encode`] wrote. Absent, and any word it does not know, is the
    /// default.
    #[must_use]
    pub fn decode(stored: Option<&str>) -> Self {
        let mut groups = Self::default();
        for word in stored.unwrap_or_default().split(',').map(str::trim) {
            match word {
                Self::CHATS_FIRST => groups.voice_first = false,
                Self::VOICE_FOLDED => groups.voice_folded = true,
                Self::CHATS_FOLDED => groups.chats_folded = true,
                _ => {}
            }
        }
        groups
    }
}

#[cfg(test)]
mod groups_tests {
    use super::RoomGroups;

    #[test]
    fn the_default_is_not_stored_and_each_change_round_trips() {
        assert_eq!(RoomGroups::default().encode(), None);
        assert_eq!(RoomGroups::decode(None), RoomGroups::default());
        let all = RoomGroups {
            voice_first: false,
            voice_folded: true,
            chats_folded: true,
        };
        assert_eq!(
            all.encode().as_deref(),
            Some("chats_first,voice_folded,chats_folded")
        );
        assert_eq!(RoomGroups::decode(all.encode().as_deref()), all);
        let folded = RoomGroups {
            voice_folded: true,
            ..RoomGroups::default()
        };
        assert_eq!(RoomGroups::decode(folded.encode().as_deref()), folded);
        assert_eq!(
            RoomGroups::decode(Some("later_word")),
            RoomGroups::default()
        );
    }
}
