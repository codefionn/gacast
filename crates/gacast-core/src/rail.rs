//! Which spaces the sidebar shows, and the order the user gave them.
//!
//! A space of the account's own server is listed under the homeserver entry. It gets an entry
//! of its own in the sidebar only when the user pinned it. A space of another server has no
//! server entry to be listed under, so it always has one.
//!
//! A homeserver whose public room directory lists exactly one space has a main space: see
//! [`main_space`].
//!
//! A joined sub-space of a top-level space is listed right under its parent while
//! [`RailSettings::sub_spaces`] is on, and then follows the same rules. A server that holds
//! only sub-spaces and no room of its own is an empty server: it has no entry while
//! [`RailSettings::empty_servers`] is off, and is reached from [`hidden_servers`] instead.

use crate::id::RoomId;
use crate::model::Space;
use crate::state::AppState;

/// What the sidebar shows besides the top-level spaces. Saved for the account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RailSettings {
    /// Joined sub-spaces are spaces of their own, right under their parent. On by default.
    pub sub_spaces: bool,
    /// A server with no room of its own, only sub-spaces, keeps its entry. Off by default.
    pub empty_servers: bool,
}

impl Default for RailSettings {
    fn default() -> Self {
        Self {
            sub_spaces: true,
            empty_servers: false,
        }
    }
}

/// A joined space that a joined top-level space lists as its child.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubSpace {
    pub space: Space,
    /// The top-level space that lists it.
    pub parent: RoomId,
}

/// The spaces core works with: the top-level ones, each followed by its joined sub-spaces
/// while the user wants those. A sub-space listed by two parents comes once, under the first.
pub(crate) fn merged_spaces(s: &AppState) -> Vec<Space> {
    if !s.rail.sub_spaces || s.sub_spaces.is_empty() {
        return s.top_spaces.clone();
    }
    let mut out: Vec<Space> = Vec::with_capacity(s.top_spaces.len() + s.sub_spaces.len());
    for top in &s.top_spaces {
        out.push(top.clone());
        for sub in s.sub_spaces.iter().filter(|sub| sub.parent == top.id) {
            let known = out.iter().any(|x| x.id == sub.space.id)
                || s.top_spaces.iter().any(|x| x.id == sub.space.id);
            if !known {
                out.push(sub.space.clone());
            }
        }
    }
    out
}

/// Whether `space` is a joined sub-space and not a top-level space.
pub fn is_sub_space(s: &AppState, space: &RoomId) -> bool {
    !s.top_spaces.iter().any(|top| top.id == *space)
        && s.sub_spaces.iter().any(|sub| sub.space.id == *space)
}

/// Whether `space` holds no room of its own but at least one joined sub-space. A space that
/// holds nothing yet, such as one just made, is not empty in this sense.
pub fn is_empty_server(s: &AppState, space: &RoomId) -> bool {
    s.sub_spaces.iter().any(|sub| sub.parent == *space)
        && !s
            .rooms
            .iter()
            .any(|room| !room.is_dm && room.parent_spaces.contains(space))
}

/// The servers that would have an entry in the sidebar but are left out as empty servers.
/// Empty while the user keeps empty servers.
pub fn hidden_servers(s: &AppState) -> Vec<Space> {
    if s.rail.empty_servers {
        return Vec::new();
    }
    s.spaces
        .iter()
        .filter(|space| on_rail(s, &space.id) && is_empty_server(s, &space.id))
        .cloned()
        .collect()
}

/// The server of a room or user id (`!room:example.org`, `@user:example.org`). The room ids of
/// room version 12 name none.
fn server_of(id: &str) -> Option<&str> {
    id.split_once(':').map(|(_, server)| server)
}

/// Whether `space` is on another server than the active account. A space whose id names no
/// server counts as the account's own, and so does the space the homeserver's directory
/// lists, wherever it was made.
pub fn is_foreign_space(s: &AppState, space: &RoomId) -> bool {
    if s.server_space.as_ref() == Some(space) {
        return false;
    }
    let own = s
        .active_account
        .as_ref()
        .and_then(|a| server_of(a.as_str()));
    server_of(space.as_str()).is_some_and(|server| Some(server) != own)
}

/// `text` with everything but letters, digits and `-._~!` percent-encoded, as a part of a
/// `matrix.to` link has to be.
fn link_part(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~!".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The `matrix.to` link to `space`, through the server its id names. A room version 12 id
/// names none, so the link goes through the account's server.
pub fn space_link(s: &AppState, space: &RoomId) -> String {
    let via = server_of(space.as_str()).or_else(|| {
        s.active_account
            .as_ref()
            .and_then(|a| server_of(a.as_str()))
    });
    let id = link_part(space.as_str());
    match via {
        Some(via) => format!("https://matrix.to/#/{id}?via={}", link_part(via)),
        None => format!("https://matrix.to/#/{id}"),
    }
}

/// Whether the user pinned `space` to the sidebar.
pub fn is_pinned_space(s: &AppState, space: &RoomId) -> bool {
    s.pinned_spaces.contains(space)
}

/// The main space of the homeserver: the space its public room directory lists when it lists
/// exactly one, if the user joined it as a top-level space and did not pin it. It stands for
/// the server. The homeserver's entry in the sidebar has its name and picture, and its rooms
/// are listed with the rooms in no space.
///
/// Matrix has no field for a server's own space: no spec section, MSC, `.well-known` key or
/// client config names one, and Synapse's `auto_join_rooms` stays on the server. The public
/// directory is what the server shows everyone, so a directory with one space in it is the
/// server saying which space is its. A space the user made or joined is not enough, however
/// few the user has.
pub fn main_space(s: &AppState) -> Option<&Space> {
    let id = s.server_space.as_ref()?;
    if is_pinned_space(s, id) {
        return None;
    }
    s.spaces.iter().find(|space| space.id == *id)
}

/// Whether `space` is the [`main_space`].
pub fn is_main_space(s: &AppState, space: &RoomId) -> bool {
    main_space(s).is_some_and(|main| main.id == *space)
}

/// Whether `space` has an entry of its own in the sidebar.
pub fn on_rail(s: &AppState, space: &RoomId) -> bool {
    is_pinned_space(s, space) || is_foreign_space(s, space)
}

/// The spaces with an entry in the sidebar, in the user's order. Empty servers are left
/// out unless the user keeps them: see [`hidden_servers`].
pub fn rail_spaces(s: &AppState) -> Vec<Space> {
    s.spaces
        .iter()
        .filter(|space| {
            on_rail(s, &space.id) && (s.rail.empty_servers || !is_empty_server(s, &space.id))
        })
        .cloned()
        .collect()
}

/// The spaces listed under the homeserver entry: those of the account's own server, pinned
/// or not. The [`main_space`] is not listed: the entry itself stands for it.
pub fn home_spaces(s: &AppState) -> Vec<Space> {
    let main = main_space(s).map(|space| &space.id);
    s.spaces
        .iter()
        .filter(|space| !is_foreign_space(s, &space.id) && Some(&space.id) != main)
        .cloned()
        .collect()
}

/// `spaces` with `space` moved to the place of `target`: behind it when it came from above,
/// in front of it when it came from below. `None` when either is missing or they are the same.
pub(crate) fn moved(spaces: &[Space], space: &RoomId, target: &RoomId) -> Option<Vec<RoomId>> {
    let from = spaces.iter().position(|s| s.id == *space)?;
    let to = spaces.iter().position(|s| s.id == *target)?;
    if from == to {
        return None;
    }
    let mut order: Vec<RoomId> = spaces.iter().map(|s| s.id.clone()).collect();
    let id = order.remove(from);
    order.insert(to, id);
    Some(order)
}
