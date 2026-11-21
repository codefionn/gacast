//! Which spaces the sidebar shows, and the order the user gave them.
//!
//! A space of the account's own server is listed under the homeserver entry. It gets an entry
//! of its own in the sidebar only when the user pinned it. A space of another server has no
//! server entry to be listed under, so it always has one.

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

/// Whether the user pinned `space` to the sidebar.
pub fn is_pinned_space(s: &AppState, space: &RoomId) -> bool {
    s.pinned_spaces.contains(space)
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
/// or not.
pub fn home_spaces(s: &AppState) -> Vec<Space> {
    s.spaces
        .iter()
        .filter(|space| !is_foreign_space(s, &space.id))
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
