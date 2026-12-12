//! The jump to a message of the open room that its timeline has not loaded, from the pinned
//! bar or a search hit: older messages load page by page until the message is there. The
//! timeline's own stream brings them to core, which scrolls once the message arrives.
//!
//! The main timeline hides thread replies, so core asks for a thread reply's root instead.

use gacast_core::{Event, EventId, HistoryPaging, RoomId};
use matrix_sdk::ruma::OwnedEventId;

use crate::{
    error::{Error, Result},
    service::{Inner, open_timeline},
};

/// Events asked for per back-pagination while looking for the message.
const PAGE: u16 = 50;

/// The most back-paginations one jump makes before it gives up.
const MAX_PAGES: usize = 40;

/// Messages asked for per page while the user scrolls up the open room.
const OLDER_PAGE: u16 = 30;

/// Loads one page of messages older than the open room `room` shows, from the server once the
/// device has none, and answers with [`Event::HistoryPaging`]: at the room's first event, or
/// not, or why the page failed. A page of events gacast hides, or of messages it cannot
/// decrypt, is a page all the same: the room's start is what the server says it is.
pub(crate) async fn load_older(inner: &Inner, room: RoomId) {
    let paging = match older_page(inner, &room).await {
        Ok(true) => HistoryPaging::Start,
        Ok(false) => HistoryPaging::Idle,
        Err(e) => {
            tracing::info!("loading older messages of {room} failed: {e}");
            HistoryPaging::Failed(e.user_message())
        }
    };
    inner.sink.send(Event::HistoryPaging { room, paging });
}

async fn older_page(inner: &Inner, room: &RoomId) -> Result<bool> {
    let (timeline, _) = open_timeline(inner, room).await?;
    timeline
        .paginate_backwards(OLDER_PAGE)
        .await
        .map_err(Error::external)
}

/// Loads older messages of the open room `room` until `event` is among them, and answers
/// with [`Event::JumpLoaded`].
pub(crate) async fn jump(inner: &Inner, room: RoomId, event: EventId) {
    let result = load_until(inner, &room, &event).await.map_err(|e| {
        tracing::info!("loading older messages up to {event} failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::JumpLoaded {
        room,
        event,
        result,
    });
}

async fn load_until(inner: &Inner, room: &RoomId, event: &EventId) -> Result<()> {
    let (timeline, _) = open_timeline(inner, room).await?;
    let id = OwnedEventId::try_from(event.as_str()).map_err(Error::external)?;
    let mut at_start = false;
    for _ in 0..MAX_PAGES {
        if timeline.item_by_event_id(&id).await.is_some() {
            return Ok(());
        }
        at_start = timeline
            .paginate_backwards(PAGE)
            .await
            .map_err(Error::external)?;
        if at_start {
            break;
        }
    }
    if timeline.item_by_event_id(&id).await.is_some() {
        Ok(())
    } else if at_start {
        // The whole history is loaded and the message is not in it.
        Err(Error::other("err.message_not_found"))
    } else {
        // Further back than one jump reads: the next jump goes on from the pages loaded.
        Err(Error::other("err.message_too_far"))
    }
}
