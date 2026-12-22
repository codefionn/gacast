use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex},
};

use futures_util::{StreamExt, pin_mut};
use gacast_core::{Event, ListDiff, Membership, RoomId, RoomPreview, RoomSummary, UserId};
use matrix_sdk::{
    Client, Room, RoomState,
    deserialized_responses::SyncOrStrippedState,
    ruma::{
        OwnedRoomId,
        events::{
            GlobalAccountDataEvent, StateEventType, SyncStateEvent, direct::DirectEventContent,
            space::parent::SpaceParentEventContent,
        },
    },
};
use matrix_sdk_ui::{
    RoomListService,
    room_list_service::{RoomListItem, filters},
    spaces::SpaceService,
    timeline::{LatestEventValue, RoomExt, TimelineDetails},
};

use crate::{diff::list_diff, service::EventSink};

/// How many rooms the list asks for. Sliding sync loads them in ranges.
const PAGE: usize = 2000;

/// Which joined spaces a room is in, for the room list.
///
/// A space lists a room with `m.space.child`, which the SDK's space graph holds. A room can
/// also name its space with its own `m.space.parent`, which the graph leaves out for rooms;
/// the spec counts that claim when its sender may add children to the space. A room in a
/// joined sub-space is in every joined space above it as well, so the rail's top-level space
/// lists it: the rail shows no sub-spaces of its own.
///
/// The graph is rebuilt by the SDK on each sync response, in a task of its own that can run
/// after the room list read a room. A list that waits for nothing would keep a room out of
/// its space until the room changes again, so the list rebuilds the graph itself
/// ([`Parents::rebuild`]) and looks every room up again ([`Parents::of`]).
pub(crate) struct Parents {
    spaces: Arc<SpaceService>,
    /// The joined spaces each room claims in its `m.space.parent`, as last read.
    claims: Mutex<HashMap<OwnedRoomId, Vec<OwnedRoomId>>>,
}

impl Parents {
    pub(crate) fn new(spaces: Arc<SpaceService>) -> Self {
        Self {
            spaces,
            claims: Mutex::new(HashMap::new()),
        }
    }

    /// Reads the `m.space.parent` claims of `room` again and returns its spaces.
    async fn read(&self, room: &Room) -> Vec<RoomId> {
        let claimed = claimed_parents(room).await;
        self.claims
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(room.room_id().to_owned(), claimed);
        self.of(room.room_id()).await
    }

    /// The spaces of `room` from the graph and the claims last read: its direct parents and
    /// all the joined spaces above them, nearest first.
    async fn of(&self, room: &matrix_sdk::ruma::RoomId) -> Vec<RoomId> {
        let claimed = self
            .claims
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(room)
            .cloned()
            .unwrap_or_default();
        let mut queue: VecDeque<OwnedRoomId> =
            self.spaces.joined_parent_ids_of_child(room).await.into();
        queue.extend(claimed);
        let mut found: Vec<OwnedRoomId> = Vec::new();
        while let Some(space) = queue.pop_front() {
            if space == room || found.contains(&space) {
                continue;
            }
            queue.extend(self.spaces.joined_parent_ids_of_child(&space).await);
            found.push(space);
        }
        found
            .iter()
            .filter_map(|p| RoomId::new(p.to_string()).ok())
            .collect()
    }

    /// Builds the space graph again from the store, so it holds what the last sync response
    /// brought.
    async fn rebuild(&self) {
        self.spaces.top_level_joined_spaces().await;
    }
}

/// The joined spaces `room` names in its `m.space.parent` events, where the sender of the
/// event may send `m.space.child` in that space. An event with no `via` was removed.
async fn claimed_parents(room: &Room) -> Vec<OwnedRoomId> {
    let Ok(events) = room
        .get_state_events_static::<SpaceParentEventContent>()
        .await
    else {
        return Vec::new();
    };
    let client = room.client();
    let mut out = Vec::new();
    for raw in events {
        let Ok(SyncOrStrippedState::Sync(SyncStateEvent::Original(event))) = raw.deserialize()
        else {
            continue;
        };
        if event.content.via.is_empty() {
            continue;
        }
        let Some(space) = client.get_room(&event.state_key) else {
            continue;
        };
        if !space.is_space() || space.state() != RoomState::Joined {
            continue;
        }
        if space
            .power_levels_or_default()
            .await
            .user_can_send_state(&event.sender, StateEventType::SpaceChild)
        {
            out.push(event.state_key);
        }
    }
    out
}

/// One row of the room list. `None` for a room that stays out of it: an invite from a user
/// in `ignored`, or an id core rejects.
async fn summarize(
    item: &Room,
    parents: &Parents,
    ignored: &HashSet<String>,
) -> Option<RoomSummary> {
    let id = RoomId::new(item.room_id().to_string()).ok()?;
    let name = match item.display_name().await {
        Ok(n) => n.to_string(),
        Err(_) => item.room_id().to_string(),
    };
    let is_dm = item.is_direct().await.unwrap_or(false);
    let counts = item.unread_notification_counts();
    let membership = if item.state() == RoomState::Invited {
        let (inviter, inviter_id) = inviter_of(item).await;
        // An invite from an ignored user stays out of the list. The server drops new ones;
        // this covers the ones that came before the ignore.
        if inviter_id.is_some_and(|id| ignored.contains(&id)) {
            return None;
        }
        Membership::Invited { inviter }
    } else {
        Membership::Joined
    };
    let dm_peer = if is_dm {
        item.direct_targets()
            .iter()
            .find_map(|t| t.as_user_id())
            .and_then(|u| UserId::new(u.to_string()).ok())
    } else {
        None
    };
    let avatar = match item.avatar_url() {
        Some(url) => Some(url.to_string()),
        None if is_dm => dm_avatar(item, dm_peer.as_ref()).await,
        None => None,
    };
    let (can_join_call, can_notify_room, can_pin, can_redact) = match item.power_levels().await {
        Ok(levels) => (
            levels.user_can_send_state(
                item.own_user_id(),
                matrix_sdk::ruma::events::StateEventType::from(crate::rtc::MEMBER_EVENT),
            ),
            levels.user_can_trigger_room_notification(item.own_user_id()),
            levels.user_can_send_state(
                item.own_user_id(),
                matrix_sdk::ruma::events::StateEventType::RoomPinnedEvents,
            ),
            levels.user_can_redact_event_of_other(item.own_user_id()),
        ),
        // Not known yet: the server decides, core keeps `@room` out and offers no pin.
        Err(_) => (true, false, false, false),
    };
    let parent_spaces = parents.read(item).await;
    Some(RoomSummary {
        id,
        name,
        is_dm,
        unread: clamp(
            counts
                .notification_count
                .max(item.num_unread_notifications()),
        ),
        highlight: clamp(counts.highlight_count.max(item.num_unread_mentions())),
        parent_spaces,
        encrypted: item.encryption_state().is_encrypted(),
        membership,
        dm_peer,
        avatar,
        can_join_call,
        marked_unread: item.is_marked_unread(),
        alias: item.canonical_alias().map(|a| a.to_string()),
        can_notify_room,
        can_pin,
        can_redact,
        is_call: item
            .room_type()
            .is_some_and(|kind| is_call_type(kind.as_str())),
        preview: preview_of(item, ignored).await.map(Box::new),
    })
}

/// Whether a room of the type `kind` (the `type` of its `m.room.create`) is a place for a
/// call and not for chat: a call room of MSC3417, or one of Element's video rooms.
fn is_call_type(kind: &str) -> bool {
    matches!(kind, "org.matrix.msc3417.call" | "io.element.video")
}

/// The picture of the person of the direct message `item`, which has no picture of its own:
/// from the room's heroes, which sliding sync sends with the room, else from the member
/// list the store holds. A direct message that names no person takes its only hero's.
async fn dm_avatar(item: &Room, peer: Option<&UserId>) -> Option<String> {
    let heroes = item.heroes().await;
    let hero = match peer {
        Some(peer) => heroes.iter().find(|h| h.user_id.as_str() == peer.as_str()),
        None if heroes.len() == 1 => heroes.first(),
        None => None,
    };
    if let Some(url) = hero.and_then(|h| h.avatar_url.as_ref()) {
        return Some(url.to_string());
    }
    let peer = <&matrix_sdk::ruma::UserId>::try_from(peer?.as_str()).ok()?;
    let member = item.get_member_no_sync(peer).await.ok().flatten()?;
    member.avatar_url().map(ToString::to_string)
}

/// The latest message of `item` for the room list. The SDK keeps it up to date once it was
/// asked to listen to the room, and reports each change as a room info update. An invite has
/// no preview: its row says who invited the user.
///
/// The SDK does not know about ignored users. When its latest message is from one, the
/// preview is the newest message from anyone else that the event cache holds in memory, or
/// none.
async fn preview_of(item: &Room, ignored: &HashSet<String>) -> Option<RoomPreview> {
    if item.state() != RoomState::Joined {
        return None;
    }
    if let Some(latest) = item.client().latest_events().await
        && let Err(e) = latest.listen_to_room(item.room_id()).await
    {
        tracing::debug!("latest event of {}: {e}", item.room_id());
    }
    let name = |profile: &TimelineDetails<matrix_sdk_ui::timeline::Profile>| match profile {
        TimelineDetails::Ready(p) => p.display_name.clone(),
        _ => None,
    };
    match item.latest_event().await {
        LatestEventValue::Remote { sender, .. } if ignored.contains(sender.as_str()) => {
            preview_not_from(item, ignored).await
        }
        LatestEventValue::Remote {
            timestamp,
            sender,
            is_own,
            profile,
            content,
        } => Some(RoomPreview {
            body: crate::timeline::body_of(
                &content,
                &crate::timeline::name_or_id(name(&profile).as_deref(), sender.as_str()),
            ),
            sender: UserId::new(sender.to_string()).ok()?,
            sender_name: name(&profile),
            own: is_own,
            timestamp_ms: u64::from(timestamp.get()),
        }),
        LatestEventValue::Local {
            timestamp,
            sender,
            profile,
            content,
            ..
        } => Some(RoomPreview {
            body: crate::timeline::body_of(
                &content,
                &crate::timeline::name_or_id(name(&profile).as_deref(), sender.as_str()),
            ),
            sender: UserId::new(sender.to_string()).ok()?,
            sender_name: name(&profile),
            own: true,
            timestamp_ms: u64::from(timestamp.get()),
        }),
        LatestEventValue::None | LatestEventValue::RemoteInvite { .. } => None,
    }
}

/// The newest message in `item` that no user in `ignored` sent, from the events the event
/// cache holds in memory. Messages and stickers count, as for the SDK's latest event; an
/// edit, a verification request and anything that is not a message do not.
async fn preview_not_from(item: &Room, ignored: &HashSet<String>) -> Option<RoomPreview> {
    use matrix_sdk::ruma::events::room::message::MessageType;
    use matrix_sdk::ruma::events::{
        AnyMessageLikeEventContent, AnySyncTimelineEvent, room::message::Relation,
    };
    let (cache, _drop) = crate::room_event_cache(item)
        .await
        .inspect_err(|e| tracing::debug!("event cache of {}: {e}", item.room_id()))
        .ok()?;
    let own = item.own_user_id().to_owned();
    let (sender, ts, body) = cache
        .rfind_map_event_in_memory_by(|event| {
            let AnySyncTimelineEvent::MessageLike(ev) = event.raw().deserialize().ok()? else {
                return None;
            };
            if ignored.contains(ev.sender().as_str()) {
                return None;
            }
            let body = match ev.original_content()? {
                AnyMessageLikeEventContent::RoomMessage(m) => {
                    if matches!(m.msgtype, MessageType::VerificationRequest(_))
                        || matches!(m.relates_to, Some(Relation::Replacement(_)))
                    {
                        return None;
                    }
                    crate::timeline::message_body(&m.msgtype)
                }
                AnyMessageLikeEventContent::Sticker(sticker) => {
                    crate::timeline::sticker_body(&sticker)
                }
                _ => return None,
            };
            Some((ev.sender().to_owned(), ev.origin_server_ts(), body))
        })
        .await
        .ok()??;
    let sender_name = item
        .get_member_no_sync(&sender)
        .await
        .ok()
        .flatten()
        .and_then(|m| m.display_name().map(str::to_owned));
    Some(RoomPreview {
        body,
        own: sender == own,
        sender: UserId::new(sender.to_string()).ok()?,
        sender_name,
        timestamp_ms: u64::from(ts.get()),
    })
}

/// Who invited the user: the inviter's name, else their user id, and the user id when known.
async fn inviter_of(item: &Room) -> (String, Option<String>) {
    match item.invite_details().await {
        Ok(invite) => {
            let id = invite.inviter_id.to_string();
            let name = invite
                .inviter
                .map_or_else(|| id.clone(), |m| m.name().to_owned());
            (name, Some(id))
        }
        Err(e) => {
            tracing::debug!("invite details: {e}");
            ("Unknown".to_owned(), None)
        }
    }
}

fn clamp(n: u64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Streams joined and invited non-space rooms as `RoomsChanged` diffs.
///
/// A room [`summarize`] leaves out (an invite from an ignored user, or an id core rejects)
/// keeps its place in a mirror of the SDK list as `None`, so the SDK's indices still line
/// up, and [`shown_diff`] turns each SDK diff into the diff of the rows that show. A change
/// of the ignored users summarizes every room again, so an unignore brings a pending invite
/// back and the previews skip or show that user's messages.
///
/// The SDK list sends a room again only when the room changes. Its spaces can change without
/// that: a space and its `m.space.child` often arrive in a later response than a quiet room
/// of it. So after each sync response the space graph is rebuilt and every row whose spaces
/// differ is set again.
pub(crate) async fn run(
    client: Client,
    service: Arc<RoomListService>,
    parents: Arc<Parents>,
    sink: Arc<dyn EventSink>,
) {
    let list = match service.all_rooms().await {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!("room list: {e}");
            return;
        }
    };
    let (stream, ctrl) = list.entries_with_dynamic_adapters(PAGE);
    ctrl.set_filter(Box::new(filters::new_filter_all(vec![
        Box::new(filters::new_filter_any(vec![
            Box::new(filters::new_filter_joined()),
            Box::new(filters::new_filter_invite()),
        ])),
        Box::new(filters::new_filter_not(Box::new(
            filters::new_filter_space(),
        ))),
    ])));
    pin_mut!(stream);
    let mut updates = client.subscribe_to_all_room_updates();
    let mut ignores = client.subscribe_to_ignore_user_list_changes();
    let mut ignored = crate::ignore::current(&client).await;
    let mut raw: Vec<RoomListItem> = Vec::new();
    let mut rows: Vec<Option<RoomSummary>> = Vec::new();
    loop {
        tokio::select! {
            batch = stream.next() => {
                let Some(batch) = batch else { return };
                for d in batch {
                    let d = list_diff(d, |r| r);
                    d.apply(&mut raw);
                    let row = convert(d, &parents, &ignored).await;
                    if let Some(shown) = shown_diff(row, &mut rows) {
                        sink.send(Event::RoomsChanged(shown));
                    }
                }
                sink.send(Event::RoomsBatchEnd);
            }
            changed = ignores.next() => {
                let Some(list) = changed else { return };
                ignored = list.into_iter().map(String::from).collect();
                for (index, item) in raw.iter().enumerate() {
                    let value = summarize(item, &parents, &ignored).await;
                    if rows.get(index) == Some(&value) {
                        continue;
                    }
                    if let Some(shown) = shown_diff(ListDiff::Set { index, value }, &mut rows) {
                        sink.send(Event::RoomsChanged(shown));
                    }
                }
                sink.send(Event::RoomsBatchEnd);
            }
            response = updates.recv() => {
                use tokio::sync::broadcast::error::RecvError::{Closed, Lagged};
                match response {
                    Ok(response) if response.is_empty() => continue,
                    Ok(_) | Err(Lagged(_)) => {}
                    Err(Closed) => return,
                }
                parents.rebuild().await;
                let mut changed = false;
                for (index, item) in raw.iter().enumerate() {
                    let Some(Some(row)) = rows.get(index) else {
                        continue;
                    };
                    let now = parents.of(item.room_id()).await;
                    if row.parent_spaces == now {
                        continue;
                    }
                    let mut value = row.clone();
                    value.parent_spaces = now;
                    let diff = ListDiff::Set { index, value: Some(value) };
                    if let Some(shown) = shown_diff(diff, &mut rows) {
                        sink.send(Event::RoomsChanged(shown));
                        changed = true;
                    }
                }
                if changed {
                    sink.send(Event::RoomsBatchEnd);
                }
            }
        }
    }
}

/// Applies `d` to `rows`, where `None` is a row that does not show, and returns what it
/// does to the rows that show, or `None` when it changes none of them.
fn shown_diff<T: Clone>(d: ListDiff<Option<T>>, rows: &mut Vec<Option<T>>) -> Option<ListDiff<T>> {
    // Where the slot at `index` is, or would be, among the rows that show.
    let shown_at = |rows: &[Option<T>], index: usize| rows.iter().take(index).flatten().count();
    match d {
        ListDiff::Append(v) => {
            let out: Vec<T> = v.iter().flatten().cloned().collect();
            rows.extend(v);
            (!out.is_empty()).then_some(ListDiff::Append(out))
        }
        ListDiff::Clear => {
            rows.clear();
            Some(ListDiff::Clear)
        }
        ListDiff::PushFront(v) => {
            rows.insert(0, v.clone());
            v.map(ListDiff::PushFront)
        }
        ListDiff::PushBack(v) => {
            rows.push(v.clone());
            v.map(ListDiff::PushBack)
        }
        ListDiff::PopFront => {
            if rows.is_empty() {
                return None;
            }
            rows.remove(0).map(|_| ListDiff::PopFront)
        }
        ListDiff::PopBack => rows.pop().flatten().map(|_| ListDiff::PopBack),
        ListDiff::Insert { index, value } => {
            let index = index.min(rows.len());
            let at = shown_at(rows, index);
            rows.insert(index, value.clone());
            value.map(|value| ListDiff::Insert { index: at, value })
        }
        ListDiff::Set { index, value } => {
            let at = shown_at(rows, index);
            let slot = rows.get_mut(index)?;
            let was = std::mem::replace(slot, value.clone()).is_some();
            match (was, value) {
                (true, Some(value)) => Some(ListDiff::Set { index: at, value }),
                (true, None) => Some(ListDiff::Remove { index: at }),
                (false, Some(value)) => Some(ListDiff::Insert { index: at, value }),
                (false, None) => None,
            }
        }
        ListDiff::Remove { index } => {
            if index >= rows.len() {
                return None;
            }
            let at = shown_at(rows, index);
            rows.remove(index).map(|_| ListDiff::Remove { index: at })
        }
        ListDiff::Truncate { length } => {
            if length >= rows.len() {
                return None;
            }
            let before = shown_at(rows, rows.len());
            rows.truncate(length);
            let after = shown_at(rows, length);
            (after < before).then_some(ListDiff::Truncate { length: after })
        }
        ListDiff::Reset(v) => {
            *rows = v;
            Some(ListDiff::Reset(rows.iter().flatten().cloned().collect()))
        }
    }
}

async fn convert(
    raw: ListDiff<RoomListItem>,
    parents: &Parents,
    ignored: &HashSet<String>,
) -> ListDiff<Option<RoomSummary>> {
    match raw {
        ListDiff::Append(v) => ListDiff::Append(many(&v, parents, ignored).await),
        ListDiff::Clear => ListDiff::Clear,
        ListDiff::PushFront(v) => ListDiff::PushFront(summarize(&v, parents, ignored).await),
        ListDiff::PushBack(v) => ListDiff::PushBack(summarize(&v, parents, ignored).await),
        ListDiff::PopFront => ListDiff::PopFront,
        ListDiff::PopBack => ListDiff::PopBack,
        ListDiff::Insert { index, value } => ListDiff::Insert {
            index,
            value: summarize(&value, parents, ignored).await,
        },
        ListDiff::Set { index, value } => ListDiff::Set {
            index,
            value: summarize(&value, parents, ignored).await,
        },
        ListDiff::Remove { index } => ListDiff::Remove { index },
        ListDiff::Truncate { length } => ListDiff::Truncate { length },
        ListDiff::Reset(v) => ListDiff::Reset(many(&v, parents, ignored).await),
    }
}

async fn many(
    items: &[RoomListItem],
    parents: &Parents,
    ignored: &HashSet<String>,
) -> Vec<Option<RoomSummary>> {
    let mut out = Vec::with_capacity(items.len());
    for i in items {
        out.push(summarize(i, parents, ignored).await);
    }
    out
}

/// Whether a room belongs in the v2 room list: joined or invited, and not a
/// space.
fn listed(room: &Room) -> bool {
    !room.is_space() && matches!(room.state(), RoomState::Joined | RoomState::Invited)
}

/// Keeps the room list for a client on `/sync` v2: joined and invited rooms
/// that are not spaces, read from the client's room state.
///
/// The SDK has no room list stream without sliding sync. The first pass reads
/// every room. After that, each sync response re-summarizes only the rooms it
/// names and sends what changed. Parent spaces are the exception: their graph
/// changes with the spaces, not the room, so every pass rebuilds it and looks
/// each room up again, which costs a lookup in memory per room. A change of the direct message
/// list, which names no room, a change the adapter made itself (a declined
/// invite leaves the room with no response to say so), and a lagged receiver,
/// which missed responses, re-read everything. So does a change of the ignored users. A room
/// that is listed but stays out of the list (an invite from an ignored user) is remembered
/// as hidden, so it is read again only when a response names it.
pub(crate) async fn run_v2(
    client: Client,
    parents: Arc<Parents>,
    sink: Arc<dyn EventSink>,
    local_change: Arc<tokio::sync::Notify>,
) {
    let mut updates = client.subscribe_to_all_room_updates();
    // The latest message of a room is computed after the response that brought it, and again
    // when a late key decrypts it. Each time the SDK says which room it was.
    let mut infos = client.room_info_notable_update_receiver();
    // Which rooms are direct messages comes from account data, which names
    // no room in a sync response.
    let direct = client.observe_events::<GlobalAccountDataEvent<DirectEventContent>, ()>();
    let mut direct = direct.subscribe();
    // An ignore or unignore hides or brings back a pending invite from that user.
    let mut ignores = client.subscribe_to_ignore_user_list_changes();
    let mut ignored = crate::ignore::current(&client).await;
    let mut known: BTreeMap<String, RoomSummary> = BTreeMap::new();
    // Listed rooms that `summarize` left out, by id.
    let mut hidden: HashSet<String> = HashSet::new();
    let mut last: Option<Vec<RoomSummary>> = None;
    // `None`: read every room.
    let mut touched: Option<Vec<matrix_sdk::ruma::OwnedRoomId>> = None;
    loop {
        match &touched {
            None => {
                known.clear();
                hidden.clear();
            }
            Some(ids) => {
                for id in ids {
                    known.remove(id.as_str());
                    hidden.remove(id.as_str());
                }
            }
        }
        // The SDK rebuilds the space graph in a task of its own, which may not
        // have read this response yet.
        parents.rebuild().await;
        // Summarize the rooms the response names. Whether a room belongs in
        // the list at all is cheap to ask for every room: a room that left
        // it (declined invite, left, became a space) goes, and one that
        // joined it without being named gets its first summary.
        let mut to_summarize: Vec<Room> = Vec::new();
        for room in client.rooms() {
            let named = touched
                .as_ref()
                .is_none_or(|ids| ids.iter().any(|id| id == room.room_id()));
            let id = room.room_id().as_str();
            if !listed(&room) {
                known.remove(id);
                hidden.remove(id);
            } else if named || !(known.contains_key(id) || hidden.contains(id)) {
                to_summarize.push(room);
            }
        }
        for room in to_summarize {
            match summarize(&room, &parents, &ignored).await {
                Some(summary) => {
                    known.insert(summary.id.as_str().to_owned(), summary);
                }
                None => {
                    hidden.insert(room.room_id().as_str().to_owned());
                }
            }
        }
        // A room the response did not name can still have new parents: the
        // graph changes with the spaces. Reading them is a lookup in memory,
        // unlike the rest of a summary.
        for (id, summary) in &mut known {
            if let Ok(room_id) = matrix_sdk::ruma::RoomId::parse(id.as_str()) {
                summary.parent_spaces = parents.of(&room_id).await;
            }
        }
        // `BTreeMap` iterates by id, the stable order that keeps diffs small.
        let list: Vec<RoomSummary> = known.values().cloned().collect();
        if let Some(diff) = changes(last.as_deref(), &list) {
            sink.send(Event::RoomsChanged(diff));
            sink.send(Event::RoomsBatchEnd);
        }
        last = Some(list);
        use tokio::sync::broadcast::error::RecvError::{Closed, Lagged};
        touched = tokio::select! {
            response = updates.recv() => match response {
                Ok(response) => Some(response.iter_all_room_ids().cloned().collect()),
                Err(Lagged(_)) => None,
                Err(Closed) => return,
            },
            // A leave here, which a server on classic sync may never answer with a response.
            // The space list is recomputed only on a response, so it is recomputed here too:
            // a left space leaves the sidebar, and its rooms lose it as a parent.
            () = local_change.notified() => None,
            // Only a new latest message. The other reasons come with a sync response, which
            // the first arm reads, or before the room's first response, when the room is not
            // ready to be listed.
            info = async {
                loop {
                    match infos.recv().await {
                        Ok(info)
                            if !info.reasons.contains(
                                matrix_sdk_base::RoomInfoNotableUpdateReasons::LATEST_EVENT,
                            ) => {}
                        other => break other,
                    }
                }
            } => match info {
                Ok(info) => Some(vec![info.room_id]),
                Err(Lagged(_)) => None,
                Err(Closed) => return,
            },
            changed = direct.next() => {
                if changed.is_none() {
                    return;
                }
                None
            }
            changed = ignores.next() => {
                let Some(list) = changed else { return };
                ignored = list.into_iter().map(String::from).collect();
                None
            }
        };
    }
}

/// What turns `old` into `new`: `Set` per changed entry while the ids stay
/// the same, else a `Reset`. `None` when nothing changed.
fn changes(old: Option<&[RoomSummary]>, new: &[RoomSummary]) -> Option<ListDiff<RoomSummary>> {
    let Some(old) = old else {
        return Some(ListDiff::Reset(new.to_vec()));
    };
    if old == new {
        return None;
    }
    if old.len() != new.len() || old.iter().zip(new).any(|(a, b)| a.id != b.id) {
        return Some(ListDiff::Reset(new.to_vec()));
    }
    let sets: Vec<_> = old
        .iter()
        .zip(new)
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(index, (_, b))| ListDiff::Set {
            index,
            value: b.clone(),
        })
        .collect();
    // One diff per event; several changes send a Reset for simplicity.
    match <[_; 1]>::try_from(sets) {
        Ok([one]) => Some(one),
        Err(_) => Some(ListDiff::Reset(new.to_vec())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(id: &str, unread: u32) -> RoomSummary {
        RoomSummary {
            id: RoomId::new(id.to_owned()).unwrap(),
            name: id.to_owned(),
            is_dm: false,
            unread,
            highlight: 0,
            parent_spaces: Vec::new(),
            encrypted: false,
            membership: Membership::Joined,
            dm_peer: None,
            can_join_call: true,
            marked_unread: false,
            alias: None,
            can_notify_room: false,
            can_pin: false,
            can_redact: false,
            is_call: false,
            preview: None,
            avatar: None,
        }
    }

    #[test]
    fn v2_room_diffs_are_small() {
        let a = [room("!a:x", 0), room("!b:x", 0)];
        assert!(matches!(changes(None, &a), Some(ListDiff::Reset(v)) if v.len() == 2));
        assert!(changes(Some(&a), &a).is_none());
        let b = [room("!a:x", 0), room("!b:x", 3)];
        assert!(matches!(
            changes(Some(&a), &b),
            Some(ListDiff::Set { index: 1, .. })
        ));
        let c = [room("!a:x", 0)];
        assert!(matches!(changes(Some(&a), &c), Some(ListDiff::Reset(_))));
    }

    /// Applies `d` to the mirror and to the rows core holds, and checks that core's rows are
    /// the mirror's rows that show.
    fn step(
        rows: &mut Vec<Option<&'static str>>,
        core: &mut Vec<&'static str>,
        d: ListDiff<Option<&'static str>>,
    ) -> Option<ListDiff<&'static str>> {
        let out = shown_diff(d, rows);
        if let Some(d) = &out {
            d.apply(core);
        }
        let shown: Vec<_> = rows.iter().flatten().copied().collect();
        assert_eq!(*core, shown);
        out
    }

    #[test]
    fn hidden_rows_send_small_diffs_with_shifted_indices() {
        let (mut rows, mut core) = (Vec::new(), Vec::new());
        // A hidden invite at the front.
        let d = step(
            &mut rows,
            &mut core,
            ListDiff::Append(vec![None, Some("a"), Some("b")]),
        );
        assert_eq!(d, Some(ListDiff::Append(vec!["a", "b"])));
        // Index 2 in the SDK list is index 1 among the rows that show.
        let d = step(
            &mut rows,
            &mut core,
            ListDiff::Set {
                index: 2,
                value: Some("b2"),
            },
        );
        assert_eq!(
            d,
            Some(ListDiff::Set {
                index: 1,
                value: "b2"
            })
        );
        let d = step(
            &mut rows,
            &mut core,
            ListDiff::Insert {
                index: 1,
                value: Some("c"),
            },
        );
        assert_eq!(
            d,
            Some(ListDiff::Insert {
                index: 0,
                value: "c"
            })
        );
        // Changes to the hidden row send nothing.
        assert_eq!(
            step(
                &mut rows,
                &mut core,
                ListDiff::Set {
                    index: 0,
                    value: None
                }
            ),
            None
        );
        assert_eq!(step(&mut rows, &mut core, ListDiff::PopFront), None);
        assert_eq!(step(&mut rows, &mut core, ListDiff::PushBack(None)), None);
        assert_eq!(core, vec!["c", "a", "b2"]);
    }

    #[test]
    fn a_row_that_hides_is_removed_and_one_that_shows_is_inserted() {
        let (mut rows, mut core) = (Vec::new(), Vec::new());
        step(
            &mut rows,
            &mut core,
            ListDiff::Reset(vec![Some("a"), Some("b"), Some("c")]),
        );
        // An ignore hides b's invite.
        let d = step(
            &mut rows,
            &mut core,
            ListDiff::Set {
                index: 1,
                value: None,
            },
        );
        assert_eq!(d, Some(ListDiff::Remove { index: 1 }));
        // The unignore brings it back at the same place.
        let d = step(
            &mut rows,
            &mut core,
            ListDiff::Set {
                index: 1,
                value: Some("b"),
            },
        );
        assert_eq!(
            d,
            Some(ListDiff::Insert {
                index: 1,
                value: "b"
            })
        );
        assert_eq!(core, vec!["a", "b", "c"]);
    }

    #[test]
    fn removes_pops_and_truncates_count_only_rows_that_show() {
        let (mut rows, mut core) = (Vec::new(), Vec::new());
        step(
            &mut rows,
            &mut core,
            ListDiff::Reset(vec![Some("a"), None, Some("b"), None, Some("c"), None]),
        );
        assert_eq!(
            step(&mut rows, &mut core, ListDiff::Remove { index: 2 }),
            Some(ListDiff::Remove { index: 1 })
        );
        assert_eq!(
            step(&mut rows, &mut core, ListDiff::Remove { index: 1 }),
            None
        );
        // [a, None, c, None]
        assert_eq!(step(&mut rows, &mut core, ListDiff::PopBack), None);
        assert_eq!(
            step(&mut rows, &mut core, ListDiff::PushFront(Some("z"))),
            Some(ListDiff::PushFront("z"))
        );
        // [z, a, None, c]: cutting to 3 drops c, which shows.
        assert_eq!(
            step(&mut rows, &mut core, ListDiff::Truncate { length: 3 }),
            Some(ListDiff::Truncate { length: 2 })
        );
        // Cutting the hidden row only sends nothing.
        assert_eq!(
            step(&mut rows, &mut core, ListDiff::Truncate { length: 2 }),
            None
        );
        assert_eq!(
            step(&mut rows, &mut core, ListDiff::PopFront),
            Some(ListDiff::PopFront)
        );
        // Out of range never panics.
        assert_eq!(
            step(&mut rows, &mut core, ListDiff::Remove { index: 9 }),
            None
        );
        assert_eq!(
            step(
                &mut rows,
                &mut core,
                ListDiff::Set {
                    index: 9,
                    value: Some("q")
                }
            ),
            None
        );
        assert_eq!(
            step(&mut rows, &mut core, ListDiff::Clear),
            Some(ListDiff::Clear)
        );
        assert!(rows.is_empty());
    }
}
