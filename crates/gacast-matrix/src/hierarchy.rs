//! Browse rooms: a page of a space's `/hierarchy` and joining one of its children.
//!
//! Each page is one stateless `GET /_matrix/client/v1/rooms/{space}/hierarchy` with
//! `max_depth` 1, from the token core keeps. The SDK's `SpaceRoomList` keeps its token itself
//! and offers no way to put suggested children first, so core orders the rows instead.
//!
//! The first page starts with the space itself. Its `children_state` (the `m.space.child`
//! events) gives each child's `suggested` flag and `via` servers. A later page has no such
//! entry, so its children take those from the space's state this device has synced. The
//! first page's links also go to core, which applies them to later pages, so an unjoined
//! space keeps them too. A child no link names counts as not suggested and is joined through
//! the servers of the two room ids.
//!
//! Synapse counts the space itself toward `limit`, so a page can hold no children and still
//! offer a next one. The adapter reads on until a page has children or the list ends, at most
//! [`MAX_EMPTY_PAGES`] requests, so the user never sees an empty page with Show more.
//!
//! Every answer, failed or not, is one [`Event::HierarchyPage`] that echoes the space and the
//! token, so core can tell it from the answer to an older request.

use std::collections::HashMap;

use std::collections::BTreeMap;

use gacast_core::{ChildLink, Event, RoomId, SpaceChild};
use matrix_sdk::{
    Client, RoomState,
    deserialized_responses::SyncOrStrippedState,
    ruma::{
        OwnedRoomId, OwnedServerName, UInt, api::client::space::get_hierarchy,
        events::SyncStateEvent, events::space::child::SpaceChildEventContent, room::RoomType,
    },
};

use crate::{
    error::{Error, Result},
    service::{Inner, active_client},
};

/// Children asked for per page, unless the config sets another size.
const PAGE_SIZE: u32 = 50;

/// Requests one page may take while the server answers with no children but a next token.
const MAX_EMPTY_PAGES: usize = 5;

/// Reads the page of `space` from `from` and sends [`Event::HierarchyPage`].
pub(crate) async fn page(inner: &Inner, space: RoomId, from: Option<String>) {
    let size = inner.config.hierarchy_page_size.unwrap_or(PAGE_SIZE);
    let r = async {
        let client = active_client(inner).await?;
        read(&client, &space, from.clone(), size).await
    }
    .await;
    let event = match r {
        Ok(p) => Event::HierarchyPage {
            space,
            from,
            rooms: p.rooms,
            next: p.next,
            links: p.links,
            error: None,
        },
        Err(e) => {
            tracing::info!("reading the hierarchy failed: {e}");
            Event::HierarchyPage {
                space,
                from,
                rooms: Vec::new(),
                next: None,
                links: BTreeMap::new(),
                error: Some(e.user_message()),
            }
        }
    };
    inner.sink.send(event);
}

/// The children read for one page, the token after them and the first page's links.
struct Read {
    rooms: Vec<SpaceChild>,
    next: Option<String>,
    links: BTreeMap<RoomId, ChildLink>,
}

async fn read(client: &Client, space: &RoomId, from: Option<String>, size: u32) -> Result<Read> {
    let space_id = OwnedRoomId::try_from(space.as_str()).map_err(Error::external)?;
    let mut links = synced_links(client, &space_id).await;
    // The children the space's own `m.space.child` events name, from the first page.
    let mut named = Vec::new();
    let mut rooms = Vec::new();
    let mut from = from;
    for _ in 0..MAX_EMPTY_PAGES {
        let mut req = get_hierarchy::v1::Request::new(space_id.clone());
        req.from = from.take();
        req.limit = Some(UInt::from(size));
        req.max_depth = Some(UInt::from(1u32));
        let resp = client.send(req).await?;
        if let Some(root) = resp.rooms.iter().find(|c| c.summary.room_id == space_id) {
            for raw in &root.children_state {
                let Ok(ev) = raw.deserialize() else {
                    continue;
                };
                if let Ok(id) = RoomId::new(ev.state_key.to_string()) {
                    named.push(id);
                }
                links
                    .entry(ev.state_key.to_string())
                    .or_insert_with(|| link(&ev.content));
            }
        }
        rooms.extend(
            resp.rooms
                .into_iter()
                .filter(|c| c.summary.room_id != space_id)
                .filter_map(|c| child(client, &space_id, &links, c.summary)),
        );
        from = resp.next_batch;
        if !rooms.is_empty() || from.is_none() {
            break;
        }
    }
    // The links core keeps are what this device read, the synced state first.
    let links = named
        .into_iter()
        .filter_map(|id| {
            let l = links.get(id.as_str())?;
            Some((id, l.clone()))
        })
        .collect();
    Ok(Read {
        rooms,
        next: from,
        links,
    })
}

fn child(
    client: &Client,
    space_id: &OwnedRoomId,
    links: &HashMap<String, ChildLink>,
    s: matrix_sdk::ruma::room::RoomSummary,
) -> Option<SpaceChild> {
    let id = RoomId::new(s.room_id.to_string()).ok()?;
    let joined = client
        .get_room(&s.room_id)
        .is_some_and(|r| r.state() == RoomState::Joined);
    let link = links.get(s.room_id.as_str()).cloned().unwrap_or_default();
    let via = if link.via.is_empty() {
        fallback_via(client, &s.room_id, space_id)
    } else {
        link.via
    };
    Some(SpaceChild {
        id,
        name: s.name,
        alias: s.canonical_alias.map(|a| a.to_string()),
        topic: s.topic,
        members: u64::from(s.num_joined_members),
        is_space: matches!(s.room_type, Some(RoomType::Space)),
        suggested: link.suggested,
        joined,
        via,
    })
}

fn link(content: &SpaceChildEventContent) -> ChildLink {
    ChildLink {
        suggested: content.suggested,
        via: content.via.iter().map(ToString::to_string).collect(),
    }
}

/// The `m.space.child` events of `space` as this device synced them. Empty when the user is
/// not in the space.
async fn synced_links(client: &Client, space: &OwnedRoomId) -> HashMap<String, ChildLink> {
    let mut out = HashMap::new();
    let Some(room) = client.get_room(space) else {
        return out;
    };
    let Ok(events) = room
        .get_state_events_static::<SpaceChildEventContent>()
        .await
    else {
        return out;
    };
    for raw in events {
        let Ok(SyncOrStrippedState::Sync(SyncStateEvent::Original(ev))) = raw.deserialize() else {
            continue;
        };
        out.insert(ev.state_key.to_string(), link(&ev.content));
    }
    out
}

/// The servers of the child's and the space's ids, then the user's own.
fn fallback_via(client: &Client, child: &OwnedRoomId, space: &OwnedRoomId) -> Vec<String> {
    let mut via: Vec<OwnedServerName> = Vec::new();
    for s in [child.server_name(), space.server_name()]
        .into_iter()
        .flatten()
        .map(ToOwned::to_owned)
        .chain(client.user_id().map(|u| u.server_name().to_owned()))
    {
        if !via.contains(&s) {
            via.push(s);
        }
    }
    via.iter().map(ToString::to_string).collect()
}

/// Joins the child `room` through `via` and sends [`Event::SpaceChildJoined`].
pub(crate) async fn join(inner: &Inner, room: RoomId, via: Vec<String>) {
    let r = async {
        let client = active_client(inner).await?;
        let id = OwnedRoomId::try_from(room.as_str()).map_err(Error::external)?;
        let via: Vec<OwnedServerName> = via
            .iter()
            .filter_map(|s| OwnedServerName::try_from(s.as_str()).ok())
            .collect();
        client
            .join_room_by_id_or_alias(<&matrix_sdk::ruma::RoomOrAliasId>::from(&*id), &via)
            .await?;
        Ok::<_, Error>(())
    }
    .await;
    let error = r.err().map(|e| {
        tracing::info!("joining space child failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::SpaceChildJoined { room, error });
}
