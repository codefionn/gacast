//! Typing notifications: sends the user's typing state with the throttle from core, and
//! reports who else types in the open room.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gacast_core::{
    Event, RoomId, TYPING_IDLE_MS, TYPING_TIMEOUT_MS, Typer, TypingThrottle, UserId,
};
use matrix_sdk::ruma::api::client::typing::create_typing_event::v3::{Request, Typing, TypingInfo};

use crate::service::{EventSink, Inner, active_client, spawn_boxed};

/// The throttle and the clock it runs on.
pub(crate) struct Typist {
    start: Instant,
    throttle: std::sync::Mutex<TypingThrottle>,
    /// Notices queue here in the order they were decided, and one task sends them in turn,
    /// so a `false` never overtakes the `true` before it.
    queue: tokio::sync::mpsc::UnboundedSender<(RoomId, bool)>,
    /// The queue's receiving end until the sender task takes it on the first notice.
    pending: std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<(RoomId, bool)>>>,
}

impl Default for Typist {
    fn default() -> Self {
        let (queue, rx) = tokio::sync::mpsc::unbounded_channel();
        Self {
            start: Instant::now(),
            throttle: std::sync::Mutex::new(TypingThrottle::default()),
            queue,
            pending: std::sync::Mutex::new(Some(rx)),
        }
    }
}

impl Typist {
    fn now(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

/// A keystroke in the composer of `room`. Sends what the throttle says and arms the idle
/// timer.
pub(crate) fn input(inner: &Arc<Inner>, room: RoomId, empty: bool) {
    let typist = &inner.typist;
    let now = typist.now();
    let sends = match typist.throttle.lock() {
        Ok(mut t) => t.input(&room, empty, now),
        Err(_) => return,
    };
    for (room, on) in sends {
        send(inner, room, on);
    }
    if !empty {
        let inner = inner.clone();
        spawn_boxed(async move {
            tokio::time::sleep(Duration::from_millis(TYPING_IDLE_MS)).await;
            let now = inner.typist.now();
            let stop = inner
                .typist
                .throttle
                .lock()
                .ok()
                .and_then(|mut t| t.tick(now));
            if let Some((room, on)) = stop {
                send(&inner, room, on);
            }
        });
    }
}

/// Typing stops now: a send, a room switch, the setting turned off.
pub(crate) fn stop(inner: &Arc<Inner>) {
    let stop = inner.typist.throttle.lock().ok().and_then(|mut t| t.stop());
    if let Some((room, on)) = stop {
        send(inner, room, on);
    }
}

/// Queues one typing notice. The first notice starts the task that sends them in order.
fn send(inner: &Arc<Inner>, room: RoomId, on: bool) {
    let rx = inner.typist.pending.lock().ok().and_then(|mut p| p.take());
    if let Some(mut rx) = rx {
        let inner = inner.clone();
        spawn_boxed(async move {
            while let Some((room, on)) = rx.recv().await {
                if let Err(e) = deliver(&inner, room, on).await {
                    tracing::warn!("typing notice failed: {e}");
                }
            }
        });
    }
    let _ = inner.typist.queue.send((room, on));
}

/// Sends one typing notice with the spec's 30 s timeout. The SDK's `typing_notice` uses its own
/// 4 s timeout, so the request goes out directly.
async fn deliver(inner: &Arc<Inner>, room: RoomId, on: bool) -> crate::error::Result<()> {
    let client = active_client(inner).await?;
    let user = client
        .user_id()
        .ok_or_else(|| crate::error::Error::other("err.not_signed_in"))?
        .to_owned();
    let room_id =
        matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(crate::error::Error::external)?;
    let state = if on {
        Typing::Yes(TypingInfo::new(Duration::from_millis(TYPING_TIMEOUT_MS)))
    } else {
        Typing::No
    };
    client
        .send(Request::new(user, room_id, state))
        .await
        .map_err(crate::error::Error::external)?;
    Ok(())
}

/// Reports who else types in `room` whenever it changes, until the task is aborted.
pub(crate) async fn run_typing(room: RoomId, sdk_room: matrix_sdk::Room, sink: Arc<dyn EventSink>) {
    let (_guard, mut rx) = sdk_room.subscribe_to_typing_notifications();
    let me = sdk_room.own_user_id().to_owned();
    loop {
        let ids = match rx.recv().await {
            Ok(ids) => ids,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(_) => break,
        };
        let mut typers = Vec::new();
        for id in ids.into_iter().filter(|id| *id != me) {
            let name = match sdk_room.get_member_no_sync(&id).await {
                Ok(Some(m)) => m.name().to_owned(),
                _ => id.localpart().to_owned(),
            };
            if let Ok(user) = UserId::new(id.to_string()) {
                typers.push(Typer { user, name });
            }
        }
        sink.send(Event::TypingChanged {
            room: room.clone(),
            typers,
        });
    }
}
