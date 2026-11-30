//! Presence: sends the user's own state with `Client::set_presence`, reports `m.presence`
//! events from sync as core `PresenceChanged`, and polls `GET /presence/{userId}/status`
//! under sliding sync, which carries no presence. The poll only asks about the users core
//! says the user can see ([`gacast_core::watched`]): the peers of the direct messages, and the
//! members of the open room while its member panel or a person panel is open.
//!
//! Whether the server tracks presence at all is found by asking, once this account's stored
//! choice is known: after the own state is sent, the server's answer for the user's own
//! status says online or away, or carries a last-active time. A server with presence off
//! (Synapse with it turned off, or the testbed's Conduit) takes the state and answers plain
//! offline to an online or away state, and core then shows no dots. A server that refuses
//! the state or the read with a 4xx counts as one without presence too. A transport error, a
//! 5xx, or a plain offline after the user chose offline proves nothing: the adapter asks
//! again with backoff and when the choice changes, and meanwhile any presence of another
//! user (sync, or under sliding sync a poll of a few watched users) shows that the server
//! tracks it.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gacast_core::{Event, Presence, PresenceKind, UserId, effective_presence};
use matrix_sdk::Client;
use matrix_sdk::event_handler::EventHandlerDropGuard;
use matrix_sdk::ruma::OwnedUserId;
use matrix_sdk::ruma::api::client::presence::get_presence;
use matrix_sdk::ruma::events::presence::PresenceEvent;
use matrix_sdk::ruma::presence::PresenceState;
use tokio::task::JoinHandle;

use crate::service::{EventSink, Inner, active_client, spawn_boxed};

/// How often the sliding-sync poll asks again about one watched user. The crate's own tests
/// poll faster, so a test that waits out poll rounds waits seconds, not minutes.
#[cfg(not(feature = "testing"))]
const POLL: Duration = Duration::from_secs(30);
#[cfg(feature = "testing")]
const POLL: Duration = Duration::from_secs(3);

/// How often the poll wakes to see whose answer is due and whether the own state is due.
#[cfg(not(feature = "testing"))]
const TICK: Duration = Duration::from_secs(10);
#[cfg(feature = "testing")]
const TICK: Duration = Duration::from_secs(1);

/// How often the own state is sent again under sliding sync. Synapse does not count a
/// sliding sync as being online and marks the user offline after half a minute without it.
const RENEW: Duration = Duration::from_secs(20);

/// The most watched users asked while support is still unknown.
const PROBE_PEERS: usize = 5;

/// How long the probe waits for the stored choice before it gives up on this session.
const LOAD_WAIT: Duration = Duration::from_secs(60);

/// The first and the longest wait between two support probes that proved nothing.
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(300);

/// The user's choice, whether it was loaded for this account, and whether the app is away
/// by itself.
#[derive(Default)]
pub(crate) struct Own {
    state: std::sync::Mutex<OwnState>,
    /// Woken on every choice, so the probe can go on.
    changed: tokio::sync::Notify,
    /// The users whose dots the user can see, as core last said.
    watched: std::sync::Mutex<Vec<OwnedUserId>>,
    /// Woken when `watched` changes, so the poll asks about new users at once.
    watch_changed: tokio::sync::Notify,
}

#[derive(Default)]
struct OwnState {
    choice: PresenceKind,
    /// The choice came for the account that is active now.
    loaded: bool,
    away: bool,
}

impl Own {
    fn effective(&self) -> PresenceKind {
        self.state
            .lock()
            .map(|s| effective_presence(s.choice, s.away))
            .unwrap_or_default()
    }

    fn loaded(&self) -> bool {
        self.state.lock().is_ok_and(|s| s.loaded)
    }

    fn watched(&self) -> Vec<OwnedUserId> {
        self.watched.lock().map(|w| w.clone()).unwrap_or_default()
    }

    /// A new account became active: its choice is not known yet, and nothing of the last
    /// account's choice goes to it. Auto-away belongs to the device and stays.
    fn reset(&self) {
        if let Ok(mut s) = self.state.lock() {
            s.choice = PresenceKind::default();
            s.loaded = false;
        }
    }

    /// Waits until the stored choice came, or [`LOAD_WAIT`] passed. True when it came.
    async fn wait_loaded(&self) -> bool {
        let wait = async {
            loop {
                let changed = self.changed.notified();
                if self.loaded() {
                    return;
                }
                changed.await;
            }
        };
        tokio::time::timeout(LOAD_WAIT, wait).await.is_ok()
    }
}

fn to_sdk(kind: PresenceKind) -> PresenceState {
    match kind {
        PresenceKind::Online => PresenceState::Online,
        PresenceKind::Unavailable => PresenceState::Unavailable,
        PresenceKind::Offline => PresenceState::Offline,
    }
}

fn from_sdk(state: &PresenceState) -> PresenceKind {
    match state {
        PresenceState::Online => PresenceKind::Online,
        PresenceState::Unavailable => PresenceKind::Unavailable,
        _ => PresenceKind::Offline,
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn presence(state: &PresenceState, ago_ms: Option<u64>, active: Option<bool>) -> Presence {
    Presence {
        kind: from_sdk(state),
        // To the minute: the words say no more, and a poll's network delay then does not
        // make every answer look new.
        last_active: ago_ms.map(|ago| now_ms().saturating_sub(ago) / 60_000 * 60_000),
        currently_active: active.unwrap_or(false),
    }
}

/// The user chose `kind` in the profile menu.
pub(crate) fn set(inner: &Arc<Inner>, kind: PresenceKind) {
    let was_loaded = inner.presence.loaded();
    if let Ok(mut s) = inner.presence.state.lock() {
        s.choice = kind;
        s.loaded = true;
    }
    inner.presence.changed.notify_waiters();
    // The first choice of a session is sent by the probe in [`watch`].
    if was_loaded {
        publish(inner);
    }
}

/// Core says whose dots the user can see. Under sliding sync the poll asks about them.
pub(crate) fn watch_users(inner: &Inner, users: Vec<UserId>) {
    let users: Vec<OwnedUserId> = users
        .iter()
        .filter_map(|u| matrix_sdk::ruma::UserId::parse(u.as_str()).ok())
        .collect();
    if let Ok(mut w) = inner.presence.watched.lock() {
        *w = users;
    }
    inner.presence.watch_changed.notify_one();
}

/// The app went away by itself or came back.
pub(crate) fn auto_away(inner: &Arc<Inner>, away: bool) {
    let changed = inner
        .presence
        .state
        .lock()
        .map(|mut s| std::mem::replace(&mut s.away, away) != away)
        .unwrap_or(false);
    // Before the choice is known nothing goes out; the probe sends it with the away.
    if changed && inner.presence.loaded() {
        publish(inner);
    }
}

/// Sends the effective state, off the caller's task. Without a session it waits for the
/// next sign-in, which sends it from [`watch`].
fn publish(inner: &Arc<Inner>) {
    let inner = inner.clone();
    spawn_boxed(async move {
        let Ok(client) = active_client(&inner).await else {
            return;
        };
        let kind = inner.presence.effective();
        if let Err(e) = client.set_presence(to_sdk(kind), None, true).await {
            tracing::debug!("could not set presence: {e}");
        }
    });
}

/// Starts reporting presence for `client`: the sync handler, and a task that sends the
/// user's state, finds out whether the server tracks presence and, under sliding sync,
/// polls. Dropping the guards unregisters the handler; the owner aborts the task.
pub(crate) fn watch(
    inner: &Arc<Inner>,
    client: &Client,
    sliding: bool,
) -> (Vec<EventHandlerDropGuard>, Vec<JoinHandle<()>>) {
    inner.presence.reset();
    // `/sync` sends the SDK's default (online) with every request. Until this account's
    // choice is known it sends offline, which changes nothing on the server.
    {
        use futures_util::FutureExt as _;
        // Without `immediate` it only sets the default and is ready at once.
        let _ = client
            .set_presence(PresenceState::Offline, None, false)
            .now_or_never();
    }
    let sink = inner.sink.clone();
    let handler = {
        let sink = sink.clone();
        client.add_event_handler(move |ev: PresenceEvent| {
            let c = &ev.content;
            if let Ok(user) = UserId::new(ev.sender.to_string()) {
                sink.send(Event::PresenceChanged {
                    user,
                    presence: presence(
                        &c.presence,
                        c.last_active_ago.map(u64::from),
                        c.currently_active,
                    ),
                });
            }
            async {}
        })
    };
    let guards = vec![client.event_handler_drop_guard(handler)];
    let task = {
        let client = client.clone();
        let inner = inner.clone();
        spawn_boxed(async move {
            // Never publish a state this account did not choose: wait for its stored one.
            if !inner.presence.wait_loaded().await {
                tracing::warn!("the presence choice never came; presence stays unknown");
                return;
            }
            let mut retry = RETRY_FIRST;
            loop {
                let changed = inner.presence.changed.notified();
                match probe(&client, inner.presence.effective()).await {
                    Support::Yes => break,
                    Support::No => {
                        sink.send(Event::PresenceSupported(false));
                        return;
                    }
                    Support::Unknown => {}
                }
                if sliding && watched_show_presence(&inner, &client).await {
                    break;
                }
                // Again after a while, or as soon as the choice changes.
                tokio::select! {
                    () = tokio::time::sleep(retry) => {}
                    () = changed => {}
                }
                retry = (retry * 2).min(RETRY_MAX);
            }
            sink.send(Event::PresenceSupported(true));
            if sliding {
                poll(&inner, &client, sink.as_ref()).await;
            }
        })
    };
    (guards, vec![task])
}

/// What one probe found out.
#[derive(Debug, PartialEq, Eq)]
enum Support {
    Yes,
    No,
    /// No answer, a server fault, or an answer that fits both.
    Unknown,
}

/// A refusal is a real answer (4xx, except too many requests); anything else may pass.
fn refused(e: Option<&matrix_sdk::ruma::api::error::Error>) -> bool {
    e.is_some_and(|e| e.status_code.is_client_error() && e.status_code.as_u16() != 429)
}

/// Sends `kind` as the user's state and reads it back.
async fn probe(client: &Client, kind: PresenceKind) -> Support {
    if let Err(e) = client.set_presence(to_sdk(kind), None, true).await {
        if refused(e.as_client_api_error()) {
            tracing::info!("the server does not take presence: {e}");
            return Support::No;
        }
        tracing::debug!("could not send presence, will ask again: {e}");
        return Support::Unknown;
    }
    let Some(me) = client.user_id().map(ToOwned::to_owned) else {
        return Support::Unknown;
    };
    match client.send(get_presence::v3::Request::new(me)).await {
        Ok(r) => {
            if r.presence != PresenceState::Offline
                || r.last_active_ago.is_some()
                || r.currently_active.is_some()
            {
                Support::Yes
            } else if kind == PresenceKind::Offline {
                // Offline is what a server without presence says too.
                Support::Unknown
            } else {
                Support::No
            }
        }
        Err(e) if refused(e.as_client_api_error()) => {
            tracing::info!("the server does not report presence: {e}");
            Support::No
        }
        Err(e) => {
            tracing::debug!("could not read presence, will ask again: {e}");
            Support::Unknown
        }
    }
}

/// Whether the server reports one of the first watched users as anything but plain offline.
async fn watched_show_presence(inner: &Inner, client: &Client) -> bool {
    for user in inner.presence.watched().into_iter().take(PROBE_PEERS) {
        if let Ok(r) = client.send(get_presence::v3::Request::new(user)).await
            && (r.presence != PresenceState::Offline
                || r.last_active_ago.is_some()
                || r.currently_active.is_some())
        {
            return true;
        }
    }
    false
}

/// Asks for the presence of each watched user every [`POLL`], and of a newly watched user at
/// once. Sends the user's own state again every [`RENEW`].
async fn poll(inner: &Inner, client: &Client, sink: &dyn EventSink) {
    // When each watched user was last asked about.
    let mut asked: HashMap<OwnedUserId, Instant> = HashMap::new();
    // The probe has just sent the own state.
    let mut renewed = Instant::now();
    loop {
        if renewed.elapsed() >= RENEW {
            renewed = Instant::now();
            let kind = inner.presence.effective();
            if let Err(e) = client.set_presence(to_sdk(kind), None, true).await {
                tracing::debug!("could not renew presence: {e}");
            }
        }
        let users = inner.presence.watched();
        asked.retain(|u, _| users.contains(u));
        for user in users {
            if asked.get(&user).is_some_and(|at| at.elapsed() < POLL) {
                continue;
            }
            asked.insert(user.clone(), Instant::now());
            let Ok(r) = client
                .send(get_presence::v3::Request::new(user.clone()))
                .await
            else {
                continue;
            };
            let ago = r
                .last_active_ago
                .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
            if let Ok(user) = UserId::new(user.to_string()) {
                sink.send(Event::PresenceChanged {
                    user,
                    presence: presence(&r.presence, ago, r.currently_active),
                });
            }
        }
        tokio::select! {
            () = tokio::time::sleep(TICK) => {}
            () = inner.presence.watch_changed.notified() => {}
        }
    }
}
