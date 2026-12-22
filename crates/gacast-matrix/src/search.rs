//! Search in a room. The jump to a hit is in [`crate::jump`].
//!
//! An unencrypted room asks the server's `/search` for room events, filtered to that room and
//! paged by `next_batch`. The server cannot read an encrypted room, so there the search looks
//! only at the decrypted events the SDK's event cache holds in memory: the messages this
//! device has loaded. Nothing is written to disk for it; gacast keeps no plaintext index.

use gacast_core::{Event, EventId, PendingOp, RoomId, SearchHit, UserId};
use matrix_sdk::{
    Client, Room,
    ruma::{
        UInt,
        api::client::search::search_events::v3::{Categories, Criteria, OrderBy, Request},
        events::{
            AnyMessageLikeEvent, AnySyncMessageLikeEvent, AnySyncTimelineEvent, AnyTimelineEvent,
            MessageLikeEvent, SyncMessageLikeEvent, room::message::Relation,
        },
    },
};

use crate::{
    error::{Error, Result},
    service::{Inner, active_client},
};

/// Hits asked for per `/search` page, unless the config sets another size.
const PAGE_SIZE: u32 = 20;

/// The most hits the local search of an encrypted room gives.
const MAX_LOCAL_HITS: usize = 200;

/// The most `/search` pages one answer reads while its pages hold no hit.
const MAX_SERVER_PAGES: usize = 5;

/// Searches `room` for `term` from the page `from` and sends [`Event::RoomSearchResults`],
/// then ends [`PendingOp::SearchRoom`]. A failed first page answers with no hits first, so
/// the error shows over an empty list and not over "searching". A failed next page sends no
/// hits at all: core keeps the hits it has and the token, so More can try that page again.
pub(crate) async fn run(inner: &Inner, room: RoomId, term: String, from: Option<String>) {
    // Whether the room is encrypted, as soon as it is known, so a failure keeps it.
    let mut local = None;
    let r = async {
        let client = active_client(inner).await?;
        let sdk_room = sdk_room(&client, &room)?;
        // The cached state first: a failed request for the latest one still knows it.
        local = Some(sdk_room.encryption_state().is_encrypted());
        let encrypted = sdk_room
            .latest_encryption_state()
            .await
            .map_err(Error::external)?
            .is_encrypted();
        local = Some(encrypted);
        if encrypted {
            Ok((local_hits(&sdk_room, &term).await?, None))
        } else {
            let page = inner.config.search_page_size.unwrap_or(PAGE_SIZE);
            server_hits(&client, &sdk_room, &term, from.clone(), page).await
        }
    }
    .await;
    let (hits, next_batch, r) = match r {
        Ok((hits, next)) => (hits, next, Ok(())),
        // A failed next page: only the error, so core keeps the token for More.
        Err(e) if from.is_some() => {
            finish(inner, PendingOp::SearchRoom, Err(e));
            return;
        }
        Err(e) => (Vec::new(), None, Err(e)),
    };
    inner.sink.send(Event::RoomSearchResults {
        room,
        term,
        from,
        // Unknown only when the room could not be found. Core keeps what it knows then.
        local: local.unwrap_or(false),
        hits,
        next_batch,
    });
    finish(inner, PendingOp::SearchRoom, r);
}

fn finish(inner: &Inner, op: PendingOp, r: Result<()>) {
    let error = r.err().map(|e| {
        tracing::info!("{op:?} failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::OpFinished { op, error });
}

fn sdk_room(client: &Client, room: &RoomId) -> Result<Room> {
    let id = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
    client
        .get_room(&id)
        .ok_or_else(|| Error::other("err.unknown_room"))
}

/// One page of the server's hits for `term` in `room`, newest first, and the token of the
/// next page.
pub(crate) async fn server_hits(
    client: &Client,
    room: &Room,
    term: &str,
    from: Option<String>,
    page: u32,
) -> Result<(Vec<SearchHit>, Option<String>)> {
    let mut criteria = Criteria::new(term.to_owned());
    criteria.filter.rooms = Some(vec![room.room_id().to_owned()]);
    criteria.filter.limit = Some(UInt::from(page));
    criteria.order_by = Some(OrderBy::Recent);
    let mut categories = Categories::new();
    categories.room_events = Some(criteria);
    let mut request = Request::new(categories);
    request.next_batch = from;
    let mut hits: Vec<SearchHit> = Vec::new();
    let mut next = None;
    // A page can hold only events that are not hits of their own (edits of a hit already
    // seen, name or topic changes). Read on, a few pages at most, so the answer has a hit.
    for _ in 0..MAX_SERVER_PAGES {
        let response = client.send(request.clone()).await?;
        let found = response.search_categories.room_events;
        for result in found.results {
            let Some(Ok(AnyTimelineEvent::MessageLike(AnyMessageLikeEvent::RoomMessage(
                MessageLikeEvent::Original(msg),
            )))) = result.result.map(|r| r.deserialize())
            else {
                continue;
            };
            let found = match &msg.content.relates_to {
                // An edit stands for its original, with the new words.
                Some(Relation::Replacement(r)) => {
                    let Some((ts, root)) = original(room, &r.event_id).await else {
                        continue;
                    };
                    hit(
                        room,
                        &r.event_id,
                        &msg.sender,
                        ts,
                        r.new_content.msgtype.body(),
                        root,
                    )
                    .await
                }
                relation => {
                    hit(
                        room,
                        &msg.event_id,
                        &msg.sender,
                        msg.origin_server_ts,
                        msg.content.body(),
                        thread_root(relation.as_ref()),
                    )
                    .await
                }
            };
            if let Some(found) = found
                && !hits.iter().any(|h| h.event_id == found.event_id)
            {
                hits.push(found);
            }
        }
        next = found.next_batch;
        if !hits.is_empty() || next.is_none() {
            break;
        }
        request.next_batch = next.clone();
    }
    Ok((hits, next))
}

/// The thread root of a message related by `relation`, if it is a thread reply.
pub(crate) fn thread_root<C>(relation: Option<&Relation<C>>) -> Option<EventId> {
    match relation {
        Some(Relation::Thread(t)) => EventId::new(t.event_id.as_str()).ok(),
        _ => None,
    }
}

/// When the edited message `id` was sent, and its thread root if it is a thread reply.
/// `None` when the original cannot be read.
async fn original(
    room: &Room,
    id: &matrix_sdk::ruma::EventId,
) -> Option<(
    matrix_sdk::ruma::MilliSecondsSinceUnixEpoch,
    Option<EventId>,
)> {
    let ev = room.load_or_fetch_event(id, None).await.ok()?;
    let Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(
        SyncMessageLikeEvent::Original(msg),
    ))) = ev.raw().deserialize()
    else {
        return None;
    };
    Some((
        msg.origin_server_ts,
        thread_root(msg.content.relates_to.as_ref()),
    ))
}

/// The messages the event cache holds in memory for `room` that contain every word of
/// `term`, ignoring case, newest first. Edits count as their original.
pub(crate) async fn local_hits(room: &Room, term: &str) -> Result<Vec<SearchHit>> {
    let words: Vec<String> = term.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let (cache, _drop) = crate::room_event_cache(room)
        .await
        .map_err(Error::external)?;
    let events = cache.events().await.map_err(Error::external)?;
    let mut hits = Vec::new();
    for ev in events.iter().rev() {
        let Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(
            SyncMessageLikeEvent::Original(msg),
        ))) = ev.raw().deserialize()
        else {
            continue;
        };
        if matches!(msg.content.relates_to, Some(Relation::Replacement(_))) {
            continue;
        }
        let body = msg.content.body().to_lowercase();
        if !words.iter().all(|w| body.contains(w.as_str())) {
            continue;
        }
        if let Some(hit) = hit(
            room,
            &msg.event_id,
            &msg.sender,
            msg.origin_server_ts,
            msg.content.body(),
            thread_root(msg.content.relates_to.as_ref()),
        )
        .await
        {
            hits.push(hit);
        }
        if hits.len() == MAX_LOCAL_HITS {
            break;
        }
    }
    Ok(hits)
}

async fn hit(
    room: &Room,
    event: &matrix_sdk::ruma::EventId,
    sender: &matrix_sdk::ruma::UserId,
    ts: matrix_sdk::ruma::MilliSecondsSinceUnixEpoch,
    body: &str,
    thread_root: Option<EventId>,
) -> Option<SearchHit> {
    let sender_name = room
        .get_member_no_sync(sender)
        .await
        .ok()
        .flatten()
        .and_then(|m| m.display_name().map(str::to_owned));
    Some(SearchHit {
        event_id: EventId::new(event.as_str()).ok()?,
        sender: UserId::new(sender.as_str()).ok()?,
        sender_name,
        timestamp_ms: u64::from(ts.0),
        body: body.to_owned(),
        thread_root,
    })
}
