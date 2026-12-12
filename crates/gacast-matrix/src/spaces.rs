use std::{collections::HashMap, sync::Arc};

use futures_util::StreamExt;
use gacast_core::{Event, ListDiff, MediaRef, RoomId, Space, SubSpace, Thumbnail};
use matrix_sdk::{Client, RoomState, ruma::events::StateEventType};
use matrix_sdk_ui::spaces::{SpaceFilter, SpaceService, room::SpaceRoom};
use tokio::sync::mpsc;

use crate::{avatar, diff::list_diff, service::EventSink};

/// Whether the user may add children to the space: the power to send `m.space.child` in it.
async fn can_add_children(client: &Client, id: &matrix_sdk::ruma::RoomId) -> bool {
    let (Some(me), Some(room)) = (client.user_id(), client.get_room(id)) else {
        return false;
    };
    room.power_levels_or_default()
        .await
        .user_can_send_state(me, StateEventType::SpaceChild)
}

/// Whether the user may invite people to the space.
async fn can_invite(client: &Client, id: &matrix_sdk::ruma::RoomId) -> bool {
    let (Some(me), Some(room)) = (client.user_id(), client.get_room(id)) else {
        return false;
    };
    room.power_levels_or_default().await.user_can_invite(me)
}

/// What the power levels of a space let the user do: add rooms, invite people.
async fn perms_of(client: &Client, id: &matrix_sdk::ruma::RoomId) -> (bool, bool) {
    (
        can_add_children(client, id).await,
        can_invite(client, id).await,
    )
}

type Perms = HashMap<String, (bool, bool)>;

fn to_space(r: &SpaceRoom, thumbs: &HashMap<String, Thumbnail>, perms: &Perms) -> Option<Space> {
    let id = RoomId::new(r.room_id.to_string()).ok()?;
    let avatar = r.avatar_url.as_ref().map(|u| MediaRef {
        mxc: u.to_string(),
        thumbnail: thumbs.get(u.as_str()).cloned(),
    });
    Some(Space {
        id,
        name: r.display_name.clone(),
        avatar,
        can_add_children: perms.get(r.room_id.as_str()).is_some_and(|p| p.0),
        can_invite: perms.get(r.room_id.as_str()).is_some_and(|p| p.1),
        topic: r.topic.clone().filter(|t| !t.trim().is_empty()),
        members: r.num_joined_members,
    })
}

/// Whether `filter` is a joined sub-space: the second level of the SDK's space filters.
fn is_joined_sub(filter: &SpaceFilter) -> bool {
    filter.level == 1 && filter.space_room.state == Some(RoomState::Joined)
}

/// The joined sub-spaces of the space filters, each under the top-level space listed before
/// it. The SDK lists a top-level space (level 0) and then its child spaces (level 1).
fn sub_spaces(
    filters: &eyeball_im::Vector<SpaceFilter>,
    thumbs: &HashMap<String, Thumbnail>,
    perms: &Perms,
) -> Vec<SubSpace> {
    let mut parent: Option<RoomId> = None;
    let mut out = Vec::new();
    for filter in filters {
        if filter.level == 0 {
            parent = RoomId::new(filter.space_room.room_id.to_string()).ok();
        } else if is_joined_sub(filter)
            && let (Some(parent), Some(space)) =
                (&parent, to_space(&filter.space_room, thumbs, perms))
        {
            out.push(SubSpace {
                space,
                parent: parent.clone(),
            });
        }
    }
    out
}

/// Reads the powers of every joined sub-space in `filters` into `perms`, and lists the
/// pictures they need in `want`.
async fn note_sub_spaces(
    client: &Client,
    filters: &eyeball_im::Vector<SpaceFilter>,
    perms: &mut Perms,
    want: &mut Vec<String>,
) {
    for filter in filters.iter().filter(|f| is_joined_sub(f)) {
        let room = &filter.space_room;
        perms.insert(
            room.room_id.to_string(),
            perms_of(client, &room.room_id).await,
        );
        if let Some(url) = &room.avatar_url {
            want.push(url.to_string());
        }
    }
}

/// The `m.space_order` of the space at `index` of the user's order: four digits, so the
/// strings sort as the indexes do.
fn order_at(index: usize) -> String {
    format!("{index:04}")
}

/// Writes `order` as the user's order of top-level spaces: `m.space_order` room account data
/// (MSC3230) on each space whose stored order differs. The SDK sorts the top-level spaces by
/// it, so the list moves once sync brings the account data back. Spaces the user is not in
/// are skipped.
pub(crate) async fn reorder(inner: &crate::service::Inner, order: Vec<RoomId>) {
    use matrix_sdk::ruma::{OwnedSpaceChildOrder, events::space_order::SpaceOrderEventContent};
    let Ok(client) = crate::service::active_client(inner).await else {
        return;
    };
    let writes = order.iter().enumerate().filter_map(|(index, id)| {
        let id = matrix_sdk::ruma::RoomId::parse(id.as_str()).ok()?;
        let room = client.get_room(&id)?;
        let want = OwnedSpaceChildOrder::try_from(order_at(index)).ok()?;
        Some(async move {
            let stored = room
                .account_data_static::<SpaceOrderEventContent>()
                .await
                .ok()
                .flatten()
                .and_then(|raw| raw.deserialize().ok())
                .map(|event| event.content.order);
            if stored.as_ref() == Some(&want) {
                return;
            }
            if let Err(e) = room
                .set_account_data(SpaceOrderEventContent::new(want))
                .await
            {
                tracing::warn!("saving the place of space {id} failed: {e}");
            }
        })
    });
    futures_util::future::join_all(writes).await;
}

/// Where the last answer of [`crate::explore::directory_space`] is kept, so the sidebar has
/// the main space from the start and does not wait for the directory.
const SERVER_SPACE_KEY: &[u8] = b"gacast.server_space";

/// How long the directory's answer stands before it is asked again.
const SERVER_SPACE_EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Reports the space the homeserver's public room directory stands behind as
/// `ServerSpace`: the stored answer first, then the directory's, again every hour. A failed
/// request keeps the answer there is.
pub(crate) async fn run_server_space(client: Client, sink: Arc<dyn EventSink>) {
    let store = client.state_store();
    let stored = store
        .get_custom_value(SERVER_SPACE_KEY)
        .await
        .ok()
        .flatten()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let mut last = stored.as_deref().and_then(|id| RoomId::new(id).ok());
    sink.send(Event::ServerSpace(last.clone()));
    loop {
        match crate::explore::directory_space(&client).await {
            Ok(space) => {
                if space != last {
                    let bytes = space
                        .as_ref()
                        .map_or_else(Vec::new, |id| id.as_str().into());
                    if let Err(e) = store.set_custom_value(SERVER_SPACE_KEY, bytes).await {
                        tracing::debug!("keeping the server's space failed: {e}");
                    }
                    sink.send(Event::ServerSpace(space.clone()));
                    last = space;
                }
            }
            Err(e) => tracing::debug!("reading the server's space from its directory: {e}"),
        }
        tokio::time::sleep(SERVER_SPACE_EVERY).await;
    }
}

/// Streams top-level joined spaces as `SpacesChanged` diffs and fills in
/// avatar thumbnails with `Set` diffs once they are decoded.
pub(crate) async fn run(client: Client, service: Arc<SpaceService>, sink: Arc<dyn EventSink>) {
    // Room names can arrive after the space list entry. The SDK list does not
    // emit a diff for that, so watch sync updates and refresh names ourselves.
    let mut updates = Some(client.subscribe_to_all_room_updates());
    let (initial, mut stream) = service.subscribe_to_top_level_joined_spaces().await;
    let mut thumbs: HashMap<String, Thumbnail> = HashMap::new();
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<(String, Thumbnail)>();
    let mut requested: std::collections::HashSet<String> = Default::default();
    // The SDK list may hold rooms whose id is not a valid core id. Those are
    // skipped, so the mirror keeps the SDK index of each entry to stay aligned.
    let mut perms = Perms::new();
    for r in initial.iter() {
        perms.insert(r.room_id.to_string(), perms_of(&client, &r.room_id).await);
    }
    let mut mirror: Vec<Option<Space>> = initial
        .iter()
        .map(|r| to_space(r, &thumbs, &perms))
        .collect();

    let visible = |m: &[Option<Space>]| m.iter().flatten().cloned().collect::<Vec<_>>();
    sink.send(Event::SpacesChanged(ListDiff::Reset(visible(&mirror))));
    let mut want: Vec<String> = initial
        .iter()
        .filter_map(|r| r.avatar_url.as_ref().map(|u| u.to_string()))
        .collect();
    // The joined sub-spaces come from the SDK's space filters, which list each top-level
    // space with its child spaces under it.
    let (mut filters, filter_stream) = service.subscribe_to_space_filters().await;
    let mut filter_stream = Some(filter_stream);
    note_sub_spaces(&client, &filters, &mut perms, &mut want).await;
    let mut subs = sub_spaces(&filters, &thumbs, &perms);
    sink.send(Event::SubSpacesChanged(subs.clone()));

    loop {
        for mxc in want.drain(..) {
            if thumbs.contains_key(&mxc) || !requested.insert(mxc.clone()) {
                continue;
            }
            let client = client.clone();
            let tx = done_tx.clone();
            tokio::spawn(async move {
                match avatar::fetch_thumbnail(&client, &mxc).await {
                    Ok(t) => {
                        let _ = tx.send((mxc, t));
                    }
                    Err(e) => tracing::debug!("avatar {mxc}: {e}"),
                }
            });
        }
        tokio::select! {
            batch = stream.next() => {
                let Some(batch) = batch else { break };
                for d in batch {
                    // Collect avatar urls the diff introduces.
                    let mut urls = Vec::new();
                    let mut ids = Vec::new();
                    let mapped = list_diff(d, |r: SpaceRoom| {
                        if let Some(u) = &r.avatar_url {
                            urls.push(u.to_string());
                        }
                        ids.push(r.room_id.clone());
                        r
                    });
                    want.extend(urls);
                    for id in ids {
                        perms.insert(id.to_string(), perms_of(&client, &id).await);
                    }
                    if let Some(out) = apply(&mut mirror, mapped, &thumbs, &perms) {
                        sink.send(Event::SpacesChanged(out));
                    }
                }
            }
            batch = async {
                match filter_stream.as_mut() {
                    Some(stream) => stream.next().await,
                    None => std::future::pending().await,
                }
            } => {
                let Some(batch) = batch else {
                    filter_stream = None;
                    continue;
                };
                for d in batch {
                    d.apply(&mut filters);
                }
                note_sub_spaces(&client, &filters, &mut perms, &mut want).await;
                let now = sub_spaces(&filters, &thumbs, &perms);
                if now != subs {
                    subs = now;
                    sink.send(Event::SubSpacesChanged(subs.clone()));
                }
            }
            upd = async {
                match updates.as_mut() {
                    Some(u) => u.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                match upd {
                    Ok(upd) => {
                        // A promotion or a demotion in a sub-space shows too.
                        let touched = filters.iter().any(|f| {
                            is_joined_sub(f) && upd.joined.keys().any(|k| *k == f.space_room.room_id)
                        });
                        if touched {
                            let mut ignored = Vec::new();
                            note_sub_spaces(&client, &filters, &mut perms, &mut ignored).await;
                            let now = sub_spaces(&filters, &thumbs, &perms);
                            if now != subs {
                                subs = now;
                                sink.send(Event::SubSpacesChanged(subs.clone()));
                            }
                        }
                        let mut idx = 0;
                        for slot in &mut mirror {
                            let Some(space) = slot else { continue };
                            let Ok(room_id) =
                                <&matrix_sdk::ruma::RoomId>::try_from(space.id.as_str())
                            else {
                                idx += 1;
                                continue;
                            };
                            if upd.joined.keys().any(|k| k.as_str() == space.id.as_str()) {
                                let mut changed = false;
                                if let Some(room) = client.get_room(room_id)
                                    && let Some(name) = room.cached_display_name()
                                {
                                    let name = name.to_string();
                                    if name != space.name {
                                        space.name = name;
                                        changed = true;
                                    }
                                }
                                // Power levels arrive through sync, so a promotion or a
                                // demotion shows here.
                                let can = perms_of(&client, room_id).await;
                                if can != (space.can_add_children, space.can_invite) {
                                    (space.can_add_children, space.can_invite) = can;
                                    perms.insert(space.id.as_str().to_owned(), can);
                                    changed = true;
                                }
                                if changed {
                                    sink.send(Event::SpacesChanged(ListDiff::Set {
                                        index: idx,
                                        value: space.clone(),
                                    }));
                                }
                            }
                            idx += 1;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => updates = None,
                }
            }
            Some((mxc, thumb)) = done_rx.recv() => {
                thumbs.insert(mxc.clone(), thumb.clone());
                let mut idx = 0;
                for slot in &mut mirror {
                    let Some(space) = slot else { continue };
                    if let Some(a) = &mut space.avatar
                        && a.mxc == mxc
                        && a.thumbnail.is_none()
                    {
                        a.thumbnail = Some(thumb.clone());
                        sink.send(Event::SpacesChanged(ListDiff::Set {
                            index: idx,
                            value: space.clone(),
                        }));
                    }
                    idx += 1;
                }
                let now = sub_spaces(&filters, &thumbs, &perms);
                if now != subs {
                    subs = now;
                    sink.send(Event::SubSpacesChanged(subs.clone()));
                }
            }
        }
    }
}

/// Applies an SDK-level diff to the mirror and returns the equivalent diff over
/// the visible (valid) entries.
fn apply(
    mirror: &mut Vec<Option<Space>>,
    d: ListDiff<SpaceRoom>,
    thumbs: &HashMap<String, Thumbnail>,
    perms: &Perms,
) -> Option<ListDiff<Space>> {
    let conv = |r: &SpaceRoom| to_space(r, thumbs, perms);
    let vis_idx = |m: &[Option<Space>], i: usize| m.iter().take(i).flatten().count();
    match d {
        ListDiff::Append(v) => {
            let items: Vec<_> = v.iter().map(conv).collect();
            let out: Vec<_> = items.iter().flatten().cloned().collect();
            mirror.extend(items);
            (!out.is_empty()).then_some(ListDiff::Append(out))
        }
        ListDiff::Clear => {
            mirror.clear();
            Some(ListDiff::Clear)
        }
        ListDiff::PushFront(r) => {
            let s = conv(&r);
            mirror.insert(0, s.clone());
            s.map(ListDiff::PushFront)
        }
        ListDiff::PushBack(r) => {
            let s = conv(&r);
            mirror.push(s.clone());
            s.map(ListDiff::PushBack)
        }
        ListDiff::PopFront => {
            if mirror.is_empty() {
                return None;
            }
            mirror.remove(0).map(|_| ListDiff::PopFront)
        }
        ListDiff::PopBack => mirror.pop().flatten().map(|_| ListDiff::PopBack),
        ListDiff::Insert { index, value } => {
            let index = index.min(mirror.len());
            let s = conv(&value);
            let vi = vis_idx(mirror, index);
            mirror.insert(index, s.clone());
            s.map(|value| ListDiff::Insert { index: vi, value })
        }
        ListDiff::Set { index, value } => {
            let slot = mirror.get_mut(index)?;
            let old = slot.is_some();
            let new = conv(&value);
            *slot = new.clone();
            let vi = vis_idx(mirror, index);
            match (old, new) {
                (true, Some(value)) => Some(ListDiff::Set { index: vi, value }),
                (true, None) => Some(ListDiff::Remove { index: vi }),
                (false, Some(value)) => Some(ListDiff::Insert { index: vi, value }),
                (false, None) => None,
            }
        }
        ListDiff::Remove { index } => {
            if index >= mirror.len() {
                return None;
            }
            let vi = vis_idx(mirror, index);
            mirror.remove(index).map(|_| ListDiff::Remove { index: vi })
        }
        ListDiff::Truncate { length } => {
            if length >= mirror.len() {
                return None;
            }
            mirror.truncate(length);
            Some(ListDiff::Truncate {
                length: mirror.iter().flatten().count(),
            })
        }
        ListDiff::Reset(v) => {
            *mirror = v.iter().map(conv).collect();
            Some(ListDiff::Reset(mirror.iter().flatten().cloned().collect()))
        }
    }
}
