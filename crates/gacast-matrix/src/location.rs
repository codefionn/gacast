//! Sending a location (`m.location`). The SDK's content carries the legacy `body` and
//! `geo_uri` and the extensible `m.text` and `m.location` fields. No live location.

use gacast_core::{Event, RoomId};
use matrix_sdk::ruma::events::room::message::{
    LocationMessageEventContent, MessageType, RoomMessageEventContent,
};

use crate::{
    error::{Error, Result},
    service::{Inner, open_timeline},
};

/// The content of a location: `description` as its body, the URI when it is empty.
pub(crate) fn content(description: &str, geo_uri: &str) -> RoomMessageEventContent {
    let body = match description.trim() {
        "" => geo_uri.to_owned(),
        d => d.to_owned(),
    };
    RoomMessageEventContent::new(MessageType::Location(LocationMessageEventContent::new(
        body,
        geo_uri.to_owned(),
    )))
}

/// Queues the location in the open `room` and answers with [`Event::LocationSent`].
pub(crate) async fn send(inner: &Inner, room: RoomId, description: String, geo_uri: String) {
    let result = queue(inner, &room, &description, &geo_uri)
        .await
        .map_err(|e| {
            tracing::info!("sending a location failed: {e}");
            e.user_message()
        });
    inner.sink.send(Event::LocationSent { room, result });
}

async fn queue(inner: &Inner, room: &RoomId, description: &str, geo_uri: &str) -> Result<()> {
    let (tl, _) = open_timeline(inner, room).await?;
    tl.send(content(description, geo_uri).into())
        .await
        .map_err(Error::external)?;
    Ok(())
}
