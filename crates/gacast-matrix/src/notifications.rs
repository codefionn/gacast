//! `NotifyCandidate`: a new message that the account's push rules mark as notify.
//!
//! The message watcher in `messages.rs` calls [`candidate`] for every new message of a joined
//! room it sees, after it dropped history, edits and events it delivered already. So the rules
//! about what is new and what is seen twice are the same for notifications as for extensions,
//! and an encrypted message is only seen once it is decrypted, whether it came decrypted in
//! the sync or the key arrived later.
//!
//! The push actions come from the SDK's evaluation of the account's push rules against the
//! room's state (`Room::push_context`). The adapter reports the `notify` action and whether the
//! sender is on the ignore list. It does not decide anything else: core and the app do, with the
//! settings, the focused room and the lock.

use gacast_core::{EventId, NotifyCandidate, RoomId, UserId};
use matrix_sdk::{
    Client, Room,
    ruma::{
        events::{
            AnySyncTimelineEvent,
            room::message::{MessageType, OriginalSyncRoomMessageEvent},
        },
        push::Action,
        serde::Raw,
    },
};

/// What a notification says about a message that is not text: its own body (a file name, a
/// caption), which is what other clients show too.
fn body_of(ev: &OriginalSyncRoomMessageEvent) -> Option<String> {
    let body = match &ev.content.msgtype {
        MessageType::Text(t) => &t.body,
        MessageType::Notice(t) => &t.body,
        MessageType::Emote(t) => &t.body,
        MessageType::Image(m) => &m.body,
        MessageType::File(m) => &m.body,
        MessageType::Audio(m) => &m.body,
        MessageType::Video(m) => &m.body,
        MessageType::Location(m) => &m.body,
        other => return Some(other.body().to_owned()).filter(|b| !b.is_empty()),
    };
    Some(body.clone()).filter(|b| !b.is_empty())
}

/// Whether `actions` contain `notify`.
fn notifies(actions: &[Action]) -> bool {
    actions.iter().any(Action::should_notify)
}

/// The candidate for `ev`, or `None` when the push rules cannot be evaluated for the room.
pub(crate) async fn candidate(
    client: &Client,
    room: &Room,
    ev: &OriginalSyncRoomMessageEvent,
    raw: &Raw<AnySyncTimelineEvent>,
    sender_name: Option<String>,
) -> Option<NotifyCandidate> {
    let (Ok(room_id), Ok(sender), Ok(event_id)) = (
        RoomId::new(room.room_id().as_str()),
        UserId::new(ev.sender.as_str()),
        EventId::new(ev.event_id.as_str()),
    ) else {
        return None;
    };
    // The push rules match on the event as the server sent it.
    let actions = match room.event_push_actions(raw).await {
        Ok(Some(actions)) => actions,
        Ok(None) => return None,
        Err(e) => {
            tracing::debug!("no push actions for {}: {e}", ev.event_id);
            return None;
        }
    };
    Some(NotifyCandidate {
        room: room_id,
        event_id,
        sender,
        sender_name,
        body: body_of(ev),
        notify: notifies(&actions),
        sender_ignored: client.is_user_ignored(&ev.sender).await,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use matrix_sdk::ruma::push::{HighlightTweakValue, Tweak};
    use serde_json::json;

    fn event(content: serde_json::Value) -> OriginalSyncRoomMessageEvent {
        serde_json::from_value(json!({
            "type": "m.room.message",
            "event_id": "$e:x",
            "sender": "@bob:x",
            "origin_server_ts": 1234,
            "content": content,
        }))
        .unwrap()
    }

    #[test]
    fn text_and_media_have_their_body() {
        let text = event(json!({ "msgtype": "m.text", "body": "hi" }));
        assert_eq!(body_of(&text).as_deref(), Some("hi"));
        let image = event(json!({ "msgtype": "m.image", "body": "cat.png", "url": "mxc://x/y" }));
        assert_eq!(body_of(&image).as_deref(), Some("cat.png"));
        let empty = event(json!({ "msgtype": "m.text", "body": "" }));
        assert_eq!(body_of(&empty), None);
    }

    #[test]
    fn only_the_notify_action_notifies() {
        assert!(!notifies(&[]));
        assert!(!notifies(&[Action::SetTweak(Tweak::Highlight(
            HighlightTweakValue::Yes
        ))]));
        assert!(notifies(&[Action::Notify]));
    }
}
