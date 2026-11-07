//! `RemovedFromRoom`: someone else kicked or banned the user, with their reason.
//!
//! The kick notice in the room's timeline is not enough. A server may send a room the user was
//! removed from with no timeline at all (Conduit does), and the room leaves the lists anyway.
//! The user's own `m.room.member` event still arrives, in the room's state or its timeline, so
//! a sync handler reads it there: a `leave` or `ban` for the user, sent by someone else.
//!
//! The same event may come through both the state and the timeline, so ids are remembered.

use std::{collections::HashSet, sync::Arc};

use gacast_core::{Event, RoomId};
use matrix_sdk::{
    Client, Room,
    event_handler::EventHandlerDropGuard,
    ruma::{
        OwnedEventId, OwnedUserId,
        events::{
            AnySyncStateEvent, SyncStateEvent,
            room::member::{MembershipChange, RoomMemberEventContent},
        },
        serde::Raw,
    },
};
use tokio::{sync::mpsc, task::JoinHandle};

use crate::service::{EventSink, spawn_boxed};

/// A removal of the user the handler saw, before the names are looked up.
struct Removal {
    room: Room,
    event: OwnedEventId,
    sender: OwnedUserId,
    reason: Option<String>,
    banned: bool,
}

/// The removal `ev` describes, when it is someone else removing `own`.
fn removal_of(
    ev: &SyncStateEvent<RoomMemberEventContent>,
    own: &OwnedUserId,
) -> Option<(OwnedEventId, OwnedUserId, Option<String>, bool)> {
    let SyncStateEvent::Original(ev) = ev else {
        return None;
    };
    if ev.state_key != *own || ev.sender == *own {
        return None;
    }
    // The previous membership decides: an unban, a revoked invite or a denied knock is also a
    // `leave` sent by someone else, but nobody removed the user.
    let banned = match ev.membership_change() {
        MembershipChange::Kicked => false,
        MembershipChange::Banned | MembershipChange::KickedAndBanned => true,
        _ => return None,
    };
    let reason = ev
        .content
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(str::to_owned);
    Some((ev.event_id.clone(), ev.sender.clone(), reason, banned))
}

/// Starts reporting removals for `client`. Dropping the guard unregisters the handler; the
/// task is aborted by the owner.
pub(crate) fn watch(
    client: &Client,
    sink: Arc<dyn EventSink>,
) -> (EventHandlerDropGuard, JoinHandle<()>) {
    let (tx, mut rx) = mpsc::unbounded_channel::<Removal>();
    let own = client.user_id().map(ToOwned::to_owned);
    let handler = client.add_event_handler(move |raw: Raw<AnySyncStateEvent>, room: Room| {
        // The SDK awaits handlers inline: only queue.
        if let Some(own) = &own
            && let Ok(AnySyncStateEvent::RoomMember(ev)) = raw.deserialize()
            && let Some((event, sender, reason, banned)) = removal_of(&ev, own)
        {
            let _ = tx.send(Removal {
                room,
                event,
                sender,
                reason,
                banned,
            });
        }
        async {}
    });
    let guard = client.event_handler_drop_guard(handler);
    let task = spawn_boxed(async move {
        let mut seen: HashSet<OwnedEventId> = HashSet::new();
        while let Some(r) = rx.recv().await {
            if !seen.insert(r.event.clone()) {
                continue;
            }
            let Ok(room) = RoomId::new(r.room.room_id().to_string()) else {
                continue;
            };
            let name = match r.room.cached_display_name() {
                Some(n) => n.to_string(),
                None => r.room.room_id().to_string(),
            };
            let by = match r.room.get_member_no_sync(&r.sender).await {
                Ok(Some(m)) => m
                    .display_name()
                    .map_or_else(|| r.sender.to_string(), ToOwned::to_owned),
                _ => r.sender.to_string(),
            };
            sink.send(Event::RemovedFromRoom {
                room,
                name,
                by,
                reason: r.reason,
                banned: r.banned,
            });
        }
    });
    (guard, task)
}

#[cfg(test)]
mod tests {
    use super::*;
    use matrix_sdk::ruma::serde::Raw;

    fn event(prev: &str, now: &str) -> SyncStateEvent<RoomMemberEventContent> {
        let json = serde_json::json!({
            "type": "m.room.member",
            "event_id": "$e",
            "sender": "@bob:x",
            "state_key": "@alice:x",
            "origin_server_ts": 1,
            "content": { "membership": now, "reason": "why" },
            "unsigned": { "prev_content": { "membership": prev } },
        });
        Raw::<SyncStateEvent<RoomMemberEventContent>>::from_json(
            serde_json::value::to_raw_value(&json).unwrap(),
        )
        .deserialize()
        .unwrap()
    }

    fn own() -> OwnedUserId {
        "@alice:x".try_into().unwrap()
    }

    #[test]
    fn only_kicks_and_bans_count() {
        assert_eq!(
            removal_of(&event("join", "leave"), &own()).map(|r| r.3),
            Some(false)
        );
        assert_eq!(
            removal_of(&event("join", "ban"), &own()).map(|r| r.3),
            Some(true)
        );
        assert_eq!(
            removal_of(&event("leave", "ban"), &own()).map(|r| r.3),
            Some(true)
        );
        assert!(removal_of(&event("ban", "leave"), &own()).is_none());
        assert!(removal_of(&event("invite", "leave"), &own()).is_none());
        assert!(removal_of(&event("knock", "leave"), &own()).is_none());
    }
}
