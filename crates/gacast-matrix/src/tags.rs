//! Room tags and room upgrades.
//!
//! [`set_tag`] writes the room's `m.favourite` or `m.lowpriority` tag through the SDK, which
//! removes the other one, so the two exclude each other. Clearing removes both. [`run`]
//! reports each room's tag and its upgrade links (the successor from `m.room.tombstone`, the
//! predecessor from the `m.room.create` event) to core. Both kinds of data arrive in sync
//! responses, which the SDK broadcasts for `/sync` v2 and sliding sync alike, so one task
//! serves both sync modes. [`join_successor`] joins the room that replaced another.

use std::{collections::BTreeMap, sync::Arc};

use gacast_core::{Event, Replacement, RoomId, RoomTag};
use matrix_sdk::{Client, Room, RoomState, ruma::OwnedServerName};

use crate::{
    error::Error,
    service::{EventSink, Inner, active_client},
};

/// Sets `room`'s tag to `tag`, or removes both notable tags for `None`.
pub(crate) async fn set_tag(inner: &Inner, room: &RoomId, tag: Option<RoomTag>) {
    let r = async {
        let client = active_client(inner).await?;
        let id = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
        let sdk = client
            .get_room(&id)
            .ok_or_else(|| Error::other("err.unknown_room"))?;
        match tag {
            Some(RoomTag::Favourite) => sdk.set_is_favourite(true, None).await,
            Some(RoomTag::LowPriority) => sdk.set_is_low_priority(true, None).await,
            None => {
                // Another client may have set both; neither stays.
                let (favourite, low) = (sdk.is_favourite(), sdk.is_low_priority());
                let mut r = Ok(());
                if favourite {
                    r = sdk.set_is_favourite(false, None).await;
                }
                if low && r.is_ok() {
                    r = sdk.set_is_low_priority(false, None).await;
                }
                r
            }
        }
        .map_err(Error::external)
    }
    .await;
    if let Err(e) = r {
        tracing::warn!("tagging {room:?} failed: {e}");
    }
}

/// The tag core sees for `room`. A room another client tagged with both is a favourite.
fn tag_of(room: &Room) -> Option<RoomTag> {
    if room.is_favourite() {
        Some(RoomTag::Favourite)
    } else if room.is_low_priority() {
        Some(RoomTag::LowPriority)
    } else {
        None
    }
}

fn core_id(id: &matrix_sdk::ruma::RoomId) -> Option<RoomId> {
    RoomId::new(id.to_string()).ok()
}

/// The upgrade links of `room`, read from the store only: this runs for every room a sync
/// response names, so it never asks the server for the member list.
async fn replacement_of(room: &Room) -> Replacement {
    let successor = room.successor_room();
    // In the new room already: nothing to join, so no servers to name.
    let joined = successor.as_ref().is_some_and(|next| {
        room.client()
            .get_room(&next.room_id)
            .is_some_and(|r| r.state() == RoomState::Joined)
    });
    let via = match &successor {
        Some(next) if !joined => successor_via(room, &next.room_id).await,
        _ => Vec::new(),
    };
    Replacement {
        successor: successor.and_then(|s| core_id(&s.room_id)),
        predecessor: room.predecessor_room().and_then(|p| core_id(&p.room_id)),
        via,
    }
}

/// Servers that can help to join `next`, the room that replaced `room`: the server of whoever
/// sent the tombstone (it is in the new room), the server of an old-style successor id, then
/// the old room's servers: its id's and those of the joined members this device has synced,
/// up to four in all. The member list is never fetched for this.
pub(crate) async fn successor_via(room: &Room, next: &matrix_sdk::ruma::RoomId) -> Vec<String> {
    let mut via: Vec<String> = Vec::new();
    if let Ok(Some(raw)) = room
        .get_state_event_static::<matrix_sdk::ruma::events::room::tombstone::RoomTombstoneEventContent>()
        .await
        && let Ok(event) = raw.deserialize()
    {
        add_via(&mut via, event.sender().server_name().as_str());
    }
    for server in [next.server_name(), room.room_id().server_name()]
        .into_iter()
        .flatten()
    {
        add_via(&mut via, server.as_str());
    }
    if let Ok(members) = room
        .members_no_sync(matrix_sdk::RoomMemberships::JOIN)
        .await
    {
        for m in members {
            if via.len() >= 4 {
                break;
            }
            add_via(&mut via, m.user_id().server_name().as_str());
        }
    }
    via
}

/// Joins the room that replaced `room`, through [`successor_via`], and sends
/// [`Event::SuccessorJoined`]. The new room enters the lists through sync.
pub(crate) async fn join_successor(inner: &Inner, room: RoomId) {
    let r = async {
        let client = active_client(inner).await?;
        let id = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
        let old = client
            .get_room(&id)
            .ok_or_else(|| Error::other("err.unknown_room"))?;
        let next = old
            .successor_room()
            .ok_or_else(|| Error::other("err.unknown_room"))?
            .room_id;
        let via: Vec<OwnedServerName> = successor_via(&old, &next)
            .await
            .iter()
            .filter_map(|s| OwnedServerName::try_from(s.as_str()).ok())
            .collect();
        client
            .join_room_by_id_or_alias(<&matrix_sdk::ruma::RoomOrAliasId>::from(&*next), &via)
            .await?;
        Ok::<_, Error>(())
    }
    .await;
    let error = r.err().map(|e| {
        tracing::info!("joining the new room of {room:?} failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::SuccessorJoined { room, error });
}

fn add_via(via: &mut Vec<String>, server: &str) {
    if !via.iter().any(|v| v == server) {
        via.push(server.to_owned());
    }
}

/// What core last heard about one room.
#[derive(Default, PartialEq)]
struct Known {
    tag: Option<RoomTag>,
    replacement: Replacement,
}

/// Sends `RoomTagChanged` and `ReplacementChanged` for each room whose tag or links differ
/// from what core last heard. The first pass reads every room; after that each sync response
/// re-reads only the rooms it names, and a lagged receiver re-reads everything.
pub(crate) async fn run(client: Client, sink: Arc<dyn EventSink>) {
    let mut updates = client.subscribe_to_all_room_updates();
    let mut known: BTreeMap<RoomId, Known> = BTreeMap::new();
    let mut touched: Option<Vec<matrix_sdk::ruma::OwnedRoomId>> = None;
    loop {
        let rooms: Vec<Room> = match &touched {
            None => client.rooms(),
            Some(ids) => ids.iter().filter_map(|id| client.get_room(id)).collect(),
        };
        for room in rooms {
            let Some(id) = core_id(room.room_id()) else {
                continue;
            };
            let now = Known {
                tag: tag_of(&room),
                replacement: replacement_of(&room).await,
            };
            let before = known.get(&id);
            if before.map(|k| k.tag) != Some(now.tag) && (before.is_some() || now.tag.is_some()) {
                sink.send(Event::RoomTagChanged {
                    room: id.clone(),
                    tag: now.tag,
                });
            }
            if before.map(|k| &k.replacement) != Some(&now.replacement)
                && (before.is_some() || !now.replacement.is_empty())
            {
                sink.send(Event::ReplacementChanged {
                    room: id.clone(),
                    replacement: now.replacement.clone(),
                });
            }
            known.insert(id, now);
        }
        use tokio::sync::broadcast::error::RecvError::{Closed, Lagged};
        touched = match updates.recv().await {
            Ok(response) => Some(response.iter_all_room_ids().cloned().collect()),
            Err(Lagged(_)) => None,
            Err(Closed) => return,
        };
    }
}
