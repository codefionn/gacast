//! MatrixRTC voice calls on the Matrix side: where the call server is, who is in each room's
//! call, our own membership, and the media keys that go between the members.
//!
//! This module speaks Matrix only. The app hands the results to gacast-rtc, which does the
//! LiveKit side, and hands the media keys that arrive here back to it.
//!
//! What goes over the wire matches Element Call 0.28.2, so the two clients can share a call:
//!
//! - The membership is the state event `org.matrix.msc3401.call.member` with the state key
//!   `_@user:server_DEVICE_m.call` ([`MemberContent`]). Leaving sends `{}` under the same key.
//!   `expires` is four hours and the event is sent again (with `created_ts`) at half of it.
//! - Where the server has delayed events (MSC4140), a delayed `{}` is scheduled first and
//!   restarted every few seconds, so a client that dies leaves the call by itself. There is no
//!   server check: if scheduling fails for any reason, the call goes on without it and relies
//!   on `expires`. The restart is the original MSC4140 request, which carries the access
//!   token: Synapse refuses the newer path form without one. The delayed leave goes first
//!   because a server without delayed events would apply the `{}` at once, and the join sent
//!   right after then wins.
//! - Media keys travel as Olm-encrypted to-device events of type
//!   `io.element.call.encryption_keys`: 16 random bytes, unpadded base64, index
//!   `(previous + 1) % 256`. A key that arrived unencrypted is dropped. We send our current key
//!   to everybody in the call when we join and to every newcomer, and rotate when somebody
//!   leaves. The new key is used locally one second after it was sent.
//! - Who is in a call comes from the state events themselves, on both sync protocols. A
//!   member whose `created_ts + expires` has passed, or whose content is `{}`, is not in it.
//!   The user is the event's sender, never a name inside the content.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::Engine as _;
use gacast_core::Message;
use gacast_core::{CallMember, Event, RoomId, UserId};
use matrix_sdk::{
    Client, Room,
    deserialized_responses::EncryptionInfo,
    event_handler::EventHandlerDropGuard,
    ruma::{
        OwnedDeviceId, OwnedUserId,
        api::client::{
            delayed_events::{
                DelayParameters, delayed_state_event,
                update_delayed_event::{UpdateAction, msc4140_v1 as update_delayed},
            },
            rtc::RtcTransport,
        },
        events::{AnySyncStateEvent, AnyToDeviceEvent, AnyToDeviceEventContent, StateEventType},
        serde::Raw,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    sync::{broadcast, mpsc},
    task::JoinHandle,
};
use zeroize::Zeroizing;

use crate::{
    error::{Error, Result},
    service::{EventSink, spawn_boxed},
};

/// The slot of a room's one call, as JWT services and homeservers hash it into the name of
/// the LiveKit room. Both spellings of it name the same room there.
pub const SLOT_ID: &str = "m.call#ROOM";
/// The state event type of a call membership.
pub const MEMBER_EVENT: &str = "org.matrix.msc3401.call.member";
/// The to-device type of a media key.
pub const KEYS_EVENT: &str = "io.element.call.encryption_keys";
/// How long a membership lasts without being sent again, as Element Call sets it.
pub const DEFAULT_EXPIRES_MS: u64 = 14_400_000;
/// A media key is this many bytes.
const KEY_LEN: usize = 16;
/// The event that tells a room a call started (MSC4075), under the name clients listen for.
pub const NOTIFICATION_EVENT: &str = "org.matrix.msc4075.rtc.notification";

/// How long a client that got the notification keeps ringing.
const RING_MS: u64 = 30_000;

/// How long after its first membership began a call still counts as just started.
const START_FRESH_MS: u64 = 60_000;
/// How far the clock of a member's client may lag behind ours and its call still count as
/// started after we began to watch.
const START_SKEW_MS: u64 = 10_000;

/// Whether a call whose first membership began at `began` started just now, for a watch that
/// began at `since`: less than [`START_FRESH_MS`] ago, and not before the watch. A call that
/// was already running when the app started, or that the first sync brings, is no news.
fn fresh_start(began: u64, now: u64, since: u64) -> bool {
    now.saturating_sub(began) <= START_FRESH_MS && began.saturating_add(START_SKEW_MS) >= since
}

/// The content of the notification that a call started: a ring in a direct message, a plain
/// notification anywhere else, for everybody in the room.
fn notification_content(member_event: &str, ring: bool, now_ms: u64) -> Value {
    json!({
        "sender_ts": now_ms,
        "lifetime": RING_MS,
        "m.mentions": { "user_ids": [], "room": true },
        "m.relates_to": { "rel_type": "m.reference", "event_id": member_event },
        "notification_type": if ring { "ring" } else { "notification" },
    })
}

/// The power level that lets any member join a call: sent as the level of [`MEMBER_EVENT`].
pub(crate) const MEMBER_POWER_LEVEL: u8 = 0;

/// The `events` part of the power levels of a room gacast creates: the defaults every server
/// gives a new room, and the call membership at level 0 so that any member can join a call.
/// A power level override replaces the whole `events` map, so the defaults are listed here.
pub(crate) fn power_level_override()
-> Result<Raw<matrix_sdk::ruma::api::client::room::create_room::RoomPowerLevelsContentOverride>> {
    let events = json!({
        "m.room.name": 50,
        "m.room.power_levels": 100,
        "m.room.history_visibility": 100,
        "m.room.canonical_alias": 50,
        "m.room.avatar": 50,
        "m.room.tombstone": 100,
        "m.room.server_acl": 100,
        "m.room.encryption": 100,
        MEMBER_EVENT: MEMBER_POWER_LEVEL,
    });
    Ok(Raw::new(&json!({ "events": events }))?.cast_unchecked())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The state key under which `user`'s `device` keeps its membership.
#[must_use]
pub fn member_state_key(user: &str, device: &str) -> String {
    format!("_{user}_{device}_m.call")
}

/// The `membershipID` of a member and the `member.id` of its keys.
fn membership_id(user: &str, device: &str) -> String {
    format!("{user}:{device}")
}

// --- membership content ---

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusActive {
    #[serde(rename = "type")]
    pub kind: String,
    pub focus_selection: String,
}

/// The transport type of MSC4195 as clients have sent it so far.
pub const LIVEKIT: &str = "livekit";
/// The transport type of the stable MSC4195.
pub const M_LIVEKIT: &str = "m.livekit";

/// The content of a joined membership, exactly as Element Call sends it. ruma's own type
/// lacks `membershipID` and the `multi_sfu` selection, so gacast keeps this one and its tests
/// pin the JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberContent {
    pub application: String,
    pub call_id: String,
    pub scope: String,
    pub device_id: String,
    #[serde(rename = "membershipID")]
    pub membership_id: String,
    pub expires: u64,
    pub focus_active: FocusActive,
    /// The transports this member publishes on: one, its own.
    pub foci_preferred: Vec<Value>,
    /// When the membership began, on the sender's clock. Only updates carry it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_ts: Option<u64>,
}

impl MemberContent {
    /// The first join of `user` on `device` to the call of `room`, whose LiveKit service is
    /// at `service_url`.
    #[must_use]
    pub fn join(user: &str, device: &str, room: &str, service_url: &str, expires_ms: u64) -> Self {
        Self::join_on(user, device, room, &Focus::service(service_url), expires_ms)
    }

    /// The first join of `user` on `device` to the call of `room`, publishing on `focus`.
    #[must_use]
    pub fn join_on(user: &str, device: &str, room: &str, focus: &Focus, expires_ms: u64) -> Self {
        Self {
            application: "m.call".to_owned(),
            call_id: String::new(),
            scope: "m.room".to_owned(),
            device_id: device.to_owned(),
            membership_id: membership_id(user, device),
            expires: expires_ms,
            focus_active: FocusActive {
                kind: "livekit".to_owned(),
                focus_selection: "multi_sfu".to_owned(),
            },
            foci_preferred: vec![focus.to_json(room)],
            created_ts: None,
        }
    }

    /// This membership sent again at `now_ms`: `created_ts` stays the time of the first join
    /// and `expires` grows by the time since, so it ends `base` after the new send.
    #[must_use]
    pub fn refreshed(&self, created_ms: u64, now_ms: u64, base_ms: u64) -> Self {
        Self {
            created_ts: Some(created_ms),
            expires: now_ms.saturating_sub(created_ms).saturating_add(base_ms),
            ..self.clone()
        }
    }
}

/// A member as the tracker sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tracked {
    user: String,
    device: String,
    /// The `membershipID`, or what stands for it where the event has none.
    member_id: String,
    /// When the membership began: the oldest one names the call server for a member whose
    /// homeserver has none.
    began: u64,
    transports: Vec<Focus>,
    /// When it ends, in milliseconds since the epoch.
    expires_at: u64,
}

/// Reads a call.member event. `None` for a leave (`{}`), another application, or a content
/// that has no device.
fn parse_member(sender: &str, origin_ts: u64, content: &Value) -> Option<Tracked> {
    #[derive(Deserialize)]
    struct Loose {
        application: Option<String>,
        scope: Option<String>,
        device_id: Option<String>,
        expires: Option<u64>,
        created_ts: Option<u64>,
        #[serde(rename = "membershipID")]
        membership_id: Option<String>,
        #[serde(default)]
        foci_preferred: Vec<Value>,
    }
    let loose: Loose = serde_json::from_value(content.clone()).ok()?;
    if loose.application.as_deref().is_some_and(|a| a != "m.call")
        || loose.scope.as_deref().is_some_and(|s| s != "m.room")
    {
        return None;
    }
    let device = loose.device_id.filter(|d| !d.is_empty())?;
    let began = loose.created_ts.unwrap_or(origin_ts);
    // Clamp expiry so a malicious member cannot send `expires = u64::MAX` or a far-future
    // `created_ts` to persist indefinitely in the call roster and keep receiving media keys.
    let max_expires_at = if origin_ts > 0 {
        origin_ts.saturating_add(DEFAULT_EXPIRES_MS)
    } else {
        began.saturating_add(DEFAULT_EXPIRES_MS)
    };
    let expires_at = began
        .saturating_add(loose.expires.unwrap_or(DEFAULT_EXPIRES_MS))
        .min(max_expires_at);
    Some(Tracked {
        user: sender.to_owned(),
        member_id: loose
            .membership_id
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| membership_id(sender, &device)),
        device,
        began,
        transports: loose
            .foci_preferred
            .iter()
            .filter_map(Focus::parse)
            .collect(),
        expires_at,
    })
}

// --- discovery ---

/// A LiveKit transport (MSC4195): where a member publishes its media. A homeserver
/// advertises one, and every member names its own in its membership. It has the address of
/// the LiveKit JWT service, the WebSocket address of the SFU, or both while servers migrate
/// from the first to the second.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Focus {
    /// [`LIVEKIT`] or [`M_LIVEKIT`], as it was advertised.
    pub kind: String,
    /// The JWT service. A token comes from it for an OpenID token.
    pub service_url: Option<String>,
    /// The SFU. A token for it comes from the homeserver.
    pub url: Option<String>,
    /// The homeserver the SFU at `url` belongs to, where it is not the sender's.
    pub server_name: Option<String>,
}

/// How a token for a [`Focus`] is had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FocusAuth {
    /// From the JWT service at this address, for an OpenID token. The LiveKit identity is
    /// `{mxid}:{device}`.
    Service(String),
    /// From our homeserver (`/rtc/livekit/get_token`), for the SFU at this address. The
    /// LiveKit identity is a hash of the Matrix user and the member id.
    Homeserver(String),
}

impl Focus {
    /// The transport of a JWT service, as gacast and older clients know it.
    #[must_use]
    pub fn service(service_url: &str) -> Self {
        Self {
            kind: LIVEKIT.to_owned(),
            service_url: Some(service_url.to_owned()),
            url: None,
            server_name: None,
        }
    }

    /// Reads a transport from a membership or from what a homeserver advertises. `None` for
    /// another kind of transport, or one with neither address.
    #[must_use]
    pub fn parse(value: &Value) -> Option<Self> {
        let kind = value.get("type")?.as_str()?;
        if kind != LIVEKIT && kind != M_LIVEKIT {
            return None;
        }
        let text = |name: &str| {
            value
                .get(name)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        // Reject malformed or non-HTTP(S)/WS(S) transport URLs up front.
        let valid_url = |raw: Option<String>, schemes: &[&str]| {
            raw.filter(|s| {
                url::Url::parse(s)
                    .ok()
                    .is_some_and(|u| schemes.contains(&u.scheme()) && u.host_str().is_some())
            })
        };
        let service_url = valid_url(text("livekit_service_url"), &["https", "http"]);
        let url = valid_url(text("url"), &["wss", "ws"]);
        if service_url.is_none() && url.is_none() {
            return None;
        }
        Some(Self {
            kind: kind.to_owned(),
            service_url,
            // It only has a meaning beside `url`.
            server_name: url.as_ref().and_then(|_| text("server_name")),
            url,
        })
    }

    /// The transport as a membership names it. `livekit_alias` goes with a JWT service: no
    /// service reads it any more, but clients built on older Ruma refuse an entry without.
    #[must_use]
    pub fn to_json(&self, room: &str) -> Value {
        let mut out = serde_json::Map::new();
        out.insert("type".to_owned(), json!(self.kind));
        if let Some(service) = &self.service_url {
            out.insert("livekit_service_url".to_owned(), json!(service));
            out.insert("livekit_alias".to_owned(), json!(room));
        }
        if let Some(url) = &self.url {
            out.insert("url".to_owned(), json!(url));
            if let Some(server) = &self.server_name {
                out.insert("server_name".to_owned(), json!(server));
            }
        }
        Value::Object(out)
    }

    /// How a token for this transport is had. Like Element Call: the homeserver only where
    /// there is no JWT service, because the way decides the LiveKit identity, and clients
    /// from before the hashed identity look for `{mxid}:{device}`.
    #[must_use]
    pub fn auth(&self) -> Option<FocusAuth> {
        match (&self.service_url, &self.url) {
            (Some(service), _) => Some(FocusAuth::Service(service.clone())),
            (None, Some(url)) => Some(FocusAuth::Homeserver(url.clone())),
            (None, None) => None,
        }
    }

    /// The address a person would name the transport by.
    #[must_use]
    pub fn address(&self) -> &str {
        self.service_url
            .as_deref()
            .or(self.url.as_deref())
            .unwrap_or_default()
    }
}

/// The transport to use from a list: the first `m.livekit` one, else the first `livekit`.
fn select_focus(list: &[Value]) -> Option<Focus> {
    let all: Vec<Focus> = list.iter().filter_map(Focus::parse).collect();
    all.iter()
        .find(|f| f.kind == M_LIVEKIT)
        .or_else(|| all.first())
        .cloned()
}

/// Unpadded base64 of the SHA-256 of the JSON list of `parts`: how MSC4195 hashes names.
fn hashed(parts: &[&str]) -> String {
    use sha2::{Digest as _, Sha256};
    let json = serde_json::to_vec(parts).unwrap_or_default();
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(Sha256::digest(json))
}

/// Someone in a room's call, as their membership has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallPeer {
    pub user: String,
    pub device: String,
    pub member_id: String,
    /// When the membership began, in milliseconds since the epoch.
    pub began: u64,
    /// The transports the member publishes on.
    pub transports: Vec<Focus>,
}

impl CallPeer {
    /// The names this member may have on LiveKit. Which one depends on how its client got
    /// its token: `{mxid}:{device}` from a JWT service, a hash of the user and the member id
    /// from a homeserver. Element Call of mid 2026 hashed the device in as well.
    #[must_use]
    pub fn identities(&self) -> Vec<String> {
        vec![
            membership_id(&self.user, &self.device),
            hashed(&[&self.user, &self.member_id]),
            hashed(&[&self.user, &self.device, &self.member_id]),
        ]
    }

    /// The transport the member publishes on.
    #[must_use]
    pub fn transport(&self) -> Option<&Focus> {
        self.transports
            .iter()
            .find(|f| f.kind == M_LIVEKIT)
            .or_else(|| self.transports.first())
    }
}

/// What asking the homeserver for its call server found.
#[derive(Debug)]
pub enum Discovery {
    /// The transport it advertises.
    Advertised(Focus),
    /// The server answered that it has none.
    NotAdvertised,
    /// The question failed (network, 5xx). Nothing is known.
    Unknown(Error),
}

/// An OpenID token, as the jwt service takes it.
#[derive(Debug, Clone)]
pub struct OpenId {
    pub access_token: String,
    pub token_type: String,
    pub matrix_server_name: String,
    pub expires_in: u64,
}

// --- keys ---

/// A media key for a participant of the call, to hand to the media layer.
pub struct CallKey {
    /// The LiveKit identity the key belongs to, `{mxid}:{device_id}`.
    pub identity: String,
    pub index: u32,
    pub key: Zeroizing<Vec<u8>>,
    /// True for our own key.
    pub local: bool,
}

impl std::fmt::Debug for CallKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallKey")
            .field("identity", &self.identity)
            .field("index", &self.index)
            .field("local", &self.local)
            .field("key", &"..")
            .finish()
    }
}

/// A key that came in over to-device, from the device the Olm session says sent it.
#[derive(Clone)]
struct Incoming {
    room: String,
    user: String,
    device: String,
    index: u32,
    key: Zeroizing<Vec<u8>>,
}

/// The members of a room's call changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MembersUpdate {
    pub room: String,
}

fn decode_key(s: &str) -> Option<Zeroizing<Vec<u8>>> {
    let engine = base64::engine::general_purpose::STANDARD_NO_PAD;
    // Padded input is tolerated.
    let key = engine.decode(s.trim_end_matches('=')).ok()?;
    (!key.is_empty() && key.len() <= 64).then(|| Zeroizing::new(key))
}

fn encode_key(key: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(key)
}

/// The to-device content of a media key.
fn key_content(room: &str, user: &str, device: &str, index: u32, key: &[u8]) -> Value {
    let key = encode_key(key);
    let id = membership_id(user, device);
    json!({
        "room_id": room,
        "member_id": id,
        "media_key": { "index": index, "key": key },
        "keys": { "index": index, "key": key },
        "member": { "claimed_device_id": device, "id": id },
    })
}

/// Reads a media key event. The room and the key come from the content; who sent it is not
/// decided here.
fn parse_key(content: &Value) -> Option<(String, u32, Zeroizing<Vec<u8>>)> {
    let room = content.get("room_id")?.as_str()?.to_owned();
    let entry = content
        .get("media_key")
        .filter(|v| v.is_object())
        .or_else(|| content.get("keys").filter(|v| v.is_object()))?;
    let index = u32::try_from(entry.get("index")?.as_u64()?).ok()?;
    if index > 255 {
        return None;
    }
    let key = decode_key(entry.get("key")?.as_str()?)?;
    Some((room, index, key))
}

fn random_key() -> Result<Zeroizing<Vec<u8>>> {
    let mut key = Zeroizing::new(vec![0u8; KEY_LEN]);
    getrandom::fill(&mut key)
        .map_err(|e| Error::other(Message::with_error("err.no_randomness", e)))?;
    Ok(key)
}

// --- the account's side: tracker and handlers ---

type Snapshot = Arc<Mutex<HashMap<String, Vec<(String, String)>>>>;
/// Per room, the members of its call with what the media side needs, oldest first.
type Peers = Arc<Mutex<HashMap<String, Vec<CallPeer>>>>;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

enum Update {
    State {
        room: Room,
        state_key: String,
        sender: String,
        origin_ts: u64,
        content: Value,
    },
    /// A room's `m.room.member` state changed: re-check active call members so kicked, banned
    /// or departed users are evicted immediately instead of receiving future media keys.
    RoomMember { room: Room },
}

/// What the active account has for calls. Cheap to clone.
#[derive(Clone)]
pub struct Rtc {
    client: Client,
    members: Snapshot,
    peers: Peers,
    updates: broadcast::Sender<MembersUpdate>,
    keys: broadcast::Sender<Incoming>,
}

/// Starts watching call members and incoming media keys for `client`. The guards unregister
/// the handlers when dropped, and the task is aborted by the owner.
pub(crate) async fn watch(
    client: &Client,
    sink: Arc<dyn EventSink>,
) -> (Rtc, Vec<EventHandlerDropGuard>, Vec<JoinHandle<()>>) {
    let (tx, rx) = mpsc::unbounded_channel::<Update>();
    let (updates, _) = broadcast::channel(64);
    let (keys, _) = broadcast::channel(64);
    let members: Snapshot = Arc::default();
    let peers: Peers = Arc::default();
    let rtc = Rtc {
        client: client.clone(),
        members: members.clone(),
        peers: peers.clone(),
        updates: updates.clone(),
        keys: keys.clone(),
    };

    let state_handler = {
        let tx = tx.clone();
        client.add_event_handler(move |raw: Raw<AnySyncStateEvent>, room: Room| {
            // The SDK awaits handlers inline: only queue.
            if let Ok(v) = raw.deserialize_as_unchecked::<Value>() {
                match v.get("type").and_then(Value::as_str) {
                    Some(MEMBER_EVENT) => {
                        if let Some(update) = update_of(room, &v) {
                            let _ = tx.send(update);
                        }
                    }
                    Some("m.room.member") => {
                        let _ = tx.send(Update::RoomMember { room });
                    }
                    _ => {}
                }
            }
            async {}
        })
    };
    let key_handler = {
        let keys = keys.clone();
        client.add_event_handler(
            move |raw: Raw<AnyToDeviceEvent>, info: Option<EncryptionInfo>| {
                if let Ok(v) = raw.deserialize_as_unchecked::<Value>()
                    && v.get("type").and_then(Value::as_str) == Some(KEYS_EVENT)
                {
                    match incoming_key(&v, info.as_ref()) {
                        Some(k) => {
                            let _ = keys.send(k);
                        }
                        None => tracing::warn!(
                            "dropped a media key that was not Olm-encrypted or malformed"
                        ),
                    }
                }
                async {}
            },
        )
    };
    let guards = vec![
        client.event_handler_drop_guard(state_handler),
        client.event_handler_drop_guard(key_handler),
    ];

    // What the store already has, from before this start. New events follow through the handler.
    for room in client.joined_rooms() {
        if let Ok(events) = room
            .get_state_events(StateEventType::from(MEMBER_EVENT))
            .await
        {
            for ev in events {
                let matrix_sdk::deserialized_responses::RawAnySyncOrStrippedState::Sync(raw) = ev
                else {
                    continue;
                };
                if let Ok(v) = raw.deserialize_as_unchecked::<Value>()
                    && let Some(update) = update_of(room.clone(), &v)
                {
                    let _ = tx.send(update);
                }
            }
        }
    }
    let task = spawn_boxed(track(rx, sink, members, peers, updates));
    (rtc, guards, vec![task])
}

fn update_of(room: Room, ev: &Value) -> Option<Update> {
    Some(Update::State {
        room,
        state_key: ev.get("state_key")?.as_str()?.to_owned(),
        sender: ev.get("sender")?.as_str()?.to_owned(),
        origin_ts: ev
            .get("origin_server_ts")
            .and_then(Value::as_u64)
            .unwrap_or_else(now_ms),
        content: ev.get("content").cloned().unwrap_or(Value::Null),
    })
}

/// Accepts a key only from an Olm-decrypted event whose sender and device are the ones the
/// claim names.
fn incoming_key(ev: &Value, info: Option<&EncryptionInfo>) -> Option<Incoming> {
    let info = info?;
    let content = ev.get("content")?;
    let (room, index, key) = parse_key(content)?;
    let device = info.sender_device.as_ref()?.to_string();
    // The claim is checked against the session, never trusted.
    if let Some(claimed) = content
        .pointer("/member/claimed_device_id")
        .and_then(Value::as_str)
        && claimed != device
    {
        return None;
    }
    Some(Incoming {
        room,
        user: info.sender.to_string(),
        device,
        index,
        key,
    })
}

/// Whether `state_key` belongs to `sender` per MSC3401/MSC3757 (`{sender}` or `_{sender}_...`).
fn state_key_matches_sender(state_key: &str, sender: &str) -> bool {
    state_key == sender
        || state_key
            .strip_prefix('_')
            .and_then(|rest| rest.strip_prefix(sender))
            .is_some_and(|rest| rest.starts_with('_'))
}

/// Keeps the member lists, drops expired or departed members, and says what changed.
async fn track(
    mut rx: mpsc::UnboundedReceiver<Update>,
    sink: Arc<dyn EventSink>,
    snapshot: Snapshot,
    peers: Peers,
    updates: broadcast::Sender<MembersUpdate>,
) {
    use matrix_sdk::ruma::events::room::member::MembershipState;
    // Per room, by state key.
    let mut state: HashMap<String, (Room, BTreeMap<String, Tracked>)> = HashMap::new();
    // What was last reported, per room.
    let mut reported: HashMap<String, Vec<(String, String)>> = HashMap::new();
    // Calls that began before this are no news: see `fresh_start`.
    let since = now_ms();
    loop {
        let next_expiry = state
            .values()
            .flat_map(|(_, m)| m.values())
            .map(|t| t.expires_at)
            .filter(|at| *at > now_ms())
            .min();
        let wait = next_expiry.map_or(Duration::from_secs(3600), |at| {
            Duration::from_millis(at.saturating_sub(now_ms()).max(20))
        });
        let mut touched: BTreeSet<String> = BTreeSet::new();
        tokio::select! {
            update = rx.recv() => {
                match update {
                    Some(Update::State { room, state_key, sender, origin_ts, content }) => {
                        if !state_key_matches_sender(&state_key, &sender) {
                            tracing::debug!(
                                "ignoring call.member state_key {state_key:?} from mismatched sender {sender:?}"
                            );
                            continue;
                        }
                        let id = room.room_id().to_string();
                        let entry = state.entry(id.clone()).or_insert_with(|| (room.clone(), BTreeMap::new()));
                        entry.0 = room;
                        match parse_member(&sender, origin_ts, &content) {
                            Some(t) => {
                                entry.1.insert(state_key, t);
                            }
                            None => {
                                entry.1.remove(&state_key);
                            }
                        }
                        touched.insert(id);
                    }
                    Some(Update::RoomMember { room }) => {
                        let id = room.room_id().to_string();
                        if let Some(entry) = state.get_mut(&id) {
                            entry.0 = room;
                            touched.insert(id);
                        }
                    }
                    None => return,
                }
            }
            () = tokio::time::sleep(wait) => {
                // Something expired: look at every room.
                touched.extend(state.keys().cloned());
            }
        }
        let now = now_ms();
        for id in touched {
            let Some((room, members)) = state.get(&id) else {
                continue;
            };
            // Only keep call members who are not expired and have not left / been kicked or banned.
            let mut active: Vec<(&Tracked, Option<String>)> = Vec::new();
            for t in members.values().filter(|t| t.expires_at > now) {
                let member = match OwnedUserId::try_from(t.user.as_str()) {
                    Ok(u) => room.get_member_no_sync(&u).await.ok().flatten(),
                    Err(_) => continue,
                };
                if let Some(m) = &member
                    && *m.membership() != MembershipState::Join
                {
                    continue;
                }
                let display_name = member.and_then(|m| m.display_name().map(str::to_owned));
                active.push((t, display_name));
            }
            let mut live: Vec<(String, String)> = active
                .iter()
                .map(|(t, _)| (t.user.clone(), t.device.clone()))
                .collect();
            live.sort();
            live.dedup();
            // Who they are on LiveKit and where they publish, for the media side. A changed
            // transport is news to it even when the same people are in the call.
            let mut detail: Vec<CallPeer> = active
                .iter()
                .map(|(t, _)| CallPeer {
                    user: t.user.clone(),
                    device: t.device.clone(),
                    member_id: t.member_id.clone(),
                    began: t.began,
                    transports: t.transports.clone(),
                })
                .collect();
            detail
                .sort_by(|a, b| (a.began, &a.user, &a.device).cmp(&(b.began, &b.user, &b.device)));
            let detail_changed = {
                let mut peers = lock(&peers);
                let changed = peers.get(&id) != Some(&detail);
                peers.insert(id.clone(), detail);
                changed
            };
            if reported
                .get(&id)
                .map_or(live.is_empty(), |old| *old == live)
            {
                if detail_changed {
                    let _ = updates.send(MembersUpdate { room: id });
                }
                continue;
            }
            // A room without a call that has one now: the call may have just started.
            let begins = reported.get(&id).is_none_or(Vec::is_empty) && !live.is_empty();
            lock(&snapshot).insert(id.clone(), live.clone());
            reported.insert(id.clone(), live.clone());
            let mut out = Vec::new();
            for (user, device) in &live {
                let Ok(uid) = UserId::new(user.clone()) else {
                    continue;
                };
                let display_name = active
                    .iter()
                    .find(|(t, _)| t.user == *user)
                    .and_then(|(_, name)| name.clone());
                out.push(CallMember {
                    user: uid,
                    device: device.clone(),
                    display_name,
                });
            }
            // Who started it: the first member, if that was just now.
            let caller = active
                .iter()
                .min_by_key(|(t, _)| t.began)
                .filter(|(t, _)| begins && fresh_start(t.began, now, since))
                .and_then(|(t, name)| {
                    Some(CallMember {
                        user: UserId::new(t.user.clone()).ok()?,
                        device: t.device.clone(),
                        display_name: name.clone(),
                    })
                });
            if let Ok(room_id) = RoomId::new(id.clone()) {
                sink.send(Event::RoomCallsChanged {
                    room: room_id.clone(),
                    members: out,
                });
                // After the members, so core knows the call when it decides about the ring.
                if let Some(caller) = caller {
                    sink.send(Event::CallStarted {
                        room: room_id,
                        caller,
                    });
                }
            }
            let _ = updates.send(MembersUpdate { room: id });
        }
    }
}

// --- joining ---

/// Timings of a join. The defaults are Element Call's; tests shorten them.
#[derive(Debug, Clone)]
pub struct JoinOptions {
    /// `expires` of the membership, in milliseconds.
    pub expires_ms: u64,
    /// How long the server waits for a restart before it sends the delayed leave.
    pub delayed_leave: Duration,
    /// How often the delayed leave is restarted.
    pub delayed_restart: Duration,
    /// How long after sending a rotated key we start using it.
    pub rotation_delay: Duration,
}

impl Default for JoinOptions {
    fn default() -> Self {
        Self {
            expires_ms: DEFAULT_EXPIRES_MS,
            delayed_leave: Duration::from_secs(18),
            delayed_restart: Duration::from_secs(4),
            rotation_delay: Duration::from_secs(1),
        }
    }
}

impl Rtc {
    /// The account's user id.
    pub fn user_id(&self) -> Result<String> {
        self.client
            .user_id()
            .map(ToString::to_string)
            .ok_or_else(|| Error::other("err.not_signed_in"))
    }

    /// Our `membershipID` in a call: what a homeserver hashes into our LiveKit identity.
    pub fn member_id(&self) -> Result<String> {
        Ok(membership_id(&self.user_id()?, &self.device_id()?))
    }

    /// The account's device id.
    pub fn device_id(&self) -> Result<String> {
        self.client
            .device_id()
            .map(ToString::to_string)
            .ok_or_else(|| Error::other("err.not_signed_in"))
    }

    /// Asks the homeserver for its call server. Only "endpoint not found" (404 or
    /// M_UNRECOGNIZED) and an empty list mean it advertises none. Anything else, such as a
    /// network error or a 5xx, says nothing about the server and comes back as `Unknown`.
    ///
    /// The stable endpoint of MSC4143 is asked first, as Element Call asks it: it is the only
    /// place a homeserver names an SFU by its `url`. The SDK then asks the endpoint's
    /// unstable name and `.well-known`.
    pub async fn discover(&self) -> Discovery {
        // A stable endpoint that could not be asked says nothing. Without its answer the
        // other places can still name a call server, but they cannot rule one out: the
        // homeserver may name its SFU on the stable endpoint only.
        let unasked = match self.advertised().await {
            Ok(Some(focus)) => return Discovery::Advertised(focus),
            Ok(None) => None,
            Err(e) => {
                tracing::info!("the homeserver's transports could not be read: {e}");
                Some(e)
            }
        };
        let none = |unasked: Option<Error>| match unasked {
            Some(e) => Discovery::Unknown(e),
            None => Discovery::NotAdvertised,
        };
        match self.client.discover_rtc_transports().await {
            Ok(list) => {
                // The JWT service of the `livekit` transport of earlier MSC4195 versions. An
                // `m.livekit` transport names its SFU, which only the stable endpoint above reads.
                #[allow(deprecated)]
                let service = |t| match t {
                    RtcTransport::LegacyLiveKit(info) => info.service_url,
                    RtcTransport::LiveKit(info) => info.service_url,
                    _ => None,
                };
                match list.unwrap_or_default().into_iter().find_map(service) {
                    Some(url) => Discovery::Advertised(Focus::service(&url)),
                    None => none(unasked),
                }
            }
            Err(e) if means_not_found(&e) => {
                tracing::info!("no call server advertised: {e}");
                none(unasked)
            }
            Err(e) => {
                tracing::warn!("could not ask for the call server: {e}");
                Discovery::Unknown(e.into())
            }
        }
    }

    /// `GET /_matrix/client/v1/rtc/transports`: the transport to use of those the homeserver
    /// lists, `None` when it has no such endpoint or lists none gacast can use.
    async fn advertised(&self) -> Result<Option<Focus>> {
        let body = self
            .authed(reqwest::Method::GET, "v1/rtc/transports", None)
            .await?;
        let Some(body) = body else {
            return Ok(None);
        };
        let list = body
            .get("transports")
            .or_else(|| body.get("rtc_transports"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(select_focus(&list))
    }

    /// A request to `/_matrix/client/<path>` of the homeserver with the session's access
    /// token. `Ok(None)` when the server has no such endpoint.
    ///
    /// The SDK renews an access token only for its own requests. Right after a start the
    /// stored token of an OAuth session has run out, so a 401 here renews it and the request
    /// goes out once more.
    async fn authed(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Option<Value>> {
        let base = self.client.homeserver();
        let url = format!(
            "{}/_matrix/client/{path}",
            base.as_str().trim_end_matches('/')
        );
        let mut renewed = false;
        let (status, text) = loop {
            let token = self
                .client
                .access_token()
                .ok_or_else(|| Error::other("err.not_signed_in"))?;
            let mut request = self
                .client
                .http_client()
                .raw()
                .request(method.clone(), &url)
                .bearer_auth(token)
                .timeout(Duration::from_secs(20));
            if let Some(body) = body {
                request = request
                    .header("content-type", "application/json")
                    .body(body.to_string());
            }
            let response = request.send().await.map_err(Error::external)?;
            let status = response.status();
            if status.as_u16() == 401 && !renewed {
                renewed = true;
                match self.client.refresh_access_token().await {
                    Ok(()) => continue,
                    Err(e) => tracing::info!("the access token could not be renewed: {e}"),
                }
            }
            break (status, response.text().await.map_err(Error::external)?);
        };
        if status.as_u16() == 404 {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(Error::external(format!("{status}: {text}")));
        }
        serde_json::from_str(&text)
            .map(Some)
            .map_err(Error::external)
    }

    /// A LiveKit token for the SFU at `url` from our homeserver (MSC4195). The homeserver
    /// checks that we are in `room`, and asks the server `server_name` where the SFU is not
    /// its own. `member_id` is our `membershipID`.
    pub async fn livekit_token(
        &self,
        url: &str,
        server_name: Option<&str>,
        room: &RoomId,
        member_id: &str,
    ) -> Result<String> {
        let mut body = json!({
            "url": url,
            "room_id": room.as_str(),
            "slot_id": SLOT_ID,
            "member_id": member_id,
        });
        if let (Some(server), Some(map)) = (server_name, body.as_object_mut()) {
            map.insert("server_name".to_owned(), json!(server));
        }
        for path in [
            "v1/rtc/livekit/get_token",
            "unstable/io.element.msc4195/rtc/livekit/get_token",
        ] {
            if let Some(answer) = self
                .authed(reqwest::Method::POST, path, Some(&body))
                .await?
            {
                return answer
                    .get("jwt")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| Error::other("err.no_call_token"));
            }
        }
        Err(Error::other("err.no_call_server"))
    }

    /// The transport to publish on: what the homeserver advertises, else `fallback` (the
    /// account's "Call server" setting), else the one the oldest other member of the call
    /// of `room` publishes on, when it has a JWT service: that takes anybody in the room,
    /// whatever their homeserver. If the server could not be asked, the setting is used when
    /// there is one, because nothing is known to contradict it.
    pub async fn focus(&self, fallback: Option<&str>, room: &RoomId) -> Result<Focus> {
        let borrowed = self
            .peers(room)
            .into_iter()
            .filter(|peer| !self.is_me(peer))
            .find_map(|peer| {
                peer.transport()
                    .filter(|focus| focus.service_url.is_some())
                    .cloned()
            });
        pick_focus(self.discover().await, fallback, borrowed)
    }

    fn is_me(&self, peer: &CallPeer) -> bool {
        self.user_id().is_ok_and(|user| user == peer.user)
            && self.device_id().is_ok_and(|device| device == peer.device)
    }

    /// The members of the call of `room`, oldest first.
    #[must_use]
    pub fn peers(&self, room: &RoomId) -> Vec<CallPeer> {
        lock(&self.peers)
            .get(room.as_str())
            .cloned()
            .unwrap_or_default()
    }

    /// Says when the members of a call changed, or where one of them publishes.
    #[must_use]
    pub fn member_updates(&self) -> broadcast::Receiver<MembersUpdate> {
        self.updates.subscribe()
    }

    /// An OpenID token for the jwt service.
    pub async fn openid_token(&self) -> Result<OpenId> {
        let r = self.client.account().request_openid_token().await?;
        Ok(OpenId {
            access_token: r.access_token,
            token_type: r.token_type.to_string(),
            matrix_server_name: r.matrix_server_name.to_string(),
            expires_in: r.expires_in.as_secs(),
        })
    }

    /// Joins the call of `room`: schedules the delayed leave where the server allows it, sends
    /// the membership, shares a media key and keeps all of it up to date. Dropping the session
    /// without [`CallSession::leave`] stops the refreshing, as a crash would.
    pub async fn join(
        &self,
        room: &RoomId,
        focus: &Focus,
        options: JoinOptions,
    ) -> Result<CallSession> {
        let room_id = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
        let joined = self
            .client
            .get_room(&room_id)
            .filter(|r| r.state() == matrix_sdk::RoomState::Joined)
            .ok_or_else(|| Error::other("err.not_in_room"))?;
        let (user, device) = (self.user_id()?, self.device_id()?);
        // Listen before anybody can see us, so no key is missed.
        let mut updates = self.updates.subscribe();
        let mut keys_in = self.keys.subscribe();
        let first_key = random_key()?;

        let ctx = Arc::new(Membership {
            room: joined,
            state_key: member_state_key(&user, &device),
            first: MemberContent::join_on(&user, &device, room.as_str(), focus, options.expires_ms),
            created_ms: now_ms(),
            options: options.clone(),
            delay_id: Mutex::new(None),
        });
        // Nobody was in the call: we start it, so the others are told.
        let starts = lock(&self.members)
            .get(room.as_str())
            .is_none_or(|members| members.iter().all(|m| *m == (user.clone(), device.clone())));
        let member_event = ctx.arm().await?;
        if starts {
            let ctx = ctx.clone();
            tokio::spawn(async move { ctx.notify_started(&member_event).await });
        }

        let (key_tx, key_rx) = mpsc::unbounded_channel();
        let identity = format!("{user}:{device}");
        let _ = key_tx.send(CallKey {
            identity: identity.clone(),
            index: 0,
            key: first_key.clone(),
            local: true,
        });

        let me = (user.clone(), device.clone());
        let mut tasks = Vec::new();
        tasks.push(spawn_boxed(ctx.clone().refresh()));

        // The key manager.
        let client = self.client.clone();
        let snapshot = self.members.clone();
        let room_s = room.as_str().to_owned();
        let rotation_delay = options.rotation_delay;
        let sender = KeySender {
            client: client.clone(),
            room: room_s.clone(),
            user: user.clone(),
            device: device.clone(),
        };
        tasks.push(spawn_boxed(async move {
            let mut index = 0u32;
            let mut key = first_key;
            let mut known: BTreeSet<(String, String)> = lock(&snapshot)
                .get(&room_s)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|m| *m != me)
                .collect();
            sender.send(&known, index, &key).await;
            loop {
                tokio::select! {
                    update = updates.recv() => {
                        match update {
                            Ok(u) if u.room != room_s => continue,
                            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                            Err(broadcast::error::RecvError::Closed) => return,
                        }
                        let now: BTreeSet<(String, String)> = lock(&snapshot)
                            .get(&room_s)
                            .cloned()
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|m| *m != me)
                            .collect();
                        let left = known.difference(&now).count() > 0;
                        let joined: BTreeSet<_> = now.difference(&known).cloned().collect();
                        known = now;
                        if left {
                            // Somebody who had our key is gone: change it for everybody left.
                            index = (index + 1) % 256;
                            key = match random_key() {
                                Ok(k) => k,
                                Err(e) => {
                                    tracing::warn!("no new media key: {e}");
                                    continue;
                                }
                            };
                            sender.send(&known, index, &key).await;
                            tokio::time::sleep(rotation_delay).await;
                            let _ = key_tx.send(CallKey {
                                identity: identity.clone(),
                                index,
                                key: key.clone(),
                                local: true,
                            });
                        } else if !joined.is_empty() {
                            sender.send(&joined, index, &key).await;
                        }
                    }
                    incoming = keys_in.recv() => {
                        match incoming {
                            Ok(k) if k.room == room_s => {
                                let _ = key_tx.send(CallKey {
                                    identity: format!("{}:{}", k.user, k.device),
                                    index: k.index,
                                    key: k.key,
                                    local: false,
                                });
                            }
                            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                            Err(broadcast::error::RecvError::Closed) => return,
                        }
                    }
                }
            }
        }));
        Ok(CallSession {
            ctx,
            keys: key_rx,
            tasks,
            identity: format!("{user}:{device}"),
        })
    }
}

/// Sends our key to devices with an Olm-encrypted to-device event.
struct KeySender {
    client: Client,
    room: String,
    user: String,
    device: String,
}

impl KeySender {
    async fn send(&self, to: &BTreeSet<(String, String)>, index: u32, key: &[u8]) {
        let content = key_content(&self.room, &self.user, &self.device, index, key);
        let mut missing: Vec<(String, String)> = to.iter().cloned().collect();
        // A device we have not seen yet shows up after the next key query.
        for attempt in 0..6 {
            if missing.is_empty() {
                return;
            }
            let mut devices = Vec::new();
            let mut unknown = Vec::new();
            for (user, device) in &missing {
                match self.device(user, device, attempt > 0).await {
                    Some(d) => devices.push(d),
                    None => unknown.push((user.clone(), device.clone())),
                }
            }
            let mut failed = Vec::new();
            if !devices.is_empty() {
                let raw = match Raw::new(&content) {
                    Ok(r) => r.cast_unchecked::<AnyToDeviceEventContent>(),
                    Err(e) => {
                        tracing::warn!("could not build a media key event: {e}");
                        return;
                    }
                };
                match self
                    .client
                    .encryption()
                    .encrypt_and_send_raw_to_device(
                        devices.iter().collect(),
                        KEYS_EVENT,
                        raw,
                        matrix_sdk_base::crypto::CollectStrategy::AllDevices,
                    )
                    .await
                {
                    Ok(f) => {
                        failed = f
                            .into_iter()
                            .map(|(u, d)| (u.to_string(), d.to_string()))
                            .collect()
                    }
                    Err(e) => {
                        tracing::warn!("sending media keys failed: {e}");
                        failed = devices
                            .iter()
                            .map(|d| (d.user_id().to_string(), d.device_id().to_string()))
                            .collect();
                    }
                }
            }
            missing = unknown;
            missing.extend(failed);
            if !missing.is_empty() {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
        tracing::warn!("media key not delivered to {} device(s)", missing.len());
    }

    async fn device(
        &self,
        user: &str,
        device: &str,
        ask_server: bool,
    ) -> Option<matrix_sdk::encryption::identities::Device> {
        use matrix_sdk::ruma::events::room::member::MembershipState;
        let user = OwnedUserId::try_from(user).ok()?;
        // Never send media keys to someone who is no longer joined to the room.
        if let Ok(room_id) = matrix_sdk::ruma::RoomId::parse(self.room.as_str())
            && let Some(room) = self.client.get_room(&room_id)
            && let Ok(Some(member)) = room.get_member_no_sync(&user).await
            && *member.membership() != MembershipState::Join
        {
            return None;
        }
        let device = OwnedDeviceId::from(device);
        let enc = self.client.encryption();
        if ask_server {
            let _ = enc.request_user_identity(&user).await;
        }
        enc.get_device(&user, &device)
            .await
            .ok()
            .flatten()
            .filter(|d| !d.is_blacklisted())
    }
}

/// Picks the call server from what discovery found and the account's setting. An advertised
/// server wins. When the question failed, the setting stands in, and the failure is logged.
fn pick_focus(found: Discovery, fallback: Option<&str>, borrowed: Option<Focus>) -> Result<Focus> {
    let setting = || {
        fallback
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(Focus::service)
    };
    let focus = match found {
        Discovery::Advertised(focus) => Some(focus),
        Discovery::NotAdvertised => setting(),
        Discovery::Unknown(e) => match setting() {
            Some(focus) => {
                tracing::warn!("using the call server setting, the homeserver was not asked: {e}");
                Some(focus)
            }
            None if borrowed.is_none() => return Err(e),
            None => None,
        },
    };
    if focus.is_none()
        && let Some(other) = &borrowed
    {
        tracing::info!(
            "no call server of our own, publishing on the one of the call: {}",
            other.address()
        );
    }
    focus
        .or(borrowed)
        .ok_or_else(|| Error::other("err.no_call_server"))
}

/// Whether a failed discovery means the endpoint does not exist (404 or M_UNRECOGNIZED).
fn means_not_found(e: &matrix_sdk::HttpError) -> bool {
    // The SDK wraps every discovery error in `Cached`.
    if let matrix_sdk::HttpError::Cached(inner) = e {
        return means_not_found(inner);
    }
    e.as_client_api_error().is_some_and(|api| {
        api.status_code.as_u16() == 404
            || matches!(
                api.error_kind(),
                Some(matrix_sdk::ruma::api::error::ErrorKind::Unrecognized)
            )
    })
}

/// Whether a failed restart of the delayed leave means the server has dropped it (M_NOT_FOUND).
fn should_rearm(e: &matrix_sdk::HttpError) -> bool {
    matches!(
        e.client_api_error_kind(),
        Some(matrix_sdk::ruma::api::error::ErrorKind::NotFound)
    )
}

/// Everything needed to send our membership again.
struct Membership {
    room: Room,
    state_key: String,
    first: MemberContent,
    created_ms: u64,
    options: JoinOptions,
    /// The delayed leave that is armed, if the server took one.
    delay_id: Mutex<Option<String>>,
}

impl Membership {
    /// Schedules the delayed leave if the server supports it, then sends the membership.
    /// Returns the id of the membership event.
    async fn arm(&self) -> Result<matrix_sdk::ruma::OwnedEventId> {
        self.schedule_delayed_leave().await;
        let sent = self
            .room
            .send_state_event_raw(MEMBER_EVENT, &self.state_key, self.first_json())
            .await?;
        Ok(sent.event_id)
    }

    /// Tells the room that a call started (MSC4075), so the others' clients ring in a direct
    /// message and notify in any other room. `member` is our membership event, which the
    /// notification refers to. Element Call sends the same when it starts a call.
    async fn notify_started(&self, member: &matrix_sdk::ruma::EventId) {
        let ring = self.room.is_direct().await.unwrap_or(false);
        let content = notification_content(member.as_str(), ring, now_ms());
        if let Err(e) = self.room.send_raw(NOTIFICATION_EVENT, content).await {
            tracing::warn!("telling the room about the call failed: {e}");
        }
    }

    fn first_json(&self) -> Value {
        serde_json::to_value(&self.first).unwrap_or(Value::Null)
    }

    async fn schedule_delayed_leave(&self) {
        let Ok(raw) = Raw::new(&json!({})) else {
            return;
        };
        let request = delayed_state_event::msc4140::Request::new_raw(
            self.room.room_id().to_owned(),
            self.state_key.clone(),
            StateEventType::from(MEMBER_EVENT),
            DelayParameters::Timeout {
                timeout: self.options.delayed_leave,
            },
            raw.cast_unchecked(),
        );
        // Any failure means "this server has no delayed events": go without.
        match self.room.client().send(request).await {
            Ok(r) => *lock(&self.delay_id) = Some(r.delay_id),
            Err(e) => tracing::info!("no delayed leave: {e}"),
        }
    }

    /// Sends the membership again at half its life and restarts the delayed leave.
    async fn refresh(self: Arc<Self>) {
        let half = Duration::from_millis((self.options.expires_ms / 2).max(100));
        let restart = self.options.delayed_restart;
        let mut membership = tokio::time::interval_at(tokio::time::Instant::now() + half, half);
        let mut delayed = tokio::time::interval_at(tokio::time::Instant::now() + restart, restart);
        membership.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        delayed.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = membership.tick() => {
                    let content = self.first.refreshed(self.created_ms, now_ms(), self.options.expires_ms);
                    let json = serde_json::to_value(&content).unwrap_or(Value::Null);
                    if let Err(e) = self.room.send_state_event_raw(MEMBER_EVENT, &self.state_key, json).await {
                        tracing::warn!("refreshing the call membership failed: {e}");
                    }
                }
                _ = delayed.tick() => {
                    let id = lock(&self.delay_id).clone();
                    let Some(id) = id else { continue };
                    let r = self
                        .room
                        .client()
                        .send(update_delayed::Request::new(id, UpdateAction::Restart))
                        .await;
                    if let Err(e) = r {
                        tracing::info!("the delayed leave could not be restarted: {e}");
                        // Only a delayed event the server no longer knows needs a new one.
                        // Any other failure may be a blip: the old one is still pending, so
                        // keep its id and restart it at the next tick.
                        if should_rearm(&e) {
                            *lock(&self.delay_id) = None;
                            if let Err(e) = self.arm().await {
                                tracing::warn!("joining the call again failed: {e}");
                            }
                        }
                    }
                }
            }
        }
    }

    /// Sends the leave event, then cancels the delayed leave. If the send failed, the delayed
    /// leave stays armed (it is still our way out) and the error is returned.
    async fn leave(&self) -> Result<()> {
        self.room
            .send_state_event_raw(MEMBER_EVENT, &self.state_key, json!({}))
            .await?;
        let id = lock(&self.delay_id).take();
        if let Some(id) = id {
            let _ = self
                .room
                .client()
                .send(update_delayed::Request::new(id, UpdateAction::Cancel))
                .await;
        }
        Ok(())
    }
}

/// A joined call, Matrix side.
pub struct CallSession {
    ctx: Arc<Membership>,
    /// Media keys to hand to the media layer: ours when we start using them, and everyone
    /// else's as they arrive.
    pub keys: mpsc::UnboundedReceiver<CallKey>,
    tasks: Vec<JoinHandle<()>>,
    identity: String,
}

impl CallSession {
    /// Our LiveKit identity, `{mxid}:{device_id}`.
    #[must_use]
    pub fn identity(&self) -> &str {
        &self.identity
    }

    /// Leaves the call: stops the background work and sends the leave event.
    pub async fn leave(mut self) -> Result<()> {
        for t in self.tasks.drain(..) {
            t.abort();
        }
        self.ctx.leave().await
    }
}

impl Drop for CallSession {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use matrix_sdk::ruma::api::{
        client::uiaa::UiaaResponse,
        error::{ErrorBody, ErrorKind, FromHttpResponseError, StandardErrorBody},
    };

    use super::*;

    fn api_error(status: u16, kind: ErrorKind) -> matrix_sdk::HttpError {
        let body = ErrorBody::Standard(StandardErrorBody::new(kind, "x".into()));
        let e = matrix_sdk::ruma::api::error::Error::new(
            matrix_sdk::reqwest::StatusCode::from_u16(status).unwrap(),
            body,
        );
        matrix_sdk::HttpError::Api(Box::new(FromHttpResponseError::Server(
            UiaaResponse::MatrixError(e),
        )))
    }

    #[test]
    fn an_unknown_discovery_uses_the_setting_and_fails_without_one() {
        let unknown = || Discovery::Unknown(Error::other("network down"));
        let f = pick_focus(unknown(), Some(" https://lk.example "), None).unwrap();
        assert_eq!(f.address(), "https://lk.example");
        let e = pick_focus(unknown(), None, None).unwrap_err();
        assert_eq!(e.to_string(), "network down");
        assert!(pick_focus(unknown(), Some("  "), None).is_err());
        // An advertised server still wins over the setting.
        let adv = pick_focus(
            Discovery::Advertised(Focus::service("https://a")),
            Some("https://b"),
            None,
        );
        assert_eq!(adv.unwrap().address(), "https://a");
        assert!(pick_focus(Discovery::NotAdvertised, None, None).is_err());
    }

    #[test]
    fn only_not_found_rearms_the_delayed_leave() {
        assert!(should_rearm(&api_error(404, ErrorKind::NotFound)));
        assert!(!should_rearm(&api_error(500, ErrorKind::Unknown)));
    }

    #[test]
    fn only_a_missing_endpoint_means_no_call_server() {
        assert!(means_not_found(&api_error(404, ErrorKind::Unknown)));
        assert!(means_not_found(&api_error(400, ErrorKind::Unrecognized)));
        assert!(!means_not_found(&api_error(500, ErrorKind::Unknown)));
        assert!(!means_not_found(&api_error(502, ErrorKind::Unknown)));
        assert!(!means_not_found(&api_error(403, ErrorKind::Forbidden)));
    }

    #[test]
    fn a_cached_discovery_error_is_classified_like_the_error_inside() {
        let cached = |e| matrix_sdk::HttpError::Cached(std::sync::Arc::new(e));
        assert!(means_not_found(&cached(api_error(404, ErrorKind::Unknown))));
        assert!(means_not_found(&cached(api_error(
            404,
            ErrorKind::NotFound
        ))));
        assert!(means_not_found(&cached(api_error(
            400,
            ErrorKind::Unrecognized
        ))));
        assert!(!means_not_found(&cached(api_error(
            500,
            ErrorKind::Unknown
        ))));
        assert!(!means_not_found(&cached(api_error(
            403,
            ErrorKind::Forbidden
        ))));
    }

    #[test]
    fn the_state_key_is_underscore_user_device_m_call() {
        assert_eq!(
            member_state_key("@alice:example.org", "ABCDEF"),
            "_@alice:example.org_ABCDEF_m.call"
        );
    }

    #[test]
    fn a_refresh_keeps_created_ts_and_stretches_expires() {
        let first = MemberContent::join("@a:x", "D", "!r:x", "https://sfu.test", 1000);
        let again = first.refreshed(5_000, 5_700, 1000);
        assert_eq!(again.created_ts, Some(5_000));
        assert_eq!(again.expires, 1_700);
        assert_eq!(
            parse_member("@a:x", 0, &serde_json::to_value(&again).unwrap())
                .unwrap()
                .expires_at,
            6_700
        );
    }

    #[test]
    fn parsing_reads_expiry_from_created_ts_then_the_event_time() {
        let c = json!({"application":"m.call","scope":"m.room","device_id":"D","expires":1000,"created_ts":50});
        assert_eq!(parse_member("@a:x", 9, &c).unwrap().expires_at, 1050);
        let c = json!({"application":"m.call","scope":"m.room","device_id":"D","expires":1000});
        assert_eq!(parse_member("@a:x", 9, &c).unwrap().expires_at, 1009);
        let c = json!({"device_id":"D"});
        assert_eq!(
            parse_member("@a:x", 9, &c).unwrap().expires_at,
            9 + DEFAULT_EXPIRES_MS
        );
    }

    #[test]
    fn leaves_and_other_applications_are_not_members() {
        assert!(parse_member("@a:x", 1, &json!({})).is_none());
        assert!(
            parse_member("@a:x", 1, &json!({"application":"m.other","device_id":"D"})).is_none()
        );
        assert!(parse_member("@a:x", 1, &json!({"application":"m.call"})).is_none());
        assert!(parse_member("@a:x", 1, &Value::Null).is_none());
    }

    #[test]
    fn keys_are_unpadded_base64_and_both_field_names_parse() {
        let key = [1u8; 16];
        let c = key_content("!r:x", "@a:x", "D", 3, &key);
        assert_eq!(c["media_key"], c["keys"]);
        assert_eq!(c["member"]["claimed_device_id"], "D");
        assert!(!c["media_key"]["key"].as_str().unwrap().contains('='));
        let (room, index, got) = parse_key(&c).unwrap();
        assert_eq!(
            (room.as_str(), index, got.as_slice()),
            ("!r:x", 3, key.as_slice())
        );
        // Only the deprecated field.
        let old = json!({"room_id":"!r:x","keys":{"index":1,"key":encode_key(&key)}});
        assert_eq!(parse_key(&old).unwrap().1, 1);
        assert!(
            parse_key(&json!({"room_id":"!r:x","media_key":{"index":256,"key":"AAAA"}})).is_none()
        );
        assert!(parse_key(&json!({"room_id":"!r:x"})).is_none());
    }
    #[test]
    fn a_transport_is_read_with_either_address_and_written_as_it_was() {
        let service = json!({"type": "livekit", "livekit_service_url": "https://jwt.x", "livekit_alias": "!r:x"});
        let focus = Focus::parse(&service).expect("a transport");
        assert_eq!(focus, Focus::service("https://jwt.x"));
        assert_eq!(
            focus.auth(),
            Some(FocusAuth::Service("https://jwt.x".to_owned()))
        );
        assert_eq!(focus.to_json("!r:x"), service);

        let sfu = json!({"type": "m.livekit", "url": "wss://sfu.y", "server_name": "y"});
        let focus = Focus::parse(&sfu).expect("a transport");
        assert_eq!(
            focus.auth(),
            Some(FocusAuth::Homeserver("wss://sfu.y".to_owned()))
        );
        // No alias beside a url alone: nothing reads it there.
        assert_eq!(focus.to_json("!r:x"), sfu);

        // With both, the JWT service is asked, as Element Call asks it.
        let both = json!({"type": "livekit", "url": "wss://sfu.y", "livekit_service_url": "https://jwt.y"});
        let focus = Focus::parse(&both).expect("a transport");
        assert_eq!(
            focus.auth(),
            Some(FocusAuth::Service("https://jwt.y".to_owned()))
        );

        // Another kind, no address, or a server name with nothing to belong to.
        assert_eq!(Focus::parse(&json!({"type": "full_mesh"})), None);
        assert_eq!(Focus::parse(&json!({"type": "livekit"})), None);
        let stray =
            json!({"type": "livekit", "livekit_service_url": "https://jwt.x", "server_name": "y"});
        assert_eq!(Focus::parse(&stray).and_then(|f| f.server_name), None);
    }

    #[test]
    fn only_a_call_that_began_just_now_and_after_the_watch_is_news() {
        let since = 1_000_000;
        // Began a few seconds ago, after the watch.
        assert!(fresh_start(since + 5_000, since + 8_000, since));
        // A sender whose clock lags a little still counts.
        assert!(fresh_start(since - 4_000, since + 1_000, since));
        // A sender whose clock runs ahead too.
        assert!(fresh_start(since + 9_000, since + 8_000, since));
        // Running for minutes when the app started, or delivered by the first sync.
        assert!(!fresh_start(since - 300_000, since + 2_000, since));
        // Began after the watch, but long enough ago to be no ring any more.
        assert!(!fresh_start(
            since + 5_000,
            since + 5_000 + START_FRESH_MS + 1,
            since
        ));
    }

    #[test]
    fn starting_a_call_rings_in_a_direct_message_and_notifies_a_room() {
        let ring = notification_content("$member", true, 1_000);
        assert_eq!(
            ring,
            json!({
                "sender_ts": 1_000,
                "lifetime": 30_000,
                "m.mentions": { "user_ids": [], "room": true },
                "m.relates_to": { "rel_type": "m.reference", "event_id": "$member" },
                "notification_type": "ring",
            })
        );
        let notify = notification_content("$member", false, 1_000);
        assert_eq!(notify["notification_type"], "notification");
    }

    #[test]
    fn the_stable_transport_type_wins_among_those_a_server_lists() {
        let list = [
            json!({"type": "full_mesh"}),
            json!({"type": "livekit", "livekit_service_url": "https://jwt.x"}),
            json!({"type": "m.livekit", "url": "wss://sfu.x"}),
        ];
        assert_eq!(
            select_focus(&list).map(|f| f.kind),
            Some(M_LIVEKIT.to_owned())
        );
        assert_eq!(
            select_focus(&list[..2]),
            Some(Focus::service("https://jwt.x"))
        );
        assert_eq!(select_focus(&list[..1]), None);
    }

    #[test]
    fn a_member_has_the_livekit_names_of_every_way_to_a_token() {
        // sha256 of ["@alice:example.org","@alice:example.org:DEVICE"], unpadded base64.
        assert_eq!(
            hashed(&["@alice:example.org", "@alice:example.org:DEVICE"]),
            "0hMfNcnI2D7jCotI6EdGGpdAEhEIQcKpDMGZu4PyeOM"
        );
        let content = json!({
            "application": "m.call", "call_id": "", "scope": "m.room", "device_id": "DEVICE",
            "focus_active": {"type": "livekit", "focus_selection": "multi_sfu"},
            "foci_preferred": [{"type": "livekit", "url": "wss://sfu.x"}],
        });
        let t = parse_member("@alice:example.org", 5, &content).expect("a member");
        // Without a membershipID it is the user and the device.
        assert_eq!(t.member_id, "@alice:example.org:DEVICE");
        assert_eq!(t.transports.len(), 1);
        let peer = CallPeer {
            user: t.user,
            device: t.device,
            member_id: t.member_id,
            began: t.began,
            transports: t.transports,
        };
        let names = peer.identities();
        assert_eq!(names[0], "@alice:example.org:DEVICE");
        assert_eq!(names[1], "0hMfNcnI2D7jCotI6EdGGpdAEhEIQcKpDMGZu4PyeOM");
        assert_eq!(names.len(), 3);

        let mut with_id = content.clone();
        with_id["membershipID"] = json!("abc");
        let t = parse_member("@alice:example.org", 5, &with_id).expect("a member");
        assert_eq!(t.member_id, "abc");
    }

    #[test]
    fn without_a_server_of_our_own_the_call_s_server_is_used() {
        let other = Focus::service("https://jwt.other");
        let got = pick_focus(Discovery::NotAdvertised, None, Some(other.clone())).unwrap();
        assert_eq!(got, other);
        // The setting and the homeserver come first.
        let got = pick_focus(
            Discovery::NotAdvertised,
            Some("https://mine"),
            Some(other.clone()),
        );
        assert_eq!(got.unwrap(), Focus::service("https://mine"));
        let own = Focus::service("https://jwt.home");
        let got = pick_focus(Discovery::Advertised(own.clone()), None, Some(other));
        assert_eq!(got.unwrap(), own);
        assert!(pick_focus(Discovery::NotAdvertised, None, None).is_err());
    }

    #[test]
    fn call_member_expires_is_clamped_and_state_key_must_match_sender() {
        let content = json!({
            "application": "m.call",
            "call_id": "",
            "scope": "m.room",
            "device_id": "DEV",
            "expires": u64::MAX,
            "foci_preferred": [{"type": "livekit", "url": "wss://sfu.x"}],
        });
        let t = parse_member("@alice:example.org", 1_000, &content).unwrap();
        assert_eq!(t.expires_at, 1_000 + DEFAULT_EXPIRES_MS);

        assert!(state_key_matches_sender(
            "_@alice:example.org_DEV_m.call",
            "@alice:example.org"
        ));
        assert!(state_key_matches_sender(
            "@alice:example.org",
            "@alice:example.org"
        ));
        assert!(!state_key_matches_sender(
            "_@bob:example.org_DEV_m.call",
            "@alice:example.org"
        ));
        assert!(!state_key_matches_sender(
            "_@alice:example.org.evil_DEV",
            "@alice:example.org"
        ));
        assert_eq!(
            Focus::parse(&json!({"type": "livekit", "url": "file:///etc/passwd"})),
            None
        );
    }
}
