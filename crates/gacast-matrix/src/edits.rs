//! What the user sees of an edited message: every version the sender sent, the original and
//! each `m.replace` edit.
//!
//! The edits come from the server's `/relations` endpoint, filtered to `m.replace`. The SDK
//! decrypts them in encrypted rooms. Only edits by the original sender count, as the spec says.

use gacast_core::{EditVersion, Event, EventId, RoomId, TimelineId, UserId};
use matrix_sdk::{
    Room,
    deserialized_responses::TimelineEvent,
    room::{IncludeRelations, RelationsOptions},
    ruma::{
        OwnedEventId, UInt,
        events::{
            AnySyncMessageLikeEvent, AnySyncTimelineEvent, SyncMessageLikeEvent,
            relation::RelationType,
            room::message::{MessageType, Relation},
        },
    },
};

use crate::{
    error::{Error, Result},
    service::{Inner, active_client},
    timeline,
};

/// The most pages of edits fetched for one message.
const MAX_PAGES: usize = 1000;

/// Edits asked for per `/relations` page, unless the config sets another size.
const PAGE_SIZE: u32 = 50;

/// Loads every version of the event `event` of `room` and sends them as
/// [`Event::EditHistoryLoaded`].
pub(crate) async fn load(inner: &Inner, room: RoomId, item: TimelineId, event: EventId) {
    let result = async {
        let client = active_client(inner).await?;
        let rid = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
        let sdk_room = client
            .get_room(&rid)
            .ok_or_else(|| Error::other("err.unknown_room"))?;
        let eid = OwnedEventId::try_from(event.as_str()).map_err(Error::external)?;
        versions(
            &sdk_room,
            eid,
            inner.config.edit_page_size.unwrap_or(PAGE_SIZE),
        )
        .await
    }
    .await
    .map_err(|e| {
        tracing::info!("loading the edit history failed: {e}");
        e.user_message()
    });
    inner
        .sink
        .send(Event::EditHistoryLoaded { room, item, result });
}

/// The original of `event` and each of its edits by the same sender, in no set order.
pub(crate) async fn versions(
    room: &Room,
    event: OwnedEventId,
    page_size: u32,
) -> Result<Vec<EditVersion>> {
    let original = room.event(&event, None).await.map_err(Error::external)?;
    let (sender, first) =
        version(&original, true).ok_or_else(|| Error::other("err.unknown_message"))?;
    let mut out = vec![first];
    let mut from = None;
    let mut seen = std::collections::HashSet::new();
    for _ in 0..MAX_PAGES {
        let opts = RelationsOptions {
            from,
            limit: Some(UInt::from(page_size)),
            include_relations: IncludeRelations::RelationsOfType(RelationType::Replacement),
            ..Default::default()
        };
        let page = room
            .relations(event.clone(), opts)
            .await
            .map_err(Error::external)?;
        // `next_batch` names the next page. The seen set only guards against a server
        // that loops.
        let fresh: Vec<_> = page
            .chunk
            .iter()
            .filter(|e| e.event_id().is_some_and(|id| seen.insert(id.to_string())))
            .collect();
        if fresh.is_empty() {
            break;
        }
        out.extend(
            fresh
                .into_iter()
                .filter_map(|e| version(e, false))
                .filter(|(s, _)| *s == sender)
                .map(|(_, v)| v),
        );
        match page.next_batch_token {
            Some(token) => from = Some(token),
            None => break,
        }
    }
    Ok(out)
}

/// One version from a room message: the message itself for the original, its `m.new_content`
/// for an edit. `None` for anything else, an event that could not be decrypted among them.
fn version(ev: &TimelineEvent, original: bool) -> Option<(UserId, EditVersion)> {
    let AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(
        SyncMessageLikeEvent::Original(msg),
    )) = ev.raw().deserialize().ok()?
    else {
        return None;
    };
    let msgtype: MessageType = if original {
        msg.content.msgtype
    } else {
        match msg.content.relates_to {
            Some(Relation::Replacement(r)) => r.new_content.msgtype,
            _ => return None,
        }
    };
    let sender = UserId::new(msg.sender.as_str()).ok()?;
    Some((
        sender.clone(),
        EditVersion {
            sender,
            timestamp_ms: u64::from(msg.origin_server_ts.0),
            body: timeline::message_body(&msgtype),
            original,
        },
    ))
}
