//! Forwarding: a copy of a message of the open room goes to another joined room.
//!
//! The copy carries the message's content as it reads now: the same words with the same
//! formatted body, or the same file. A file keeps its `mxc` URI, and in an encrypted room its
//! key and hashes too, so nothing is uploaded again. The copy names no one in `m.mentions`
//! and answers nothing, so forwarding pings nobody. It goes through the target room's send
//! queue, which encrypts it when that room is encrypted.

use gacast_core::{Event, RoomId, TimelineId};
use matrix_sdk::ruma::events::{
    Mentions,
    room::message::{MessageType, RoomMessageEventContent},
};

use crate::{
    error::{Error, Result},
    service::{Inner, active_client},
};

/// Sends a copy of `item` of the open room `room` to `to` and answers with
/// [`Event::Forwarded`].
pub(crate) async fn forward(inner: &Inner, room: RoomId, item: TimelineId, to: RoomId) {
    let result = send(inner, &room, &item, &to).await.map_err(|e| {
        tracing::info!("forwarding failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::Forwarded {
        room,
        item,
        to,
        result,
    });
}

async fn send(inner: &Inner, room: &RoomId, item: &TimelineId, to: &RoomId) -> Result<()> {
    let tl = crate::service::item_timeline(inner, room, item).await?;
    let (_, msgtype) = crate::chat::sdk_event(&tl, item).await?;
    let content = copy_of(msgtype.ok_or_else(|| Error::other("err.unknown_message"))?)?;
    let client = active_client(inner).await?;
    let rid = matrix_sdk::ruma::RoomId::parse(to.as_str()).map_err(Error::external)?;
    let target = client
        .get_room(&rid)
        .filter(|r| r.state() == matrix_sdk::RoomState::Joined)
        .ok_or_else(|| Error::other("err.unknown_room"))?;
    target
        .send_queue()
        .send(content.into())
        .await
        .map_err(Error::external)?;
    Ok(())
}

/// The content of the copy: the message type as it is, without relations, and with an empty
/// `m.mentions`, so clients that read it ping no one and do not fall back to the body's
/// words. Only words, files and pictures are forwarded.
fn copy_of(msgtype: MessageType) -> Result<RoomMessageEventContent> {
    let mut content = match msgtype {
        MessageType::Text(_)
        | MessageType::Notice(_)
        | MessageType::Emote(_)
        | MessageType::Image(_)
        | MessageType::File(_)
        | MessageType::Audio(_)
        | MessageType::Video(_) => RoomMessageEventContent::new(msgtype),
        _ => return Err(Error::other("err.cannot_forward")),
    };
    content.mentions = Some(Mentions::new());
    Ok(content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use matrix_sdk::ruma::{
        events::room::message::{FileMessageEventContent, TextMessageEventContent},
        mxc_uri,
    };

    fn json(t: &MessageType) -> serde_json::Value {
        serde_json::to_value(t).unwrap()
    }

    #[test]
    fn a_copy_keeps_the_formatted_body_and_mentions_no_one() {
        let text = MessageType::Text(TextMessageEventContent::html("**hi**", "<b>hi</b>"));
        let copy = copy_of(text.clone()).unwrap();
        assert_eq!(json(&copy.msgtype), json(&text));
        assert!(copy.relates_to.is_none());
        let sent = serde_json::to_value(&copy).unwrap();
        assert_eq!(sent["m.mentions"], serde_json::json!({}));
        assert!(sent.get("m.relates_to").is_none());
    }

    #[test]
    fn a_copy_of_a_file_keeps_its_uri() {
        let file = MessageType::File(FileMessageEventContent::plain(
            "a.txt".into(),
            mxc_uri!("mxc://x/abc").to_owned(),
        ));
        let copy = copy_of(file.clone()).unwrap();
        assert_eq!(json(&copy.msgtype), json(&file));
    }
}
