//! Identities of other users: loading them with their devices, following the SDK's identity
//! streams, listing room members, and watching every joined encrypted room for identity
//! changes.
//!
//! The SDK exposes a verification violation (`UserIdentity::has_verification_violation`) but
//! no pin violation accessor. Pin violations come from the room identity status streams, so
//! every joined encrypted room gets one watcher. Core turns them into notices and the open
//! room's banner.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::StreamExt;
use gacast_core::{DeviceTrust, Event, Identity, ListDiff, Member, RoomId, TimelineItem, UserId};
use matrix_sdk::{Client, RoomMemberships, RoomState};
use tokio::{
    sync::Notify,
    task::{AbortHandle, JoinSet},
};

use crate::{
    error::{Error, Result},
    service::EventSink,
};

/// How often joined rooms are looked at again for a new encryption state, and loaded
/// identities are read again when no stream fired.
const RECHECK: Duration = Duration::from_secs(5);
const RELOAD: Duration = Duration::from_secs(30);

/// Who asked for an identity. A user stays tracked while one of these still wants them.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Source {
    /// The senders of the open room's timeline.
    Timeline(RoomId, u64),
    /// The members of the open room.
    Members(RoomId, u64),
    /// The user of the last user panel that was opened.
    Panel,
}

/// The users whose identity core wants, and the wake-ups for the tasks that serve them.
#[derive(Default)]
pub(crate) struct Tracker {
    users: Mutex<HashMap<Source, BTreeSet<UserId>>>,
    /// Tells leases apart: a room opened again must not lose its users to the lease of the
    /// task that is still winding down.
    leases: std::sync::atomic::AtomicU64,
    /// Something to load: a user was added or a change was made.
    wake: Notify,
    /// The set of rooms to watch may have changed.
    rooms: Notify,
}

impl Tracker {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// The senders of the open room's timeline. They stay until the lease is dropped.
    pub(crate) fn timeline(self: &Arc<Self>, room: RoomId) -> Lease {
        Lease::new(self, Source::Timeline(room, self.next_lease()))
    }

    /// The members of the open room. They stay until the lease is dropped.
    pub(crate) fn members(self: &Arc<Self>, room: RoomId) -> Lease {
        Lease::new(self, Source::Members(room, self.next_lease()))
    }

    /// The user of an opened user panel. The next panel replaces them.
    pub(crate) fn panel(&self, user: UserId) {
        self.put(Source::Panel, [user], true);
    }

    /// The user panel closed: its user is no longer wanted.
    pub(crate) fn close_panel(&self) {
        self.drop_source(&Source::Panel);
    }

    fn next_lease(&self) -> u64 {
        self.leases
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    }

    fn put(&self, source: Source, users: impl IntoIterator<Item = UserId>, replace: bool) {
        let mut changed = false;
        if let Ok(mut map) = self.users.lock() {
            let set = map.entry(source).or_default();
            if replace {
                let new: BTreeSet<UserId> = users.into_iter().collect();
                changed = new.iter().any(|u| !set.contains(u));
                *set = new;
            } else {
                for u in users {
                    changed |= set.insert(u);
                }
            }
        }
        if changed {
            self.wake.notify_one();
        }
    }

    fn drop_source(&self, source: &Source) {
        if let Ok(mut map) = self.users.lock() {
            map.remove(source);
        }
        // The loop prunes what nobody wants any more.
        self.wake.notify_one();
    }

    /// Reads every tracked identity again.
    pub(crate) fn refresh(&self) {
        self.wake.notify_one();
    }

    /// Looks at the joined rooms again.
    pub(crate) fn rooms_changed(&self) {
        self.rooms.notify_one();
    }

    fn snapshot(&self) -> Vec<UserId> {
        self.users
            .lock()
            .map(|m| {
                m.values()
                    .flatten()
                    .cloned()
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// One source's claim on tracked users. Dropping it, also when its task is aborted, lets go
/// of every user only it wanted.
pub(crate) struct Lease {
    tracker: Arc<Tracker>,
    source: Source,
}

impl Lease {
    fn new(tracker: &Arc<Tracker>, source: Source) -> Self {
        Self {
            tracker: tracker.clone(),
            source,
        }
    }

    /// Wants these users as well.
    pub(crate) fn add(&self, users: impl IntoIterator<Item = UserId>) {
        self.tracker.put(self.source.clone(), users, false);
    }

    /// Wants exactly these users.
    pub(crate) fn set(&self, users: impl IntoIterator<Item = UserId>) {
        self.tracker.put(self.source.clone(), users, true);
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.tracker.drop_source(&self.source);
    }
}

/// The senders of the items a diff adds, to load their identities.
pub(crate) fn senders(diff: &ListDiff<TimelineItem>) -> Vec<UserId> {
    let items: &[TimelineItem] = match diff {
        ListDiff::Append(v) | ListDiff::Reset(v) => v,
        ListDiff::PushFront(v) | ListDiff::PushBack(v) => std::slice::from_ref(v),
        ListDiff::Insert { value, .. } | ListDiff::Set { value, .. } => std::slice::from_ref(value),
        _ => &[],
    };
    items.iter().map(|i| i.sender.clone()).collect()
}

/// Reads one user's identity and devices from the crypto store. With `ask_server` an unknown
/// user is requested from the homeserver. `None` means the user has no cross-signing identity.
pub(crate) async fn load(
    client: &Client,
    user: &UserId,
    ask_server: bool,
) -> Result<Option<Identity>> {
    let uid = matrix_sdk::ruma::UserId::parse(user.as_str()).map_err(Error::external)?;
    let enc = client.encryption();
    let found = match enc.get_user_identity(&uid).await? {
        Some(i) => Some(i),
        None if ask_server => enc.request_user_identity(&uid).await?,
        None => None,
    };
    let Some(identity) = found else {
        return Ok(None);
    };
    let mut devices = devices_of(client, &uid).await?;
    devices.sort_by(|a, b| a.device_id.cmp(&b.device_id));
    Ok(Some(Identity {
        verified: identity.is_verified(),
        was_verified: identity.was_previously_verified(),
        needs_approval: false,
        devices,
    }))
}

/// What a user without a cross-signing identity looks like: not verified, with the devices
/// the crypto store has for them.
async fn plain(client: &Client, user: &UserId) -> Result<Identity> {
    let uid = matrix_sdk::ruma::UserId::parse(user.as_str()).map_err(Error::external)?;
    let mut devices = devices_of(client, &uid).await?;
    devices.sort_by(|a, b| a.device_id.cmp(&b.device_id));
    Ok(Identity {
        verified: false,
        was_verified: false,
        needs_approval: false,
        devices,
    })
}

async fn devices_of(client: &Client, uid: &matrix_sdk::ruma::UserId) -> Result<Vec<DeviceTrust>> {
    Ok(client
        .encryption()
        .get_user_devices(uid)
        .await?
        .devices()
        .map(|d| DeviceTrust {
            device_id: d.device_id().to_string(),
            display_name: d.display_name().map(ToOwned::to_owned),
            verified: d.is_verified(),
        })
        .collect())
}

/// Asks the homeserver for one user's identity so a user panel can show it, then lets the
/// tracking task send it.
pub(crate) async fn open_user(client: &Client, tracker: &Tracker, user: UserId) {
    if let Err(e) = load(client, &user, true).await {
        tracing::debug!("identity of {user} unavailable: {e}");
    }
    tracker.panel(user);
    tracker.refresh();
}

/// Sends the identity of every tracked user, and again whenever it changes, until aborted.
pub(crate) async fn run(client: Client, sink: Arc<dyn EventSink>, tracker: Arc<Tracker>) {
    let enc = client.encryption();
    let mut identities = match enc.user_identities_stream().await {
        Ok(s) => Some(Box::pin(s.map(|_| ()))),
        Err(e) => {
            tracing::warn!("no identity updates: {e}");
            None
        }
    };
    let mut devices = match enc.devices_stream().await {
        Ok(s) => Some(Box::pin(s.map(|_| ()))),
        Err(e) => {
            tracing::warn!("no device updates: {e}");
            None
        }
    };
    let mut sent: BTreeMap<UserId, Identity> = BTreeMap::new();
    // Users the homeserver was asked about once. One without a cross-signing identity is
    // not asked again on every pass.
    let mut asked: BTreeSet<UserId> = BTreeSet::new();
    let mut reload = tokio::time::interval(RELOAD);
    loop {
        let wanted = tracker.snapshot();
        // Users nobody wants any more are forgotten here and in core.
        let gone: Vec<UserId> = sent
            .keys()
            .filter(|u| !wanted.contains(u))
            .cloned()
            .collect();
        for user in gone {
            sent.remove(&user);
            sink.send(Event::IdentityChanged {
                user,
                identity: None,
            });
        }
        asked.retain(|u| wanted.contains(u));
        for user in wanted {
            let found = match load(&client, &user, false).await {
                Ok(Some(i)) => Ok(i),
                Ok(None) => {
                    let ask = asked.insert(user.clone());
                    match if ask {
                        load(&client, &user, true).await
                    } else {
                        Ok(None)
                    } {
                        Ok(Some(i)) => Ok(i),
                        Ok(None) => plain(&client, &user).await,
                        Err(e) => {
                            asked.remove(&user);
                            Err(e)
                        }
                    }
                }
                Err(e) => Err(e),
            };
            let now = match found {
                Ok(i) => i,
                Err(e) => {
                    tracing::debug!("identity of {user} unavailable: {e}");
                    continue;
                }
            };
            if sent.get(&user) != Some(&now) {
                sink.send(Event::IdentityChanged {
                    user: user.clone(),
                    identity: Some(now.clone()),
                });
                sent.insert(user, now);
            }
        }
        tokio::select! {
            () = tick(&mut identities) => {}
            () = tick(&mut devices) => {}
            () = tracker.wake.notified() => {}
            _ = reload.tick() => {}
        }
    }
}

async fn tick<S: futures_util::Stream<Item = ()> + Unpin>(s: &mut Option<S>) {
    match s {
        Some(st) => {
            if st.next().await.is_none() {
                *s = None;
            }
        }
        None => std::future::pending().await,
    }
}

/// Lists the joined members of a room and keeps the list current while it is open.
pub(crate) async fn run_members(
    id: RoomId,
    room: matrix_sdk::Room,
    sink: Arc<dyn EventSink>,
    tracker: Arc<Tracker>,
) {
    let mut info = room.subscribe_info();
    let lease = tracker.members(id.clone());
    let mut last: Option<Vec<Member>> = None;
    let mut last_moderation = None;
    loop {
        // Roles and the banned members change with the same room state.
        match crate::moderation::read(&id, &room).await {
            Ok(m) if last_moderation.as_ref() != Some(&m) => {
                sink.send(Event::ModerationChanged(m.clone()));
                last_moderation = Some(m);
            }
            Ok(_) => {}
            Err(e) => tracing::debug!("no power levels for {id}: {e}"),
        }
        match members(&room).await {
            Ok(list) => {
                lease.set(list.iter().map(|m| m.user.clone()));
                if last.as_ref() != Some(&list) {
                    sink.send(Event::MembersChanged {
                        room: id.clone(),
                        members: list.clone(),
                    });
                    last = Some(list);
                }
            }
            Err(e) => tracing::debug!("no members for {id}: {e}"),
        }
        // Any change of the room info may be a join or a leave.
        if info.next().await.is_none() {
            return;
        }
        // Several changes arrive together: read once.
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The joined members of `room`, sorted by name then id.
pub(crate) async fn members(room: &matrix_sdk::Room) -> Result<Vec<Member>> {
    let mut out = Vec::new();
    for m in room.members(RoomMemberships::JOIN).await? {
        let Ok(user) = UserId::new(m.user_id().to_string()) else {
            continue;
        };
        out.push(Member {
            user,
            name: m.display_name().map(ToOwned::to_owned),
            avatar: m.avatar_url().map(ToString::to_string),
        });
    }
    out.sort_by(|a, b| {
        let key = |m: &Member| {
            (
                m.name.clone().unwrap_or_default().to_lowercase(),
                m.user.clone(),
            )
        };
        key(a).cmp(&key(b))
    });
    Ok(out)
}

/// Watches every joined encrypted room for identity changes until aborted. Each room reports
/// through `IdentityWarnings`, so a change in a room that is not open still becomes a notice.
pub(crate) async fn run_violations(
    client: Client,
    sink: Arc<dyn EventSink>,
    tracker: Arc<Tracker>,
) {
    let mut set = JoinSet::new();
    let mut watched: HashMap<RoomId, AbortHandle> = HashMap::new();
    let mut every = tokio::time::interval(RECHECK);
    loop {
        while set.try_join_next().is_some() {}
        let mut live = BTreeSet::new();
        for room in client.joined_rooms() {
            if room.state() != RoomState::Joined || !room.encryption_state().is_encrypted() {
                continue;
            }
            let Ok(id) = RoomId::new(room.room_id().to_string()) else {
                continue;
            };
            live.insert(id.clone());
            if watched.get(&id).is_some_and(|h| !h.is_finished()) {
                continue;
            }
            let handle = set.spawn(crate::trust::run_identity_warnings(
                id.clone(),
                room,
                sink.clone(),
            ));
            watched.insert(id, handle);
        }
        // A room that was left or is no longer encrypted stops warning.
        watched.retain(|id, handle| {
            if live.contains(id) {
                return true;
            }
            handle.abort();
            sink.send(Event::IdentityWarnings {
                room: id.clone(),
                users: Vec::new(),
                was_verified: Vec::new(),
            });
            false
        });
        tokio::select! {
            () = tracker.rooms.notified() => {}
            _ = every.tick() => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(s: &str) -> UserId {
        UserId::new(s).unwrap()
    }

    fn room(s: &str) -> RoomId {
        RoomId::new(s).unwrap()
    }

    #[test]
    fn users_stay_tracked_only_while_someone_wants_them() {
        let t = Tracker::new();
        let senders = t.timeline(room("!r:x"));
        let members = t.members(room("!r:x"));
        senders.add([user("@a:x"), user("@b:x")]);
        members.set([user("@b:x"), user("@c:x")]);
        t.panel(user("@d:x"));
        assert_eq!(t.snapshot().len(), 4);
        // A member who left is let go, a sender stays while the timeline is open.
        members.set([user("@c:x")]);
        assert_eq!(t.snapshot().len(), 4);
        drop(senders);
        assert_eq!(t.snapshot(), [user("@c:x"), user("@d:x")]);
        // The next panel replaces the last one.
        t.panel(user("@e:x"));
        assert_eq!(t.snapshot(), [user("@c:x"), user("@e:x")]);
        drop(members);
        assert_eq!(t.snapshot(), [user("@e:x")]);
    }

    #[test]
    fn closing_the_panel_lets_go_of_its_user() {
        let t = Tracker::new();
        let members = t.members(room("!r:x"));
        members.set([user("@c:x")]);
        t.panel(user("@d:x"));
        t.close_panel();
        assert_eq!(t.snapshot(), [user("@c:x")]);
    }

    #[test]
    fn a_room_opened_again_keeps_its_users_when_the_old_lease_drops_late() {
        let t = Tracker::new();
        let old = t.timeline(room("!r:x"));
        old.add([user("@a:x")]);
        let new = t.timeline(room("!r:x"));
        new.add([user("@a:x")]);
        drop(old);
        assert_eq!(t.snapshot(), [user("@a:x")]);
    }
}
