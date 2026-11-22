//! Which spaces the sidebar shows, and the order the user gave them.
//!
//! A space of the account's own server is listed under the homeserver entry. It gets an entry
//! of its own in the sidebar only when the user pinned it. A space of another server has no
//! server entry to be listed under, so it always has one.
//!
//! A server with one space of its own has a main space: see [`main_space`].

use crate::id::RoomId;
use crate::model::Space;
use crate::state::AppState;

/// The server of a room or user id (`!room:example.org`, `@user:example.org`). The room ids of
/// room version 12 name none.
fn server_of(id: &str) -> Option<&str> {
    id.split_once(':').map(|(_, server)| server)
}

/// Whether `space` is on another server than the active account. A space whose id names no
/// server counts as the account's own.
pub fn is_foreign_space(s: &AppState, space: &RoomId) -> bool {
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

/// The main space of the homeserver: the only joined top-level space of the account's own
/// server, unless the user pinned it. It stands for the server. The homeserver's entry in the
/// sidebar has its name and picture, and its rooms are listed with the rooms in no space. With
/// a second space on the server, or with a pin, no space is the main one.
pub fn main_space(s: &AppState) -> Option<&Space> {
    let mut own = s
        .spaces
        .iter()
        .filter(|space| !is_foreign_space(s, &space.id));
    let only = own.next()?;
    (own.next().is_none() && !is_pinned_space(s, &only.id)).then_some(only)
}

/// Whether `space` is the [`main_space`].
pub fn is_main_space(s: &AppState, space: &RoomId) -> bool {
    main_space(s).is_some_and(|main| main.id == *space)
}

/// Whether `space` has an entry of its own in the sidebar.
pub fn on_rail(s: &AppState, space: &RoomId) -> bool {
    is_pinned_space(s, space) || is_foreign_space(s, space)
}

/// The spaces with an entry in the sidebar, in the user's order.
pub fn rail_spaces(s: &AppState) -> Vec<Space> {
    s.spaces
        .iter()
        .filter(|space| on_rail(s, &space.id))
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
