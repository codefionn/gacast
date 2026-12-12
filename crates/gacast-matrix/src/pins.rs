//! Pinned messages: the room's `m.room.pinned_events`, read for the pinned bar, and changed by
//! pin and unpin. The jump to a pin is in [`crate::jump`].
//!
//! The SDK appends a new pin at the end of the list, so the bar reads the list backwards to
//! show the newest pin first. Each pinned event is fetched once per open room, decrypted by
//! the SDK in an encrypted room.

use std::{collections::HashMap, sync::Arc};

use futures_util::StreamExt;
use gacast_core::{Event, EventId, PinnedMessage, RoomId, TimelineBody};
use matrix_sdk::{
    Room,
    ruma::{
        OwnedEventId,
        events::{AnySyncMessageLikeEvent, AnySyncTimelineEvent, SyncMessageLikeEvent},
    },
};

use crate::{
    error::Error,
    service::{EventSink, Inner, active_client},
    timeline,
};

/// Follows the pinned messages of the open room `room` and reports each change as
/// [`Event::PinsChanged`]. Runs while the room is open.
pub(crate) async fn run(room: RoomId, sdk_room: Room, sink: Arc<dyn EventSink>) {
    let mut changes = sdk_room.pinned_event_ids_stream();
    let mut ids = match sdk_room.pinned_event_ids() {
        Some(ids) => ids,
        // Not in the local state yet: ask the server.
        None => sdk_room
            .load_pinned_events()
            .await
            .ok()
            .flatten()
            .unwrap_or_default(),
    };
    let mut known: HashMap<OwnedEventId, PinnedMessage> = HashMap::new();
    let mut last: Option<Vec<OwnedEventId>> = None;
    loop {
        if last.as_ref() != Some(&ids) {
            // First the list as it is known, so a new pin shows at once, then with what each
            // message says.
            let missing = ids.iter().any(|id| !known.contains_key(id));
            if missing {
                sink.send(Event::PinsChanged {
                    room: room.clone(),
                    pins: newest_first(&ids, &known),
                });
                for id in &ids {
                    if !known.contains_key(id)
                        && let Some(message) = load(&sdk_room, id).await
                    {
                        known.insert(id.clone(), message);
                    }
                }
            }
            sink.send(Event::PinsChanged {
                room: room.clone(),
                pins: newest_first(&ids, &known),
            });
            last = Some(ids.clone());
        }
        match changes.next().await {
            Some(next) => ids = next,
            None => break,
        }
    }
}

/// The pins of `ids` for core, newest pin first, with what is known of each.
fn newest_first(
    ids: &[OwnedEventId],
    known: &HashMap<OwnedEventId, PinnedMessage>,
) -> Vec<PinnedMessage> {
    ids.iter()
        .rev()
        .filter_map(|id| match known.get(id) {
            Some(m) => Some(m.clone()),
            None => Some(PinnedMessage {
                event: EventId::new(id.as_str()).ok()?,
                sender: None,
                sender_id: None,
                timestamp_ms: None,
                body: None,
                thread_root: None,
            }),
        })
        .collect()
}

/// The pinned event `id` with its sender and words. A message the server will not give keeps
/// `body: None`; one this session cannot decrypt says so.
async fn load(room: &Room, id: &OwnedEventId) -> Option<PinnedMessage> {
    let event = EventId::new(id.as_str()).ok()?;
    let mut out = PinnedMessage {
        event,
        sender: None,
        sender_id: None,
        timestamp_ms: None,
        body: None,
        thread_root: None,
    };
    let Ok(ev) = room.event(id, None).await else {
        return Some(out);
    };
    match ev.raw().deserialize() {
        Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(
            SyncMessageLikeEvent::Original(msg),
        ))) => {
            let name = match room.get_member_no_sync(&msg.sender).await {
                Ok(Some(member)) => member.display_name().map(str::to_owned),
                _ => None,
            };
            out.sender = Some(name.unwrap_or_else(|| msg.sender.to_string()));
            out.sender_id = gacast_core::UserId::new(msg.sender.to_string()).ok();
            out.timestamp_ms = Some(u64::from(msg.origin_server_ts.get()));
            let mut body = timeline::message_body(&msg.content.msgtype);
            if timeline::raw_spoiler(ev.raw()) {
                timeline::mark_spoiler(&mut body);
            }
            out.body = Some(body);
            out.thread_root = crate::search::thread_root(msg.content.relates_to.as_ref());
        }
        Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomEncrypted(_))) => {
            out.body = Some(TimelineBody::Encrypted);
        }
        _ => {}
    }
    Some(out)
}

/// Pins or unpins `event` in `room`. A failure comes back as [`Event::PinFailed`]; success
/// shows when the new list arrives through [`run`].
pub(crate) async fn set_pinned(inner: &Inner, room: RoomId, event: EventId, pinned: bool) {
    let r = async {
        let client = active_client(inner).await?;
        let rid = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
        let sdk_room = client
            .get_room(&rid)
            .ok_or_else(|| Error::other("err.unknown_room"))?;
        let eid = OwnedEventId::try_from(event.as_str()).map_err(Error::external)?;
        if pinned {
            sdk_room.pin_event(&eid).await.map_err(Error::external)?;
        } else {
            sdk_room.unpin_event(&eid).await.map_err(Error::external)?;
        }
        Ok::<_, Error>(())
    }
    .await;
    if let Err(e) = r {
        tracing::info!("changing the pins failed: {e}");
        inner.sink.send(Event::PinFailed {
            room,
            error: e.user_message(),
        });
    }
}
