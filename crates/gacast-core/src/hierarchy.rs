//! Browse rooms: the rooms and sub-spaces a space lists in its `/hierarchy`.
//!
//! The adapter reads the hierarchy one page at a time, one level deep, and answers with
//! [`crate::Event::HierarchyPage`]. Core keeps the pages of the space that is browsed and
//! orders them: suggested children first, then the server's order. A later page can bring a
//! suggested child, which then moves up among the suggested ones; the rest keep their place.
//!
//! Only the first page carries the space's own `m.space.child` links. Core keeps them and
//! gives a child on a later page its `suggested` flag and `via` servers from them, so an
//! unjoined space keeps its order past page one.
//!
//! Each answer echoes the space and the token it was asked from. Only the answer to the
//! request on its way ends the pending state or shows an error, so a page of a space browsed
//! before, or of a request since replaced, changes nothing.
//!
//! Joining a child runs per row. The row says it is joining until
//! [`crate::Event::SpaceChildJoined`] comes back, then it offers Open. A failed join keeps
//! its error on that row only, so the other Join buttons stay usable.

use std::collections::{BTreeMap, BTreeSet};

use crate::{Message, RoomId};

/// One child of a browsed space, as its `/hierarchy` chunk describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceChild {
    pub id: RoomId,
    pub name: Option<String>,
    pub alias: Option<String>,
    pub topic: Option<String>,
    pub members: u64,
    pub is_space: bool,
    /// The space's `m.space.child` event marks it as suggested.
    pub suggested: bool,
    /// The user was in the room when the page was read.
    pub joined: bool,
    /// Servers that can help to join, from the `m.space.child` event.
    pub via: Vec<String>,
}

impl SpaceChild {
    /// The name, else the alias, else the room id.
    #[must_use]
    pub fn title(&self) -> String {
        self.name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .or_else(|| self.alias.clone())
            .unwrap_or_else(|| self.id.as_str().to_owned())
    }
}

/// What the browsed space's `m.space.child` event says of one child.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChildLink {
    pub suggested: bool,
    /// Servers that can help to join.
    pub via: Vec<String>,
}

/// A space on the way into the browsed one: the top-level space first, the browsed one last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub id: RoomId,
    pub name: String,
}

/// One answer to a page request, as [`crate::Event::HierarchyPage`] carries it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Page {
    /// The children on the page. The space itself is left out.
    pub rooms: Vec<SpaceChild>,
    /// The token of the page after this one.
    pub next: Option<String>,
    /// The space's `m.space.child` links. Only a first page has them.
    pub links: BTreeMap<RoomId, ChildLink>,
    /// Why the page could not be read. The other fields are empty then.
    pub error: Option<Message>,
}

/// What Browse rooms shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HierarchyState {
    /// The spaces browsed into. Empty when nothing is browsed.
    pub trail: Vec<Crumb>,
    /// The children read so far, suggested first.
    pub rooms: Vec<SpaceChild>,
    /// The first page arrived, or failed.
    pub loaded: bool,
    /// The token of the next page. `None` when the last page is in.
    pub next: Option<String>,
    /// The children being joined.
    pub joining: BTreeSet<RoomId>,
    /// The children joined since the page was read.
    pub joined: BTreeSet<RoomId>,
    /// Why a join failed, per child.
    pub join_errors: BTreeMap<RoomId, Message>,
    /// The token of the page on its way: `Some(None)` for the first page. `None` when no
    /// page is asked for.
    pub asked: Option<Option<String>>,
    /// Why the last page failed. A failed first page leaves `rooms` empty; a failed later
    /// page keeps the rooms and `next`, so More asks for it again.
    pub error: Option<Message>,
    /// The space's `m.space.child` links from the first page, by child.
    pub links: BTreeMap<RoomId, ChildLink>,
}

impl HierarchyState {
    /// The space that is browsed.
    #[must_use]
    pub fn space(&self) -> Option<&RoomId> {
        self.trail.last().map(|c| &c.id)
    }

    /// A page is on its way.
    #[must_use]
    pub fn pending(&self) -> bool {
        self.asked.is_some()
    }

    /// The first page failed, so there is nothing to show but the error.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.loaded && self.rooms.is_empty() && self.error.is_some()
    }

    /// Marks the page of `space` from `from` as on its way, when `space` is the browsed one.
    pub(crate) fn ask(&mut self, space: &RoomId, from: Option<String>) {
        if self.space() == Some(space) {
            self.error = None;
            self.asked = Some(from);
        }
    }

    /// Starts over on the space `trail` ends with.
    pub(crate) fn restart(&mut self, trail: Vec<Crumb>) {
        *self = HierarchyState {
            trail,
            ..HierarchyState::default()
        };
    }

    /// Takes the answer to the request for `space` from `from`: its rooms and next token,
    /// or `error`. Returns whether it was taken: an answer to any other request is dropped.
    pub(crate) fn take_page(&mut self, space: &RoomId, from: Option<&str>, page: Page) -> bool {
        if self.space() != Some(space) || self.asked.as_ref().map(Option::as_deref) != Some(from) {
            return false;
        }
        self.asked = None;
        self.loaded = true;
        if let Some(error) = page.error {
            self.error = Some(error);
            return true;
        }
        self.error = None;
        if from.is_none() {
            self.rooms.clear();
            self.links = page.links;
        }
        for mut room in page.rooms {
            if room.id == *space || self.rooms.iter().any(|r| r.id == room.id) {
                continue;
            }
            if let Some(link) = self.links.get(&room.id) {
                room.suggested = link.suggested;
                if !link.via.is_empty() {
                    room.via.clone_from(&link.via);
                }
            }
            self.rooms.push(room);
        }
        // Stable: within each group the server's order stays.
        self.rooms.sort_by_key(|r| !r.suggested);
        self.next = page.next;
        true
    }

    /// Whether `room` counts as joined: when the page was read, or since.
    #[must_use]
    pub fn is_joined(&self, room: &SpaceChild) -> bool {
        room.joined || self.joined.contains(&room.id)
    }
}
