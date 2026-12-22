//! matrix-sdk adapter for gacast.
//!
//! [`MatrixService::spawn`] starts an actor on a tokio runtime. The app sends
//! it [`gacast_core::Command`] values through [`MatrixHandle::send`], which
//! never blocks. The adapter answers with [`gacast_core::Event`] values pushed
//! into an [`EventSink`]. Nothing here touches the UI thread.
//!
//! Commands and their answers:
//!
//! - `Login` and `Register` go through [`MatrixHandle::sign_in`], which takes the
//!   secrets for that account. `Login` ends in `SignedIn` followed by `OpFinished`, or in
//!   `AuthFailed`. `Register` is a flow like the browser sign-ins: it picks the server's
//!   registration flow that fits the form (invite code, terms, email), sends
//!   `SignupStep::CheckEmail` while the user opens the mailed link and `LoginBrowserUrl` for a
//!   stage only the server's fallback page can do, polls until the user went through them,
//!   and ends in `SignedIn` and `OpFinished(Register)` or in `LoginFailed`. `CancelLogin`
//!   stops it. A new session also goes to [`EventSink::session`] as a
//!   [`SessionBlob`] for the app to store. Tokens are never written to disk by
//!   this crate except inside the SDK's own passphrase-protected store.
//! - `DiscoverServer` asks the server how it signs people in (OAuth through its
//!   authorization server, password, SSO providers, device grant) and, with an empty
//!   `/register`, whether and how it registers people. It answers
//!   with `ServerDiscovered` or `DiscoveryFailed`. A server with an authorization
//!   server offers no password or registration next to it.
//! - `LoginOAuth` (with `register` for `prompt=create`), `LoginSso` and
//!   `LoginDeviceGrant` also go through [`MatrixHandle::sign_in`]. The OAuth
//!   client is registered dynamically (native, loopback redirect) and its id
//!   is kept through [`EventSink::oauth_client_id`] and
//!   [`EventSink::oauth_client_registered`]. The browser flows listen on
//!   `127.0.0.1:0` for one request to `/callback` and send the page to open as
//!   `LoginBrowserUrl`; the app opens it. The device grant sends
//!   `LoginDeviceCode` and polls. They end like `Login`. `CancelLogin` stops
//!   the flow and its listener without any further event. Ten minutes without
//!   an answer ends a flow with `AuthFailed`.
//! - `LoginQr` and `LoginQrScanned` (QR login, MSC4108, new device) also go
//!   through [`MatrixHandle::sign_in`]. Progress arrives as `LoginQrPhase`: the
//!   QR payload to show, the request for the check code the other device
//!   displays, the check code to show for the other device, and the user code to
//!   approve with. `SubmitCheckCode` answers the request. A wrong check code ends
//!   the flow with `LoginFailed`.
//! - `LinkDevice` and `LinkDeviceScanned` (signed-in device) answer with
//!   `LinkDevicePhase`, ending in `Done` or `Failed`. `CancelLinkDevice` stops
//!   the flow without an event. The approval page is sent as `ConfirmInBrowser`.
//! - Refreshed OAuth tokens reach [`EventSink::session`] as a new blob for the
//!   same account and SDK store, as soon as the client rotates them.
//!   `SignOut` of an OAuth session revokes its token at the authorization
//!   server.
//! - [`MatrixHandle::restore`] signs in again from a stored blob. It answers
//!   with `SignedIn` or `AuthFailed`.
//! - `CreateRoom` (a room or a space) and `Join` end in `OpFinished`. The new space arrives
//!   through sync as a `SpacesChanged` diff.
//! - `AcceptInvite` and `DeclineInvite` end in `InviteAnswered`, with the error
//!   if the server refused. The room's new state arrives through sync.
//! - `LoadRoomRights` answers with `RoomRightsChanged`, and so does `SelectRoom` for the
//!   room it opens. `LeaveRoom` leaves and forgets the
//!   room and ends in `RoomLeft`; the room leaves the lists through sync. `SearchUsers`
//!   waits until the typing stops and answers with `UsersFound`. `SendInvite` ends in
//!   `InviteSent`.
//! - `SelectRoom` emits `TimelineChanged` diffs, starting with a `Reset`.
//! - `HierarchyPage` answers with `HierarchyPage`, which echoes the space and the token and
//!   carries the error of a failed page.
//!   `JoinSpaceChild` answers with `SpaceChildJoined`.
//! - `OpenExplore` answers with `PublicRooms`. A failure sends an empty list
//!   so the loading state ends, and logs the error.
//! - `SignOut` answers with `SignedOut`. Local state is dropped even when the
//!   server cannot be reached.
//! - `SwitchAccount` moves sync to another account that this service already
//!   holds a session for. The app restores the session first.
//!
//! - `RequestSelfVerification`, `RequestUserVerification` and
//!   `RequestDeviceVerification` start a verification request and end in
//!   `OpFinished(RequestVerification)`. The flow itself is reported as
//!   `VerificationChanged`, for requests that come in (to-device and in a
//!   room) as well. One flow is open at a time: a second incoming request is
//!   declined with `m.user` and logged. `AcceptVerification`, `StartSas`,
//!   `ConfirmSas`, `MismatchSas`, `CancelVerification` and
//!   `DismissVerification` drive it and answer through `VerificationChanged`.
//! - `TrustChanged` (this session verified, cross-signing, recovery) and
//!   `SessionsChanged` follow the SDK's streams and a recheck every 20 s.
//! - `SetupRecovery` and `ResetRecoveryKey` send `RecoveryKey` (a
//!   `Zeroizing<String>`, never logged or stored) and then `OpFinished`.
//!   `EnterRecoveryKey` ends in `OpFinished(RecoverKey)`.
//! - `SignOutSession` deletes another session with password UIA. A wrong
//!   password ends in `OpFinished(SignOutSession)` with an error.
//! - `SignedIn` names how the account signed in (`SignIn`), which decides how its password
//!   changes. `ChangePassword` is for an account whose homeserver keeps the password: the old
//!   password answers a password stage, and an SSO stage sends `PasswordBrowserUrl` for the
//!   homeserver's confirmation page and waits until the user went through it.
//!   `ManagePassword` is for an OAuth account: it sends `PasswordBrowserUrl` with the
//!   authorization server's account page. Both end in `OpFinished(ChangePassword)`. The other
//!   sessions stay signed in. `CancelPasswordChange` stops the wait and sends nothing.
//! - [`MatrixHandle::export_data`] writes the account's data to a file and reports
//!   `ExportProgress` per room, then `DataExported` and `OpFinished(ExportData)`.
//!   `CancelExport` stops it and removes the file.
//! - `ExportRoomKeys` writes every room key to the file the app made, in the spec'd megolm
//!   export format under the user's passphrase, and ends in `OpFinished(ExportRoomKeys)`.
//!   `ImportRoomKeys` reads one back, sends `RoomKeysImported` with the counts and ends in
//!   `OpFinished(ImportRoomKeys)`; a wrong passphrase or a file that is no export has its own
//!   message.
//! - `DeactivateAccount` deactivates an account the homeserver keeps, with the password for
//!   user-interactive auth and `erase` as given, then signs it out without a server logout:
//!   `OpFinished(DeactivateAccount)`, then `SignedOut`. `ManageDeactivate` sends
//!   `AccountPageUrl` with the authorization server's `org.matrix.account_deactivate` page.
//! - `LoadThreePids` sends `ThreePidsLoaded`; `ManageThreePids` sends `AccountPageUrl` with the
//!   profile page. Both end in `OpFinished(LoadThreePids)`. `RemoveThreePid` deletes one and
//!   sends the list again (`OpFinished(RemoveThreePid)`). `RequestEmailToken` asks the server
//!   to mail a link and sends `EmailTokenSent`; `AddEmail` adds it with password
//!   user-interactive auth and sends the list again. Both end in `OpFinished(AddEmail)`.
//!   `CancelAddEmail` forgets the link's secret.
//! - `PinIdentity` pins the user's identity, `WithdrawVerification`
//!   drops the verification. `IdentityWarnings` follow the SDK's identity status stream of
//!   every joined encrypted room, not only the open one.
//! - `IdentityChanged` carries a user's identity and devices. The adapter loads it for the
//!   senders of the open timeline, the members of the open room and the user of
//!   `OpenUserPanel`, and sends it again when `user_identities_stream` or the device stream
//!   reports a change. `MembersChanged` lists the open room's joined members and follows
//!   membership changes. `RequestUserVerification` works with any user: the SDK uses the
//!   existing DM or creates one.
//!
//! - `RoomMessage` arrives for every new decrypted text message in a joined room (text,
//!   notice and emote; never edits, media or undecryptable events), on sliding sync
//!   and on `/sync` v2. A message whose key arrives later is delivered once it decrypts.
//!   Each event id is delivered once. The remote echo of the user's own message is
//!   delivered like any other; local echoes are not. Core ignores it: the app hands it to
//!   the extension host.
//!
//! - Calls (MatrixRTC) do not go through `Command`: the app asks [`MatrixHandle::rtc`] for an
//!   [`Rtc`] and uses it to find the call server, get an OpenID token and join a call
//!   ([`Rtc::join`]), which sends the membership event and shares media keys over Olm.
//!   [`Rtc::peers`] says where every other member publishes ([`Focus`]) and which names
//!   they may have on LiveKit, and [`Rtc::livekit_token`] gets a token from the homeserver
//!   for an SFU that has no JWT service (MSC4195). The
//!   adapter itself sends `RoomCallsChanged` for every room whose call members change
//!   (expired members drop out), on both sync protocols. Rooms made by `CreateRoom` let any
//!   member send the call membership. See the `rtc` module for the details.
//!
//! - `SetDisplayName` sends `AccountNamed` once the server took the name and ends in
//!   `OpFinished(SetDisplayName)`. `SetAvatar` squares and re-encodes the picture (see the
//!   `profile` module), uploads it and sets it; `RemoveAvatar` clears it. Both send
//!   `AccountAvatar` once the server took the change and end in `OpFinished(SetAvatar)`.
//!   After a sign-in or restore the adapter sends `AccountAvatar` for the avatar the server
//!   has. `PickAvatar` belongs to the app, which opens the dialog and sends `SetAvatar`.
//!
//! `OpenExplore`, `SelectRoom`, `SignOut` and `SwitchAccount` have no
//! `PendingOp` in core, so they cannot report through `OpFinished`.
//!
//! Spaces come from the SDK's `SpaceService` (top-level joined spaces). Rooms
//! come from the `RoomListService` over simplified sliding sync, joined rooms
//! that are not spaces. A server without sliding sync runs classic `/sync` v2
//! instead, and the room list is read from the client's room state. Either way
//! the adapter sends `SyncModeChanged` after `SignedIn`. Space avatars arrive
//! as a `Set` diff once the 64x64 thumbnail is decoded to RGBA.

// The SDK futures nest deeply; the auto trait checks for `Send` need room.
#![recursion_limit = "512"]

mod account;
mod avatar;
mod chat;
mod create;
mod deactivate;
mod dehydration;
mod diff;
mod edits;
mod error;
mod explore;
mod forward;
mod hierarchy;
mod html;
mod identities;
mod ignore;
mod join;
mod jump;
mod key_export;
mod knock;
mod location;
mod login;
mod membership;
mod mention;
mod messages;
mod moderation;
mod notice;
mod notifications;
mod pins;
mod polls;
mod power_levels;
mod presence;
mod preview;
mod profile;
mod push_rules;
mod qr;
mod receipts;
mod removed;
mod room_settings;
mod rooms;
mod rtc;
mod search;
mod service;
mod session;
mod signup;
mod sliding;
mod space_children;
mod spaces;
mod sync_v2;
mod tags;
mod threads;
mod threepid;
mod timeline;
mod trust;
mod typing;
mod verification;

/// The event cache of `room`, as `Room::event_cache` gave it before matrix-sdk 0.21. A client
/// built without an event cache has none, which reads as a room the cache does not know.
pub(crate) async fn room_event_cache(
    room: &matrix_sdk::Room,
) -> matrix_sdk::event_cache::Result<(
    matrix_sdk::event_cache::RoomEventCache,
    std::sync::Arc<matrix_sdk::event_cache::EventCacheDropHandles>,
)> {
    match room.client().event_cache() {
        Some(cache) => cache.room(room.room_id()).await,
        None => Err(matrix_sdk::event_cache::EventCacheError::RoomNotFound {
            room_id: room.room_id().to_owned(),
        }),
    }
}

pub use error::{Error, Result};
pub use rtc::{
    CallKey, CallPeer, CallSession, DEFAULT_EXPIRES_MS, Discovery, Focus, FocusActive, FocusAuth,
    JoinOptions, KEYS_EVENT, MEMBER_EVENT, MemberContent, MembersUpdate, OpenId, Rtc,
    member_state_key,
};
pub use service::{EventSink, MatrixConfig, MatrixHandle, MatrixService, SdkSecrets};
pub use session::SessionBlob;
#[cfg(feature = "testing")]
pub use trust::DmHold;
/// Pure parsers at trust boundaries, exposed only for the fuzz harnesses in `tests/`.
#[cfg(feature = "testing")]
pub mod fuzz {
    pub use crate::chat::{MAX_AUTO_MEDIA_BYTES, decode_bounded_image, decode_scaled};
    pub use crate::html::{mark_everyone, parse, rich_body, safe_link};
    pub use crate::mention::target_of;
    pub use crate::preview::parse as parse_preview;
}
