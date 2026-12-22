//! `RoomMessage`: every new decrypted text message in a joined room, for the extension host.
//!
//! Core does not keep these events. The app forwards them to the host, which hands each one only
//! to extensions that may read its room.
//!
//! Two sources feed one worker task, so messages go out in the order they arrive:
//! - a sync event handler, which sees events the SDK decrypted while processing a sync
//!   response (sliding sync and `/sync` v2 alike), and
//! - the event cache's decryption reports, for events whose key arrived later.
//!
//! Only messages sent after the watcher started count. A sync response also carries history
//! (the last events of each room on a first sync, a larger batch when a room is opened, a replay
//! after an expired position), and that must not reach extensions as new. Events older than the
//! start are dropped, by their server timestamp.
//!
//! The start is a point on the server's clock, so the two clocks must be compared. A sync
//! response gives the means: each event in it carries `unsigned.age`, the milliseconds between
//! its `origin_server_ts` and the moment the server built the response. The first response
//! (and each one after it) therefore says what time the server thinks it is, and the offset to
//! the local clock follows from that. A server's age is not always true (Conduit reports a
//! few milliseconds for old events), so the worker also reads the `Date` header of a request
//! at the start, and the offset is the largest value any of them gave. The handler reads the local clock when the response's
//! event arrives and carries it to the worker, which may run later. The cutoff is the local
//! start moved by that offset. A server that sends no `age` leaves the offset unknown, and
//! then the cutoff is the local clock as it is: a local clock that runs ahead of the server by
//! more than the time since the start drops new messages for that long, and one that runs
//! behind lets recent history through as new. Events the redecryptor resolves later carry a
//! stale `age`, so they never move the offset.
//!
//! An event never produces two `RoomMessage`s: ids are remembered. Local echoes do not reach a
//! sync handler, so they are skipped by construction. The remote echo of the user's own message
//! is delivered like any other. Edits, state events and undecryptable events are never delivered.
//!
//! The same worker hands each new message, text or media, to `notifications.rs`, which reports
//! it as a `NotifyCandidate`.

use std::{
    collections::{HashSet, VecDeque},
    sync::Arc,
};

use futures_util::StreamExt;
use gacast_core::{Event, EventId, RoomId, UserId};
use matrix_sdk::{
    Client, Room, RoomState,
    event_cache::RedecryptorReport,
    event_handler::{EventHandlerDropGuard, RawEvent},
    ruma::{
        MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, UInt,
        events::{
            AnySyncMessageLikeEvent, AnySyncTimelineEvent, SyncMessageLikeEvent,
            room::message::{MessageType, OriginalSyncRoomMessageEvent, Relation},
        },
        serde::Raw,
    },
};
use tokio::{sync::mpsc, task::JoinHandle};

use crate::service::{EventSink, spawn_boxed};

/// How many event ids the dedup set keeps. A message delivered twice needs two paths to see it
/// within this many messages of each other.
const SEEN_CAPACITY: usize = 4096;

#[derive(Default)]
struct Seen {
    set: HashSet<String>,
    order: VecDeque<String>,
}

impl Seen {
    /// Records `id`. False if it was already there.
    fn first_time(&mut self, id: &str) -> bool {
        if !self.set.insert(id.to_owned()) {
            return false;
        }
        self.order.push_back(id.to_owned());
        if self.order.len() > SEEN_CAPACITY
            && let Some(old) = self.order.pop_front()
        {
            self.set.remove(&old);
        }
        true
    }
}

enum Work {
    /// An event from a sync response, with the local time in milliseconds when the handler took
    /// it. The worker may run later, so it must not read the clock itself.
    Synced(
        Room,
        Box<OriginalSyncRoomMessageEvent>,
        Raw<AnySyncTimelineEvent>,
        i64,
    ),
    /// An event the redecryptor could read only now.
    Resolved(OwnedRoomId, OwnedEventId),
}

/// The text of a message worth delivering: plain text, notice or emote (the timeline treats all
/// three as text), and not an edit.
fn text_of(ev: &OriginalSyncRoomMessageEvent) -> Option<String> {
    if matches!(ev.content.relates_to, Some(Relation::Replacement(_))) {
        return None;
    }
    match &ev.content.msgtype {
        MessageType::Text(t) => Some(t.body.clone()),
        MessageType::Notice(t) => Some(t.body.clone()),
        MessageType::Emote(t) => Some(t.body.clone()),
        _ => None,
    }
}

/// Starts delivering `RoomMessage` events for `client`. Dropping the guards unregisters the
/// handler; the tasks are aborted by the owner.
pub(crate) async fn watch_messages(
    client: &Client,
    sink: Arc<dyn EventSink>,
) -> (Vec<EventHandlerDropGuard>, Vec<JoinHandle<()>>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let handler = {
        let tx = tx.clone();
        client.add_event_handler(
            move |ev: OriginalSyncRoomMessageEvent, room: Room, raw: RawEvent| {
                // The SDK awaits handlers inline, so this only queues the event.
                let received = i64::from(MilliSecondsSinceUnixEpoch::now().get());
                // The push rules match on the event's own JSON, so it travels with the event.
                let raw = Raw::from_json(raw.0);
                let _ = tx.send(Work::Synced(room, Box::new(ev), raw, received));
                async {}
            },
        )
    };
    let guards = vec![client.event_handler_drop_guard(handler)];

    // The stream borrows the event cache, so it lives inside its task. The task says when it
    // has subscribed, so no report is missed once sync starts.
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let reports = {
        let cache = client.event_cache().cloned();
        spawn_boxed(async move {
            // Without an event cache nothing is decrypted later, so there is nothing to hear.
            let Some(cache) = cache else {
                let _ = ready_tx.send(());
                return;
            };
            let mut stream = Box::pin(cache.subscribe_to_decryption_reports());
            let _ = ready_tx.send(());
            while let Some(report) = stream.next().await {
                if let Err(e) = &report {
                    tracing::warn!("decryption reports: {e}: decrypted messages may be missed");
                }
                if let Ok(RedecryptorReport::ResolvedUtds { room_id, events }) = report {
                    tracing::debug!("decrypted later in {room_id}: {events:?}");
                    for id in events {
                        if tx.send(Work::Resolved(room_id.clone(), id)).is_err() {
                            return;
                        }
                    }
                }
            }
        })
    };
    let _ = ready_rx.await;
    let worker = spawn_boxed(work(client.clone(), sink, rx));
    (guards, vec![worker, reports])
}

/// The offset between the server's clock and the local one, learned from `unsigned.age` and
/// from the `Date` header of a request made at the start.
///
/// Every sample is a lower bound of the real offset: the server built the response before the
/// local clock was read, a `Date` is cut to whole seconds, and a server may report an age that
/// is too small (Conduit stamps an age of about 1 ms on events that are seconds old, which
/// made history look new). So the offset is the largest sample seen, never the latest.
#[derive(Default)]
struct Skew {
    /// Server time minus local time, in milliseconds. `None` until a sample came in.
    offset_ms: Option<i64>,
}

impl Skew {
    /// Learns from an event that arrived in a sync response at local time `now`.
    fn learn(&mut self, sent: MilliSecondsSinceUnixEpoch, age: Option<i64>, now: i64) {
        if let Some(age) = age {
            // The server built the response `age` ms after the event was sent.
            self.raise(i64::from(sent.get()) + age - now);
        }
    }

    /// Learns from a `Date` header read when the response arrived at local time `now`.
    fn learn_date(&mut self, date: std::time::SystemTime, now: i64) {
        if let Ok(since) = date.duration_since(std::time::UNIX_EPOCH) {
            // `Date` is cut to whole seconds, so the server's clock may be up to 999 ms past it.
            // Take the end of that second: a message the server sent just before the start
            // (Conduit's welcome to its first user) must not count as new. A message sent in
            // the first second after the start may be dropped in exchange.
            let end = i64::try_from(since.as_millis()).unwrap_or(i64::MAX - 999) + 999;
            self.raise(end - now);
        }
    }

    fn raise(&mut self, offset: i64) {
        self.offset_ms = Some(self.offset_ms.map_or(offset, |o| o.max(offset)));
    }

    /// Learns from a synced event the handler received at local time `received`.
    fn learn_from(&mut self, ev: &OriginalSyncRoomMessageEvent, received: i64) {
        self.learn(
            ev.origin_server_ts,
            ev.unsigned.age.map(i64::from),
            received,
        );
    }

    /// The local instant `local` on the server's clock.
    fn server_time(&self, local: MilliSecondsSinceUnixEpoch) -> MilliSecondsSinceUnixEpoch {
        let shifted = i64::from(local.get()).saturating_add(self.offset_ms.unwrap_or(0));
        let millis = UInt::try_from(shifted.max(0)).unwrap_or(UInt::MAX);
        MilliSecondsSinceUnixEpoch(millis)
    }
}

async fn work(client: Client, sink: Arc<dyn EventSink>, mut rx: mpsc::UnboundedReceiver<Work>) {
    let mut seen = Seen::default();
    let started = MilliSecondsSinceUnixEpoch::now();
    let mut skew = Skew::default();
    // Events can come in at once, and a server's age may be wrong: ask for its clock first.
    if let Some(date) = server_date(&client).await {
        skew.learn_date(date, i64::from(MilliSecondsSinceUnixEpoch::now().get()));
    }
    while let Some(item) = rx.recv().await {
        let (room, ev, raw) = match item {
            Work::Synced(room, ev, raw, received) => {
                skew.learn_from(&ev, received);
                (room, *ev, raw)
            }
            Work::Resolved(room_id, event_id) => {
                match resolved(&client, &room_id, &event_id).await {
                    Some(found) => found,
                    None => {
                        tracing::debug!("decrypted {event_id} is no room message, or not found");
                        continue;
                    }
                }
            }
        };
        tracing::debug!("message {} in {}", ev.event_id, room.room_id());
        if room.state() != RoomState::Joined {
            tracing::debug!("passed over {}: the room is not joined", ev.event_id);
            continue;
        }
        if is_history(ev.origin_server_ts, skew.server_time(started)) {
            tracing::debug!(
                "passed over {} as history: sent {}, watcher started {} on the server's clock",
                ev.event_id,
                ev.origin_server_ts.get(),
                skew.server_time(started).get()
            );
            continue;
        }
        // Edits change a message that was already seen: neither extensions nor
        // notifications hear of them again.
        if matches!(ev.content.relates_to, Some(Relation::Replacement(_))) {
            continue;
        }
        let text = text_of(&ev);
        let (Ok(room_id), Ok(sender), Ok(event_id)) = (
            RoomId::new(room.room_id().as_str()),
            UserId::new(ev.sender.as_str()),
            EventId::new(ev.event_id.as_str()),
        ) else {
            continue;
        };
        if !seen.first_time(event_id.as_str()) {
            tracing::debug!("passed over {event_id}: delivered before");
            continue;
        }
        let sender_name = match room.get_member_no_sync(&ev.sender).await {
            Ok(Some(member)) => member.display_name().map(str::to_owned),
            _ => None,
        };
        // Every new message, text or not, is a notification candidate.
        if let Some(candidate) =
            crate::notifications::candidate(&client, &room, &ev, &raw, sender_name.clone()).await
        {
            sink.send(Event::NotifyCandidate(candidate));
        }
        let Some(body) = text else { continue };
        sink.send(Event::RoomMessage {
            room: room_id,
            sender,
            sender_name,
            body,
            event_id,
            ts: u64::from(ev.origin_server_ts.get()),
        });
    }
}

/// The server's clock from the `Date` header of an unauthenticated request, if it sends one.
async fn server_date(client: &Client) -> Option<std::time::SystemTime> {
    let url = client.homeserver().join("_matrix/client/versions").ok()?;
    let response = client
        .http_client()
        .raw()
        .get(url)
        .timeout(std::time::Duration::from_secs(3))
        .send()
        .await
        .ok()?;
    let date = response.headers().get(matrix_sdk::reqwest::header::DATE)?;
    httpdate::parse_http_date(date.to_str().ok()?).ok()
}

/// Whether an event was sent before the watcher started.
fn is_history(sent: MilliSecondsSinceUnixEpoch, started: MilliSecondsSinceUnixEpoch) -> bool {
    sent < started
}

/// Loads an event the redecryptor decrypted and returns it if it is a room message.
async fn resolved(
    client: &Client,
    room_id: &OwnedRoomId,
    event_id: &OwnedEventId,
) -> Option<(
    Room,
    OriginalSyncRoomMessageEvent,
    Raw<AnySyncTimelineEvent>,
)> {
    let room = client.get_room(room_id)?;
    let found = room.load_or_fetch_event(event_id, None).await.ok()?;
    let raw = found.raw().clone();
    match raw.deserialize().ok()? {
        AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(
            SyncMessageLikeEvent::Original(ev),
        )) => Some((room, ev, raw)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn text_notice_and_emote_are_text() {
        for msgtype in ["m.text", "m.notice", "m.emote"] {
            let ev = event(json!({ "msgtype": msgtype, "body": "hi" }));
            assert_eq!(text_of(&ev).as_deref(), Some("hi"), "{msgtype}");
        }
    }

    #[test]
    fn media_and_edits_are_not_delivered() {
        let image = event(json!({ "msgtype": "m.image", "body": "cat.png", "url": "mxc://x/y" }));
        assert_eq!(text_of(&image), None);
        let edit = event(json!({
            "msgtype": "m.text",
            "body": "* fixed",
            "m.new_content": { "msgtype": "m.text", "body": "fixed" },
            "m.relates_to": { "rel_type": "m.replace", "event_id": "$old:x" },
        }));
        assert_eq!(text_of(&edit), None);
        let reply = event(json!({
            "msgtype": "m.text",
            "body": "answer",
            "m.relates_to": { "m.in_reply_to": { "event_id": "$old:x" } },
        }));
        assert_eq!(text_of(&reply).as_deref(), Some("answer"));
    }

    #[test]
    fn events_older_than_the_start_are_history() {
        let ts = |n: u32| MilliSecondsSinceUnixEpoch(n.into());
        assert!(is_history(ts(99), ts(100)));
        assert!(!is_history(ts(100), ts(100)));
        assert!(!is_history(ts(101), ts(100)));
    }

    #[test]
    fn the_cutoff_follows_the_servers_clock_when_events_carry_an_age() {
        let ts = |n: u64| MilliSecondsSinceUnixEpoch(UInt::new(n).unwrap());
        let mut skew = Skew::default();
        // No age yet: the local clock is all there is.
        assert_eq!(skew.server_time(ts(900)), ts(900));
        skew.learn(ts(5000), None, 1000);
        assert_eq!(skew.server_time(ts(900)), ts(900));

        // The server's clock is 4100 ms ahead: an event sent at 5000 with age 100 arrived at local 1000.
        skew.learn(ts(5000), Some(100), 1000);
        let cutoff = skew.server_time(ts(900));
        assert_eq!(cutoff, ts(5000));
        assert!(is_history(ts(4999), cutoff));
        assert!(!is_history(ts(5000), cutoff));

        // A later, smaller sample (a lagging receive) does not pull the offset back.
        skew.learn(ts(5000), Some(100), 3000);
        assert_eq!(skew.server_time(ts(900)), ts(5000));

        // A clock that is behind works the same way.
        let mut behind = Skew::default();
        behind.learn(ts(100), Some(50), 1000);
        assert_eq!(behind.server_time(ts(900)), ts(50));
    }

    #[test]
    fn a_wrong_age_on_old_events_does_not_move_the_cutoff_before_the_start() {
        use std::time::{Duration, UNIX_EPOCH};
        let ts = |n: u64| MilliSecondsSinceUnixEpoch(UInt::new(n).unwrap());
        // The clocks agree. The watcher started at 10_000. The server's Date at the start says
        // 10_000 (whole seconds).
        let mut skew = Skew::default();
        skew.learn_date(UNIX_EPOCH + Duration::from_secs(10), 10_020);
        // Conduit: an event sent at 7_700 arrives at 10_100 with an age of 1.
        skew.learn(ts(7_700), Some(1), 10_100);
        let cutoff = skew.server_time(ts(10_000));
        assert!(is_history(ts(7_700), cutoff), "the old event looked new");
        // The same event without the Date sample is the bug: the cutoff slides to 7_601.
        let mut bare = Skew::default();
        bare.learn(ts(7_700), Some(1), 10_100);
        assert!(!is_history(ts(7_700), bare.server_time(ts(10_000))));
    }

    #[test]
    fn a_message_sent_within_the_dates_second_before_the_start_is_history() {
        use std::time::{Duration, UNIX_EPOCH};
        let ts = |n: u64| MilliSecondsSinceUnixEpoch(UInt::new(n).unwrap());
        // The server's clock reads 10_800 at the start; its Date header says 10 s.
        let mut skew = Skew::default();
        skew.learn_date(UNIX_EPOCH + Duration::from_secs(10), 10_800);
        assert!(is_history(ts(10_500), skew.server_time(ts(10_800))));
    }

    #[test]
    fn the_skew_uses_the_time_the_handler_received_the_event() {
        let ts = |n: u64| MilliSecondsSinceUnixEpoch(UInt::new(n).unwrap());
        let ev: OriginalSyncRoomMessageEvent = serde_json::from_value(json!({
            "type": "m.room.message",
            "event_id": "$e:x",
            "sender": "@a:x",
            "origin_server_ts": 5000,
            "unsigned": { "age": 100 },
            "content": { "msgtype": "m.text", "body": "hi" },
        }))
        .unwrap();
        // Received at local 1000. A worker that read the clock later (say 9000) would get a
        // different offset, so only the carried time counts.
        let mut skew = Skew::default();
        skew.learn_from(&ev, 1000);
        assert_eq!(skew.server_time(ts(900)), ts(5000));
    }

    #[test]
    fn an_event_id_counts_once_and_old_ids_expire() {
        let mut seen = Seen::default();
        assert!(seen.first_time("$a"));
        assert!(!seen.first_time("$a"));
        for i in 0..SEEN_CAPACITY {
            assert!(seen.first_time(&format!("$n{i}")));
        }
        // "$a" aged out, so it counts as new again; the set stays bounded.
        assert!(seen.first_time("$a"));
        assert!(seen.set.len() <= SEEN_CAPACITY);
        assert_eq!(seen.set.len(), seen.order.len());
    }
}
