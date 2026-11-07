//! Mentions: pills in a message that name a user, a room or everyone in the room. The composer
//! offers them as the user types `@` or `#`, a send carries them, and a received message marks
//! them so the timeline can draw chips.

use crate::{AppState, Membership, RoomId, UserId};

/// What a pill points at.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MentionTarget {
    User(UserId),
    /// A room, by its alias (`#name:server`) or, without one, its id.
    Room(String),
    /// Everyone in the room: `@room`.
    Everyone,
}

/// A pill: the bytes `start..end` of a message's text name `target`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mention {
    pub start: usize,
    pub end: usize,
    pub target: MentionTarget,
}

/// The words of the `@room` pill, the same in every language: other clients read them.
pub const EVERYONE: &str = "@room";

/// How many suggestions the composer lists at most.
pub const MAX_SUGGESTIONS: usize = 8;

/// One row of the composer's autocomplete: the words the pick puts into the draft, and what
/// they point at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionSuggestion {
    pub label: String,
    /// The user id or room address under the label. Empty for `@room`.
    pub detail: String,
    pub target: MentionTarget,
    /// What picks the avatar's colour: the room's id for a room, so its badge has the colour
    /// it has in the room list; the user id for a person; empty for `@room`.
    pub seed: String,
}

/// Finds each pill's words in `body`, in order, each after the one before. A pill whose words
/// the user deleted is left out.
#[must_use]
pub fn locate_mentions(body: &str, pills: &[(String, MentionTarget)]) -> Vec<Mention> {
    let mut out = Vec::new();
    let mut from = 0;
    for (words, target) in pills {
        if words.is_empty() {
            continue;
        }
        let found = body
            .get(from..)
            .and_then(|rest| rest.find(words.as_str()))
            .map(|at| from + at)
            // Out of order: look from the start, past any pill already placed there.
            .or_else(|| {
                let mut at = 0;
                while let Some(i) = body.get(at..).and_then(|r| r.find(words.as_str())) {
                    let start = at + i;
                    let end = start + words.len();
                    if !out.iter().any(|m: &Mention| start < m.end && m.start < end) {
                        return Some(start);
                    }
                    at = end;
                }
                None
            });
        if let Some(start) = found {
            let end = start + words.len();
            out.push(Mention {
                start,
                end,
                target: target.clone(),
            });
            from = end;
        }
    }
    out.sort_by_key(|m| m.start);
    out
}

/// Whether every pill lies inside `body` on character bounds and none overlaps another.
#[must_use]
pub fn mentions_fit(body: &str, mentions: &[Mention]) -> bool {
    let mut sorted: Vec<&Mention> = mentions.iter().collect();
    sorted.sort_by_key(|m| m.start);
    let mut last = 0;
    sorted.iter().all(|m| {
        let ok = m.start < m.end
            && m.start >= last
            && m.end <= body.len()
            && body.is_char_boundary(m.start)
            && body.is_char_boundary(m.end);
        last = m.end;
        ok
    })
}

/// The suggestions for `query` typed after `@` (`rooms` false: members of `room`, and `@room`
/// when the user may notify it) or after `#` (`rooms` true: joined rooms). A member list that
/// has not loaded yet gives no members.
#[must_use]
pub fn mention_suggestions(
    s: &AppState,
    room: &RoomId,
    query: &str,
    rooms: bool,
) -> Vec<MentionSuggestion> {
    let q = query.to_lowercase();
    let hit = |text: &str| text.to_lowercase().contains(&q);
    let mut out = Vec::new();
    if rooms {
        for r in s
            .rooms
            .iter()
            .filter(|r| r.membership == Membership::Joined && !r.is_dm)
        {
            let address = r.alias.clone().unwrap_or_else(|| r.id.as_str().to_owned());
            if hit(&r.name) || hit(&address) {
                out.push(MentionSuggestion {
                    label: address.clone(),
                    detail: r.name.clone(),
                    target: MentionTarget::Room(address),
                    seed: r.id.as_str().to_owned(),
                });
            }
        }
    } else {
        let may_notify = s
            .rooms
            .iter()
            .find(|r| r.id == *room)
            .is_some_and(|r| r.can_notify_room);
        if may_notify && "room".starts_with(&q) {
            out.push(MentionSuggestion {
                label: EVERYONE.to_owned(),
                detail: String::new(),
                seed: String::new(),
                target: MentionTarget::Everyone,
            });
        }
        if let Some((open, members)) = &s.members
            && open == room
        {
            let me = s.active_account.clone().map(UserId::from);
            for m in members.iter().filter(|m| Some(&m.user) != me.as_ref()) {
                let name = m
                    .name
                    .clone()
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or_else(|| m.user.as_str().to_owned());
                if hit(&name) || hit(m.user.as_str()) {
                    out.push(MentionSuggestion {
                        label: name,
                        detail: m.user.as_str().to_owned(),
                        seed: m.user.as_str().to_owned(),
                        target: MentionTarget::User(m.user.clone()),
                    });
                }
            }
        } else if let Some((open, items)) = &s.timeline
            && open == room
        {
            // The member list is still on its way: the people who wrote in the loaded part
            // of the room are members too, newest first, so "@bo" finds Bob at once.
            let me = s.active_account.clone().map(UserId::from);
            let mut seen: Vec<&UserId> = Vec::new();
            for item in items.iter().rev() {
                if Some(&item.sender) == me.as_ref() || seen.contains(&&item.sender) {
                    continue;
                }
                seen.push(&item.sender);
                let name = item
                    .sender_name
                    .clone()
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or_else(|| item.sender.as_str().to_owned());
                if hit(&name) || hit(item.sender.as_str()) {
                    out.push(MentionSuggestion {
                        label: name,
                        detail: item.sender.as_str().to_owned(),
                        seed: item.sender.as_str().to_owned(),
                        target: MentionTarget::User(item.sender.clone()),
                    });
                }
            }
        }
    }
    out.truncate(MAX_SUGGESTIONS);
    out
}
