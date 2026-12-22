//! Read state: the user's read receipt and fully-read marker, and the room's
//! `m.marked_unread` flag. The SDK sends all three; other members' receipts reach the timeline
//! items through the SDK timeline, which tracks them.

use gacast_core::{EventId, RoomId};
use matrix_sdk::{
    Room, room::Receipts, ruma::api::client::receipt::create_receipt::v3::ReceiptType,
    ruma::events::fully_read::FullyReadEventContent, ruma::events::receipt::ReceiptThread,
};

use crate::{
    error::Error,
    service::{Inner, active_client, open_timeline},
};

/// Sends the receipt for `up_to` (public or private), moves the fully-read marker there and
/// clears `m.marked_unread`.
pub(crate) async fn mark_read(inner: &Inner, room: &RoomId, up_to: &EventId, private: bool) {
    let r = async {
        let (tl, _) = open_timeline(inner, room).await?;
        let event =
            matrix_sdk::ruma::OwnedEventId::try_from(up_to.as_str()).map_err(Error::external)?;
        // The receipt goes to the receipt endpoint of its own: Conduit resets the room's
        // notification count only there, not for a receipt sent with the read markers.
        let kind = if private {
            ReceiptType::ReadPrivate
        } else {
            ReceiptType::Read
        };
        // The main timeline hides thread replies, so its receipt would be threaded ("main")
        // and stop short of them. Send it unthreaded, on the room's newest event, so a read
        // room counts its thread replies as read too.
        let newest = newest_event(tl.room())
            .await
            .unwrap_or_else(|| event.clone());
        tl.room()
            .send_single_receipt(kind, ReceiptThread::Unthreaded, newest)
            .await
            .map_err(Error::external)?;
        tl.send_multiple_receipts(Receipts::new().fully_read_marker(event))
            .await
            .map_err(Error::external)?;
        tl.room()
            .set_unread_flag(false)
            .await
            .map_err(Error::external)
    }
    .await;
    if let Err(e) = r {
        tracing::warn!("marking {room:?} read failed: {e}");
    }
}

/// The newest event the event cache holds for `room`, thread replies included.
async fn newest_event(room: &Room) -> Option<matrix_sdk::ruma::OwnedEventId> {
    let (cache, _drop) = crate::room_event_cache(room).await.ok()?;
    cache
        .rfind_map_event_in_memory_by(|e| e.event_id().map(ToOwned::to_owned))
        .await
        .ok()
        .flatten()
}

/// Marks each of `rooms` as read without opening it: a receipt (public or private) and the
/// fully-read marker on its newest event, and `m.marked_unread` cleared.
pub(crate) async fn mark_rooms_read(inner: &Inner, rooms: &[RoomId], private: bool) {
    let Ok(client) = active_client(inner).await else {
        return;
    };
    let kind = if private {
        ReceiptType::ReadPrivate
    } else {
        ReceiptType::Read
    };
    for id in rooms {
        let r = async {
            let rid = matrix_sdk::ruma::RoomId::parse(id.as_str()).map_err(Error::external)?;
            let room = client
                .get_room(&rid)
                .ok_or_else(|| Error::other("err.unknown_room"))?;
            // A room that was not opened may have no event in memory: ask the server for
            // its newest one.
            let newest = match newest_event(&room).await {
                Some(event) => Some(event),
                None => room
                    .messages(matrix_sdk::room::MessagesOptions::backward())
                    .await
                    .map_err(Error::external)?
                    .chunk
                    .iter()
                    .find_map(|e| e.event_id().map(ToOwned::to_owned)),
            };
            if let Some(newest) = newest {
                room.send_single_receipt(kind.clone(), ReceiptThread::Unthreaded, newest.clone())
                    .await
                    .map_err(Error::external)?;
                room.send_multiple_receipts(Receipts::new().fully_read_marker(newest))
                    .await
                    .map_err(Error::external)?;
            }
            room.set_unread_flag(false).await.map_err(Error::external)
        }
        .await;
        if let Err(e) = r {
            tracing::warn!("marking {id:?} read failed: {e}");
        }
    }
}

/// Sets or clears `m.marked_unread` on `room`.
pub(crate) async fn set_marked_unread(inner: &Inner, room: &RoomId, unread: bool) {
    let r = async {
        let client = active_client(inner).await?;
        let id = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
        let room = client
            .get_room(&id)
            .ok_or_else(|| Error::other("err.unknown_room"))?;
        room.set_unread_flag(unread).await.map_err(Error::external)
    }
    .await;
    if let Err(e) = r {
        tracing::warn!("marking {room:?} unread failed: {e}");
    }
}

/// The room's `m.fully_read` marker from the local store.
pub(crate) async fn fully_read(room: &Room) -> Option<EventId> {
    let raw = room
        .account_data_static::<FullyReadEventContent>()
        .await
        .ok()
        .flatten()?;
    let content = raw.deserialize().ok()?.content;
    EventId::new(content.event_id.to_string()).ok()
}
