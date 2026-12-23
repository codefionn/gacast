//! Trust: what the account's devices and identities look like to this
//! session, recovery, signing out other sessions and identity warnings.
//!
//! Everything calls `matrix_sdk::Encryption`. gacast writes no crypto. Recovery
//! keys exist as `Zeroizing<String>` from the moment the SDK hands them over,
//! and are never logged or stored here.

use std::{collections::BTreeMap, pin::Pin, sync::Arc};

use futures_util::{Stream, StreamExt};
use gacast_core::{CrossSigning, Event, Recovery, RoomId, Session, TrustPart, UserId};
use matrix_sdk::{
    Client,
    encryption::{VerificationState, recovery::RecoveryState},
    ruma::{OwnedDeviceId, api::client::uiaa},
};
use matrix_sdk_base::crypto::IdentityState;
use tokio::sync::Notify;
use zeroize::Zeroizing;

use crate::{
    error::{Error, Result},
    service::EventSink,
    verification::{Flows, methods},
};

type Ticks = Option<Pin<Box<dyn Stream<Item = ()> + Send>>>;

fn ticks<S: Stream + Send + 'static>(s: S) -> Ticks {
    Some(Box::pin(s.map(|_| ())))
}

async fn next_tick(s: &mut Ticks) {
    match s {
        Some(st) => {
            if st.next().await.is_none() {
                *s = None;
            }
        }
        None => std::future::pending().await,
    }
}

/// How often the status is read again when no stream fired.
const RECHECK: std::time::Duration = std::time::Duration::from_secs(20);

/// Watches this session's trust and the account's sessions until aborted.
pub(crate) async fn run_status(client: Client, sink: Arc<dyn EventSink>, pulse: Arc<Notify>) {
    let enc = client.encryption();
    let Some(me) = client.user_id().map(ToOwned::to_owned) else {
        return;
    };
    let mut verification = ticks(enc.verification_state());
    let mut recovery = ticks(enc.recovery().state_stream());
    let mut identities = match enc.user_identities_stream().await {
        Ok(s) => ticks(s),
        Err(e) => {
            tracing::warn!("no identity updates: {e}");
            None
        }
    };
    let mut devices = match enc.devices_stream().await {
        Ok(s) => ticks(s),
        Err(e) => {
            tracing::warn!("no device updates: {e}");
            None
        }
    };
    // Whether the server was asked for our identity, so "none" means "not set up".
    let mut asked = false;
    let mut recheck = tokio::time::interval(RECHECK);
    // `Unknown` means the probe failed (a network blip, a server error): ask again on the next
    // round instead of showing "unknown" until the next restart.
    let mut dehydration = gacast_core::Dehydration::Unknown;
    loop {
        dehydration = reprobe(dehydration, || crate::dehydration::publish(&client, &sink)).await;
        if !asked {
            asked = enc.request_user_identity(&me).await.is_ok();
        }
        publish_parts(&client, &me, asked, &sink).await;
        match sessions(&client, &me).await {
            Ok(list) => sink.send(Event::SessionsChanged(list)),
            Err(e) => tracing::debug!("sessions unavailable: {e}"),
        }
        tokio::select! {
            () = next_tick(&mut verification) => {}
            () = next_tick(&mut recovery) => {}
            () = next_tick(&mut identities) => {}
            () = next_tick(&mut devices) => {}
            () = pulse.notified() => {}
            _ = recheck.tick() => {}
        }
    }
}

/// The dehydrated device's state after one round: `current` when it is known, a new probe when
/// the last one failed (`Unknown`).
async fn reprobe<F: std::future::Future<Output = gacast_core::Dehydration>>(
    current: gacast_core::Dehydration,
    probe: impl FnOnce() -> F,
) -> gacast_core::Dehydration {
    if current == gacast_core::Dehydration::Unknown {
        probe().await
    } else {
        current
    }
}

async fn publish_parts(
    client: &Client,
    me: &matrix_sdk::ruma::UserId,
    asked: bool,
    sink: &Arc<dyn EventSink>,
) {
    let enc = client.encryption();
    // Unknown (right after a restore) is not unverified: no banner yet.
    let part = match enc.verification_state().get() {
        VerificationState::Verified => TrustPart::SessionVerified(true),
        VerificationState::Unverified => TrustPart::SessionVerified(false),
        VerificationState::Unknown => TrustPart::SessionUnknown,
    };
    sink.send(Event::TrustChanged(part));
    let has_identity = enc.get_user_identity(me).await.ok().flatten().is_some()
        || enc
            .cross_signing_status()
            .await
            .is_some_and(|s| s.has_master);
    let cross = if has_identity {
        CrossSigning::Ready
    } else if asked {
        CrossSigning::NotSetUp
    } else {
        CrossSigning::Unknown
    };
    sink.send(Event::TrustChanged(TrustPart::CrossSigning(cross)));
    let rec = match enc.recovery().state() {
        RecoveryState::Unknown => Recovery::Unknown,
        RecoveryState::Enabled => Recovery::Enabled,
        RecoveryState::Disabled => Recovery::Disabled,
        RecoveryState::Incomplete => Recovery::Incomplete,
    };
    sink.send(Event::TrustChanged(TrustPart::Recovery(rec)));
}

async fn sessions(client: &Client, me: &matrix_sdk::ruma::UserId) -> Result<Vec<Session>> {
    let enc = client.encryption();
    let own = client.device_id().map(ToOwned::to_owned);
    let this_verified = enc.verification_state().get() == VerificationState::Verified;
    let mut out = Vec::new();
    for d in client.devices().await?.devices {
        let this = own.as_deref() == Some(d.device_id.as_ref());
        let verified = if this {
            this_verified
        } else {
            enc.get_device(me, &d.device_id)
                .await
                .ok()
                .flatten()
                .is_some_and(|dev| dev.is_verified())
        };
        out.push(Session {
            device_id: d.device_id.to_string(),
            display_name: d.display_name,
            this_session: this,
            verified,
            last_seen_ts: d.last_seen_ts.map(|t| u64::from(t.get())),
        });
    }
    Ok(out)
}

/// Follows the identity warnings of one room until aborted.
pub(crate) async fn run_identity_warnings(
    id: RoomId,
    room: matrix_sdk::Room,
    sink: Arc<dyn EventSink>,
) {
    let mut stream = match room.subscribe_to_identity_status_changes().await {
        Ok(s) => Box::pin(s),
        Err(e) => {
            tracing::debug!("no identity warnings for {id}: {e}");
            return;
        }
    };
    // Each warned user, and whether they were verified before the change.
    let mut bad: BTreeMap<UserId, bool> = BTreeMap::new();
    while let Some(changes) = stream.next().await {
        for c in changes {
            let Ok(user) = UserId::new(c.user_id.to_string()) else {
                continue;
            };
            match c.changed_to {
                IdentityState::PinViolation => {
                    bad.insert(user, false);
                }
                IdentityState::VerificationViolation => {
                    bad.insert(user, true);
                }
                _ => {
                    bad.remove(&user);
                }
            }
        }
        sink.send(Event::IdentityWarnings {
            room: id.clone(),
            users: bad.keys().cloned().collect(),
            was_verified: bad
                .iter()
                .filter(|(_, verified)| **verified)
                .map(|(u, _)| u.clone())
                .collect(),
        });
    }
}

/// What a verification request is made for.
pub(crate) enum Target {
    OwnSessions,
    User(UserId),
    Device(String),
}

/// Lets the user call off a request that still waits for the other user to join a chat.
/// Once the request is being sent it cannot be called off: the send finishes, and the
/// core cancels the flow that comes out of it. An abort between the send and `track`
/// would leave a request on the server that nobody follows.
#[derive(Default)]
pub(crate) struct RequestCancel {
    asked: std::sync::atomic::AtomicBool,
    wake: tokio::sync::Notify,
    #[cfg(feature = "testing")]
    hold: Option<Arc<DmHold>>,
}

/// A test-only gate in `ensure_dm`. The request stops right after it created the DM, says
/// so through [`DmHold::reached`], and goes on after [`DmHold::release`]. Cancel is checked
/// between the steps, so a cancel that arrives while the gate is closed must still end with
/// the DM made once and nothing left running.
#[cfg(feature = "testing")]
#[derive(Debug, Default)]
pub struct DmHold {
    reached: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

#[cfg(feature = "testing")]
impl DmHold {
    /// Resolves once a request is waiting at the gate.
    pub async fn reached(&self) {
        self.reached.notified().await;
    }

    /// Lets the waiting request (or the next one) go on.
    pub fn release(&self) {
        self.release.notify_one();
    }

    async fn wait(&self) {
        self.reached.notify_one();
        self.release.notified().await;
    }
}

impl RequestCancel {
    #[cfg(feature = "testing")]
    pub(crate) fn holding(hold: Option<Arc<DmHold>>) -> Self {
        Self {
            hold,
            ..Self::default()
        }
    }

    pub(crate) fn cancel(&self) {
        self.asked.store(true, std::sync::atomic::Ordering::SeqCst);
        self.wake.notify_one();
    }

    fn asked(&self) -> bool {
        self.asked.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// Starts a verification request and tracks it in `flows`.
pub(crate) async fn request_verification(
    client: &Client,
    flows: &Arc<Flows>,
    target: Target,
    cancel: &RequestCancel,
) -> Result<()> {
    let enc = client.encryption();
    let me = client
        .user_id()
        .ok_or_else(|| Error::other("err.not_signed_in"))?
        .to_owned();
    let request = match target {
        Target::OwnSessions | Target::User(_) => {
            let user = match &target {
                Target::User(u) => {
                    matrix_sdk::ruma::UserId::parse(u.as_str()).map_err(Error::external)?
                }
                _ => me.clone(),
            };
            // The identity first: an account without one gets no DM.
            // A request to our own sessions goes to the devices in the crypto store. A
            // session that signed in moments ago may not be there yet, and the request
            // would reach nobody. So our own devices are always asked from the server.
            let cached = match &target {
                Target::OwnSessions => None,
                _ => enc.get_user_identity(&user).await?,
            };
            let identity = match cached {
                Some(i) => i,
                None => enc
                    .request_user_identity(&user)
                    .await?
                    .ok_or_else(|| Error::other("err.no_identity_account"))?,
            };
            if matches!(target, Target::User(_)) && user != me {
                // Making the DM or inviting them again is never dropped half way: a
                // second DM could follow. Only the wait for the join can be called off.
                if cancel.asked() {
                    return Ok(());
                }
                let (room, reinvited) = ensure_dm(client, &user, cancel).await?;
                if cancel.asked() {
                    return Ok(());
                }
                tokio::select! {
                    r = wait_for_join(client, &user, &room, reinvited) => r?,
                    () = cancel.wake.notified() => return Ok(()),
                }
            }
            if cancel.asked() {
                return Ok(());
            }
            identity
                .request_verification_with_methods(methods())
                .await
                .map_err(Error::external)?
        }
        Target::Device(device) => {
            let device = OwnedDeviceId::from(device);
            enc.get_device(&me, &device)
                .await?
                .ok_or_else(|| Error::other("err.session_unknown"))?
                .request_verification_with_methods(methods())
                .await
                .map_err(Error::external)?
        }
    };
    if let Err(request) = flows.track(request) {
        let _ = request.cancel().await;
        return Err(Error::other("err.verification_open"));
    }
    Ok(())
}

/// How long a request waits for the other user to join the DM that was made for it.
const DM_JOIN_WAIT: std::time::Duration = std::time::Duration::from_secs(600);

/// The membership of `user` in `room` as the server has it, `None` when they never were in it.
async fn server_membership(
    client: &Client,
    room: &matrix_sdk::Room,
    user: &matrix_sdk::ruma::UserId,
) -> std::result::Result<Option<matrix_sdk::ruma::events::room::member::MembershipState>, String> {
    use matrix_sdk::ruma::api::client::membership::get_member_events;
    let resp = client
        .send(get_member_events::v3::Request::new(
            room.room_id().to_owned(),
        ))
        .await
        .map_err(|e| e.to_string())?;
    Ok(resp
        .chunk
        .iter()
        .filter_map(|e| e.deserialize().ok())
        .find(|e| e.state_key() == user)
        .map(|e| e.membership().clone()))
}

/// How long a DM the server lists in `m.direct` may take to arrive through the sync.
const DM_SYNC_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// The DM with `user` this client knows of. A DM made moments ago is in the server's
/// `m.direct` before the sync brings it here (Conduit in CI, 2026-12-22), and the SDK only
/// looks at the synced one: it would make a second DM and send the request there, where the
/// other side never looks. So when the server lists a room this client has joined, the sync
/// is waited for.
async fn known_dm(client: &Client, user: &matrix_sdk::ruma::UserId) -> Option<matrix_sdk::Room> {
    use matrix_sdk::{RoomState, ruma::events::direct::DirectEventContent};
    if let Some(r) = client.get_dm_room(user) {
        return Some(r);
    }
    let listed = match client
        .account()
        .fetch_account_data_static::<DirectEventContent>()
        .await
    {
        Ok(Some(raw)) => raw.deserialize().ok()?,
        Ok(None) => return None,
        Err(e) => {
            tracing::debug!("asking for m.direct failed: {e}");
            return None;
        }
    };
    let joined = listed
        .iter()
        .filter(|(target, _)| target.as_str() == user.as_str())
        .flat_map(|(_, rooms)| rooms)
        .any(|id| {
            client
                .get_room(id)
                .is_some_and(|r| r.state() == RoomState::Joined)
        });
    if !joined {
        return None;
    }
    let deadline = tokio::time::Instant::now() + DM_SYNC_WAIT;
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        if let Some(r) = client.get_dm_room(user) {
            return Some(r);
        }
        if tokio::time::Instant::now() >= deadline {
            tracing::debug!("the DM with {user} did not arrive through the sync");
            return None;
        }
    }
}

/// Makes sure a DM with `user` exists and `user` has joined it. The SDK sends the request into
/// that DM, and an invited user only sees a message sent before they joined if their sync
/// delivers it, which sliding sync and Conduit do not. So the request waits for the join, and
/// the other side sees the invite first (as a notice) and the request once they accept.
///
/// This first half changes the server and must run to its end. The room comes back with
/// whether `user` was invited again, for `wait_for_join`.
async fn ensure_dm(
    client: &Client,
    user: &matrix_sdk::ruma::UserId,
    cancel: &RequestCancel,
) -> Result<(matrix_sdk::Room, bool)> {
    use matrix_sdk::ruma::events::room::member::MembershipState;
    let mut room = None;
    // After a re-invite the server's answer is followed until they have joined.
    let mut reinvited_waiting = false;
    if let Some(r) = known_dm(client, user).await {
        // The synced member state lags behind a leave: sliding sync does not send other
        // users' membership changes of a room that is not open. Ask the server.
        let state = match server_membership(client, &r, user).await {
            Ok(s) => s,
            Err(e) => {
                tracing::debug!("asking for the members of the DM failed: {e}");
                r.get_member_no_sync(user)
                    .await
                    .map_err(Error::external)?
                    .map(|m| m.membership().clone())
            }
        };
        match state {
            // A user who left or declined is invited again, a banned one is unbanned first.
            // The SDK sends the request into the first joined DM it finds, so a second DM
            // would never get it.
            Some(m @ (MembershipState::Leave | MembershipState::Ban)) => {
                if m == MembershipState::Ban {
                    r.unban_user(user, None).await.map_err(Error::external)?;
                }
                r.invite_user_by_id(user).await.map_err(Error::external)?;
                reinvited_waiting = true;
                room = Some(r);
            }
            _ => room = Some(r),
        }
    }
    let room = match room {
        Some(r) => r,
        None => {
            let made = client.create_dm(user).await.map_err(Error::external)?;
            // The gate sits after the DM exists, so a cancel that lands here is a cancel
            // while the DM is made.
            #[cfg(not(feature = "testing"))]
            let _ = cancel;
            #[cfg(feature = "testing")]
            if let Some(hold) = &cancel.hold {
                hold.wait().await;
            }
            made
        }
    };
    Ok((room, reinvited_waiting))
}

/// Waits until `user` has joined the DM. It changes nothing, so it can be dropped at any await.
async fn wait_for_join(
    client: &Client,
    user: &matrix_sdk::ruma::UserId,
    room: &matrix_sdk::Room,
    reinvited_waiting: bool,
) -> Result<()> {
    use matrix_sdk::ruma::events::room::member::MembershipState;
    let mut seen_invite = false;
    let deadline = tokio::time::Instant::now() + DM_JOIN_WAIT;
    loop {
        let local = room
            .get_member_no_sync(user)
            .await
            .map_err(Error::external)?
            .map(|m| m.membership().clone());
        // In a DM we invited them back into, the synced state still holds the old membership
        // (they were joined before they left), so the server decides until they have joined.
        let state = if reinvited_waiting {
            server_membership(client, room, user)
                .await
                .unwrap_or(local.clone())
        } else {
            local.clone()
        };
        match state {
            Some(MembershipState::Join) if !reinvited_waiting || local == state => return Ok(()),
            Some(MembershipState::Invite) => seen_invite = true,
            Some(MembershipState::Leave | MembershipState::Ban)
                if !reinvited_waiting || seen_invite =>
            {
                return Err(Error::other("err.dm_declined"));
            }
            _ => {}
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(Error::other("err.dm_not_joined"));
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}

pub(crate) async fn setup_recovery(client: &Client, sink: &Arc<dyn EventSink>) -> Result<()> {
    let enc = client.encryption();
    // With `auto_enable_backups` the SDK creates a backup of its own after login. While it
    // does, the backup is on the server but not yet enabled here, and `enable()` refuses with
    // `BackupExistsOnServer` (Synapse in CI, recovery set up right after sign-in). Let the
    // SDK finish first, and if it still came in between, give its backup a moment to be
    // enabled: `enable()` then goes on with the backup it finds.
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        enc.wait_for_e2ee_initialization_tasks(),
    )
    .await;
    let key = match enc.recovery().enable().await {
        Err(matrix_sdk::encryption::recovery::RecoveryError::BackupExistsOnServer) => {
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
            while !enc.backups().are_enabled().await && tokio::time::Instant::now() < deadline {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
            Zeroizing::new(enc.recovery().enable().await?)
        }
        r => Zeroizing::new(r?),
    };
    sink.send(Event::RecoveryKey(key));
    Ok(())
}

pub(crate) async fn reset_recovery_key(client: &Client, sink: &Arc<dyn EventSink>) -> Result<()> {
    let key = Zeroizing::new(client.encryption().recovery().reset_key().await?);
    sink.send(Event::RecoveryKey(key));
    Ok(())
}

pub(crate) async fn enter_recovery_key(client: &Client, key: &Zeroizing<String>) -> Result<()> {
    client.encryption().recovery().recover(key.trim()).await?;
    Ok(())
}

/// Sets up cross-signing for a password account when the SDK's own attempt
/// after login failed. Servers such as Conduit want the password again for
/// the first upload of the signing keys. Does nothing when the account has an
/// identity already, so Synapse never sees a second attempt.
pub(crate) async fn bootstrap_cross_signing(
    client: &Client,
    password: &Zeroizing<String>,
) -> Result<()> {
    let enc = client.encryption();
    // The SDK starts its own bootstrap after login. Let it finish first, so
    // the two do not upload different keys.
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        enc.wait_for_e2ee_initialization_tasks(),
    )
    .await;
    let me = client
        .user_id()
        .ok_or_else(|| Error::other("err.not_signed_in"))?;
    let err = match enc.bootstrap_cross_signing_if_needed(None).await {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };
    let Some(info) = err.as_uiaa_response() else {
        return Err(err.into());
    };
    let mut auth = uiaa::Password::new(
        uiaa::UserIdentifier::Matrix(uiaa::MatrixUserIdentifier::new(me.localpart().to_owned())),
        password.to_string(),
    );
    auth.session = info.session.clone();
    enc.bootstrap_cross_signing_if_needed(Some(uiaa::AuthData::Password(auth)))
        .await?;
    Ok(())
}

/// Signs out another session. The server asks for the account password.
pub(crate) async fn sign_out_session(
    client: &Client,
    device: &str,
    password: &Zeroizing<String>,
) -> Result<()> {
    let device = OwnedDeviceId::from(device);
    let me = client
        .user_id()
        .ok_or_else(|| Error::other("err.not_signed_in"))?;
    let devices = [device];
    let err = match client.delete_devices(&devices, None).await {
        Ok(_) => return Ok(()),
        Err(e) => e,
    };
    let Some(info) = err.as_uiaa_response() else {
        return Err(err.into());
    };
    let mut auth = uiaa::Password::new(
        uiaa::UserIdentifier::Matrix(uiaa::MatrixUserIdentifier::new(me.localpart().to_owned())),
        password.to_string(),
    );
    auth.session = info.session.clone();
    match client
        .delete_devices(&devices, Some(uiaa::AuthData::Password(auth)))
        .await
    {
        Ok(_) => Ok(()),
        // The server asks again: the password was refused.
        Err(e) if e.as_uiaa_response().is_some() => Err(Error::other("err.wrong_password")),
        Err(e) => Err(e.into()),
    }
}

/// Trusts the user's current identity, or drops the verification of a user
/// whose identity changed.
pub(crate) async fn change_identity(client: &Client, user: &UserId, withdraw: bool) -> Result<()> {
    let uid = matrix_sdk::ruma::UserId::parse(user.as_str()).map_err(Error::external)?;
    let identity = client
        .encryption()
        .get_user_identity(&uid)
        .await?
        .ok_or_else(|| Error::other("err.no_identity_user"))?;
    if withdraw {
        identity.withdraw_verification().await?;
    } else {
        identity.pin().await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gacast_core::Dehydration;

    use super::reprobe;

    /// A probe that failed once (a network blip) is asked again on the next round, and a
    /// known answer stops the probing.
    #[tokio::test]
    async fn a_failed_dehydration_probe_is_asked_again() {
        let answers = [Dehydration::Unknown, Dehydration::On];
        let calls = &Cell::new(0);
        let probe = || async move {
            let n = calls.get();
            calls.set(n + 1);
            answers[n]
        };
        let mut state = Dehydration::Unknown;
        state = reprobe(state, probe).await;
        assert_eq!(state, Dehydration::Unknown);
        state = reprobe(state, probe).await;
        assert_eq!(state, Dehydration::On);
        state = reprobe(state, probe).await;
        assert_eq!(state, Dehydration::On);
        assert_eq!(calls.get(), 2, "a known state is not probed again");
    }
}
