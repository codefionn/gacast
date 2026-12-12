use std::collections::{BTreeMap, BTreeSet};

use crate::account::{DataExport, DeactivateStep, EmailStep, PasswordStep, ThreePid, ThreePids};
use crate::call::{
    ActiveCall, AudioSettings, CallAudio, CallFailure, CallMember, CallParticipant, CallPhase,
    DenoiseDevice, GpuDevice, QrPurpose, RoomCall, ScreenSource, ScreenSourceId, VideoSettings,
    VoiceGate, Volume,
};
use crate::diff::ListDiff;
use crate::extension::{Capability, ExtStatus, ExtensionInfo, Panel, PanelItem};
use crate::hierarchy::{ChildLink, Crumb, HierarchyState, SpaceChild};
use crate::id::{AccountId, EventId, RoomId, UserId};
use crate::identity::{self, Identity, Member, RoomViolations};
use crate::knock::{KnockDialog, KnockRequests, KnockState};
use crate::location::{Coordinates, LocationDialog, LocationState};
use crate::lock::{LockSettings, LockState};
use crate::login::{
    LinkDeviceState, LoginMethod, QrPhase, Signup, SignupStep, has_oauth, signup_of,
};
use crate::membership::{InviteDialog, LeaveDialog, RoomRights, UserProfile, UserSearch};
use crate::message::Message;
use crate::model::{
    Account, ItemOp, ItemOpKind, MediaId, MediaState, PublicRoom, RoomHeader, RoomSummary,
    SaveState, SignIn, Space, Thumbnail, TimelineBody, TimelineId, TimelineItem,
};
use crate::model::{AddToSpace, RemoveFromSpace, SpaceChildrenDialog};
use crate::model::{EditHistory, EditHistoryState, EditVersion};
use crate::model::{ForwardDialog, ForwardState, Jump, PinnedMessage, Pins};
use crate::model::{RoomSearch, SearchHit};
use crate::moderation::{
    DialogState, Moderation, ModerationAction, ModerationDialog, ReportDialog, ReportTarget,
};
use crate::notice::{self, Notice, NoticeId, NoticeKind};
use crate::profile::display_name_problem;
use crate::room::{Access, NewRoom, RoomField, RoomProblem};
use crate::room_settings::{RoomSettings, RoomSettingsPanel, SettingChange, SettingsField};
use crate::setup::{Setup, SetupStep};
use crate::storage::{StorageSettings, StorageState};
use crate::trust::{Session, TrustPart, TrustState, Verification, VerificationPhase};
use zeroize::Zeroizing;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthState {
    SignedOut {
        pending: bool,
        error: Option<Message>,
    },
    /// The stored accounts are opening. It stands in for the sign-in screens until an account
    /// is signed in, a restore fails or none comes back, so a start with an account never
    /// shows the sign-in first.
    Restoring,
    /// Asking the server how it signs people in.
    Discovering {
        server: String,
    },
    /// The server's methods. `error` is why the last attempt failed.
    Choose {
        server: String,
        methods: Vec<LoginMethod>,
        error: Option<Message>,
    },
    /// The user finishes signing in in the system browser.
    WaitingForBrowser {
        server: String,
        url: String,
    },
    /// The user types `user_code` at `verification_uri` on another device.
    /// `expires_at` is in milliseconds since the Unix epoch.
    DeviceGrant {
        server: String,
        user_code: String,
        verification_uri: String,
        expires_at: u64,
    },
    /// Signing in with a QR code (MSC4108).
    QrLogin {
        server: String,
        phase: QrPhase,
    },
    /// Creating an account on `server` through its own registration. `error` is why the
    /// last attempt failed.
    Register {
        server: String,
        signup: Signup,
        step: SignupStep,
        error: Option<Message>,
    },
    Ready,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncState {
    Idle,
    Syncing,
    Error(Message),
}

/// Which sync protocol the active account runs. For diagnostics: the Profile
/// shows it. `AppState::sync_mode` is `None` until the adapter reports one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncMode {
    /// Simplified sliding sync (MSC4186).
    Sliding,
    /// Classic `/sync` v2, for servers without sliding sync.
    V2,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    Dms,
    /// The homeserver's own list: the rooms that are in none of the joined spaces.
    Homeserver,
    Space(RoomId),
    Explore,
    Profile,
    Room(RoomId),
    /// Browse rooms of the top-level space `0`. What is browsed is in `hierarchy`.
    Browse(RoomId),
}

/// An in-flight command the UI shows as pending.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PendingOp {
    Login,
    Register,
    Join,
    /// An answer to a request to join (approve or deny) is on its way.
    AnswerKnock,
    CreateDm,
    CreateRoom,
    /// A verification request is on its way to the other side.
    RequestVerification,
    SignOutSession,
    SetupRecovery,
    /// Entering a recovery key.
    RecoverKey,
    ResetRecoveryKey,
    /// Turning the dehydrated device on or off.
    SetDehydration,
    /// Pinning a warned user's new identity.
    PinIdentity,
    /// Withdrawing the verification of a warned user.
    WithdrawVerification,
    /// Copying and checking an extension folder.
    AddExtension,
    /// Joining a call, until it is connected or failed.
    JoinCall,
    /// Opening the camera for the call.
    Camera,
    /// Starting a screen share, until it runs, failed or the user is asked to pick a source.
    ScreenShare,
    /// Checking a scanned verification code.
    ScanVerificationQr,
    /// Opening the camera behind the QR scanner. Its failure never touches the call camera.
    QrScan,
    /// Opening the camera for the preview in Profile. Its failure never touches the call camera.
    CameraPreview,
    /// Opening the microphone for the test in Settings, Audio and calls.
    MicTest,
    /// Changing the account password, or opening the page that does.
    ChangePassword,
    /// Writing the account's data to a file.
    ExportData,
    /// Setting the global display name of the active account.
    SetDisplayName,
    /// Picking, uploading, setting or removing the avatar of the active account.
    SetAvatar,
    /// Searching the public room directory.
    SearchExplore,
    /// Reading a file the user picked and queueing it for the open room.
    SendFile,
    /// Searching the messages of the open room, a first page or the next one.
    SearchRoom,
    /// Encoding and queueing the recorded voice message for the open room.
    SendVoice,
    /// Writing every room key into a passphrase-protected file.
    ExportRoomKeys,
    /// Reading room keys from a passphrase-protected file.
    ImportRoomKeys,
    /// Deactivating the account, or opening the page that does.
    DeactivateAccount,
    /// Reading the account's emails and phone numbers.
    LoadThreePids,
    /// Removing an email or phone number.
    RemoveThreePid,
    /// Asking for the email link, or adding the address after the user clicked it.
    AddEmail,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExploreState {
    pub rooms: Vec<PublicRoom>,
    pub loaded: bool,
    /// The search the list answers, as the user typed it. Empty for the whole directory.
    pub term: String,
    /// The server whose directory is listed. `None` for the account's homeserver.
    pub server: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppState {
    pub accounts: Vec<Account>,
    pub active_account: Option<AccountId>,
    pub auth: AuthState,
    /// The server and methods of the last discovery, kept while signing in so
    /// a cancel can go back to the choice.
    pub login_methods: Option<(String, Vec<LoginMethod>)>,
    /// The id of the pending browser or device flow, which the adapter can
    /// cancel. A password login cannot be cancelled and has none.
    pub login_flow: Option<u64>,
    /// The homeserver of the account whose session just ended, so the
    /// sign-in screen can offer it again.
    pub login_server: Option<String>,
    /// The id of the running link-a-device flow.
    pub link_flow: Option<u64>,
    /// Linking a new device to the signed-in account, if the user started it.
    pub link_device: Option<LinkDeviceState>,
    /// The last flow id handed out.
    flow_seq: u64,
    pub sync: SyncState,
    /// `None` until the adapter reports the protocol it chose.
    pub sync_mode: Option<SyncMode>,
    /// Whether the active account's server offers QR login (MSC4108), so
    /// the Profile can offer to link a new device. Reported by the adapter.
    pub qr_login_offered: bool,
    /// Whether the active account's server has a room version with the knock join rule, so
    /// the New room dialog can offer Ask to join. Reported by the adapter.
    pub server_knock: bool,
    /// Whether the server's room versions have the restricted join rule (version 8 or newer),
    /// which Space members needs. True until the adapter says otherwise, so a server that
    /// was not asked yet does not block the option.
    pub server_restricted: bool,
    /// Commands core wants the app to send on, besides the one `dispatch`
    /// returns. Drained by [`Core::take_forwards`].
    pub(crate) forwards: Vec<Command>,
    /// The joined spaces core works with: `top_spaces`, each followed by its joined
    /// sub-spaces while `rail.sub_spaces` is on. See [`crate::rail`].
    pub spaces: Vec<Space>,
    /// Top-level joined spaces, in the user's order (`m.space_order`), as the adapter lists
    /// them.
    pub top_spaces: Vec<Space>,
    /// The joined sub-spaces of the top-level spaces, as the adapter lists them.
    pub sub_spaces: Vec<crate::SubSpace>,
    /// Whether the sidebar lists sub-spaces and empty servers. Saved for the account.
    pub rail: crate::RailSettings,
    /// Whether other people can verify with the user and the user with them. Off by default:
    /// Verify buttons for other people are hidden and their requests are cancelled. The own
    /// sessions verify each other either way. Saved for the account.
    pub peer_verification: bool,
    /// The saved `peer_verification` arrived since the account signed in. Until then a
    /// request from another person is held, not cancelled.
    pub(crate) peer_verification_loaded: bool,
    /// Whether the timeline shows the room changes the app has no words of its own for, as
    /// "Alice changed the room" (a call joined or left, a widget, a redacted change). Off by
    /// default. Saved for the account.
    pub room_changes: bool,
    /// The spaces the user pinned to the sidebar, saved for the account. See [`crate::on_rail`].
    pub pinned_spaces: std::collections::BTreeSet<RoomId>,
    /// The saved pins arrived ([`Event::PinnedSpaces`]) since the account signed in.
    pub(crate) pinned_spaces_loaded: bool,
    /// Pins the user set or took off before the saved pins arrived, oldest first. The load
    /// reads the account's database off the UI thread and can come seconds after sign-in; it
    /// replaced a pin made in the meantime, and the space left the sidebar again.
    pub(crate) pin_edits: Vec<(RoomId, bool)>,
    /// The one space the homeserver's public room directory lists, if it lists exactly one.
    /// See [`crate::main_space`].
    pub server_space: Option<RoomId>,
    pub rooms: Vec<RoomSummary>,
    /// Derived: sum of `unread` over direct messages.
    pub dm_unread: u32,
    pub selection: Selection,
    /// The space the user is browsing, kept while a room inside it is open.
    pub space_context: Option<RoomId>,
    /// The user is browsing the homeserver's list (the rooms in no joined space), kept while
    /// a room from it is open. Never set together with `space_context`.
    pub homeserver_context: bool,
    /// The direct message opened last. The DMs entry of the rail opens it again.
    pub last_dm: Option<RoomId>,
    pub timeline: Option<(RoomId, Vec<TimelineItem>)>,
    /// The thread open in the side panel, of the open room.
    pub thread: Option<OpenThread>,
    /// The threads of the open room, newest activity first. `None` until the list arrives.
    pub threads: Option<(RoomId, Vec<crate::model::ThreadRow>)>,
    /// Paging through `threads`: whether more can load, one is loading, or the end is in.
    pub threads_paging: crate::model::ThreadsPaging,
    /// Paging back through the open room's history: whether older messages can load, a page
    /// is on its way, the room's first event is in, or the last page failed.
    pub history: crate::model::HistoryPaging,
    /// Header of the open room, for the same room as `timeline`.
    pub header: Option<(RoomId, RoomHeader)>,
    /// Who else is typing, per room, as the adapter last reported it.
    pub typing: BTreeMap<RoomId, Vec<crate::typing::Typer>>,
    /// The "Send typing notifications" setting. On by default.
    pub send_typing: bool,
    /// Other users' presence, as the adapter last reported it.
    pub presence: BTreeMap<UserId, crate::presence::Presence>,
    /// The server showed that it tracks presence. Until then no dots show.
    pub presence_supported: bool,
    /// The presence the user chose in the profile menu. Online by default.
    pub own_presence: crate::presence::PresenceKind,
    /// The "Show link previews" setting. Off by default.
    pub link_previews: bool,
    /// The order of the room list's voice rooms and rooms for chat, and which of them are
    /// folded.
    pub room_groups: crate::RoomGroups,
    /// How loud the user hears people in calls, by Matrix user, where it is not the
    /// default. Saved for the account; every call uses it.
    pub call_volumes: BTreeMap<(UserId, CallAudio), Volume>,
    /// The switches of the Notifications card. Both on by default.
    pub notifications: crate::NotifySettings,
    /// Rooms whose running call rang already, so it rings once. A room leaves when its call
    /// ends. See [`crate::call_alert_for`].
    pub call_alerts: BTreeSet<RoomId>,
    /// Link previews by URL, kept for the session. Only unencrypted rooms ask for them.
    pub previews: BTreeMap<String, crate::PreviewState>,
    pub explore: ExploreState,
    /// Browse rooms: the hierarchy of a space.
    pub hierarchy: HierarchyState,
    /// Edits, deletes and reactions of the open room that are on their way or failed, by item.
    /// One per item: a new one replaces the last. Emptied when another room opens.
    pub item_ops: BTreeMap<TimelineId, ItemOp>,
    /// The pictures of the open room the UI asked for. Emptied when another room opens.
    pub media: BTreeMap<MediaId, MediaState>,
    /// The pictures of people and rooms the UI asked for, by `mxc://` uri. Emptied when
    /// another account becomes active.
    pub avatars: BTreeMap<String, MediaState>,
    /// The edit history dialog of a message of the open room. Closed when another room opens.
    pub edit_history: Option<EditHistory>,
    /// The pinned messages of the open room. `None` until the adapter reports them.
    pub pins: Option<Pins>,
    /// The Forward dialog of a message of the open room. Closed when another room opens.
    pub forward: Option<ForwardDialog>,
    /// The Leave question about a joined room.
    pub leave: Option<LeaveDialog>,
    /// The Invite dialog of the open room. Closed when another room opens.
    pub invite: Option<InviteDialog>,
    /// What the adapter last reported about the user's rights in the open room.
    pub room_rights: Option<(RoomId, RoomRights)>,
    /// The settings of the open room and the dialog over them. Dropped when another room
    /// opens.
    pub room_settings: Option<RoomSettingsPanel>,
    /// The message of the open room the timeline scrolls to once it is loaded, from the
    /// pinned bar or a search hit. Set by `JumpToEvent` while the adapter loads older
    /// messages; keeps the error when they could not be loaded.
    pub jump: Option<Jump>,
    /// The search in the open room, while its panel is open or was last. Dropped when another
    /// room opens.
    pub room_search: Option<RoomSearch>,
    /// The Send location dialog of the open room. Closed when another room opens.
    pub location: Option<LocationDialog>,
    /// The power levels and banned members of the open room, for roles and the moderation
    /// menu. Dropped when another room opens.
    pub moderation: Option<Moderation>,
    /// The open Kick, Ban or Unban dialog. Closed when another room opens.
    pub moderation_dialog: Option<ModerationDialog>,
    /// The open Report dialog for a message or the room. Closed when another room opens.
    pub report: Option<ReportDialog>,
    /// The "Add existing rooms" picker of a space or the "Remove from space" confirm.
    pub space_children: Option<crate::model::SpaceChildrenDialog>,
    /// The account's ignored users (`m.ignored_user_list`), sorted by user id. Dropped with
    /// the account.
    pub ignored_users: Vec<UserId>,
    /// The open Ignore or Unignore dialog.
    pub ignore_dialog: Option<crate::IgnoreDialog>,
    /// The create-poll dialog of the open room. Closed when another room opens.
    pub poll_dialog: Option<crate::PollDialog>,
    /// The power levels editor of a room. Closed when another room opens.
    pub power_levels: Option<crate::PowerDialog>,
    /// Attachments of the open room being saved to the Downloads folder, or saved, by item.
    pub saves: BTreeMap<TimelineId, SaveState>,
    /// The audio clip of the open room that plays or is paused, and the clips that failed.
    /// Stopped and emptied when another room opens.
    pub playback: crate::playback::Playback,
    /// The voice message the composer records in the open room. Dropped when another room
    /// opens.
    pub recording: Option<crate::recording::VoiceRecording>,
    pub pending: BTreeSet<PendingOp>,
    /// The avatar of each signed-in account that has one, as the server confirmed it.
    pub account_avatars: BTreeMap<AccountId, crate::MediaRef>,
    /// Error of the last finished non-auth operation, per operation, so a
    /// dialog shows only the error of its own submit.
    pub errors: BTreeMap<PendingOp, Message>,
    /// Create commands in flight that nothing was selected since: each new
    /// room gets opened when it is made. A select by the user clears this.
    pub select_after_create: u32,
    /// The first problem core found with the last `CreateRoom`, shown next to its field. A
    /// valid `CreateRoom` clears it.
    pub room_problem: Option<RoomProblem>,
    /// Rooms that were just created while `select_after_create` was set. The
    /// caller opens them with `SelectRoom`, which does not count as a click.
    pub created_unopened: Vec<RoomId>,
    /// The rooms of `created_unopened` that are spaces. The caller opens those with
    /// `SelectSpace`, the others with `SelectRoom`.
    pub created_spaces: Vec<RoomId>,
    /// Invites with an answer in flight or refused, by room.
    pub answering: BTreeMap<RoomId, InviteAnswer>,
    /// Verification, cross-signing, recovery, sessions and identity warnings.
    pub trust: TrustState,
    /// The active account's extensions, sorted by name.
    pub extensions: Vec<ExtensionInfo>,
    /// Panels of running extensions, in the order they were first set.
    pub panels: Vec<Panel>,
    /// Every room with a running call, from room state.
    pub calls: Vec<RoomCall>,
    /// The call the user is in.
    pub active_call: Option<ActiveCall>,
    pub audio: AudioSettings,
    pub video: VideoSettings,
    /// "Send read receipts", saved for the account. Off sends private receipts.
    pub send_read_receipts: bool,
    /// Whether `send_read_receipts` holds the account's saved choice. Until it does, core
    /// sends no receipt, so a user who turned public receipts off never leaks one.
    pub read_settings_loaded: bool,
    /// The open room's fully-read marker as it was when the room was opened. `None` inside
    /// the pair when the user has never read the room.
    pub fully_read: Option<(RoomId, Option<EventId>)>,
    /// The newest event the user's read receipt was sent for, per the open room.
    pub read_up_to: Option<(RoomId, EventId)>,
    /// The screens and windows gacast's own picker offers, while that picker is open. The
    /// choice comes back as `StartScreenShare(Some(id))`, and `StopScreenShare` closes the
    /// picker.
    pub screen_sources: Option<Vec<ScreenSource>>,
    /// Why a camera view is open, if one is. The app runs the camera and the scanner, and the
    /// UI shows the picture.
    pub qr_scan: Option<QrPurpose>,
    /// The camera preview of Profile, Audio, video and calls is on. The user turns it on, and
    /// it ends when Profile closes.
    pub camera_preview: bool,
    /// The microphone test of Settings, Audio and calls runs: the app opens the microphone
    /// through the call's processing, and the page shows its level. The user turns it on,
    /// and it ends when the page closes.
    pub mic_test: bool,
    /// The echo profiles of the account and the echo setup of Settings, Audio and calls.
    pub echo: crate::EchoSetup,
    /// The active account's "Call server", used when its homeserver advertises none.
    pub call_server: Option<String>,
    /// Whether the active account's homeserver advertises a call server. `None` until the app
    /// has asked.
    pub call_advertised: Option<bool>,
    /// Rooms where the last join was refused for lack of power. The Join button says so.
    pub call_denied: std::collections::BTreeSet<RoomId>,
    /// The favourite or low priority tag of each room that has one (`m.tag`).
    pub room_tags: BTreeMap<RoomId, crate::RoomTag>,
    /// The notification mode of each room that has its own; the others follow the default.
    pub room_modes: BTreeMap<RoomId, crate::NotificationMode>,
    /// The account's push settings. `None` until the adapter has read them.
    pub push_rules: Option<crate::PushRules>,
    /// The upgrade links of each room that has one: the room that replaced it, the room it
    /// replaced. Kept apart from `rooms`, so a replaced room hidden from the list still opens.
    pub replacements: BTreeMap<RoomId, crate::Replacement>,
    /// The replaced rooms whose new room is being joined.
    pub successor_joins: BTreeSet<RoomId>,
    /// Why joining the new room failed, by replaced room.
    pub successor_errors: BTreeMap<RoomId, Message>,
    /// The app lock. Not account data: it survives sign-out and switching accounts.
    pub lock: LockState,
    /// The app-wide storage passphrase. Not account data either.
    pub storage: StorageState,
    /// The setup wizard while it shows. Per device, not account data: it survives sign-out and
    /// switching accounts.
    pub setup: Option<Setup>,
    /// Updates of gacast itself. Per device, not account data: it survives sign-out and
    /// switching accounts.
    pub update: crate::update::UpdateState,
    /// Notices of every account, newest first. The home page shows the active account's.
    pub notices: Vec<Notice>,
    /// The last notice id handed out.
    pub(crate) notice_seq: NoticeId,
    /// The flow the user cancelled or declined themselves, which needs no notice when it ends.
    pub(crate) cancelled_by_us: Option<String>,
    /// The panel was closed while its request was still on its way: the flow that arrives
    /// next is cancelled.
    pub(crate) cancel_on_arrival: bool,
    /// The user whose panel a pending verification request was started from. A request that
    /// fails brings that panel back, so its error shows where the user pressed Verify.
    pub(crate) verify_from: Option<UserId>,
    /// Notices the user has read, per account, as they were when read. A notice derived again
    /// from unchanged state (a room left and entered again, an account switched away and back)
    /// comes back read.
    pub(crate) read_notices: Vec<(AccountId, NoticeKind)>,
    /// What the docked panel on the right shows, if it is open. The panel never covers the
    /// window: the rail, the room list and the timeline stay usable beside it.
    pub side_panel: Option<SidePanel>,
    /// What this session knows about other users' identities, for the senders and members of
    /// the open room and the user of an open user panel.
    pub identities: BTreeMap<UserId, Identity>,
    /// The members of one room, listed when the member list opens.
    pub members: Option<(RoomId, Vec<Member>)>,
    /// The requests to join one room, listed while the room is open.
    pub knock_requests: Option<KnockRequests>,
    /// The Ask to join preview of a knock room, while it is open.
    pub knock: Option<KnockDialog>,
    /// The rooms this session knocked on that have not answered yet.
    pub knocked: BTreeSet<RoomId>,
    /// The users whose identity changed, per joined encrypted room. Every room counts, not
    /// only the open one.
    pub violations: BTreeMap<RoomId, RoomViolations>,
    /// The password change of the active account.
    pub password: PasswordStep,
    /// The data download of the active account.
    pub export: DataExport,
    /// The room key export and import dialog of the active account.
    pub keys: crate::keys::KeyTransfer,
    /// The deactivation of the active account.
    pub deactivate: DeactivateStep,
    /// The emails and phone numbers of the active account.
    pub threepids: ThreePids,
}

/// What the docked side panel holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidePanel {
    /// The verification flow of `trust.verification`. Open while a request is on its way too.
    Verification,
    /// One user: identity, devices and actions.
    User(UserId),
    /// The members of the open room.
    Members,
    /// The thread of the open room that starts at `root`: its messages and its composer.
    Thread { root: EventId },
    /// The threads of the open room.
    Threads,
    /// The search in the open room: the field, the hits and the note of an encrypted room.
    Search,
}

/// A thread of the open room, as its own timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenThread {
    pub room: RoomId,
    pub root: EventId,
    /// The thread's messages, the root first, oldest to newest.
    pub items: Vec<TimelineItem>,
    /// The newest reply a threaded receipt was sent for.
    pub read_up_to: Option<EventId>,
}

/// The state of Accept or Decline on one invite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteAnswer {
    /// True for Accept, false for Decline.
    pub accept: bool,
    /// Why the server refused. `None` while the answer is in flight.
    pub error: Option<Message>,
}

impl AppState {
    /// How loud the user hears `audio` of `user` in calls.
    #[must_use]
    pub fn call_volume(&self, user: &UserId, audio: CallAudio) -> Volume {
        self.call_volumes
            .get(&(user.clone(), audio))
            .copied()
            .unwrap_or_default()
    }

    /// The user may end the poll `item` of the open room `room`: they started it or may
    /// redact, and it is still open.
    #[must_use]
    pub fn can_end_poll(&self, room: &RoomId, item: &TimelineItem) -> bool {
        can_end_poll(self, room, item)
    }

    /// Whether `event` is among the open room's pinned messages.
    #[must_use]
    pub fn is_pinned(&self, event: &EventId) -> bool {
        self.pins
            .as_ref()
            .is_some_and(|p| p.list.iter().any(|m| m.event == *event))
    }

    /// The id of the newest login or link flow that was started, running or over. It never
    /// goes down, so a caller that must see "a newer flow began" can compare it even when the
    /// flow already failed and `link_flow` is empty again.
    pub fn last_flow(&self) -> u64 {
        self.flow_seq
    }

    pub fn error_of(&self, op: PendingOp) -> Option<&Message> {
        self.errors.get(&op)
    }

    /// Whether a call has our microphone open: it is starting, up or reconnecting.
    pub fn call_holds_mic(&self) -> bool {
        self.active_call
            .as_ref()
            .is_some_and(|c| !matches!(c.state, CallPhase::Failed(..)))
    }

    /// How the active account signed in.
    fn sign_in(&self) -> Option<SignIn> {
        let active = self.active_account.as_ref()?;
        self.accounts
            .iter()
            .find(|a| a.id == *active)
            .map(|a| a.sign_in)
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            accounts: Vec::new(),
            active_account: None,
            auth: AuthState::SignedOut {
                pending: false,
                error: None,
            },
            login_methods: None,
            login_flow: None,
            login_server: None,
            link_flow: None,
            link_device: None,
            flow_seq: 0,
            sync: SyncState::Idle,
            sync_mode: None,
            qr_login_offered: false,
            server_knock: false,
            server_restricted: true,
            forwards: Vec::new(),
            spaces: Vec::new(),
            top_spaces: Vec::new(),
            sub_spaces: Vec::new(),
            rail: crate::RailSettings::default(),
            peer_verification: false,
            peer_verification_loaded: false,
            room_changes: false,
            pinned_spaces: std::collections::BTreeSet::new(),
            pinned_spaces_loaded: false,
            pin_edits: Vec::new(),
            server_space: None,
            rooms: Vec::new(),
            dm_unread: 0,
            selection: Selection::Dms,
            space_context: None,
            homeserver_context: false,
            last_dm: None,
            timeline: None,
            thread: None,
            threads: None,
            threads_paging: crate::model::ThreadsPaging::default(),
            history: crate::model::HistoryPaging::default(),
            typing: BTreeMap::new(),
            send_typing: true,
            presence: BTreeMap::new(),
            presence_supported: false,
            own_presence: crate::presence::PresenceKind::Online,
            link_previews: false,
            room_groups: crate::RoomGroups::default(),
            call_volumes: BTreeMap::new(),
            notifications: crate::NotifySettings::default(),
            call_alerts: BTreeSet::new(),
            previews: BTreeMap::new(),
            header: None,
            explore: ExploreState::default(),
            hierarchy: HierarchyState::default(),
            item_ops: BTreeMap::new(),
            edit_history: None,
            poll_dialog: None,
            power_levels: None,
            pins: None,
            forward: None,
            location: None,
            moderation: None,
            moderation_dialog: None,
            report: None,
            leave: None,
            invite: None,
            room_rights: None,
            room_settings: None,
            space_children: None,
            ignored_users: Vec::new(),
            ignore_dialog: None,
            jump: None,
            media: BTreeMap::new(),
            avatars: BTreeMap::new(),
            saves: BTreeMap::new(),
            playback: crate::playback::Playback::default(),
            recording: None,
            pending: BTreeSet::new(),
            account_avatars: BTreeMap::new(),
            errors: BTreeMap::new(),
            answering: BTreeMap::new(),
            select_after_create: 0,
            room_problem: None,
            created_unopened: Vec::new(),
            created_spaces: Vec::new(),
            trust: TrustState::default(),
            extensions: Vec::new(),
            panels: Vec::new(),
            calls: Vec::new(),
            active_call: None,
            audio: AudioSettings::default(),
            video: VideoSettings::default(),
            send_read_receipts: true,
            read_settings_loaded: false,
            fully_read: None,
            read_up_to: None,
            screen_sources: None,
            qr_scan: None,
            camera_preview: false,
            mic_test: false,
            echo: crate::EchoSetup::default(),
            call_server: None,
            call_advertised: None,
            call_denied: std::collections::BTreeSet::new(),
            room_tags: BTreeMap::new(),
            room_modes: BTreeMap::new(),
            push_rules: None,
            replacements: BTreeMap::new(),
            successor_joins: BTreeSet::new(),
            successor_errors: BTreeMap::new(),
            lock: LockState::default(),
            storage: StorageState::default(),
            setup: None,
            update: crate::update::UpdateState::default(),
            notices: Vec::new(),
            notice_seq: 0,
            cancelled_by_us: None,
            cancel_on_arrival: false,
            verify_from: None,
            read_notices: Vec::new(),
            side_panel: None,
            room_search: None,
            identities: BTreeMap::new(),
            members: None,
            knock_requests: None,
            knock: None,
            knocked: BTreeSet::new(),
            violations: BTreeMap::new(),
            password: PasswordStep::default(),
            export: DataExport::default(),
            keys: crate::keys::KeyTransfer::default(),
            deactivate: DeactivateStep::default(),
            threepids: ThreePids::default(),
        }
    }
}

/// UI to adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Login {
        homeserver: String,
        username: String,
        password: String,
    },
    /// Creates an account and signs in to it. `token` is an invite code
    /// (`m.login.registration_token`), `email` an address the server confirms, and
    /// `accept_terms` says the user accepted the server's policies. The adapter runs the
    /// flow of the server's that these fit, and answers like a browser flow: `SignupStep`
    /// and `LoginBrowserUrl` on the way, `LoginFailed` or `SignedIn` at the end.
    Register {
        homeserver: String,
        username: String,
        password: String,
        token: Option<String>,
        email: Option<String>,
        accept_terms: bool,
        /// Names the flow. Core fills it in; the UI passes 0.
        flow: u64,
    },
    /// Opens the registration form of the server whose methods are shown.
    OpenSignup,
    /// Step 1 of signing in: asks `server` how it signs people in. Answers
    /// with `ServerDiscovered` or `DiscoveryFailed`.
    DiscoverServer {
        server: String,
    },
    /// Signs in through the server's authorization server in the browser.
    /// `register` asks it to create an account (`prompt=create`).
    LoginOAuth {
        server: String,
        register: bool,
        /// Names the flow. Core fills it in; the UI passes 0.
        flow: u64,
    },
    /// Signs in through an identity provider in the browser.
    LoginSso {
        server: String,
        provider: Option<String>,
        /// Names the flow. Core fills it in; the UI passes 0.
        flow: u64,
    },
    /// Signs in with a code typed on another device.
    LoginDeviceGrant {
        server: String,
        /// Names the flow. Core fills it in; the UI passes 0.
        flow: u64,
    },
    /// Signs in by showing a QR code for a signed-in device to scan.
    LoginQr {
        server: String,
        /// Names the flow. Core fills it in; the UI passes 0.
        flow: u64,
    },
    /// Signs in by scanning the QR code a signed-in device shows. `data` is
    /// the scanned payload.
    LoginQrScanned {
        server: String,
        flow: u64,
        data: Vec<u8>,
    },
    /// The two-digit check code the user read off the other device, for a QR
    /// sign-in or a device link that shows its own code.
    SubmitCheckCode {
        /// Names the flow that asked for the code. Core fills it in from the
        /// open QR sign-in or device link; the UI passes 0.
        flow: u64,
        code: u8,
    },
    /// Shows a QR code that lets a new device sign in as this account.
    LinkDevice {
        /// Names the flow. Core fills it in; the UI passes 0.
        flow: u64,
    },
    /// Scans the QR code a new device shows. `data` is the scanned payload.
    LinkDeviceScanned {
        flow: u64,
        data: Vec<u8>,
    },
    /// Stops linking a device, or closes its result.
    CancelLinkDevice,
    /// Stops the browser or device flow and goes back to the choice. In the
    /// choice itself it goes back to the server field.
    CancelLogin,
    /// Asks the server again whether it offers Ask to join and Space members. The New room
    /// dialog sends it when it opens, so a request that failed at sign-in is not final.
    AskRoomOffers,
    Join {
        address: String,
    },
    /// Opens Browse rooms for `space`. Inside Browse rooms of a space, a sub-space it lists
    /// is browsed into; anything else starts over at `space`. Core asks the adapter for the
    /// first page with [`Command::HierarchyPage`].
    BrowseSpace {
        space: RoomId,
        name: String,
    },
    /// Goes back to the space Browse rooms came from. Nothing goes to the adapter but the
    /// first page of that space.
    HierarchyBack,
    /// Asks for the next page of the browsed space. Dropped when there is none or a page is
    /// already on its way.
    HierarchyMore,
    /// Asks again for the first page of the browsed space after it failed. Dropped when it
    /// did not fail.
    HierarchyRetry,
    /// Reads a page of `space`'s `/hierarchy`, one level deep, from the token `from`. The
    /// adapter answers with `Event::HierarchyPage` and `Event::OpFinished` for
    /// `PendingOp::Hierarchy`.
    HierarchyPage {
        space: RoomId,
        from: Option<String>,
    },
    /// Joins `room`, a child of the browsed space, through the servers `via`. The adapter
    /// answers with `Event::SpaceChildJoined`. Unlike `Join`, the other rows stay usable.
    JoinSpaceChild {
        room: RoomId,
        via: Vec<String>,
    },
    /// Markdown is allowed in `body`.
    SendText {
        room: RoomId,
        body: String,
    },
    /// `body` is sent as is, with no formatted body. Extensions send this way, to any joined
    /// room, so it needs no open timeline.
    SendPlainText {
        room: RoomId,
        body: String,
    },
    RetrySend {
        room: RoomId,
        item: TimelineId,
    },
    /// A keystroke in the composer of `room`; `empty` when the composer is empty after it.
    /// The adapter throttles these into typing notices. Dropped when the setting is off.
    ComposerTyping {
        room: RoomId,
        empty: bool,
    },
    /// The user stopped typing: a send. The adapter sends `typing=false` if it sent `true`.
    StopTyping,
    /// Turns the "Send typing notifications" setting on or off. The app stores it.
    SetSendTyping(bool),
    /// The user chose online, away or offline. The app stores it and the adapter sends it.
    SetPresence(crate::presence::PresenceKind),
    /// The app went away by itself (`true`: locked or idle) or came back. The adapter sends
    /// away while the user's choice is online.
    AutoAway(bool),
    /// The users whose presence the user can see now, as [`crate::watched`] lists them. The
    /// app sends it when the list changes. Under sliding sync the adapter asks the server
    /// about these users only.
    WatchPresence(Vec<UserId>),
    /// Turns the "Show link previews" setting on or off. The app stores it.
    SetLinkPreviews(bool),
    /// Sets the order of the room list's groups and which of them are folded. The app stores
    /// it.
    SetRoomGroups(crate::RoomGroups),
    /// Sets whether the sidebar lists sub-spaces and empty servers. The app stores it.
    SetRailSettings(crate::RailSettings),
    /// Turns verification with other people on or off. The app stores it.
    SetPeerVerification(bool),
    /// Shows or hides the room changes the app has no words for. The app stores it.
    SetRoomChanges(bool),
    /// Turns OS notifications on or off. The app stores it; the adapter gets nothing.
    SetNotifications(bool),
    /// Turns "Show message content" in OS notifications on or off. The app stores it.
    SetNotificationContent(bool),
    /// Turns "Call notifications" (the ring and the OS notification of a call someone else
    /// starts) on or off. The app stores it.
    SetCallNotifications(bool),
    /// Asks the homeserver for a preview of `url`, a link in a message of the open room.
    /// Core drops it when the setting is off or the room is encrypted. The answer is
    /// [`Event::PreviewLoaded`].
    LoadPreview {
        room: RoomId,
        url: String,
    },
    /// Drops the own message `item` that was not sent, so it leaves the timeline and is never
    /// sent.
    DiscardSend {
        room: RoomId,
        item: TimelineId,
    },
    /// Sends `body` (Markdown allowed) as an answer to the message `to` of the open room.
    SendReply {
        room: RoomId,
        to: EventId,
        body: String,
    },
    /// Sends `body` (Markdown allowed) with pills to the open room, as an answer to `reply_to`
    /// when it is set. Each mention is a byte range of `body` that names its target. Core
    /// drops an `@room` pill unless the user may notify the room. With `spoiler` the whole
    /// message goes as one spoiler (`<span data-mx-spoiler>`), which hides it until clicked.
    SendMentions {
        room: RoomId,
        body: String,
        mentions: Vec<crate::Mention>,
        reply_to: Option<EventId>,
        spoiler: bool,
    },
    /// Loads the members of the open room `room` for the composer's `@` suggestions, without
    /// opening the member panel. The adapter answers with `Event::MembersChanged`.
    ListMembers {
        room: RoomId,
    },
    /// Opens the Ask to join preview of `room`, a directory room whose join rule is `knock`.
    /// Core drops it for any other room. Nothing goes to the adapter.
    OpenKnock {
        room: PublicRoom,
    },
    /// Closes the Ask to join preview. A knock already on its way still goes.
    CloseKnock,
    /// Knocks on the room of the open Ask to join preview at `address` (its alias or id),
    /// with `reason` if given. Core drops it unless the preview is open for `room`. The
    /// answer is [`Event::Knocked`].
    Knock {
        room: RoomId,
        address: String,
        reason: Option<String>,
    },
    /// Approves the request to join of `user` in the open room `room` by inviting them. Core
    /// drops it unless the user may invite and `user` knocked. The adapter answers with
    /// `Event::OpFinished` for [`PendingOp::AnswerKnock`]; the list follows the sync.
    ApproveKnock {
        room: RoomId,
        user: UserId,
    },
    /// Denies the request to join of `user` in the open room `room` by kicking them, with
    /// `reason` if given. Core drops it unless the user may kick and `user` knocked. The
    /// adapter answers with `Event::OpFinished` for [`PendingOp::AnswerKnock`].
    DenyKnock {
        room: RoomId,
        user: UserId,
        reason: Option<String>,
    },
    /// Sends the user's read receipt for the newest message of the open room `room` and moves
    /// its fully-read marker there. The UI sends it while the window is focused and the
    /// bottom of the timeline shows; core fills `up_to` and `private` and drops a repeat.
    MarkRead {
        room: RoomId,
        up_to: Option<EventId>,
        private: bool,
    },
    /// Marks the rooms of `space` as read: the joined rooms right under it that have
    /// something unread or are marked as unread. The UI sends it without rooms; core fills
    /// `rooms` and `private` and drops it when nothing is unread. The adapter sends a receipt
    /// for the newest event of each room and clears its `m.marked_unread`.
    MarkSpaceRead {
        space: RoomId,
        rooms: Vec<RoomId>,
        private: bool,
    },
    /// Sets or clears the room's `m.marked_unread` flag.
    SetMarkedUnread {
        room: RoomId,
        unread: bool,
    },
    /// "Send read receipts", saved for the account. Off sends `m.read.private` instead.
    SetSendReadReceipts(bool),
    /// Sets the room's tag: favourite, low priority, or neither. Setting one removes the
    /// other. The list moves the room once the adapter reports the tag back.
    SetRoomTag {
        room: RoomId,
        tag: Option<crate::RoomTag>,
    },
    /// Joins the room that replaced `room`, through servers that can help. The adapter
    /// answers with `Event::SuccessorJoined`. Dropped when `room` was not replaced or the
    /// join is already on its way.
    JoinSuccessor {
        room: RoomId,
    },
    /// Sets the room's own notification mode, or `None` to follow the account default.
    SetRoomNotificationMode {
        room: RoomId,
        mode: Option<crate::NotificationMode>,
    },
    /// Sets the account default for direct messages (`dm`) or for group rooms.
    SetDefaultNotificationMode {
        dm: bool,
        mode: crate::NotificationMode,
    },
    /// Adds a keyword that notifies.
    AddKeyword(String),
    /// Removes a keyword.
    RemoveKeyword(String),
    /// Turns notifications for `@room` mentions on or off.
    SetRoomMentionNotify(bool),
    /// Adds the user's reaction `key` to the message `item`, or takes it back when the user
    /// already reacted with it. The timeline shows the change at once.
    ToggleReaction {
        room: RoomId,
        item: TimelineId,
        key: String,
    },
    /// Replaces the text of the user's own message `item` with `body` (Markdown allowed).
    EditMessage {
        room: RoomId,
        item: TimelineId,
        body: String,
    },
    /// Opens the dialog with every version of the edited message `item`, whose event is
    /// `event`. The versions load from the server's `/relations` in the background. The answer
    /// is [`Event::EditHistoryLoaded`], and `edit_history` shows `Loading` until then.
    OpenEditHistory {
        room: RoomId,
        item: TimelineId,
        event: EventId,
    },
    /// Closes the edit history dialog. Nothing goes to the adapter.
    CloseEditHistory,
    /// Opens the Forward dialog for the message `item` of the open room. Only a message the
    /// server has, with words, a file or a picture, can be forwarded. Nothing goes to the
    /// adapter.
    OpenForward {
        room: RoomId,
        item: TimelineId,
    },
    /// Closes the Forward dialog. Nothing goes to the adapter.
    CloseForward,
    /// Opens the Kick, Ban or Unban dialog for the member `user` of the open room. Core drops
    /// it unless the power levels allow `action` against them. Nothing goes to the adapter.
    OpenModeration {
        room: RoomId,
        user: UserId,
        action: ModerationAction,
    },
    /// Closes the moderation dialog. Nothing goes to the adapter.
    CloseModeration,
    /// Kicks, bans or unbans `user` in the open room with an optional `reason` (empty for
    /// none). Core drops it unless the dialog is open for them. The answer is
    /// [`Event::Moderated`].
    Moderate {
        room: RoomId,
        user: UserId,
        action: ModerationAction,
        reason: String,
    },
    /// Opens the "Add existing rooms" picker of the joined top-level `space`. Core drops it
    /// unless the user may send `m.space.child` there. Nothing goes to the adapter.
    OpenAddToSpace {
        space: RoomId,
    },
    /// Sets the filter of the open picker. Nothing goes to the adapter.
    SetAddToSpaceFilter(String),
    /// Ticks or unticks `room` in the open picker. Nothing goes to the adapter.
    ToggleAddToSpace {
        room: RoomId,
    },
    /// Opens the "Remove from space" confirm for `room` in `space`. Core drops it unless the
    /// room is in the space and the user may send `m.space.child` there. Nothing goes to
    /// the adapter.
    OpenRemoveFromSpace {
        space: RoomId,
        room: RoomId,
    },
    /// Closes the picker or the remove confirm. Nothing goes to the adapter.
    CloseSpaceChildren,
    /// Adds `rooms` to `space`: `m.space.child` in the space and, where allowed,
    /// `m.space.parent` in each room. Core fills `rooms` from the ticked rooms of the open
    /// picker. The answer is [`Event::SpaceChildrenChanged`].
    AddToSpace {
        space: RoomId,
        rooms: Vec<RoomId>,
    },
    /// Removes `room` from `space`: empties its `m.space.child` and, where allowed, the
    /// room's `m.space.parent`. Core drops it unless the confirm is open for it. The answer
    /// is [`Event::SpaceChildrenChanged`].
    RemoveFromSpace {
        space: RoomId,
        room: RoomId,
    },
    /// Opens the Report dialog for a message of the open room or for the room itself.
    /// Nothing goes to the adapter.
    OpenReport {
        room: RoomId,
        target: ReportTarget,
    },
    /// Closes the Report dialog. Nothing goes to the adapter.
    CloseReport,
    /// Reports the target of the open Report dialog to the homeserver's admins with `reason`
    /// (may be empty). The answer is [`Event::Reported`].
    Report {
        room: RoomId,
        target: ReportTarget,
        reason: String,
    },
    /// Opens the dialog that asks before ignoring (`ignore`) or unignoring `user`. Core drops
    /// it for the user's own account and when the list already says so. Nothing goes to the
    /// adapter.
    OpenIgnore {
        user: UserId,
        ignore: bool,
    },
    /// Closes the Ignore dialog. Nothing goes to the adapter.
    CloseIgnore,
    /// Adds `user` to `m.ignored_user_list` (`ignore`) or takes them off it. Core drops it
    /// unless the dialog is open for it. The answer is [`Event::IgnoreSet`], and the new list
    /// comes as [`Event::IgnoredUsersChanged`].
    SetIgnored {
        user: UserId,
        ignore: bool,
    },
    /// Opens the Send location dialog for the open room. Nothing goes to the adapter.
    OpenLocation {
        room: RoomId,
    },
    /// Closes the Send location dialog. Nothing goes to the adapter.
    CloseLocation,
    /// Sends the place `geo_uri` as `m.location` to the open room, with `description` as its
    /// body (the URI when it is empty). Core drops it unless the dialog is open for the room
    /// and the URI is a valid `geo:` URI. The answer is [`Event::LocationSent`].
    SendLocation {
        room: RoomId,
        description: String,
        geo_uri: String,
    },
    /// Sends a copy of the message `item` of the open room `room` to the joined room `to`:
    /// the same words, or the same file with its `mxc` URI and encryption info, uploaded
    /// once. The answer is [`Event::Forwarded`].
    ForwardMessage {
        room: RoomId,
        item: TimelineId,
        to: RoomId,
    },
    /// Adds `event` to the open room's `m.room.pinned_events`, where the power levels allow.
    /// The pinned list comes back as [`Event::PinsChanged`].
    PinMessage {
        room: RoomId,
        event: EventId,
    },
    /// Takes `event` out of the open room's `m.room.pinned_events`.
    UnpinMessage {
        room: RoomId,
        event: EventId,
    },
    /// Opens the settings dialog of `room`: the open room, or a joined space. The open room's
    /// watcher has reported its settings as [`Event::RoomSettingsChanged`], so nothing goes to
    /// the adapter then. For a space, or when core holds no settings of the room, the command
    /// goes on and the adapter reports the settings of `room` until the dialog closes.
    OpenRoomSettings {
        room: RoomId,
    },
    /// Closes the room settings dialog. Changes on their way still go. It goes on to the
    /// adapter after a space's dialog, so it stops reporting the space's settings.
    CloseRoomSettings,
    /// Shows (`true`) or hides the warning before encryption is turned on. Local.
    AskRoomEncryption {
        ask: bool,
    },
    /// Opens the system's file dialog for a new picture of `room`. The app answers with
    /// `ChangeRoomSetting` and the chosen file.
    PickRoomAvatar {
        room: RoomId,
        title: String,
    },
    /// Changes one setting of `room`, where the user's power level allows it. The answer is
    /// [`Event::RoomSettingSaved`]; the new state comes back as [`Event::RoomSettingsChanged`].
    ChangeRoomSetting {
        room: RoomId,
        change: SettingChange,
    },
    /// Scrolls the open room to `event`, a pin's or a search hit's jump target. The UI
    /// scrolls by itself to a loaded message, and core drops the command then; otherwise it
    /// asks the adapter to load older messages until `event` is among them. The answer is
    /// [`Event::JumpLoaded`], and [`Change::JumpTo`] says when the message is there.
    JumpToEvent {
        room: RoomId,
        event: EventId,
    },
    /// Deletes the user's own message `item` for everyone (a redaction).
    DeleteMessage {
        room: RoomId,
        item: TimelineId,
    },
    /// Opens the create-poll dialog for the open room `room`. Nothing goes to the adapter.
    OpenPollDialog {
        room: RoomId,
    },
    /// Closes the create-poll dialog. Nothing goes to the adapter.
    ClosePollDialog,
    /// Opens the power levels editor of `room`, for `member` or for the room alone. The
    /// adapter reads the levels; the answer is [`Event::PowerLevelsLoaded`].
    OpenPowerLevels {
        room: RoomId,
        member: Option<UserId>,
    },
    /// Closes the power levels editor. Nothing goes to the adapter.
    ClosePowerLevels,
    /// Saves the editor's form. Core checks it: a problem or a warning to confirm stays in
    /// the dialog. With `confirmed` a warning no longer stops it. What goes to the adapter is
    /// [`Command::SetPowerLevels`].
    SavePowerLevels {
        room: RoomId,
        draft: crate::PowerDraft,
        confirmed: bool,
    },
    /// Takes back the warning of the editor, to edit again. Nothing goes to the adapter.
    DismissPowerWarning,
    /// Writes `change` over the room's current power levels, as one `m.room.power_levels`
    /// event. Core makes it from [`Command::SavePowerLevels`]; the UI does not send it. The
    /// answer is [`Event::PowerLevelsSaved`].
    SetPowerLevels {
        room: RoomId,
        change: crate::PowerChange,
    },
    /// Sends a new poll (MSC3381, unstable `org.matrix.msc3381.poll.start`) to the open room
    /// `room`. Core checks it first: a question and 2 to 20 answers with words. A problem
    /// stays in the dialog and nothing goes out. The answer is [`Event::PollCreated`].
    CreatePoll {
        room: RoomId,
        poll: crate::NewPoll,
    },
    /// Votes for `answer` on the open poll `item`, replacing the user's earlier vote. The
    /// poll is in the open room's timeline or in its open thread. The answer is
    /// [`Event::ItemOpFinished`] with [`ItemOpKind::Vote`].
    VotePoll {
        room: RoomId,
        item: TimelineId,
        answer: String,
    },
    /// Ends the open poll `item`, in the open room's timeline or in its open thread. Only its
    /// creator or a user with redact power may. The answer is [`Event::ItemOpFinished`] with
    /// [`ItemOpKind::EndPoll`].
    EndPoll {
        room: RoomId,
        item: TimelineId,
    },
    /// Drops the error of a failed edit, delete or reaction on `item`.
    DismissItemError {
        item: TimelineId,
    },
    /// Opens the system's open-file dialog and sends the file the user picks to `room`.
    /// `title` is the dialog's title in the window's language. The app turns the choice into
    /// [`Command::SendFile`], and sends nothing when the user closes the dialog.
    AttachFile {
        room: RoomId,
        title: String,
        /// The root of the open thread the file goes into; `None` for the room.
        thread: Option<EventId>,
        /// Passed on to [`Command::SendFile`].
        spoiler: bool,
    },
    /// Sends the file at `path` to the open room: a picture as `m.image`, anything else as
    /// `m.file`. Encrypted rooms get encrypted media. With `thread` it goes into that open
    /// thread of the room, with the `m.thread` relation. With `spoiler` a picture or a video
    /// carries the MSC4193 spoiler flag, so clients hide it until clicked; other files have
    /// no spoiler and go as they are.
    SendFile {
        room: RoomId,
        path: std::path::PathBuf,
        thread: Option<EventId>,
        spoiler: bool,
    },
    /// Sends a picture pasted from the clipboard to the open room: `rgba` holds `width *
    /// height` pixels, row by row. The adapter makes a PNG named `name` of it off the UI
    /// thread and sends it as `m.image`, as [`Command::SendFile`] sends a picture file, with
    /// `thread` and `spoiler` the same way.
    SendPicture {
        room: RoomId,
        name: String,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        thread: Option<EventId>,
        spoiler: bool,
    },
    /// Fetches the pixels of a picture of the open room. The answer is
    /// [`Event::MediaLoaded`], and `media` shows `Loading` until then.
    LoadMedia {
        room: RoomId,
        media: MediaId,
    },
    /// Fetches the thumbnail of the picture of a person or a room. The answer is
    /// [`Event::AvatarLoaded`], and `avatars` shows `Loading` until then.
    LoadAvatar {
        mxc: String,
    },
    /// Writes the attachment of the message `item` to the Downloads folder. The answer is
    /// [`Event::AttachmentSaved`].
    SaveAttachment {
        room: RoomId,
        item: TimelineId,
    },
    /// Plays the audio clip or the video of the message `item` of the open room, or resumes
    /// it when it is the paused one. Any other clip stops. Core answers with
    /// [`Command::StartAudio`] or [`Command::StartVideo`] for the app's player.
    PlayAudio {
        room: RoomId,
        item: TimelineId,
    },
    /// Holds the clip that plays where it is. Run by the app's player.
    PauseAudio,
    /// Moves the clip of `item` to `position_ms`. Run by the app's player.
    SeekAudio {
        item: TimelineId,
        position_ms: u64,
    },
    /// Stops the clip that plays. Run by the app's player. Core also queues it when another
    /// room opens.
    StopAudio,
    /// Mutes or unmutes the sound of videos, at once for the one that plays. Run by the app's
    /// player. Voice messages and audio clips keep their sound.
    SetVideoMuted(bool),
    /// From core to the app: play `media` of `room` from `from_ms`. A player without the
    /// decoded clip asks the adapter with [`Command::LoadAudio`]. The app answers with
    /// [`Event::AudioStarted`], [`Event::AudioProgress`] and [`Event::AudioEnded`].
    StartAudio {
        room: RoomId,
        media: MediaId,
        from_ms: u64,
    },
    /// Downloads, decrypts and decodes the audio `media` of `room`. The answer is
    /// [`Event::AudioLoaded`].
    LoadAudio {
        room: RoomId,
        media: MediaId,
    },
    /// From core to the app: play the video `media` of `room` from `from_ms`. A player without
    /// the file asks the adapter with [`Command::LoadVideo`]. The app answers with the same
    /// events as for audio, and puts the picture where the UI reads it. Pause, seek and stop
    /// are the audio commands.
    StartVideo {
        room: RoomId,
        media: MediaId,
        from_ms: u64,
    },
    /// Downloads and decrypts the video `media` of `room`. The answer is
    /// [`Event::VideoLoaded`].
    LoadVideo {
        room: RoomId,
        media: MediaId,
    },
    /// Starts recording a voice message for the open room from the chosen microphone. Run by
    /// the app's recorder, which answers with [`Event::RecordingStarted`],
    /// [`Event::RecordingProgress`], [`Event::RecordingFull`] or [`Event::RecordingFailed`].
    StartRecording {
        room: RoomId,
        /// The root of the open thread the voice message goes into; `None` for the room.
        thread: Option<EventId>,
    },
    /// Throws the recording away. Core also queues it when another room opens.
    CancelRecording,
    /// Stops the recording and sends it. The app encodes it and answers with
    /// [`Command::SendVoice`].
    SendRecording,
    /// From the app: sends an encoded Ogg/Opus voice message to `room` as `m.audio` with the
    /// MSC3245 voice marker and the MSC1767 duration and waveform (0 to 1024).
    SendVoice {
        room: RoomId,
        ogg: Vec<u8>,
        duration_ms: u64,
        waveform: Vec<u16>,
        /// The root of the open thread it goes into, as `StartRecording` had it.
        thread: Option<EventId>,
    },
    CreateDm {
        user: UserId,
    },
    /// Makes a room or a space with the given options. Core checks them first and leaves the
    /// first problem in `room_problem`.
    CreateRoom(NewRoom),
    /// Joins an invited room.
    AcceptInvite {
        room: RoomId,
    },
    /// Turns an invite down.
    DeclineInvite {
        room: RoomId,
    },
    /// Opens the Leave question for the joined room or space `room`. Core sends `LoadRoomRights` on,
    /// so the question can warn.
    AskLeaveRoom {
        room: RoomId,
    },
    /// Closes the Leave question. A leave already on its way still goes.
    CloseLeaveRoom,
    /// Leaves the room of the Leave question, then forgets it. Answered by `RoomLeft`.
    LeaveRoom {
        room: RoomId,
    },
    /// Asks the adapter what the user may do in `room`. Answered by `RoomRightsChanged`.
    LoadRoomRights {
        room: RoomId,
    },
    /// Opens the Invite dialog of the open room or of a joined space, when the user may
    /// invite there.
    OpenInvite {
        room: RoomId,
    },
    CloseInvite,
    /// The user typed `term` in the Invite dialog. The adapter waits until the typing stops
    /// (`SearchDebounce`) and searches the user directory. Answered by `UsersFound`.
    SearchUsers {
        room: RoomId,
        term: String,
    },
    /// Shows the profile of `user`, one of the found people, before the invite goes.
    PickInvitee {
        room: RoomId,
        user: UserId,
    },
    /// Back from the profile to the search results.
    ClearInvitee,
    /// Invites the picked person. Answered by `InviteSent`.
    SendInvite {
        room: RoomId,
        user: UserId,
    },
    /// Asks every other verified session of this account to verify this one.
    RequestSelfVerification,
    /// Asks `user` to verify. Goes through a DM with them.
    RequestUserVerification {
        user: UserId,
    },
    /// Asks one other session of this account to verify.
    RequestDeviceVerification {
        device: String,
    },
    /// Accepts the incoming request.
    AcceptVerification,
    /// Starts emoji (SAS) verification once both sides are ready.
    StartSas,
    /// A QR code the camera read while verifying: the bytes it decodes to. A code that is not
    /// for this request ends in `OpFinished` for `PendingOp::ScanVerificationQr` with the
    /// reason.
    ScanVerificationQr(Vec<u8>),
    /// The other side scanned our code and shows a green check.
    ConfirmQrScanned,
    /// The other side did not show a green check. Cancels the verification.
    DenyQrScanned,
    /// Opens the camera to scan a QR code for `QrPurpose`. The scanned bytes come back as
    /// `ScanVerificationQr`, `LoginQrScanned` or `LinkDeviceScanned`, depending on the purpose.
    StartQrScan(QrPurpose),
    /// Closes the scanner's camera.
    StopQrScan,
    /// The emoji match.
    ConfirmSas,
    /// The emoji do not match. Cancels with `m.mismatched_sas`.
    MismatchSas,
    /// Declines or cancels the open flow.
    CancelVerification,
    /// Clears a finished flow (`Done` or `Cancelled`).
    DismissVerification,
    /// Closes the docked side panel. A verification flow that is still open is cancelled, a
    /// finished one is dismissed.
    CloseSidePanel,
    /// Opens the user panel of `user` in the side panel and loads their identity. A running
    /// verification keeps the panel.
    OpenUserPanel(UserId),
    /// Opens the member list of the open room in the side panel and loads the members.
    OpenMembers,
    /// Opens the thread that starts at `root` in the side panel. The adapter opens the SDK's
    /// thread-focused timeline and answers with `Event::ThreadTimelineChanged`. Any message
    /// the server has of the open room can start one. A running verification keeps the panel.
    OpenThread {
        room: RoomId,
        root: EventId,
    },
    /// Opens the thread list of the open room `room` in the side panel. The adapter answers
    /// with `Event::ThreadsChanged`. A running verification keeps the panel.
    OpenThreads {
        room: RoomId,
    },
    /// Loads the next page of the thread list of the open room `room`, or retries a page that
    /// failed. The adapter answers with `Event::ThreadsPaging` and, for new threads,
    /// `Event::ThreadsChanged`. Ignored while a page loads or once the end is in.
    LoadMoreThreads {
        room: RoomId,
    },
    /// Loads a page of messages older than the oldest the open room `room` shows, from the
    /// server when this device has none, or retries a page that failed. The adapter answers
    /// with `Event::HistoryPaging`; the messages come as `Event::TimelineChanged`. Ignored
    /// while a page loads or once the room's first event is in.
    LoadOlder {
        room: RoomId,
    },
    /// Opens the search of the open room `room` in the side panel. The last search of that
    /// room stays. A running verification keeps the panel.
    OpenRoomSearch {
        room: RoomId,
    },
    /// Searches the messages of the open room `room` for `term`. An unencrypted room asks the
    /// server's `/search`, from the page `from` names; an encrypted room looks only at the
    /// messages this device has loaded. The adapter answers with `Event::RoomSearchResults`
    /// and `Event::OpFinished` for `PendingOp::SearchRoom`. Core fills `from` itself for
    /// `SearchRoomMore`.
    SearchRoom {
        room: RoomId,
        term: String,
        from: Option<String>,
    },
    /// Asks for the next page of hits of the open room's search. Dropped when there is none
    /// or a page is already on its way.
    SearchRoomMore {
        room: RoomId,
    },
    /// Sends `body` (Markdown allowed) with pills into the open thread `root` of `room`. The
    /// adapter sends an `m.thread` relation with the in-reply-to fallback. Core drops it unless
    /// that thread is open, and drops an `@room` pill unless the user may notify the room.
    /// `spoiler` as in [`Command::SendMentions`].
    SendThreadReply {
        room: RoomId,
        root: EventId,
        body: String,
        mentions: Vec<crate::Mention>,
        spoiler: bool,
    },
    /// The open thread was seen to its end: sends a threaded receipt for its newest message
    /// (`up_to`, which core fills in). Core drops it when that receipt was already sent.
    MarkThreadRead {
        room: RoomId,
        root: EventId,
        up_to: Option<EventId>,
        private: bool,
    },
    /// The home page was opened: marks the active account's notices read. Local only.
    OpenNotices,
    /// Removes a notice that has no action. Local only.
    DismissNotice(NoticeId),
    /// Starts signing in another account: shows the sign-in screen while the active account
    /// stays loaded. `SwitchAccount` of the active account goes back. Local only.
    AddAccount,
    /// Signs out another session. The server asks for the password.
    SignOutSession {
        device: String,
        password: Zeroizing<String>,
    },
    SetupRecovery,
    EnterRecoveryKey {
        key: Zeroizing<String>,
    },
    /// Makes a new recovery key.
    ResetRecoveryKey,
    /// The recovery key dialog closed. Core drops the key. Local only.
    DismissRecoveryKey,
    /// Turns the dehydrated device (MSC3814) on or off. Turning it on needs
    /// the recovery key, which opens Secret Storage for the device's pickle
    /// key. Turning it off ignores `key`. Only with recovery set up.
    SetDehydration {
        enabled: bool,
        key: Zeroizing<String>,
    },
    /// Trusts the user's current identity (`pin`).
    PinIdentity {
        user: UserId,
    },
    /// Drops the verification of a user whose identity changed.
    WithdrawVerification {
        user: UserId,
    },
    /// Installs the extension in the folder `path`. Answers with `OpFinished`
    /// for `PendingOp::AddExtension` and `ExtensionsChanged`.
    AddExtension {
        path: String,
    },
    RemoveExtension {
        id: String,
    },
    EnableExtension {
        id: String,
    },
    DisableExtension {
        id: String,
    },
    /// Grants `capability`. A room-scoped capability needs `room`, any other must not have one.
    GrantCapability {
        id: String,
        capability: Capability,
        room: Option<RoomId>,
    },
    RevokeCapability {
        id: String,
        capability: Capability,
        room: Option<RoomId>,
    },
    /// Starts a stopped extension again.
    RestartExtension {
        id: String,
    },
    /// The user clicked the button `button` in the panel of extension `id`.
    PanelButton {
        id: String,
        button: String,
    },
    /// Joins the MatrixRTC call of `room`. Joining while in another call leaves that one.
    JoinCall {
        room: RoomId,
    },
    /// Leaves the call the user is in.
    LeaveCall,
    SetMuted(bool),
    SetDeafened(bool),
    /// How loud the user hears `audio` of `user` in the call they are in. Only this device
    /// plays it differently; nobody else learns of it. The percent is clamped.
    SetCallVolume {
        user: UserId,
        audio: CallAudio,
        volume: Volume,
    },
    SelectAudioInput(String),
    SelectAudioOutput(String),
    /// Noise suppression on our microphone, saved for the account.
    SetNoiseSuppression(bool),
    /// Echo cancellation on our microphone, saved for the account.
    SetEchoCancellation(bool),
    /// Gain control on our microphone, saved for the account.
    SetGainControl(bool),
    /// The voice gate on our microphone, saved for the account. Applies to the running call.
    /// Numbers out of range are clamped.
    SetVoiceGate(VoiceGate),
    /// The level of our microphone in percent, saved for the account. Applies to the running
    /// call and recording. Numbers out of range are clamped.
    SetInputLevel(u16),
    /// The level of our speakers in percent, saved for the account. Applies to the running
    /// call and clip. Numbers out of range are clamped.
    SetOutputLevel(u16),
    /// Where noise suppression runs, saved for the account. Applies to the running call.
    SetDenoiseDevice(DenoiseDevice),
    /// Turns our camera on or off in the call.
    SetCamera(bool),
    /// Shares a screen in the call. With `None`, the platform asks: either its own picker
    /// opens, or gacast's picker does (`screen_sources`) and the choice comes back here as
    /// `Some`.
    StartScreenShare(Option<ScreenSourceId>),
    /// Stops sharing, or closes gacast's source picker.
    StopScreenShare,
    /// Picks the camera called `name` (an entry of `video.cameras`).
    SelectCamera(String),
    /// Shows or hides the live camera preview of Profile.
    PreviewCamera(bool),
    /// Starts or stops the microphone test of Settings, Audio and calls.
    TestMicrophone(bool),
    /// Starts the echo setup for the microphone and speakers in use. Not during a call.
    StartEchoSetup,
    /// What core makes of [`Command::StartEchoSetup`] for the app: the devices by name, a
    /// default one named as the system's default is now. The profile is made for those
    /// names. `open_input` and `open_output` are the user's choices the app opens, `None`
    /// for the default.
    RunEchoSetup {
        input: String,
        output: String,
        open_input: Option<String>,
        open_output: Option<String>,
    },
    /// Stops the echo setup that runs. Its profile is not made.
    CancelEchoSetup,
    /// Forgets the echo profile of a microphone and speakers: echo cancellation runs as it
    /// does out of the box with them again.
    RemoveEchoProfile {
        input: String,
        output: String,
    },
    /// The "Call server" used when the homeserver advertises none. `None` clears it.
    SetCallServer(Option<String>),
    /// Locks the app at once (Ctrl+L, Lock now). Needs the lock to be on.
    Lock,
    /// Runs the platform check to unlock the app.
    Unlock,
    /// Unlocks with the lock passphrase.
    UnlockWithPassphrase(Zeroizing<String>),
    /// Turns the lock on or off and sets the idle time in minutes (0, 1, 5, 15 or 60).
    SetLock {
        enabled: bool,
        idle_minutes: u32,
    },
    /// Sets or changes the lock passphrase, or removes it with `None`.
    SetLockPassphrase(Option<Zeroizing<String>>),
    /// Sets the storage passphrase where the user skipped it. Needs no secret store in use.
    SetStoragePassphrase(Zeroizing<String>),
    /// Changes the storage passphrase: the current one, then the new one.
    ChangeStoragePassphrase {
        current: Zeroizing<String>,
        new: Zeroizing<String>,
    },
    /// Removes the storage passphrase, which asks for the current one. Storage goes back to the
    /// empty passphrase.
    RemoveStoragePassphrase {
        current: Zeroizing<String>,
    },
    /// Keeps the interface language on this device: `system`, `en` or `de`. Core holds
    /// nothing of it. The UI shows the language and the app stores the choice.
    SetLanguage(String),
    /// Looks for a newer release of gacast now (Check now). Refused while a check or an
    /// install runs, and in a build that does not look for releases.
    CheckForUpdates,
    /// Installs the release that was found. Only while one is available that the app
    /// installs itself. The app looks for the newest release again first.
    InstallUpdate,
    /// "Check for updates automatically". The app stores it on this device.
    SetUpdateCheck(bool),
    /// "Install updates automatically". The app stores it on this device.
    SetAutoUpdate(bool),
    /// Shows the setup wizard at `step`. The app sends it at start; Settings sends it with
    /// `again` to run the wizard again, which can be closed and stores nothing.
    StartSetup {
        step: SetupStep,
        again: bool,
    },
    /// Goes to the next setup step. Refused on Sign in without an account.
    SetupNext,
    /// Goes to the step before. Refused on Language.
    SetupBack,
    /// Skips the Sign in step without an account.
    SetupSignInLater,
    /// Ends the wizard on its last step. The app stores that it is done.
    FinishSetup,
    /// Closes a wizard that was run again.
    CloseSetup,
    /// The wizard moved to this step, which the app stores to resume there. Core sends it,
    /// the UI does not.
    SaveSetupStep(SetupStep),
    /// Keeps the layout (colors, spacing, type) on this device: `system`, a built-in id or
    /// `custom:<uuid>`. Core holds nothing of it. The UI shows the layout and the app stores
    /// the choice.
    SetLayout(String),
    /// Keeps the list of the user's own layouts on this device: a JSON list. Core holds nothing
    /// of it. The UI owns the list and the app stores it.
    SetLayouts(String),
    /// Writes a layout file to the user's Downloads folder: `<name>.gacast-layout.json`. The app
    /// answers with [`Event::LayoutExported`].
    ExportLayout {
        name: String,
        json: String,
    },
    /// Hands out what the app logged in the last `minutes`: as text for the clipboard, or
    /// with `to_file` as a file in the user's Downloads folder. The app answers with
    /// [`Event::LogsExported`].
    ExportLogs {
        minutes: u32,
        to_file: bool,
    },
    /// Reads what the app logged in the last `minutes` for the log viewer of Settings. The
    /// app answers with [`Event::LogsLoaded`].
    LoadLogs {
        minutes: u32,
    },
    /// Opens the system's open-file dialog and reads the layout file the user picks. `title`
    /// and `filter` are the dialog's words in the window's language. The app answers with
    /// [`Event::LayoutFilePicked`], and sends nothing when the user closes the dialog.
    ImportLayout {
        title: String,
        filter: String,
    },
    SelectSpace(RoomId),
    /// Pins `space` to the sidebar or takes it off. Core fills `all` with every pinned space
    /// after the change, which the app saves for the account. Dropped when nothing changes.
    SetSpacePinned {
        space: RoomId,
        pinned: bool,
        all: Vec<RoomId>,
    },
    /// Moves `space` to the place of `target` in the user's order of spaces. Core fills
    /// `order` with every top-level space in the new order, and the adapter writes it as
    /// `m.space_order` account data. The list changes once sync brings the order back.
    /// Dropped when either space is unknown.
    MoveSpace {
        space: RoomId,
        target: RoomId,
        order: Vec<RoomId>,
    },
    SelectDms,
    /// Opens the list of the rooms that are in no joined space.
    SelectHomeserver,
    SelectRoom(RoomId),
    OpenExplore,
    /// Searches the public room directory for `term`, on `server` or on the account's
    /// homeserver. An empty term lists the whole directory. The answer replaces the Explore
    /// list.
    SearchExplore {
        term: String,
        server: Option<String>,
    },
    OpenProfile,
    SwitchAccount(AccountId),
    SignOut,
    /// Changes the password of an account whose homeserver keeps it. `current` is the old
    /// password of an account that signed in with one. An account that signed in through an
    /// identity provider has none to give and confirms in the browser.
    ChangePassword {
        current: Option<Zeroizing<String>>,
        new: Zeroizing<String>,
    },
    /// Opens the account page of the authorization server, which owns the password of an
    /// account that signed in through it.
    ManagePassword,
    /// Stops waiting for the confirmation in the browser.
    CancelPasswordChange,
    /// Writes the active account's data to a file.
    ExportData,
    /// Stops the download and removes what it wrote.
    CancelExport,
    /// Sets the global display name of the active account. Core refuses an empty or too long
    /// name (see [`crate::display_name_problem`]) and sends it trimmed. Ends in `OpFinished`
    /// for `PendingOp::SetDisplayName`, after an `AccountNamed` when the server took it.
    SetDisplayName(String),
    /// Opens the system's open-file dialog for a picture. `title` and `filter` are the
    /// dialog's words. The app answers with `SetAvatar` for the pick, and sends nothing when
    /// the user closes the dialog.
    PickAvatar {
        title: String,
        filter: String,
    },
    /// Makes the picture at `path` the avatar of the active account: cropped to a square,
    /// re-encoded under a size cap, uploaded and set. Ends in `OpFinished` for
    /// `PendingOp::SetAvatar`, after an `AccountAvatar` when the server took it.
    SetAvatar {
        path: std::path::PathBuf,
    },
    /// Removes the avatar of the active account. Ends like `SetAvatar`.
    RemoveAvatar,
    /// Opens the room key dialog that exports or imports. Core keeps it.
    OpenKeyDialog(crate::keys::KeyDirection),
    /// Closes the room key dialog. A running transfer goes on.
    CloseKeyDialog,
    /// Opens the system's save dialog (export) or open dialog (import) for a key file.
    /// `title` and `filter` are the dialog's words, `name` the file name a save dialog
    /// proposes. The app answers with [`Event::KeyFilePicked`], and sends nothing when the user
    /// closes the dialog.
    PickKeyFile {
        direction: crate::keys::KeyDirection,
        title: String,
        filter: String,
        name: String,
    },
    /// Writes every room key of the active session to `path`, encrypted with `passphrase`.
    ExportRoomKeys {
        path: std::path::PathBuf,
        passphrase: Zeroizing<String>,
    },
    /// Reads the room keys of the export at `path`, encrypted with `passphrase`.
    ImportRoomKeys {
        path: std::path::PathBuf,
        passphrase: Zeroizing<String>,
    },
    /// Deactivates the active account, which signed in with a password, and signs it out. With
    /// `erase`, the server forgets the messages it sent.
    DeactivateAccount {
        password: Zeroizing<String>,
        erase: bool,
    },
    /// Opens the deactivation page of the authorization server, which owns an OAuth account.
    ManageDeactivate,
    /// Opens the Deactivate account dialog. Local only.
    AskDeactivate,
    /// Closes it. A deactivation already sent goes on. Local only.
    CloseDeactivate,
    /// Reads the active account's emails and phone numbers.
    LoadThreePids,
    /// Removes an email or phone number from the active account.
    RemoveThreePid(ThreePid),
    /// Asks the server to mail a link to `email`, the first step of adding it.
    RequestEmailToken {
        email: String,
    },
    /// Adds the mailed address once the user clicked the link. The server asks for the password.
    AddEmail {
        password: Zeroizing<String>,
    },
    /// Forgets the email being added.
    CancelAddEmail,
    /// Opens the account page of the authorization server, which keeps an OAuth account's
    /// emails.
    ManageThreePids,
}

impl Command {
    /// A registration with a username and password only: no invite code, no email, terms
    /// not accepted.
    pub fn register(
        homeserver: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Command::Register {
            homeserver: homeserver.into(),
            username: username.into(),
            password: password.into(),
            token: None,
            email: None,
            accept_terms: false,
            flow: 0,
        }
    }
}

/// Adapters to core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    SignedIn(Account),
    /// The display name of a signed-in account arrived late. Unlike a
    /// `SignedIn`, it never changes the active account, so it cannot undo a
    /// switch that core made before the adapter caught up.
    AccountNamed {
        account: AccountId,
        name: String,
    },
    /// The avatar of a signed-in account, or `None` when it has none, as the server confirmed.
    AccountAvatar {
        account: AccountId,
        avatar: Option<crate::MediaRef>,
    },
    AuthFailed(Message),
    /// `true`: the app is opening stored accounts, so the window waits for them instead of
    /// asking to sign in. `false`: none is coming back, so the sign-in shows. A `SignedIn` or
    /// an `AuthFailed` also ends the wait.
    Restoring(bool),
    /// Discovery of `server` finished.
    ServerDiscovered {
        server: String,
        methods: Vec<LoginMethod>,
    },
    /// Discovery of `server` failed. Ignored unless core still waits for
    /// that server, so a late failure cannot touch a newer flow.
    DiscoveryFailed {
        server: String,
        error: Message,
    },
    /// The browser must open `url` to finish signing in to `server`.
    LoginBrowserUrl {
        /// The flow this belongs to. Ignored unless it is the current one.
        flow: u64,
        server: String,
        url: String,
    },
    /// The user must enter `user_code` at `verification_uri`.
    LoginDeviceCode {
        flow: u64,
        server: String,
        user_code: String,
        verification_uri: String,
        expires_at: u64,
    },
    /// A QR sign-in moved to `phase`. Ignored unless `flow` is the current
    /// flow. A failure comes as `LoginFailed`.
    LoginQrPhase {
        flow: u64,
        phase: QrPhase,
    },
    /// Registration `flow` moved to `step`. Ignored unless it is the current flow.
    SignupStep {
        flow: u64,
        step: SignupStep,
    },
    /// Linking a device moved to `state`. Ignored unless `flow` is the current
    /// link flow.
    LinkDevicePhase {
        flow: u64,
        state: LinkDeviceState,
    },
    /// Flow `flow` failed. Ignored unless it is the current flow, so a
    /// cancelled flow's late failure cannot touch a newer one.
    LoginFailed {
        flow: u64,
        message: Message,
    },
    SignedOut(AccountId),
    /// The server no longer accepts the account's token. The account is gone
    /// from the app and the sign-in screen shows `message`. The adapter keeps
    /// its store.
    SessionEnded {
        account: AccountId,
        message: Message,
    },
    SyncStateChanged(SyncState),
    /// The sync protocol the active account runs.
    SyncModeChanged(SyncMode),
    /// Whether the active account's server offers QR login (MSC4108).
    QrLoginOffered(bool),
    /// The server's room versions have (or lack) the knock join rule.
    KnockOffered(bool),
    /// Whether the server's room versions have the restricted join rule (Space members).
    RestrictedOffered(bool),
    SpacesChanged(ListDiff<Space>),
    RoomsChanged(ListDiff<RoomSummary>),
    /// The room's favourite or low priority tag, `None` when it has neither.
    RoomTagChanged {
        room: RoomId,
        tag: Option<crate::RoomTag>,
    },
    /// The room's own notification mode on the server, `None` when it follows the default.
    RoomNotificationModeChanged {
        room: RoomId,
        mode: Option<crate::NotificationMode>,
    },
    /// The account's push settings as the server holds them.
    PushRulesChanged(crate::PushRules),
    /// The room's upgrade links, read from its tombstone and its create event.
    ReplacementChanged {
        room: RoomId,
        replacement: crate::Replacement,
    },
    /// The join of the room that replaced `room` finished, or failed with `error`. The
    /// answer to [`Command::JoinSuccessor`].
    SuccessorJoined {
        room: RoomId,
        error: Option<Message>,
    },
    /// The diffs of one room list batch have all been sent. An invite that a batch removed
    /// and did not add back is gone, and its read state is forgotten here.
    RoomsBatchEnd,
    TimelineChanged {
        room: RoomId,
        diff: ListDiff<TimelineItem>,
    },
    /// The open thread's timeline changed. Dropped when that thread is no longer open.
    ThreadTimelineChanged {
        room: RoomId,
        root: EventId,
        diff: ListDiff<TimelineItem>,
    },
    /// The threads of `room`, in any order. Core sorts them newest activity first.
    ThreadsChanged {
        room: RoomId,
        threads: Vec<crate::model::ThreadRow>,
    },
    /// Where paging through the thread list of `room` stands.
    ThreadsPaging {
        room: RoomId,
        paging: crate::model::ThreadsPaging,
    },
    /// Where paging back through the history of `room` stands.
    HistoryPaging {
        room: RoomId,
        paging: crate::model::HistoryPaging,
    },
    PublicRooms(Vec<PublicRoom>),
    /// The answer to [`Command::SearchRoom`] for `term` in `room`, from the page `from`.
    /// `local` says the room is encrypted and only loaded messages were searched. An answer
    /// to a search the user has since replaced, or to a page already taken, is dropped.
    RoomSearchResults {
        room: RoomId,
        term: String,
        from: Option<String>,
        local: bool,
        hits: Vec<SearchHit>,
        next_batch: Option<String>,
    },
    /// The answer to [`Command::SearchExplore`] for `term` on `server`. An answer to a search
    /// the user has since replaced is dropped.
    ExploreResults {
        term: String,
        server: Option<String>,
        rooms: Vec<PublicRoom>,
    },
    /// The answer to [`Command::HierarchyPage`] for `space` from `from`. The space itself is
    /// left out of `rooms`. A first page also carries the space's `m.space.child` links,
    /// which core applies to the children of later pages. A failed page has only `error`.
    /// Only the answer to the request on its way is taken; any other is dropped.
    HierarchyPage {
        space: RoomId,
        from: Option<String>,
        rooms: Vec<SpaceChild>,
        next: Option<String>,
        links: BTreeMap<RoomId, ChildLink>,
        error: Option<Message>,
    },
    /// The join of the space child `room` finished, or failed with `error`.
    SpaceChildJoined {
        room: RoomId,
        error: Option<Message>,
    },
    /// An edit, delete or reaction on `item` of `room` reached the server, or failed.
    ItemOpFinished {
        room: RoomId,
        item: TimelineId,
        kind: ItemOpKind,
        error: Option<Message>,
    },
    /// The new poll of `room` went into the send queue, or why it could not. The answer to
    /// [`Command::CreatePoll`].
    PollCreated {
        room: RoomId,
        error: Option<Message>,
    },
    /// The power levels of `room`, or why they could not be read. The answer to
    /// [`Command::OpenPowerLevels`].
    PowerLevelsLoaded {
        room: RoomId,
        result: Result<crate::LoadedPowers, Message>,
    },
    /// The change of `room`'s power levels went out, or why not. The answer to
    /// [`Command::SetPowerLevels`].
    PowerLevelsSaved {
        room: RoomId,
        error: Option<Message>,
    },
    /// The versions of the edited message `item`, in any order, or why they could not be
    /// loaded. The answer to [`Command::OpenEditHistory`].
    EditHistoryLoaded {
        room: RoomId,
        item: TimelineId,
        result: Result<Vec<EditVersion>, Message>,
    },
    /// The pinned messages of `room`, newest pin first. Sent when a room opens and whenever
    /// its `m.room.pinned_events` changes.
    PinsChanged {
        room: RoomId,
        pins: Vec<PinnedMessage>,
    },
    /// The power levels and the banned members of `room`, read again whenever its state
    /// changes while it is open.
    ModerationChanged(Moderation),
    /// The answer to [`Command::Moderate`].
    Moderated {
        room: RoomId,
        user: UserId,
        action: ModerationAction,
        result: Result<(), Message>,
    },
    /// The answer to [`Command::AddToSpace`] and [`Command::RemoveFromSpace`]. The space's
    /// room list itself changes on sync.
    SpaceChildrenChanged {
        space: RoomId,
        result: Result<(), Message>,
    },
    /// The answer to [`Command::Report`].
    Reported {
        room: RoomId,
        target: ReportTarget,
        result: Result<(), Message>,
    },
    /// The account's ignored users, read at sign-in and whenever `m.ignored_user_list` changes.
    IgnoredUsersChanged(Vec<UserId>),
    /// The answer to [`Command::SetIgnored`].
    IgnoreSet {
        user: UserId,
        ignore: bool,
        result: Result<(), Message>,
    },
    /// A pin or an unpin in `room` failed.
    PinFailed {
        room: RoomId,
        error: Message,
    },
    /// The settings of the open room `room`, with what the user's power level allows. Sent
    /// when a room opens and whenever its state changes.
    RoomSettingsChanged {
        room: RoomId,
        settings: RoomSettings,
    },
    /// A change of `field` in `room` went through, or why it did not. The answer to
    /// [`Command::ChangeRoomSetting`] and [`Command::PickRoomAvatar`].
    RoomSettingSaved {
        room: RoomId,
        field: SettingsField,
        error: Option<Message>,
    },
    /// The copy of `item` of `room` went into the send queue of `to`, or why it could not.
    /// The answer to [`Command::ForwardMessage`].
    Forwarded {
        room: RoomId,
        item: TimelineId,
        to: RoomId,
        result: Result<(), Message>,
    },
    /// The location went into the send queue of `room`, or why it could not. The answer to
    /// [`Command::SendLocation`].
    LocationSent {
        room: RoomId,
        result: Result<(), Message>,
    },
    /// The adapter loaded older messages of `room` until `event` was among them, or why it
    /// could not. The answer to [`Command::JumpToEvent`].
    JumpLoaded {
        room: RoomId,
        event: EventId,
        result: Result<(), Message>,
    },
    /// The pixels of `media`, or why they could not be fetched.
    MediaLoaded {
        media: MediaId,
        result: Result<Thumbnail, Message>,
    },
    /// The thumbnail of the picture `mxc` of a person or a room, or why it could not be
    /// fetched. The answer to [`Command::LoadAvatar`].
    AvatarLoaded {
        mxc: String,
        result: Result<Thumbnail, Message>,
    },
    /// The decoded samples of the audio `media`, or why it did not decode. The answer to
    /// [`Command::LoadAudio`].
    AudioLoaded {
        media: MediaId,
        result: Result<crate::playback::AudioClip, Message>,
    },
    /// The bytes of the video `media`, or why they could not be fetched. The answer to
    /// [`Command::LoadVideo`].
    VideoLoaded {
        media: MediaId,
        result: Result<crate::playback::VideoFile, Message>,
    },
    /// The app's player started `media`, which lasts `duration_ms`.
    AudioStarted {
        media: MediaId,
        duration_ms: u64,
    },
    /// The clip `media` is at `position_ms`, about ten times a second while it plays.
    AudioProgress {
        media: MediaId,
        position_ms: u64,
    },
    /// The clip `media` played to its end, or stopped with `error` (no speakers).
    AudioEnded {
        media: MediaId,
        error: Option<Message>,
    },
    /// The recorder opened the microphone.
    RecordingStarted,
    /// The recording is `elapsed_ms` long, about ten times a second.
    RecordingProgress {
        elapsed_ms: u64,
    },
    /// The recording reached the maximum length and stopped.
    RecordingFull {
        elapsed_ms: u64,
    },
    /// The microphone could not be opened.
    RecordingFailed {
        error: Message,
    },
    /// The attachment of `item` was written: its path, or why it could not be.
    AttachmentSaved {
        room: RoomId,
        item: TimelineId,
        result: Result<String, Message>,
    },
    /// The stored "Send typing notifications" setting of the active account was read.
    SendTypingLoaded(bool),
    /// The stored presence choice of the active account was read.
    OwnPresenceLoaded(crate::presence::PresenceKind),
    /// `user`'s presence arrived. The first one shows that the server tracks presence.
    PresenceChanged {
        user: UserId,
        presence: crate::presence::Presence,
    },
    /// Whether the server tracks presence, as the adapter found out by asking.
    PresenceSupported(bool),
    /// The stored "Show link previews" setting of the active account was read.
    LinkPreviewsLoaded(bool),
    /// The stored order and folds of the room list's groups of the active account were read.
    RoomGroupsLoaded(crate::RoomGroups),
    /// The stored sidebar settings of the active account were read.
    RailSettingsLoaded(crate::RailSettings),
    /// The stored "Verify with other people" setting of the active account was read.
    PeerVerificationLoaded(bool),
    /// The stored "Show other room changes" setting of the active account was read.
    RoomChangesLoaded(bool),
    /// The joined sub-spaces of the top-level spaces, all of them. They replace the ones held.
    SubSpacesChanged(Vec<crate::SubSpace>),
    /// The stored call volumes of the active account were read. They replace the ones held.
    CallVolumesLoaded(Vec<(UserId, CallAudio, Volume)>),
    /// The stored notification switches of the active account were read.
    NotificationSettingsLoaded(crate::NotifySettings),
    /// A new message the push rules mark as notify, in a joined room. Core keeps nothing of
    /// it: the app asks [`crate::notification_for`] whether it becomes an OS notification.
    NotifyCandidate(crate::NotifyCandidate),
    /// Someone started a call in `room` just now: `caller` is the first member. The adapter
    /// sends it after the [`Event::RoomCallsChanged`] that shows the call, once per call, and
    /// never for a call that ran before it began to watch. The app asks
    /// [`crate::call_alert_for`] whether it rings; core remembers the room.
    CallStarted {
        room: RoomId,
        caller: CallMember,
    },
    /// The preview of `url`, or why there is none.
    PreviewLoaded {
        url: String,
        result: Result<crate::LinkPreview, Message>,
    },
    /// The members typing in `room` changed. The adapter leaves the user out, and core does
    /// again.
    TypingChanged {
        room: RoomId,
        typers: Vec<crate::typing::Typer>,
    },
    /// The header of `room` changed (topic, members, encryption).
    RoomHeaderChanged {
        room: RoomId,
        header: RoomHeader,
    },
    /// `CreateDm` or `CreateRoom` made `room`. Core opens it. `space` says whether it is a space,
    /// from the kind the adapter was asked for.
    RoomCreated {
        room: RoomId,
        space: bool,
    },
    OpFinished {
        op: PendingOp,
        error: Option<Message>,
    },
    /// Accept or Decline on the invite `room` finished.
    InviteAnswered {
        room: RoomId,
        error: Option<Message>,
    },
    /// What the user may do in `room`, for `LoadRoomRights`.
    RoomRightsChanged {
        room: RoomId,
        rights: RoomRights,
    },
    /// `LeaveRoom` finished. The room leaves the lists through `RoomsChanged`.
    RoomLeft {
        room: RoomId,
        error: Option<Message>,
    },
    /// Someone else removed the user from `room`: `by` (a display name, or the user id) kicked
    /// them, or banned them when `banned`, with `reason` if they gave one. Leaves a notice.
    RemovedFromRoom {
        room: RoomId,
        name: String,
        by: String,
        reason: Option<String>,
        banned: bool,
    },
    /// The user directory search for `term` in the Invite dialog of `room` finished.
    UsersFound {
        room: RoomId,
        term: String,
        result: Result<Vec<UserProfile>, Message>,
    },
    /// `SendInvite` finished.
    InviteSent {
        room: RoomId,
        user: UserId,
        error: Option<Message>,
    },
    /// One part of the trust state changed.
    TrustChanged(TrustPart),
    /// The full list of this account's sessions.
    SessionsChanged(Vec<Session>),
    /// The open verification flow, or `None` when the adapter dropped it.
    VerificationChanged(Option<Verification>),
    /// A new recovery key. Core holds it until `DismissRecoveryKey`.
    RecoveryKey(Zeroizing<String>),
    /// What the adapter knows of `user`'s identity, or `None` when they have none. Replaces
    /// what was loaded before.
    IdentityChanged {
        user: UserId,
        identity: Option<Identity>,
    },
    /// The joined members of `room`.
    MembersChanged {
        room: RoomId,
        members: Vec<Member>,
    },
    /// The requests to join a room the user has open, whenever they change.
    KnockRequestsChanged(KnockRequests),
    /// The knock on `room` reached the server, or why it did not. The answer to
    /// [`Command::Knock`].
    Knocked {
        room: RoomId,
        result: Result<(), Message>,
    },
    /// The rooms the server says this session knocked on and that have not answered. It
    /// replaces `knocked`: an approved or denied room leaves the set.
    KnockedRooms(BTreeSet<RoomId>),
    /// The members of `room` whose identity changed. Every joined encrypted room reports
    /// here, and an empty list clears the room.
    IdentityWarnings {
        room: RoomId,
        users: Vec<UserId>,
        /// The subset of `users` that was verified before the change. They
        /// need "withdraw verification"; the rest need "OK".
        was_verified: Vec<UserId>,
    },
    /// The full list of the active account's extensions.
    ExtensionsChanged(Vec<ExtensionInfo>),
    /// The extension `id` started, stopped or was disabled.
    ExtensionStatus {
        id: String,
        status: ExtStatus,
    },
    /// The last error of extension `id`, or `None` when it was cleared.
    ExtensionError {
        id: String,
        error: Option<Message>,
    },
    /// The panel of extension `id` was set, or cleared with `None`.
    PanelChanged {
        id: String,
        panel: Option<Panel>,
    },
    /// Who is in the call of `room` now. No members means no call.
    RoomCallsChanged {
        room: RoomId,
        members: Vec<CallMember>,
    },
    /// The call of `room` moved to `state`. Ignored unless it is the active call.
    CallState {
        room: RoomId,
        state: CallPhase,
    },
    /// Everyone in the active call's media room. Ignored unless it is the active call.
    CallParticipants {
        room: RoomId,
        participants: Vec<CallParticipant>,
    },
    /// The audio devices that exist and the ones in use.
    AudioDevices(AudioSettings),
    /// The devices the system uses by default, by name. `None` when there is none. Sent at
    /// sign-in and whenever the default changes.
    DefaultAudioDevices {
        input: Option<String>,
        output: Option<String>,
        /// Names in the device lists that stand for the default rather than one device,
        /// like "default", "pipewire" and "pulse" on Linux.
        aliases: Vec<String>,
    },
    /// The echo profiles saved for the account.
    EchoProfilesLoaded(Vec<crate::EchoProfile>),
    /// The echo setup started a step.
    EchoSetupProgress(crate::EchoSetupStep),
    /// The echo setup made its profile, which the app saved.
    EchoSetupDone(crate::EchoProfile),
    /// The echo setup stopped without a profile.
    EchoSetupFailed(Message),
    /// The fully-read marker of `room` when it was opened.
    FullyRead {
        room: RoomId,
        event: Option<EventId>,
    },
    /// The saved "Send read receipts" setting of the account.
    SendReadReceipts(bool),
    /// The spaces the account pinned to the sidebar, as saved.
    PinnedSpaces(Vec<RoomId>),
    /// The one space the homeserver's public room directory lists, or `None` when it lists
    /// none or several.
    ServerSpace(Option<RoomId>),
    /// What runs the noise suppression, as the end of a sentence ("the CPU").
    DenoiseBackend(Message),
    /// The GPUs noise suppression can run on.
    DenoiseDevices(Vec<GpuDevice>),
    /// Why the chosen device is not running, in words, or `None` once it is.
    DenoiseFallback(Option<Message>),
    /// The cameras that exist and the one in use.
    VideoDevices(VideoSettings),
    /// What gacast's own picker should offer for a screen share. `None` closes the picker.
    ScreenSources(Option<Vec<ScreenSource>>),
    /// Our screen share ended on its own (the user stopped it in the OS, the window closed, the
    /// capture failed). The text says why.
    ScreenShareEnded(Message),
    /// A participant of the active call turned a camera or a screen share on or off. Ignored
    /// unless it is the active call.
    ParticipantVideo {
        room: RoomId,
        user: UserId,
        device: String,
        camera: bool,
        screen: bool,
    },
    CallServerChanged(Option<String>),
    /// The lock settings and what the platform offers, read at start and after a change.
    LockSettings(LockSettings),
    /// What the app knows about updates of gacast: the stored switches at start, then each
    /// step of a check or an install.
    Update(crate::update::UpdateReport),
    /// What protects the keys of the accounts: whether the app keeps them under a storage
    /// passphrase, and whether one is set. Read at start and after each change.
    StorageSettings(StorageSettings),
    /// A change of the storage passphrase did not happen. The text says why.
    StorageFailed(Message),
    /// The app is locked: at start, after idle time or on request.
    Locked,
    /// The check passed.
    Unlocked,
    /// The check failed or was cancelled. The text names the reason.
    UnlockFailed(Message),
    /// Whether the homeserver advertises a call server. `None` means the question failed (network
    /// error, 5xx) and nothing is known yet; the app asks again later.
    CallServerAdvertised(Option<bool>),
    /// The browser must open `url` for the password change: the identity provider's
    /// confirmation, or the authorization server's account page.
    PasswordBrowserUrl {
        url: String,
    },
    /// The download wrote `done` of `total` rooms.
    ExportProgress {
        done: u32,
        total: u32,
    },
    /// The download is complete and `path` holds it. `OpFinished(ExportData)` follows.
    DataExported {
        path: String,
    },
    /// The browser must open the authorization server's page at `url` for `op`
    /// (`DeactivateAccount` or `LoadThreePids`).
    AccountPageUrl {
        op: PendingOp,
        url: String,
    },
    /// The emails and phone numbers of `account`. Ignored unless `account` is still active.
    ThreePidsLoaded {
        account: AccountId,
        list: Vec<ThreePid>,
    },
    /// The server mailed the link for adding `email`. `OpFinished(AddEmail)` follows.
    EmailTokenSent {
        email: String,
    },
    /// A layout file was written: its path, or why it could not be. Core keeps nothing of it:
    /// the UI shows it.
    LayoutExported(Result<String, Message>),
    /// The log of the last minutes is ready, or why it is not. Core keeps nothing of it: the
    /// UI puts the text on the clipboard or shows the path.
    LogsExported(Result<LogExport, Message>),
    /// The lines the log viewer asked for, or why there are none. Core keeps nothing of them:
    /// the UI holds them while the viewer is open.
    LogsLoaded(Result<LogLines, Message>),
    /// The user picked a layout file: its text, or why it could not be read. Core keeps nothing
    /// of it: the UI checks it.
    LayoutFilePicked(Result<String, Message>),
    /// The user picked a key file in the save or open dialog that `direction` opened: its
    /// path, or why the dialog failed. Core drops it unless that dialog is still the open one.
    KeyFilePicked {
        direction: crate::keys::KeyDirection,
        picked: Result<std::path::PathBuf, Message>,
    },
    /// An import read `total` room keys, `imported` of them new to this session.
    /// `OpFinished(ImportRoomKeys)` follows.
    RoomKeysImported {
        imported: u64,
        total: u64,
    },
    /// A new decrypted text message in a joined room. Core does not keep it;
    /// the app hands it to the extension host.
    RoomMessage {
        room: RoomId,
        sender: UserId,
        sender_name: Option<String>,
        body: String,
        event_id: EventId,
        ts: u64,
    },
}

/// A fine-grained state change, so the UI patches instead of rebuilding.
/// What [`Command::ExportLogs`] made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogExport {
    /// The lines, for the clipboard.
    Text(String),
    /// The path of the file that holds them.
    File(String),
}

/// What [`Command::LoadLogs`] read: the newest lines of the span, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LogLines {
    /// The first line of a copy: the version, the system, the span and whether the account's
    /// sealed log was read too.
    pub head: String,
    pub lines: Vec<LogEntry>,
    /// The span held more lines than the viewer takes: the oldest of them were left out.
    pub cut: bool,
}

/// One line of the app's log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    /// When it was written, as `2026-11-21T21:48:26.951Z`.
    pub stamp: String,
    pub level: LogLevel,
    /// The module that wrote it.
    pub target: String,
    pub text: String,
}

impl LogEntry {
    /// The line as a copy of the log has it, the same as a saved log file.
    #[must_use]
    pub fn line(&self) -> String {
        format!(
            "{} {:>5} {}: {}",
            self.stamp,
            self.level.as_str(),
            self.target,
            self.text
        )
    }
}

/// How much a log line matters, most first: the order lets a filter keep a level and those
/// above it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl LogLevel {
    /// The level `tracing` writes as `name`. Anything else counts as a trace line.
    #[must_use]
    pub fn parse(name: &str) -> Self {
        match name {
            "ERROR" => Self::Error,
            "WARN" => Self::Warn,
            "INFO" => Self::Info,
            "DEBUG" => Self::Debug,
            _ => Self::Trace,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
            Self::Trace => "TRACE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Accounts,
    /// An entry of `account_avatars` changed.
    AccountAvatar,
    Auth,
    /// `link_device` changed.
    LinkDevice,
    Sync,
    SyncMode,
    /// `qr_login_offered` changed.
    QrLoginOffered,
    /// `server_knock` or `server_restricted` changed.
    ServerKnock,
    Spaces(ListDiff<Space>),
    Rooms(ListDiff<RoomSummary>),
    /// The tag of this room in `room_tags` changed.
    RoomTag(RoomId),
    /// The mode of this room in `room_modes` changed.
    RoomNotificationMode(RoomId),
    /// `push_rules` changed.
    PushRules,
    /// `replacements` changed.
    Replacements,
    DmUnread,
    /// `fully_read` changed.
    FullyRead,
    /// `send_read_receipts` changed.
    SendReadReceipts,
    /// `pinned_spaces` changed.
    PinnedSpaces,
    /// `server_space` changed.
    ServerSpace,
    Selection,
    Timeline {
        room: RoomId,
        diff: ListDiff<TimelineItem>,
    },
    /// `thread` changed: a diff of the open thread's items.
    ThreadTimeline {
        room: RoomId,
        root: EventId,
        diff: ListDiff<TimelineItem>,
    },
    /// `threads` changed.
    Threads,
    /// `threads_paging` changed.
    ThreadsPaging,
    /// `history` changed.
    HistoryPaging,
    Explore,
    /// `hierarchy` changed.
    Hierarchy,
    Header,
    /// `typing` changed for the open room.
    Typing,
    /// `presence_supported` changed, so every dot comes or goes.
    Presence,
    /// What the dot of this user shows changed.
    PresenceOf(UserId),
    /// `own_presence` changed from the stored setting.
    OwnPresence,
    Pending,
    /// `errors` changed.
    Error,
    /// The answer state of the invite `room` changed.
    Invite(RoomId),
    /// `trust.session_verified`, `cross_signing` or `recovery` changed.
    Trust,
    /// `trust.sessions` changed.
    Sessions,
    /// `trust.verification` changed.
    Verification,
    /// `trust.recovery_key` appeared or was dropped.
    RecoveryKey,
    /// `trust.identity_warnings` or `violations` changed.
    IdentityWarnings,
    /// The identity of one user was loaded or changed.
    Identity(UserId),
    /// `members` changed.
    Members,
    /// `extensions` changed.
    Extensions,
    /// `panels` changed.
    Panels,
    /// `calls` changed.
    Calls,
    /// `active_call` changed.
    ActiveCall,
    /// `audio` changed.
    Audio,
    /// `video` changed.
    Video,
    /// `screen_sources` changed.
    ScreenSources,
    /// `qr_scan` changed.
    QrScan,
    /// `call_server` changed.
    CallServer,
    /// `lock` changed.
    Lock,
    /// `storage` changed.
    Storage,
    /// `setup` changed.
    Setup,
    /// `update` changed.
    Update,
    /// `notices` changed.
    Notices,
    /// `side_panel` changed.
    SidePanel,
    /// `room_search` changed.
    RoomSearch,
    /// `password` changed.
    Password,
    /// `export` changed.
    Export,
    /// `keys` changed.
    Keys,
    /// `deactivate` changed.
    Deactivate,
    /// `threepids` changed.
    ThreePids,
    /// `item_ops` changed for this item.
    ItemOp(TimelineId),
    /// `media` changed for this picture.
    Media(MediaId),
    /// `avatars` changed for this `mxc://` uri.
    Avatar(String),
    /// `previews` changed for this URL.
    Preview(String),
    /// `link_previews` changed.
    LinkPreviews,
    /// `room_groups` changed.
    RoomGroups,
    /// `rail` changed.
    RailSettings,
    /// `peer_verification` changed.
    PeerVerification,
    /// `room_changes` changed.
    RoomChanges,
    /// `call_volumes` changed.
    CallVolumes,
    /// `echo` changed: a profile, the default devices or the setup's run.
    EchoSetup,
    /// `notifications` changed.
    Notifications,
    /// `edit_history` changed.
    EditHistory,
    /// `pins` changed.
    Pins,
    /// `poll_dialog` changed.
    PollDialog,
    /// `power_levels` changed.
    PowerLevels,
    /// `forward` changed.
    Forward,
    /// `leave` changed.
    Leave,
    /// `invite` changed.
    InviteDialog,
    /// `room_rights` changed.
    RoomRights,
    /// `room_settings` changed.
    RoomSettings,
    /// `jump` changed.
    Jump,
    /// `location` changed.
    Location,
    /// `moderation` changed: roles or the banned members.
    Moderation,
    /// `moderation_dialog` changed.
    ModerationDialog,
    /// `report` changed.
    Report,
    /// `knock_requests` changed.
    KnockRequests,
    /// `knock` or `knocked` changed.
    Knock,
    /// `space_children` changed.
    SpaceChildren,
    /// `ignored_users` changed.
    IgnoredUsers,
    /// `ignore_dialog` changed.
    IgnoreDialog,
    /// The message with this event is now in the open timeline: scroll to it.
    JumpTo(EventId),
    /// `saves` changed for this item.
    Save(TimelineId),
    /// `playback` changed for the clip `media`.
    Playback(MediaId),
    /// `recording` changed.
    Recording,
    /// All account data was dropped. Rebuild everything.
    Reset,
}

#[derive(Debug, Default)]
pub struct Core {
    pub state: AppState,
    /// Invites that left the room list and have not come back. A move is a Remove and an
    /// Insert, possibly with unrelated diffs between them, so they are forgotten at the end
    /// of the room batch (`RoomsBatchEnd`). They belong to the account that was active, so
    /// they are also forgotten when another account becomes active or none is.
    gone_invites: BTreeSet<RoomId>,
}

impl Core {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> &AppState {
        &self.state
    }

    /// The commands core queued while handling the last call, besides the
    /// one `dispatch` returned. Send them before that one: they end work of
    /// the account the call leaves.
    pub fn take_forwards(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.state.forwards)
    }

    /// Applies the local, synchronous part of `cmd` and returns what the
    /// adapter must still do, or `None` if the command is purely local (or a
    /// duplicate of one already in flight).
    pub fn dispatch(&mut self, cmd: Command) -> Option<Command> {
        let active = self.state.active_account.clone();
        let out = self.dispatch_inner(cmd);
        self.forget_gone_invites_of_other_account(active);
        // Commands move the open room and the invites, which notices follow.
        notice::sync(&mut self.state);
        out
    }

    fn dispatch_inner(&mut self, mut cmd: Command) -> Option<Command> {
        let s = &mut self.state;
        match cmd {
            Command::DiscoverServer { ref server } => {
                let server = server.trim();
                if server.is_empty() || matches!(s.auth, AuthState::Discovering { .. }) {
                    return None;
                }
                // A running browser or device flow ends here. The adapter
                // cancels it when it starts the discovery.
                if s.login_flow.is_some() {
                    s.pending.remove(&PendingOp::Login);
                    s.login_flow = None;
                }
                s.login_methods = None;
                s.auth = AuthState::Discovering {
                    server: server.to_owned(),
                };
                Some(Command::DiscoverServer {
                    server: server.to_owned(),
                })
            }
            Command::LoginOAuth {
                ref server,
                register,
                ..
            } => {
                let ok = offered(s, server).is_some_and(|m| {
                    m.iter().any(|m| {
                        matches!(m, LoginMethod::OAuth { can_register, .. }
                            if !register || *can_register)
                    })
                });
                let id = start_flow(s, ok)?;
                let Command::LoginOAuth { flow, .. } = &mut cmd else {
                    unreachable!("matched above")
                };
                *flow = id;
                Some(cmd)
            }
            Command::LoginSso { ref server, .. } => {
                let ok = offered(s, server)
                    .is_some_and(|m| m.iter().any(|m| matches!(m, LoginMethod::Sso { .. })));
                let id = start_flow(s, ok)?;
                let Command::LoginSso { flow, .. } = &mut cmd else {
                    unreachable!("matched above")
                };
                *flow = id;
                Some(cmd)
            }
            Command::LoginDeviceGrant { ref server, .. } => {
                let ok = offered(s, server)
                    .is_some_and(|m| m.iter().any(|m| matches!(m, LoginMethod::DeviceGrant)));
                let id = start_flow(s, ok)?;
                let Command::LoginDeviceGrant { flow, .. } = &mut cmd else {
                    unreachable!("matched above")
                };
                *flow = id;
                Some(cmd)
            }
            Command::LoginQr { ref server, .. } | Command::LoginQrScanned { ref server, .. } => {
                let ok = offered(s, server)
                    .is_some_and(|m| m.iter().any(|m| matches!(m, LoginMethod::Qr)));
                let id = start_flow(s, ok)?;
                let (Command::LoginQr { flow, .. } | Command::LoginQrScanned { flow, .. }) =
                    &mut cmd
                else {
                    unreachable!("matched above")
                };
                *flow = id;
                Some(cmd)
            }
            Command::SubmitCheckCode { code, .. } => {
                if code > 99 {
                    return None;
                }
                let target = if let AuthState::QrLogin { phase, .. } = &mut s.auth
                    && *phase == QrPhase::EnterCheckCode
                {
                    *phase = QrPhase::WaitingForOther;
                    s.login_flow
                } else if s.link_device == Some(LinkDeviceState::EnterCheckCode) {
                    s.link_device = Some(LinkDeviceState::Waiting);
                    s.link_flow
                } else {
                    None
                };
                let flow = target?;
                Some(Command::SubmitCheckCode { flow, code })
            }
            Command::LinkDevice { .. } | Command::LinkDeviceScanned { .. } => {
                // Only a signed-in account can link a device, and one link
                // at a time.
                if s.active_account.is_none() || running_link(s) {
                    return None;
                }
                s.flow_seq += 1;
                s.link_flow = Some(s.flow_seq);
                // Scanning shows the check code only once the channel is up.
                s.link_device = Some(LinkDeviceState::Waiting);
                let (Command::LinkDevice { flow } | Command::LinkDeviceScanned { flow, .. }) =
                    &mut cmd
                else {
                    unreachable!("matched above")
                };
                *flow = s.flow_seq;
                Some(cmd)
            }
            Command::CancelLinkDevice => {
                let running = running_link(s);
                s.link_device = None;
                s.link_flow = None;
                running.then_some(cmd)
            }
            Command::CancelLogin => match &s.auth {
                // Stop the running registration and go back to its form, which keeps
                // what the user typed.
                AuthState::Register { .. } if s.pending.contains(&PendingOp::Register) => {
                    s.pending.remove(&PendingOp::Register);
                    s.login_flow = None;
                    if let AuthState::Register { step, error, .. } = &mut s.auth {
                        *step = SignupStep::Form;
                        *error = None;
                    }
                    Some(cmd)
                }
                AuthState::Register { .. } => {
                    back_to_choose(s);
                    None
                }
                AuthState::QrLogin {
                    phase: QrPhase::Failed(_),
                    ..
                } => {
                    back_to_choose(s);
                    None
                }
                AuthState::WaitingForBrowser { .. }
                | AuthState::DeviceGrant { .. }
                | AuthState::QrLogin { .. } => {
                    back_to_choose(s);
                    Some(cmd)
                }
                // A flow was started and its first answer is not here yet.
                AuthState::Choose { .. }
                    if s.login_flow.is_some() && s.pending.contains(&PendingOp::Login) =>
                {
                    s.pending.remove(&PendingOp::Login);
                    s.login_flow = None;
                    Some(cmd)
                }
                // A password login in flight cannot be cancelled.
                AuthState::Choose { .. } if s.pending.contains(&PendingOp::Login) => None,
                // Stop checking the server. The adapter's answer, if it still
                // comes, is ignored.
                AuthState::Discovering { .. } => {
                    s.login_methods = None;
                    s.auth = AuthState::SignedOut {
                        pending: false,
                        error: None,
                    };
                    Some(cmd)
                }
                AuthState::Choose { .. } => {
                    // Change server.
                    s.login_methods = None;
                    s.auth = AuthState::SignedOut {
                        pending: false,
                        error: None,
                    };
                    None
                }
                _ => None,
            },
            Command::OpenSignup => {
                if let AuthState::Choose {
                    server, methods, ..
                } = &s.auth
                    && let Some(signup) = signup_of(methods)
                    && !s.pending.contains(&PendingOp::Login)
                {
                    s.auth = AuthState::Register {
                        server: server.clone(),
                        signup: signup.clone(),
                        step: SignupStep::Form,
                        error: None,
                    };
                }
                None
            }
            Command::Login { .. } | Command::Register { .. } => {
                let op = if matches!(cmd, Command::Login { .. }) {
                    PendingOp::Login
                } else {
                    PendingOp::Register
                };
                if s.pending.contains(&PendingOp::Login) || s.pending.contains(&PendingOp::Register)
                {
                    return None;
                }
                // A server with an authorization server owns passwords and
                // registration.
                let (Command::Login { homeserver, .. } | Command::Register { homeserver, .. }) =
                    &cmd
                else {
                    return None;
                };
                if offered(s, homeserver).is_some_and(has_oauth) {
                    return None;
                }
                s.pending.insert(op);
                s.login_flow = None;
                if let Command::Register { flow, .. } = &mut cmd {
                    s.flow_seq += 1;
                    s.login_flow = Some(s.flow_seq);
                    *flow = s.flow_seq;
                }
                // In the method choice and the registration form, the form stays where it is.
                if let AuthState::Register { step, error, .. } = &mut s.auth {
                    *step = SignupStep::Form;
                    *error = None;
                } else if !matches!(s.auth, AuthState::Choose { .. }) {
                    s.auth = AuthState::SignedOut {
                        pending: true,
                        error: None,
                    };
                } else if let AuthState::Choose { error, .. } = &mut s.auth {
                    *error = None;
                }
                Some(cmd)
            }
            Command::Join { .. } => {
                let op = PendingOp::Join;
                if !s.pending.insert(op) {
                    return None;
                }
                s.errors.remove(&op);
                Some(cmd)
            }
            Command::CreateDm { .. } | Command::CreateRoom(_) => {
                let op = if matches!(cmd, Command::CreateDm { .. }) {
                    PendingOp::CreateDm
                } else {
                    PendingOp::CreateRoom
                };
                if let Command::CreateRoom(new) = &cmd {
                    let me = s.active_account.clone().map(UserId::from);
                    s.room_problem = new.problem(me.as_ref(), s.server_knock);
                    if s.room_problem.is_none()
                        && new.access == Access::SpaceMembers
                        && !s.server_restricted
                    {
                        s.room_problem = Some(RoomProblem {
                            field: RoomField::Access,
                            message: "room.err.no_space_members".into(),
                        });
                    }
                    if s.room_problem.is_some() {
                        return None;
                    }
                }
                if !s.pending.insert(op) {
                    return None;
                }
                s.errors.remove(&op);
                // A new room and a new space both open when they are made.
                s.select_after_create += 1;
                Some(cmd)
            }
            Command::AskLeaveRoom { ref room } => {
                let (name, space) = match s.rooms.iter().find(|r| r.id == *room) {
                    Some(r) if r.membership == crate::model::Membership::Joined => {
                        (r.name.clone(), false)
                    }
                    Some(_) => return None,
                    // A space is not in the room list. The listed spaces are the joined ones.
                    None => {
                        let space = s.spaces.iter().find(|space| space.id == *room)?;
                        (space.name.clone(), true)
                    }
                };
                if s.leave.as_ref().is_some_and(|l| l.leaving) {
                    return None;
                }
                // Read afresh: the warnings must not come from power levels seen before the
                // room's state synced.
                s.leave = Some(LeaveDialog {
                    room: room.clone(),
                    name,
                    space,
                    rights: None,
                    leaving: false,
                    error: None,
                });
                Some(Command::LoadRoomRights { room: room.clone() })
            }
            Command::CloseLeaveRoom => {
                s.leave = None;
                None
            }
            Command::LeaveRoom { ref room } => {
                let dialog = s.leave.as_mut().filter(|l| l.room == *room && !l.leaving)?;
                dialog.leaving = true;
                dialog.error = None;
                Some(cmd)
            }
            Command::LoadRoomRights { .. } => Some(cmd),
            Command::OpenInvite { ref room } => {
                let open = matches!(&s.timeline, Some((open, _)) if open == room);
                let may =
                    matches!(&s.room_rights, Some((r, rights)) if r == room && rights.can_invite);
                // A space says itself whether the user may invite to it.
                let space = s.spaces.iter().any(|sp| sp.id == *room && sp.can_invite);
                if !(open && may || space) {
                    return None;
                }
                s.invite = Some(InviteDialog {
                    room: room.clone(),
                    query: String::new(),
                    search: UserSearch::Empty,
                    picked: None,
                    sending: false,
                    error: None,
                });
                None
            }
            Command::CloseInvite => {
                s.invite = None;
                None
            }
            Command::SearchUsers { ref room, ref term } => {
                let dialog = s.invite.as_mut().filter(|d| d.room == *room)?;
                let term = term.trim().to_owned();
                if term == dialog.query && !matches!(dialog.search, UserSearch::Empty) {
                    return None;
                }
                dialog.query.clone_from(&term);
                dialog.picked = None;
                dialog.error = None;
                if term.is_empty() {
                    dialog.search = UserSearch::Empty;
                    return None;
                }
                dialog.search = UserSearch::Searching;
                Some(Command::SearchUsers {
                    room: room.clone(),
                    term,
                })
            }
            Command::PickInvitee { ref room, ref user } => {
                let dialog = s
                    .invite
                    .as_mut()
                    .filter(|d| d.room == *room && !d.sending)?;
                let UserSearch::Found(found) = &dialog.search else {
                    return None;
                };
                let profile = found.iter().find(|p| p.user == *user)?.clone();
                dialog.picked = Some(profile);
                dialog.error = None;
                None
            }
            Command::ClearInvitee => {
                if let Some(d) = s.invite.as_mut().filter(|d| !d.sending) {
                    d.picked = None;
                    d.error = None;
                }
                None
            }
            Command::SendInvite { ref room, ref user } => {
                let dialog = s.invite.as_mut().filter(|d| {
                    d.room == *room
                        && !d.sending
                        && d.picked.as_ref().is_some_and(|p| p.user == *user)
                })?;
                dialog.sending = true;
                dialog.error = None;
                Some(cmd)
            }
            Command::AcceptInvite { ref room } | Command::DeclineInvite { ref room } => {
                // Only a room the list shows as invited can be answered, and
                // only once while an answer is in flight.
                let invited = s.rooms.iter().any(|r| r.id == *room && r.is_invited());
                if !invited || matches!(s.answering.get(room), Some(a) if a.error.is_none()) {
                    return None;
                }
                let accept = matches!(cmd, Command::AcceptInvite { .. });
                s.answering.insert(
                    room.clone(),
                    InviteAnswer {
                        accept,
                        error: None,
                    },
                );
                Some(cmd)
            }
            Command::SendText { ref room, ref body } => {
                // Local echo comes from the SDK timeline, so no pending op.
                // Only the open room has a timeline to send through.
                let open = matches!(&s.timeline, Some((open, _)) if open == room);
                (open && !body.trim().is_empty()).then_some(cmd)
            }
            Command::SendPlainText { ref body, .. } => (!body.trim().is_empty()).then_some(cmd),
            Command::RetrySend { ref room, .. } | Command::DiscardSend { ref room, .. } => {
                let open = matches!(&s.timeline, Some((open, _)) if open == room);
                open.then_some(cmd)
            }
            Command::SendReply {
                ref room,
                ref to,
                ref body,
            } => {
                // Only a message the server has can be answered.
                let known = open_items(s, room)
                    .is_some_and(|items| items.iter().any(|i| i.event_id.as_ref() == Some(to)));
                (known && !body.trim().is_empty()).then_some(cmd)
            }
            Command::SendMentions {
                ref room,
                ref body,
                ref mentions,
                ref reply_to,
                spoiler,
            } => {
                let open = matches!(&s.timeline, Some((open, _)) if open == room);
                if !open || body.trim().is_empty() || !crate::mentions_fit(body, mentions) {
                    return None;
                }
                if let Some(to) = reply_to {
                    let known = open_items(s, room)
                        .is_some_and(|items| items.iter().any(|i| i.event_id.as_ref() == Some(to)));
                    if !known {
                        return None;
                    }
                }
                // `@room` needs the power to notify the room.
                let may_notify = s
                    .rooms
                    .iter()
                    .find(|r| r.id == *room)
                    .is_some_and(|r| r.can_notify_room);
                let mentions = mentions
                    .iter()
                    .filter(|m| may_notify || m.target != crate::MentionTarget::Everyone)
                    .cloned()
                    .collect();
                Some(Command::SendMentions {
                    room: room.clone(),
                    body: body.clone(),
                    mentions,
                    reply_to: reply_to.clone(),
                    spoiler,
                })
            }
            Command::OpenKnock { ref room } => {
                if !room.knock {
                    return None;
                }
                let state = if s.knocked.contains(&room.id) {
                    KnockState::Pending
                } else {
                    KnockState::Editing
                };
                s.knock = Some(KnockDialog {
                    room: room.clone(),
                    state,
                });
                None
            }
            Command::CloseKnock => {
                s.knock = None;
                None
            }
            Command::Knock { ref room, .. } => {
                let d = s.knock.as_mut()?;
                if d.room.id != *room
                    || !matches!(d.state, KnockState::Editing | KnockState::Failed(_))
                {
                    return None;
                }
                d.state = KnockState::Sending;
                Some(cmd)
            }
            Command::ApproveKnock { ref room, ref user }
            | Command::DenyKnock {
                ref room, ref user, ..
            } => {
                let open = matches!(&s.timeline, Some((open, _)) if open == room);
                let allowed = s.knock_requests.as_ref().is_some_and(|k| {
                    k.room == *room
                        && k.of(user).is_some()
                        && if matches!(cmd, Command::ApproveKnock { .. }) {
                            k.can_invite
                        } else {
                            k.can_kick
                        }
                });
                if !open || !allowed || !s.pending.insert(PendingOp::AnswerKnock) {
                    return None;
                }
                s.errors.remove(&PendingOp::AnswerKnock);
                Some(cmd)
            }
            Command::ListMembers { ref room } => {
                let open = matches!(&s.timeline, Some((open, _)) if open == room);
                let loaded = matches!(&s.members, Some((r, _)) if r == room);
                (open && !loaded).then_some(cmd)
            }
            Command::MarkRead { ref room, .. } => {
                // The saved choice decides public or private: wait for it.
                if !s.read_settings_loaded {
                    return None;
                }
                let newest = open_items(s, room)?
                    .iter()
                    .rev()
                    .find_map(|i| i.event_id.clone())?;
                let seen = (room.clone(), newest.clone());
                if s.read_up_to.as_ref() == Some(&seen) {
                    return None;
                }
                s.read_up_to = Some(seen);
                Some(Command::MarkRead {
                    room: room.clone(),
                    up_to: Some(newest),
                    private: !s.send_read_receipts,
                })
            }
            Command::MarkSpaceRead { space, .. } => {
                // The saved choice decides public or private: wait for it.
                if !s.read_settings_loaded {
                    return None;
                }
                let rooms: Vec<RoomId> = s
                    .rooms
                    .iter()
                    .filter(|r| {
                        r.membership == crate::model::Membership::Joined
                            && r.parent_spaces.contains(&space)
                            && (r.unread > 0 || r.marked_unread)
                    })
                    .map(|r| r.id.clone())
                    .collect();
                (!rooms.is_empty()).then(|| Command::MarkSpaceRead {
                    space,
                    rooms,
                    private: !s.send_read_receipts,
                })
            }
            Command::SetMarkedUnread { ref room, unread } => {
                let known = s
                    .rooms
                    .iter()
                    .find(|r| r.id == *room)
                    .is_some_and(|r| r.marked_unread != unread);
                known.then_some(cmd)
            }
            Command::SetRoomTag { ref room, tag } => {
                let known = s.rooms.iter().any(|r| r.id == *room);
                (known && s.room_tags.get(room).copied() != tag).then_some(cmd)
            }
            Command::JoinSuccessor { ref room } => {
                if crate::successor_of(s, room).is_none() || !s.successor_joins.insert(room.clone())
                {
                    return None;
                }
                s.successor_errors.remove(room);
                Some(cmd)
            }
            Command::SetRoomNotificationMode { ref room, mode } => {
                let known = s.rooms.iter().any(|r| r.id == *room);
                (known && s.room_modes.get(room).copied() != mode).then_some(cmd)
            }
            Command::SetDefaultNotificationMode { dm, mode } => {
                // Mute is a per-room choice; the defaults are all or mentions.
                let same = s
                    .push_rules
                    .as_ref()
                    .is_some_and(|p| (if dm { p.dm_default } else { p.group_default }) == mode);
                (mode != crate::NotificationMode::Mute && !same).then_some(cmd)
            }
            Command::AddKeyword(ref k) => {
                let k = crate::clean_keyword(k)?;
                let has = s
                    .push_rules
                    .as_ref()
                    .is_some_and(|p| p.keywords.contains(&k));
                (!has).then_some(Command::AddKeyword(k))
            }
            Command::RemoveKeyword(ref k) => {
                let has = s
                    .push_rules
                    .as_ref()
                    .is_some_and(|p| p.keywords.contains(k));
                has.then_some(cmd)
            }
            Command::SetRoomMentionNotify(on) => {
                let same = s.push_rules.as_ref().is_some_and(|p| p.room_mention == on);
                (!same).then_some(cmd)
            }
            Command::SetSendReadReceipts(on) => {
                if s.read_settings_loaded && s.send_read_receipts == on {
                    return None;
                }
                s.send_read_receipts = on;
                s.read_settings_loaded = true;
                Some(cmd)
            }
            Command::ToggleReaction {
                ref room,
                ref item,
                ref key,
            } => {
                let ok = !key.trim().is_empty()
                    && open_item(s, room, item).is_some_and(TimelineItem::is_remote);
                if !ok {
                    return None;
                }
                start_item_op(s, item, ItemOpKind::React);
                Some(cmd)
            }
            Command::EditMessage {
                ref room,
                ref item,
                ref body,
            } => {
                let found = open_item(s, room, item)?;
                // An unchanged text is not an edit.
                let same = found.body.text() == Some(body.as_str());
                if !found.can_edit || same || body.trim().is_empty() {
                    return None;
                }
                start_item_op(s, item, ItemOpKind::Edit);
                Some(cmd)
            }
            Command::OpenEditHistory {
                ref room,
                ref item,
                ref event,
            } => {
                let found = open_item(s, room, item)?;
                if !found.edited || found.event_id.as_ref() != Some(event) {
                    return None;
                }
                s.edit_history = Some(EditHistory {
                    room: room.clone(),
                    item: item.clone(),
                    state: EditHistoryState::Loading,
                });
                Some(cmd)
            }
            Command::OpenPollDialog { ref room } => {
                open_items(s, room)?;
                s.poll_dialog = Some(crate::PollDialog {
                    room: room.clone(),
                    state: crate::PollDialogState::Editing { problem: None },
                });
                None
            }
            Command::ClosePollDialog => {
                s.poll_dialog = None;
                None
            }
            Command::OpenPowerLevels {
                ref room,
                ref member,
            } => {
                if !s.rooms.iter().any(|r| r.id == *room) {
                    return None;
                }
                s.power_levels = Some(crate::PowerDialog {
                    room: room.clone(),
                    member: member.clone(),
                    loaded: None,
                    state: crate::PowerDialogState::Loading,
                });
                Some(cmd)
            }
            Command::ClosePowerLevels => {
                s.power_levels = None;
                None
            }
            Command::DismissPowerWarning => {
                if let Some(d) = s.power_levels.as_mut()
                    && matches!(d.state, crate::PowerDialogState::Confirm(_))
                {
                    d.state = crate::PowerDialogState::Editing { problem: None };
                }
                None
            }
            Command::SavePowerLevels {
                ref room,
                ref draft,
                confirmed,
            } => {
                let d = s.power_levels.as_mut().filter(|d| d.room == *room)?;
                if !d.editable() && !matches!(d.state, crate::PowerDialogState::Confirm(_)) {
                    return None;
                }
                let loaded = d.loaded.as_ref().filter(|l| l.editable)?;
                let change = match crate::power::check(&loaded.levels, &loaded.own, draft) {
                    Ok(change) => change,
                    Err(problem) => {
                        d.state = crate::PowerDialogState::Editing {
                            problem: Some(problem),
                        };
                        return None;
                    }
                };
                if change.is_empty() {
                    s.power_levels = None;
                    return None;
                }
                if !confirmed
                    && let Some(w) = crate::power::warning(&loaded.levels, &loaded.own, &change)
                {
                    d.state = crate::PowerDialogState::Confirm(w);
                    return None;
                }
                d.state = crate::PowerDialogState::Saving;
                Some(Command::SetPowerLevels {
                    room: room.clone(),
                    change,
                })
            }
            Command::SetPowerLevels { .. } => None,
            Command::CreatePoll { ref room, ref poll } => {
                let dialog = s.poll_dialog.as_mut().filter(|d| d.room == *room)?;
                if dialog.state == crate::PollDialogState::Sending {
                    return None;
                }
                if let Some(problem) = poll.problem() {
                    dialog.state = crate::PollDialogState::Editing {
                        problem: Some(problem),
                    };
                    return None;
                }
                dialog.state = crate::PollDialogState::Sending;
                Some(Command::CreatePoll {
                    room: room.clone(),
                    poll: poll.trimmed(),
                })
            }
            Command::VotePoll {
                ref room,
                ref item,
                ref answer,
            } => {
                let found = open_or_thread_item(s, room, item)?;
                let TimelineBody::Poll(poll) = &found.body else {
                    return None;
                };
                let known = poll.answers.iter().any(|a| a.id == *answer);
                let same = poll.own_vote() == Some(answer.as_str());
                if !found.is_remote() || poll.ended || !known || same {
                    return None;
                }
                start_item_op(s, item, ItemOpKind::Vote);
                Some(cmd)
            }
            Command::EndPoll { ref room, ref item } => {
                let found = open_or_thread_item(s, room, item)?;
                if !can_end_poll(s, room, found) {
                    return None;
                }
                start_item_op(s, item, ItemOpKind::EndPoll);
                Some(cmd)
            }
            Command::CloseEditHistory => {
                s.edit_history = None;
                None
            }
            Command::OpenForward { ref room, ref item } => {
                let found = open_item(s, room, item)?;
                if !can_forward(found) {
                    return None;
                }
                s.forward = Some(ForwardDialog {
                    room: room.clone(),
                    item: item.clone(),
                    state: ForwardState::Picking,
                });
                None
            }
            Command::CloseForward => {
                s.forward = None;
                None
            }
            Command::OpenModeration {
                ref room,
                ref user,
                action,
            } => {
                let open = matches!(&s.timeline, Some((open, _)) if open == room);
                let may = s
                    .moderation
                    .as_ref()
                    .is_some_and(|m| m.room == *room && m.allows(action, user));
                if !open || !may {
                    return None;
                }
                let name = s
                    .members
                    .iter()
                    .flat_map(|(_, list)| list)
                    .chain(s.moderation.iter().flat_map(|m| &m.banned))
                    .find(|m| m.user == *user)
                    .and_then(|m| m.name.clone());
                s.moderation_dialog = Some(ModerationDialog {
                    room: room.clone(),
                    user: user.clone(),
                    name,
                    action,
                    state: DialogState::Editing,
                });
                None
            }
            Command::CloseModeration => {
                s.moderation_dialog = None;
                None
            }
            Command::Moderate {
                ref room,
                ref user,
                action,
                ..
            } => {
                let open = s.moderation_dialog.as_ref().is_some_and(|d| {
                    d.room == *room
                        && d.user == *user
                        && d.action == action
                        && d.state != DialogState::Sending
                });
                let may = s
                    .moderation
                    .as_ref()
                    .is_some_and(|m| m.room == *room && m.allows(action, user));
                if !open || !may {
                    return None;
                }
                if let Some(d) = s.moderation_dialog.as_mut() {
                    d.state = DialogState::Sending;
                }
                Some(cmd)
            }
            Command::OpenAddToSpace { ref space } => {
                if !may_add_children(s, space) {
                    return None;
                }
                s.space_children = Some(SpaceChildrenDialog::Add(AddToSpace {
                    space: space.clone(),
                    filter: String::new(),
                    selected: BTreeSet::new(),
                    state: DialogState::Editing,
                }));
                None
            }
            Command::SetAddToSpaceFilter(ref filter) => {
                if let Some(SpaceChildrenDialog::Add(d)) = s.space_children.as_mut() {
                    d.filter.clone_from(filter);
                }
                None
            }
            Command::ToggleAddToSpace { ref room } => {
                if let Some(SpaceChildrenDialog::Add(d)) = s.space_children.as_mut()
                    && d.state != DialogState::Sending
                    && !d.selected.remove(room)
                    && crate::model::space_candidates(&s.rooms, &d.space, "")
                        .iter()
                        .any(|r| r.id == *room)
                {
                    d.selected.insert(room.clone());
                }
                None
            }
            Command::OpenRemoveFromSpace {
                ref space,
                ref room,
            } => {
                let inside = s
                    .rooms
                    .iter()
                    .any(|r| r.id == *room && r.parent_spaces.contains(space));
                if !inside || !may_add_children(s, space) {
                    return None;
                }
                s.space_children = Some(SpaceChildrenDialog::Remove(RemoveFromSpace {
                    space: space.clone(),
                    room: room.clone(),
                    state: DialogState::Editing,
                }));
                None
            }
            Command::CloseSpaceChildren => {
                s.space_children = None;
                None
            }
            Command::AddToSpace { ref space, .. } => {
                if !may_add_children(s, space) {
                    return None;
                }
                let Some(SpaceChildrenDialog::Add(d)) = s.space_children.as_mut() else {
                    return None;
                };
                if d.space != *space || d.state == DialogState::Sending || d.selected.is_empty() {
                    return None;
                }
                d.state = DialogState::Sending;
                Some(Command::AddToSpace {
                    space: space.clone(),
                    rooms: d.selected.iter().cloned().collect(),
                })
            }
            Command::RemoveFromSpace {
                ref space,
                ref room,
            } => {
                if !may_add_children(s, space) {
                    return None;
                }
                let Some(SpaceChildrenDialog::Remove(d)) = s.space_children.as_mut() else {
                    return None;
                };
                if d.space != *space || d.room != *room || d.state == DialogState::Sending {
                    return None;
                }
                d.state = DialogState::Sending;
                Some(cmd)
            }
            Command::OpenReport {
                ref room,
                ref target,
            } => {
                let known = match target {
                    ReportTarget::Room => matches!(&s.timeline, Some((open, _)) if open == room),
                    ReportTarget::Event(event) => open_items(s, room).is_some_and(|items| {
                        items.iter().any(|i| i.event_id.as_ref() == Some(event))
                    }),
                };
                if !known {
                    return None;
                }
                s.report = Some(ReportDialog {
                    room: room.clone(),
                    target: target.clone(),
                    state: DialogState::Editing,
                });
                None
            }
            Command::CloseReport => {
                s.report = None;
                None
            }
            Command::OpenIgnore { ref user, ignore } => {
                let own = s
                    .active_account
                    .as_ref()
                    .is_none_or(|a| a.as_str() == user.as_str());
                if own || s.ignored_users.contains(user) == ignore {
                    return None;
                }
                let name = s
                    .members
                    .iter()
                    .flat_map(|(_, list)| list)
                    .find(|m| m.user == *user)
                    .and_then(|m| m.name.clone());
                s.ignore_dialog = Some(crate::IgnoreDialog {
                    user: user.clone(),
                    name,
                    ignore,
                    state: DialogState::Editing,
                });
                None
            }
            Command::CloseIgnore => {
                s.ignore_dialog = None;
                None
            }
            Command::SetIgnored { ref user, ignore } => {
                let d = s.ignore_dialog.as_mut().filter(|d| {
                    d.user == *user && d.ignore == ignore && d.state != DialogState::Sending
                })?;
                d.state = DialogState::Sending;
                Some(cmd)
            }
            Command::Report {
                ref room,
                ref target,
                ..
            } => {
                let open = s.report.as_ref().is_some_and(|d| {
                    d.room == *room && d.target == *target && d.state != DialogState::Sending
                });
                if !open {
                    return None;
                }
                if let Some(d) = s.report.as_mut() {
                    d.state = DialogState::Sending;
                }
                Some(cmd)
            }
            Command::OpenLocation { ref room } => {
                if !matches!(&s.timeline, Some((open, _)) if open == room) {
                    return None;
                }
                s.location = Some(LocationDialog {
                    room: room.clone(),
                    state: LocationState::Editing,
                });
                None
            }
            Command::CloseLocation => {
                s.location = None;
                None
            }
            Command::SendLocation {
                ref room,
                ref geo_uri,
                ..
            } => {
                let open = matches!(&s.timeline, Some((open, _)) if open == room)
                    && s.location
                        .as_ref()
                        .is_some_and(|d| d.room == *room && d.state != LocationState::Sending);
                if !open || Coordinates::parse_geo(geo_uri).is_err() {
                    return None;
                }
                if let Some(d) = s.location.as_mut() {
                    d.state = LocationState::Sending;
                }
                Some(cmd)
            }
            Command::ForwardMessage {
                ref room,
                ref item,
                ref to,
            } => {
                let open = s.forward.as_ref().is_some_and(|f| {
                    f.room == *room
                        && f.item == *item
                        && !matches!(f.state, ForwardState::Sending(_))
                });
                let joined = s
                    .rooms
                    .iter()
                    .any(|r| r.id == *to && r.membership == crate::model::Membership::Joined);
                if !open || !joined || !open_item(s, room, item).is_some_and(can_forward) {
                    return None;
                }
                if let Some(f) = s.forward.as_mut() {
                    f.state = ForwardState::Sending(to.clone());
                }
                Some(cmd)
            }
            Command::PinMessage {
                ref room,
                ref event,
            }
            | Command::UnpinMessage {
                ref room,
                ref event,
            } => {
                let open = matches!(&s.timeline, Some((r, _)) if r == room);
                let may = s.rooms.iter().any(|r| r.id == *room && r.can_pin);
                let pinned = s.is_pinned(event);
                let wanted = matches!(cmd, Command::PinMessage { .. }) != pinned;
                if !open || !may || !wanted {
                    return None;
                }
                if let Some(p) = s.pins.as_mut() {
                    p.error = None;
                }
                Some(cmd)
            }
            Command::OpenRoomSettings { ref room } => {
                let space = s.spaces.iter().any(|space| space.id == *room);
                if !space && !matches!(&s.timeline, Some((r, _)) if r == room) {
                    return None;
                }
                crate::room_settings::open(&mut s.room_settings, room, space);
                // The open room's watcher has reported its settings. Anything else has to
                // be read: a space, or the open room after a space's dialog took its place.
                let unread = s
                    .room_settings
                    .as_ref()
                    .is_some_and(|p| p.settings.is_none());
                unread.then_some(cmd)
            }
            Command::CloseRoomSettings => {
                let open_room = |room: &RoomId| matches!(&s.timeline, Some((r, _)) if r == room);
                if s.room_settings
                    .as_ref()
                    .is_some_and(|p| !open_room(&p.room))
                {
                    // Nothing reports the settings of a space once its dialog is closed.
                    s.room_settings = None;
                    return Some(cmd);
                }
                crate::room_settings::close(&mut s.room_settings);
                None
            }
            Command::AskRoomEncryption { ask } => {
                crate::room_settings::ask_encryption(&mut s.room_settings, ask);
                None
            }
            Command::PickRoomAvatar { ref room, .. } => {
                let p = s.room_settings.as_ref().filter(|p| p.room == *room)?;
                p.can_change(crate::SettingsField::Avatar).then_some(cmd)
            }
            Command::ChangeRoomSetting {
                ref room,
                ref change,
            } => {
                let change = crate::room_settings::prepare(
                    &mut s.room_settings,
                    room,
                    change,
                    s.server_restricted,
                )?;
                Some(Command::ChangeRoomSetting {
                    room: room.clone(),
                    change,
                })
            }
            Command::JumpToEvent {
                ref room,
                ref event,
            } => {
                let items = open_items(s, room)?;
                if items.iter().any(|i| i.event_id.as_ref() == Some(event)) {
                    // Loaded: the UI scrolls by itself, and an older jump is over.
                    s.jump = None;
                    return None;
                }
                // One load at a time per message. A failed one may be tried again.
                if s.jump
                    .as_ref()
                    .is_some_and(|j| j.room == *room && j.event == *event && j.error.is_none())
                {
                    return None;
                }
                s.jump = Some(Jump {
                    room: room.clone(),
                    event: event.clone(),
                    error: None,
                });
                Some(cmd)
            }
            Command::DeleteMessage { ref room, ref item } => {
                if !open_item(s, room, item).is_some_and(|i| i.own) {
                    return None;
                }
                // One delete at a time per message.
                if matches!(
                    s.item_ops.get(item),
                    Some(ItemOp {
                        kind: ItemOpKind::Delete,
                        error: None
                    })
                ) {
                    return None;
                }
                start_item_op(s, item, ItemOpKind::Delete);
                Some(cmd)
            }
            Command::DismissItemError { ref item } => {
                if matches!(s.item_ops.get(item), Some(op) if op.error.is_some()) {
                    s.item_ops.remove(item);
                }
                None
            }
            Command::AttachFile { ref room, .. } => {
                let open = matches!(&s.timeline, Some((open, _)) if open == room);
                open.then_some(cmd)
            }
            Command::SendFile { ref room, .. } | Command::SendPicture { ref room, .. } => {
                let open = matches!(&s.timeline, Some((open, _)) if open == room);
                if !open {
                    return None;
                }
                // Reading and queueing the file takes a moment; the local echo follows.
                s.errors.remove(&PendingOp::SendFile);
                s.pending.insert(PendingOp::SendFile);
                Some(cmd)
            }
            Command::LoadAvatar { ref mxc } => {
                // Asked for once: a picture that failed stays initials, so a row drawn again
                // does not ask the server again.
                if !mxc.starts_with("mxc://") || s.avatars.contains_key(mxc) {
                    return None;
                }
                s.avatars.insert(mxc.clone(), MediaState::Loading);
                Some(cmd)
            }
            Command::LoadMedia {
                ref room,
                ref media,
            } => {
                let open = matches!(&s.timeline, Some((open, _)) if open == room);
                // Loading or loaded already. A failed load can be asked for again.
                let have = matches!(
                    s.media.get(media),
                    Some(MediaState::Loading | MediaState::Ready(_))
                );
                if !open || have {
                    return None;
                }
                s.media.insert(media.clone(), MediaState::Loading);
                Some(cmd)
            }
            Command::SaveAttachment { ref room, ref item } => {
                let attached = open_item(s, room, item)
                    .filter(|i| {
                        matches!(
                            &i.body,
                            TimelineBody::File(a) | TimelineBody::Image(a) if a.media.is_some()
                        ) || matches!(&i.body, TimelineBody::Audio(a) if a.file.media.is_some())
                            || matches!(&i.body, TimelineBody::Video(v) if v.file.media.is_some())
                    })
                    .is_some();
                if !attached || s.saves.get(item) == Some(&SaveState::Saving) {
                    return None;
                }
                s.saves.insert(item.clone(), SaveState::Saving);
                Some(cmd)
            }
            Command::PlayAudio { ref room, ref item } => {
                // Play tries the speakers again for every clip they failed.
                s.playback.clear_output_failures();
                let clip = open_item(s, room, item).and_then(|i| match &i.body {
                    TimelineBody::Audio(a) => {
                        a.file.media.clone().map(|m| (m, a.duration_ms, false))
                    }
                    TimelineBody::Video(v) => {
                        v.file.media.clone().map(|m| (m, v.duration_ms, true))
                    }
                    _ => None,
                });
                let (media, duration, video) = clip?;
                match s.playback.play(room, item, &media, duration)? {
                    crate::playback::PlayerOrder::Start { media, from_ms } if video => {
                        Some(Command::StartVideo {
                            room: room.clone(),
                            media,
                            from_ms,
                        })
                    }
                    crate::playback::PlayerOrder::Start { media, from_ms } => {
                        Some(Command::StartAudio {
                            room: room.clone(),
                            media,
                            from_ms,
                        })
                    }
                    _ => None,
                }
            }
            Command::PauseAudio => s.playback.pause().map(|_| cmd),
            Command::SeekAudio {
                ref item,
                position_ms,
            } => match s.playback.seek(item, position_ms)? {
                crate::playback::PlayerOrder::Seek(ms) => Some(Command::SeekAudio {
                    item: item.clone(),
                    position_ms: ms,
                }),
                _ => None,
            },
            Command::StopAudio => s.playback.stop().map(|_| cmd),
            Command::SetVideoMuted(on) => {
                if s.playback.video_muted == on {
                    return None;
                }
                s.playback.video_muted = on;
                Some(cmd)
            }
            Command::StartAudio { .. }
            | Command::LoadAudio { .. }
            | Command::StartVideo { .. }
            | Command::LoadVideo { .. } => Some(cmd),
            Command::StartRecording {
                ref room,
                ref thread,
            } => {
                let open = matches!(&s.timeline, Some((open, _)) if open == room);
                if !open || s.recording.is_some() {
                    return None;
                }
                s.recording = Some(
                    crate::recording::VoiceRecording::new(room.clone()).in_thread(thread.clone()),
                );
                // The error of the voice message before is old news.
                s.errors.remove(&PendingOp::SendVoice);
                Some(cmd)
            }
            Command::CancelRecording => s.recording.take().map(|_| cmd),
            Command::SendRecording => {
                if !s.recording.as_ref()?.can_send() {
                    return None;
                }
                s.recording = None;
                s.errors.remove(&PendingOp::SendVoice);
                s.pending.insert(PendingOp::SendVoice);
                Some(cmd)
            }
            Command::SendVoice { ref room, .. } => {
                let open = matches!(&s.timeline, Some((open, _)) if open == room);
                if !open {
                    // The room was left while encoding: nothing is sent.
                    s.pending.remove(&PendingOp::SendVoice);
                    return None;
                }
                Some(cmd)
            }
            Command::RequestSelfVerification
            | Command::RequestUserVerification { .. }
            | Command::RequestDeviceVerification { .. } => {
                // One flow at a time. A finished flow the user has not
                // dismissed does not block a new one.
                if s.trust.flow_open() || s.pending.contains(&PendingOp::RequestVerification) {
                    return None;
                }
                // Verifying other people is off unless the user turned it on.
                if matches!(cmd, Command::RequestUserVerification { .. }) && !s.peer_verification {
                    return None;
                }
                if let Command::RequestDeviceVerification { device } = &cmd
                    && !s
                        .trust
                        .sessions
                        .iter()
                        .any(|x| x.device_id == *device && !x.this_session)
                {
                    return None;
                }
                s.trust.verification = None;
                s.cancel_on_arrival = false;
                s.verify_from = match (&cmd, &s.side_panel) {
                    (Command::RequestUserVerification { user }, Some(SidePanel::User(open)))
                        if open == user =>
                    {
                        Some(user.clone())
                    }
                    _ => None,
                };
                s.side_panel = Some(SidePanel::Verification);
                s.pending.insert(PendingOp::RequestVerification);
                s.errors.remove(&PendingOp::RequestVerification);
                Some(cmd)
            }
            Command::AcceptVerification => {
                let ok = matches!(
                    &s.trust.verification,
                    Some(v) if v.incoming && v.phase == VerificationPhase::Requested
                );
                if ok {
                    s.side_panel = Some(SidePanel::Verification);
                }
                ok.then_some(cmd)
            }
            Command::StartSas => match &mut s.trust.verification {
                Some(v) if v.phase.choosing() => {
                    // Show the wait in the same frame. The adapter sends the phase back if
                    // the start fails.
                    v.phase = VerificationPhase::SasStarting;
                    Some(cmd)
                }
                _ => None,
            },
            Command::ScanVerificationQr(ref data) => {
                let ok = !data.is_empty()
                    && matches!(&s.trust.verification, Some(v) if v.phase.choosing())
                    && s.pending.insert(PendingOp::ScanVerificationQr);
                if !ok {
                    return None;
                }
                s.errors.remove(&PendingOp::ScanVerificationQr);
                Some(cmd)
            }
            Command::ConfirmQrScanned => match &mut s.trust.verification {
                Some(v) if v.phase == VerificationPhase::QrScannedByOther => {
                    // Show the wait in the same frame.
                    v.phase = VerificationPhase::WaitingForOther;
                    Some(cmd)
                }
                _ => None,
            },
            Command::DenyQrScanned => {
                let ok = matches!(
                    &s.trust.verification,
                    Some(v) if v.phase == VerificationPhase::QrScannedByOther
                );
                ok.then_some(cmd)
            }
            Command::StartQrScan(purpose) => {
                let ok = s.qr_scan != Some(purpose)
                    && match purpose {
                        QrPurpose::Verification => {
                            matches!(&s.trust.verification, Some(v) if v.phase.choosing())
                        }
                        // The sign-in screen also shows while a second account is added.
                        QrPurpose::Login => s.login_methods.is_some(),
                        QrPurpose::LinkDevice => s.active_account.is_some(),
                    };
                if !ok {
                    return None;
                }
                s.qr_scan = Some(purpose);
                s.errors.remove(&PendingOp::QrScan);
                Some(cmd)
            }
            Command::StopQrScan => s.qr_scan.take().map(|_| cmd),
            Command::ConfirmSas => match &mut s.trust.verification {
                Some(v) if matches!(v.phase, VerificationPhase::Sas { .. }) => {
                    // Show the wait in the same frame.
                    v.phase = VerificationPhase::WaitingForOther;
                    Some(cmd)
                }
                _ => None,
            },
            Command::MismatchSas => {
                let ok = matches!(
                    &s.trust.verification,
                    Some(v) if matches!(v.phase, VerificationPhase::Sas { .. })
                );
                ok.then_some(cmd)
            }
            Command::CancelVerification => {
                if let Some(v) = s
                    .trust
                    .verification
                    .as_ref()
                    .filter(|_| s.trust.flow_open())
                {
                    s.cancelled_by_us = Some(v.id.clone());
                    Some(cmd)
                } else if s.pending.contains(&PendingOp::RequestVerification) {
                    // Still being made: stop it, and cancel any flow that is already on its way.
                    s.cancel_on_arrival = true;
                    Some(cmd)
                } else {
                    None
                }
            }
            Command::AddAccount => {
                if s.auth == AuthState::Ready && s.active_account.is_some() {
                    s.login_methods = None;
                    s.auth = AuthState::SignedOut {
                        pending: false,
                        error: None,
                    };
                }
                None
            }
            Command::OpenNotices => {
                let active = s.active_account.clone();
                for n in s
                    .notices
                    .iter_mut()
                    .filter(|n| Some(&n.account) == active.as_ref())
                {
                    n.read = true;
                    if n.kind.remembered_read()
                        && !s
                            .read_notices
                            .iter()
                            .any(|(a, k)| a == &n.account && k == &n.kind)
                    {
                        s.read_notices.push((n.account.clone(), n.kind.clone()));
                    }
                }
                None
            }
            Command::DismissNotice(id) => {
                let active = s.active_account.clone();
                s.notices.retain(|n| {
                    !(n.id == id && Some(&n.account) == active.as_ref() && !n.kind.actionable())
                });
                None
            }
            Command::OpenUserPanel(ref user) => {
                if verification_owns_panel(s) {
                    return None;
                }
                s.side_panel = Some(SidePanel::User(user.clone()));
                Some(cmd)
            }
            Command::OpenMembers => {
                if verification_owns_panel(s) || s.timeline.is_none() {
                    return None;
                }
                s.side_panel = Some(SidePanel::Members);
                Some(cmd)
            }
            Command::OpenThread { ref room, ref root } => {
                // Only a message the server has starts a thread.
                let known = open_items(s, room)
                    .is_some_and(|items| items.iter().any(|i| i.event_id.as_ref() == Some(root)))
                    // The thread list names roots the main timeline has not paginated yet.
                    || matches!(&s.threads, Some((r, rows)) if r == room && rows.iter().any(|t| t.root == *root));
                if verification_owns_panel(s) || !known {
                    return None;
                }
                s.side_panel = Some(SidePanel::Thread { root: root.clone() });
                if !matches!(&s.thread, Some(t) if t.room == *room && t.root == *root) {
                    s.thread = Some(OpenThread {
                        room: room.clone(),
                        root: root.clone(),
                        items: Vec::new(),
                        read_up_to: None,
                    });
                }
                Some(cmd)
            }
            Command::OpenThreads { ref room } => {
                if verification_owns_panel(s) || open_items(s, room).is_none() {
                    return None;
                }
                s.side_panel = Some(SidePanel::Threads);
                Some(cmd)
            }
            Command::LoadMoreThreads { ref room } => {
                let open = matches!(&s.threads, Some((r, _)) if r == room);
                if !open
                    || matches!(
                        s.threads_paging,
                        crate::model::ThreadsPaging::Loading | crate::model::ThreadsPaging::End
                    )
                {
                    return None;
                }
                s.threads_paging = crate::model::ThreadsPaging::Loading;
                Some(cmd)
            }
            Command::LoadOlder { ref room } => {
                let open = matches!(&s.timeline, Some((r, _)) if r == room);
                if !open
                    || matches!(
                        s.history,
                        crate::model::HistoryPaging::Loading | crate::model::HistoryPaging::Start
                    )
                {
                    return None;
                }
                s.history = crate::model::HistoryPaging::Loading;
                Some(cmd)
            }
            Command::OpenRoomSearch { ref room } => {
                if verification_owns_panel(s) || open_items(s, room).is_none() {
                    return None;
                }
                s.side_panel = Some(SidePanel::Search);
                let local = room_encrypted(s, room);
                match &mut s.room_search {
                    Some(search) if search.room == *room => search.local |= local,
                    _ => {
                        s.room_search = Some(RoomSearch {
                            room: room.clone(),
                            term: String::new(),
                            local,
                            hits: Vec::new(),
                            next_batch: None,
                            loaded: false,
                        });
                    }
                }
                None
            }
            Command::SearchRoom {
                ref room, ref term, ..
            } => {
                let search = s.room_search.as_mut().filter(|x| x.room == *room)?;
                let term = term.trim().to_owned();
                search.term.clone_from(&term);
                search.hits.clear();
                search.next_batch = None;
                search.loaded = false;
                s.errors.remove(&PendingOp::SearchRoom);
                if term.is_empty() {
                    s.pending.remove(&PendingOp::SearchRoom);
                    return None;
                }
                s.pending.insert(PendingOp::SearchRoom);
                Some(Command::SearchRoom {
                    room: room.clone(),
                    term,
                    from: None,
                })
            }
            Command::SearchRoomMore { ref room } => {
                let busy = s.pending.contains(&PendingOp::SearchRoom);
                let search = s.room_search.as_ref().filter(|x| x.room == *room)?;
                let from = search
                    .next_batch
                    .clone()
                    .filter(|_| !busy && search.loaded)?;
                let term = search.term.clone();
                s.errors.remove(&PendingOp::SearchRoom);
                s.pending.insert(PendingOp::SearchRoom);
                Some(Command::SearchRoom {
                    room: room.clone(),
                    term,
                    from: Some(from),
                })
            }
            Command::SendThreadReply {
                ref room,
                ref root,
                ref body,
                ref mentions,
                spoiler,
            } => {
                // Nothing loaded yet means the adapter has no thread timeline to send into:
                // the send would be lost, so it waits and the draft stays.
                let open = matches!(&s.thread,
                    Some(t) if t.room == *room && t.root == *root && !t.items.is_empty());
                if !open || body.trim().is_empty() || !crate::mentions_fit(body, mentions) {
                    return None;
                }
                let may_notify = s
                    .rooms
                    .iter()
                    .find(|r| r.id == *room)
                    .is_some_and(|r| r.can_notify_room);
                let mentions = mentions
                    .iter()
                    .filter(|m| may_notify || m.target != crate::MentionTarget::Everyone)
                    .cloned()
                    .collect();
                Some(Command::SendThreadReply {
                    room: room.clone(),
                    root: root.clone(),
                    body: body.clone(),
                    mentions,
                    spoiler,
                })
            }
            Command::MarkThreadRead {
                ref room, ref root, ..
            } => {
                if !s.read_settings_loaded {
                    return None;
                }
                let private = !s.send_read_receipts;
                let thread = s
                    .thread
                    .as_mut()
                    .filter(|t| t.room == *room && t.root == *root)?;
                let newest = thread.items.iter().rev().find_map(|i| i.event_id.clone())?;
                if thread.read_up_to.as_ref() == Some(&newest) {
                    return None;
                }
                thread.read_up_to = Some(newest.clone());
                Some(Command::MarkThreadRead {
                    room: room.clone(),
                    root: root.clone(),
                    up_to: Some(newest),
                    private,
                })
            }
            Command::CloseSidePanel => {
                let panel = s.side_panel.take();
                match (panel, &s.trust.verification) {
                    (Some(SidePanel::Verification), Some(v)) if v.phase.is_finished() => {
                        s.trust.verification = None;
                        Some(Command::DismissVerification)
                    }
                    (Some(SidePanel::Verification), Some(v)) => {
                        s.cancelled_by_us = Some(v.id.clone());
                        Some(Command::CancelVerification)
                    }
                    // The request is still on its way: whatever flow it makes is cancelled
                    // when it arrives.
                    // The adapter also stops a request that still waits for the other user
                    // and reports it finished, so a new request is not refused meanwhile.
                    (Some(SidePanel::Verification), None) => {
                        s.cancel_on_arrival = true;
                        s.pending
                            .contains(&PendingOp::RequestVerification)
                            .then_some(Command::CancelVerification)
                    }
                    // The adapter stops tracking the panel's user.
                    (Some(SidePanel::User(_)), _) => Some(Command::CloseSidePanel),
                    _ => None,
                }
            }
            Command::DismissVerification => {
                if matches!(&s.trust.verification, Some(v) if v.phase.is_finished()) {
                    s.trust.verification = None;
                    close_flow_panel(s);
                    Some(cmd)
                } else {
                    None
                }
            }
            Command::SignOutSession { ref device, .. } => {
                let other = s
                    .trust
                    .sessions
                    .iter()
                    .any(|x| x.device_id == *device && !x.this_session);
                if !other || !s.pending.insert(PendingOp::SignOutSession) {
                    return None;
                }
                s.errors.remove(&PendingOp::SignOutSession);
                Some(cmd)
            }
            Command::SetupRecovery | Command::ResetRecoveryKey => {
                let op = if matches!(cmd, Command::SetupRecovery) {
                    PendingOp::SetupRecovery
                } else {
                    PendingOp::ResetRecoveryKey
                };
                if !s.pending.insert(op) {
                    return None;
                }
                s.errors.remove(&op);
                Some(cmd)
            }
            Command::EnterRecoveryKey { ref key } => {
                if key.trim().is_empty() || !s.pending.insert(PendingOp::RecoverKey) {
                    return None;
                }
                s.errors.remove(&PendingOp::RecoverKey);
                Some(cmd)
            }
            Command::DismissRecoveryKey => {
                s.trust.recovery_key = None;
                None
            }
            Command::SetDehydration { enabled, ref key } => {
                let recovery = s.trust.recovery == crate::trust::Recovery::Enabled;
                let supported =
                    !matches!(s.trust.dehydration, crate::trust::Dehydration::Unsupported);
                if !recovery
                    || !supported
                    || (enabled && key.trim().is_empty())
                    || !s.pending.insert(PendingOp::SetDehydration)
                {
                    return None;
                }
                s.errors.remove(&PendingOp::SetDehydration);
                Some(cmd)
            }
            Command::PinIdentity { ref user } | Command::WithdrawVerification { ref user } => {
                s.identity_violation(user)?;
                let op = if matches!(cmd, Command::PinIdentity { .. }) {
                    PendingOp::PinIdentity
                } else {
                    PendingOp::WithdrawVerification
                };
                s.pending.insert(op);
                s.errors.remove(&op);
                Some(cmd)
            }
            Command::AddExtension { ref path } => {
                let path = path.trim().to_owned();
                if path.is_empty() || !s.pending.insert(PendingOp::AddExtension) {
                    return None;
                }
                s.errors.remove(&PendingOp::AddExtension);
                Some(Command::AddExtension { path })
            }
            Command::RemoveExtension { ref id } => {
                let i = s.extensions.iter().position(|e| e.id == *id)?;
                s.extensions.remove(i);
                s.panels.retain(|p| p.extension != *id);
                Some(cmd)
            }
            Command::EnableExtension { ref id } => {
                let e = s.extensions.iter_mut().find(|e| e.id == *id)?;
                if e.enabled || matches!(e.status, ExtStatus::Invalid(_)) {
                    return None;
                }
                e.enabled = true;
                Some(cmd)
            }
            Command::DisableExtension { ref id } => {
                let e = s.extensions.iter_mut().find(|e| e.id == *id)?;
                if !e.enabled {
                    return None;
                }
                e.enabled = false;
                if !matches!(e.status, ExtStatus::Invalid(_)) {
                    e.status = ExtStatus::Disabled;
                }
                s.panels.retain(|p| p.extension != *id);
                Some(cmd)
            }
            Command::GrantCapability {
                ref id,
                capability,
                ref room,
            } => {
                if capability.room_scoped() != room.is_some() {
                    return None;
                }
                let e = s.extensions.iter_mut().find(|e| e.id == *id)?;
                let g = e
                    .capabilities
                    .iter_mut()
                    .find(|g| g.capability == capability)?;
                match room {
                    Some(room) if !g.rooms.contains(room) => g.rooms.push(room.clone()),
                    Some(_) => return None,
                    None if g.granted => return None,
                    None => {}
                }
                g.granted = true;
                Some(cmd)
            }
            Command::RevokeCapability {
                ref id,
                capability,
                ref room,
            } => {
                let e = s.extensions.iter_mut().find(|e| e.id == *id)?;
                let g = e
                    .capabilities
                    .iter_mut()
                    .find(|g| g.capability == capability)?;
                if !g.granted {
                    return None;
                }
                match room {
                    Some(room) if capability.room_scoped() && g.rooms.contains(room) => {
                        g.rooms.retain(|r| r != room);
                    }
                    Some(_) => return None,
                    None => g.rooms.clear(),
                }
                g.granted = !g.rooms.is_empty();
                if capability == Capability::Panel && !g.granted {
                    s.panels.retain(|p| p.extension != *id);
                }
                Some(cmd)
            }
            Command::RestartExtension { ref id } => {
                let e = s.extensions.iter().find(|e| e.id == *id)?;
                if !e.enabled || !matches!(e.status, ExtStatus::Stopped(_)) {
                    return None;
                }
                Some(cmd)
            }
            Command::PanelButton { ref id, ref button } => {
                let panel = s.panels.iter().find(|p| p.extension == *id)?;
                panel
                    .items
                    .iter()
                    .any(|i| matches!(i, PanelItem::Button { id, .. } if id == button))
                    .then_some(cmd)
            }
            Command::JoinCall { ref room } => {
                let known = s.rooms.iter().any(|r| r.id == *room && !r.is_invited());
                let same = matches!(
                    &s.active_call,
                    Some(c) if c.room == *room && !matches!(c.state, CallPhase::Failed(..))
                );
                if s.active_account.is_none() || !known || same {
                    return None;
                }
                s.pending.insert(PendingOp::JoinCall);
                s.errors.remove(&PendingOp::JoinCall);
                // The call takes the microphone over, and Settings shows its level instead.
                if std::mem::take(&mut s.mic_test) {
                    s.forwards.push(Command::TestMicrophone(false));
                }
                // And the speakers, from an echo setup.
                crate::echo_setup::stop(s);
                // Joining another call replaces this one: the app leaves it first.
                s.active_call = Some(ActiveCall {
                    room: room.clone(),
                    state: CallPhase::Connecting,
                    muted: false,
                    deafened: false,
                    camera_on: false,
                    screen_sharing: false,
                    participants: Vec::new(),
                });
                Some(cmd)
            }
            Command::LeaveCall => {
                let was = s.active_call.take()?;
                s.screen_sources = None;
                for op in [
                    PendingOp::JoinCall,
                    PendingOp::Camera,
                    PendingOp::ScreenShare,
                ] {
                    s.pending.remove(&op);
                    s.errors.remove(&op);
                }
                drop(was);
                Some(cmd)
            }
            Command::SetMuted(muted) => {
                let call = s.active_call.as_mut()?;
                if call.muted == muted {
                    return None;
                }
                call.muted = muted;
                // Our own row follows at once; the media layer confirms it.
                Some(cmd)
            }
            Command::SetCamera(on) => {
                let call = s.active_call.as_mut()?;
                if call.camera_on == on || matches!(call.state, CallPhase::Failed(..)) {
                    return None;
                }
                call.camera_on = on;
                s.errors.remove(&PendingOp::Camera);
                if on {
                    s.pending.insert(PendingOp::Camera);
                } else {
                    s.pending.remove(&PendingOp::Camera);
                }
                Some(cmd)
            }
            Command::StartScreenShare(ref choice) => {
                let call = s.active_call.as_ref()?;
                if call.screen_sharing
                    || matches!(call.state, CallPhase::Failed(..))
                    || s.pending.contains(&PendingOp::ScreenShare)
                {
                    return None;
                }
                // A choice only answers an open picker.
                if choice.is_some() != s.screen_sources.is_some() {
                    return None;
                }
                s.screen_sources = None;
                s.pending.insert(PendingOp::ScreenShare);
                s.errors.remove(&PendingOp::ScreenShare);
                Some(cmd)
            }
            Command::StopScreenShare => {
                let call = s.active_call.as_mut()?;
                if call.screen_sharing {
                    call.screen_sharing = false;
                    Some(cmd)
                } else {
                    // Closing the picker needs no one else.
                    s.screen_sources = None;
                    None
                }
            }
            Command::SelectCamera(ref name) => {
                if !s.video.cameras.contains(name) || s.video.camera.as_ref() == Some(name) {
                    return None;
                }
                s.video.camera = Some(name.clone());
                Some(cmd)
            }
            Command::PreviewCamera(on) => {
                if s.camera_preview == on || (on && s.active_account.is_none()) {
                    return None;
                }
                s.camera_preview = on;
                if on {
                    s.errors.remove(&PendingOp::CameraPreview);
                }
                Some(cmd)
            }
            Command::StartEchoSetup
            | Command::RunEchoSetup { .. }
            | Command::CancelEchoSetup
            | Command::RemoveEchoProfile { .. } => crate::echo_setup::dispatch(s, cmd),
            Command::TestMicrophone(on) => {
                // A call has the microphone open already: Settings shows its level. The echo
                // setup has it too.
                let busy = s.call_holds_mic() || s.echo_setup_running();
                if s.mic_test == on || (on && (s.active_account.is_none() || busy)) {
                    return None;
                }
                s.mic_test = on;
                if on {
                    s.errors.remove(&PendingOp::MicTest);
                }
                Some(cmd)
            }
            Command::SetDeafened(deafened) => {
                let call = s.active_call.as_mut()?;
                if call.deafened == deafened {
                    return None;
                }
                call.deafened = deafened;
                Some(cmd)
            }
            Command::SetCallVolume {
                ref user,
                audio,
                volume,
            } => {
                let call = s.active_call.as_ref()?;
                // Only someone in the call can be made louder or quieter.
                if !call.participants.iter().any(|p| p.user == *user) {
                    return None;
                }
                let volume = volume.clamped();
                if s.call_volume(user, audio) == volume {
                    return None;
                }
                let key = (user.clone(), audio);
                if volume.is_default() {
                    s.call_volumes.remove(&key);
                } else {
                    s.call_volumes.insert(key, volume);
                }
                Some(Command::SetCallVolume {
                    user: user.clone(),
                    audio,
                    volume,
                })
            }
            Command::SelectAudioInput(ref name) => {
                if !s.audio.inputs.contains(name) || s.audio.input.as_ref() == Some(name) {
                    return None;
                }
                s.audio.input = Some(name.clone());
                Some(cmd)
            }
            Command::SelectAudioOutput(ref name) => {
                if !s.audio.outputs.contains(name) || s.audio.output.as_ref() == Some(name) {
                    return None;
                }
                s.audio.output = Some(name.clone());
                s.playback.clear_output_failures();
                Some(cmd)
            }
            Command::ComposerTyping { .. } => s.send_typing.then_some(cmd),
            Command::StopTyping => Some(cmd),
            Command::SetLinkPreviews(on) => {
                if s.link_previews == on {
                    return None;
                }
                s.link_previews = on;
                Some(cmd)
            }
            Command::SetRoomGroups(groups) => {
                if s.room_groups == groups {
                    return None;
                }
                s.room_groups = groups;
                Some(cmd)
            }
            Command::SetRailSettings(rail) => {
                if s.rail == rail {
                    return None;
                }
                s.rail = rail;
                s.spaces = crate::rail::merged_spaces(s);
                Some(cmd)
            }
            Command::SetRoomChanges(on) => {
                if s.room_changes == on {
                    return None;
                }
                s.room_changes = on;
                Some(cmd)
            }
            Command::SetPeerVerification(on) => {
                if s.peer_verification == on && s.peer_verification_loaded {
                    return None;
                }
                s.peer_verification = on;
                s.peer_verification_loaded = true;
                refuse_peer_request(s);
                Some(cmd)
            }
            Command::LoadPreview { ref room, ref url } => {
                let open = matches!(&s.timeline, Some((open, _)) if open == room);
                // Loading or loaded already. A failed one stays failed for the session.
                if !open
                    || !s.link_previews
                    || crate::room_is_encrypted(s, room)
                    || s.previews.contains_key(url)
                {
                    return None;
                }
                s.previews.insert(url.clone(), crate::PreviewState::Loading);
                Some(cmd)
            }
            Command::SetPresence(kind) => {
                if s.own_presence == kind {
                    return None;
                }
                s.own_presence = kind;
                Some(cmd)
            }
            Command::AutoAway(_) | Command::WatchPresence(_) => Some(cmd),
            Command::SetNotifications(on) => {
                if s.notifications.enabled == on {
                    return None;
                }
                s.notifications.enabled = on;
                Some(cmd)
            }
            Command::SetNotificationContent(on) => {
                if s.notifications.show_content == on {
                    return None;
                }
                s.notifications.show_content = on;
                Some(cmd)
            }
            Command::SetCallNotifications(on) => {
                if s.notifications.calls == on {
                    return None;
                }
                s.notifications.calls = on;
                Some(cmd)
            }
            Command::SetSendTyping(on) => {
                if s.send_typing == on {
                    return None;
                }
                s.send_typing = on;
                Some(cmd)
            }
            Command::SetNoiseSuppression(on) => {
                if s.audio.noise_suppression == on {
                    return None;
                }
                s.audio.noise_suppression = on;
                Some(cmd)
            }
            Command::SetEchoCancellation(on) => {
                if s.audio.echo_cancellation == on {
                    return None;
                }
                s.audio.echo_cancellation = on;
                Some(cmd)
            }
            Command::SetGainControl(on) => {
                if s.audio.gain_control == on {
                    return None;
                }
                s.audio.gain_control = on;
                Some(cmd)
            }
            Command::SetVoiceGate(gate) => {
                let gate = gate.clamped();
                if s.audio.voice_gate == gate {
                    return None;
                }
                s.audio.voice_gate = gate;
                Some(Command::SetVoiceGate(gate))
            }
            Command::SetInputLevel(percent) => {
                let percent = AudioSettings::clamp_level(percent);
                if s.audio.input_level == percent {
                    return None;
                }
                s.audio.input_level = percent;
                Some(Command::SetInputLevel(percent))
            }
            Command::SetOutputLevel(percent) => {
                let percent = AudioSettings::clamp_level(percent);
                if s.audio.output_level == percent {
                    return None;
                }
                s.audio.output_level = percent;
                Some(Command::SetOutputLevel(percent))
            }
            Command::SetDenoiseDevice(ref device) => {
                if &s.audio.denoise_device == device {
                    return None;
                }
                s.audio.denoise_device = device.clone();
                Some(cmd)
            }
            Command::SetCallServer(ref server) => {
                let server = server
                    .as_deref()
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .map(str::to_owned);
                if s.active_account.is_none() || s.call_server == server {
                    return None;
                }
                s.call_server.clone_from(&server);
                Some(Command::SetCallServer(server))
            }
            Command::Lock => s.lock.lock(cmd),
            Command::Unlock => s.lock.unlock(cmd),
            Command::UnlockWithPassphrase(ref passphrase) => {
                let passphrase = passphrase.clone();
                s.lock.unlock_with(&passphrase, cmd)
            }
            Command::SetLock {
                enabled,
                idle_minutes,
            } => s.lock.set(enabled, idle_minutes),
            Command::SetLockPassphrase(ref passphrase) => {
                let passphrase = passphrase.clone();
                s.lock.set_passphrase(passphrase.as_ref(), cmd)
            }
            Command::SetStoragePassphrase(ref new) => {
                let new = new.clone();
                s.storage.set(&new, cmd)
            }
            Command::ChangeStoragePassphrase {
                ref current,
                ref new,
            } => {
                let (current, new) = (current.clone(), new.clone());
                s.storage.change(&current, &new, cmd)
            }
            Command::RemoveStoragePassphrase { ref current } => {
                let current = current.clone();
                s.storage.remove(&current, cmd)
            }
            Command::StartSetup { step, again } => {
                s.setup = Some(Setup { step, again });
                // A first run stores its step. A run again starts from Language every time.
                (!again).then_some(Command::SaveSetupStep(step))
            }
            Command::SetupNext => {
                let signed_in = s.active_account.is_some();
                s.setup.as_mut().and_then(|w| {
                    (w.next(signed_in) && !w.again).then_some(Command::SaveSetupStep(w.step))
                })
            }
            Command::SetupBack => s
                .setup
                .as_mut()
                .and_then(|w| (w.back() && !w.again).then_some(Command::SaveSetupStep(w.step))),
            Command::SetupSignInLater => s.setup.as_mut().and_then(|w| {
                (w.sign_in_later() && !w.again).then_some(Command::SaveSetupStep(w.step))
            }),
            Command::FinishSetup => match s.setup {
                Some(w) if w.step == SetupStep::Done => {
                    s.setup = None;
                    (!w.again).then_some(Command::FinishSetup)
                }
                _ => None,
            },
            Command::CloseSetup => {
                if s.setup.is_some_and(|w| w.again) {
                    s.setup = None;
                }
                None
            }
            Command::SaveSetupStep(_) => None,
            Command::CheckForUpdates
            | Command::InstallUpdate
            | Command::SetUpdateCheck(_)
            | Command::SetAutoUpdate(_) => crate::update::dispatch(s, cmd),
            Command::SetLanguage(_)
            | Command::SetLayout(_)
            | Command::SetLayouts(_)
            | Command::ExportLayout { .. }
            | Command::ExportLogs { .. }
            | Command::LoadLogs { .. }
            | Command::ImportLayout { .. } => Some(cmd),
            Command::SetSpacePinned { space, pinned, .. } => {
                let changed = if pinned {
                    s.spaces.iter().any(|sp| sp.id == space)
                        && s.pinned_spaces.insert(space.clone())
                } else {
                    s.pinned_spaces.remove(&space)
                };
                if changed && !s.pinned_spaces_loaded {
                    s.pin_edits.push((space.clone(), pinned));
                }
                changed.then(|| Command::SetSpacePinned {
                    space,
                    pinned,
                    all: s.pinned_spaces.iter().cloned().collect(),
                })
            }
            // Only top-level spaces have an order of their own: a sub-space goes with its parent.
            Command::MoveSpace { space, target, .. } => {
                crate::rail::moved(&s.top_spaces, &space, &target).map(|order| Command::MoveSpace {
                    space,
                    target,
                    order,
                })
            }
            Command::SelectSpace(id) => {
                // Opening a space core just reported as created is not a click.
                if let Some(i) = s.created_unopened.iter().position(|r| *r == id) {
                    s.created_unopened.remove(i);
                    s.created_spaces.retain(|r| *r != id);
                } else {
                    s.select_after_create = 0;
                }
                s.space_context = Some(id.clone());
                s.homeserver_context = false;
                s.selection = Selection::Space(id);
                None
            }
            Command::SelectDms => {
                s.select_after_create = 0;
                s.space_context = None;
                s.homeserver_context = false;
                s.selection = Selection::Dms;
                None
            }
            Command::SelectHomeserver => {
                s.select_after_create = 0;
                s.space_context = None;
                s.homeserver_context = true;
                s.selection = Selection::Homeserver;
                None
            }
            Command::SelectRoom(ref id) => {
                // Opening a room core just reported as created is not a click
                // and leaves other pending creates alone.
                if let Some(i) = s.created_unopened.iter().position(|r| r == id) {
                    s.created_unopened.remove(i);
                } else {
                    s.select_after_create = 0;
                }
                s.selection = Selection::Room(id.clone());
                if s.rooms.iter().any(|r| r.id == *id && r.is_dm) {
                    s.last_dm = Some(id.clone());
                }
                if matches!(&s.timeline, Some((open, _)) if open == id) {
                    // Already subscribed: keep the items and the live header.
                    if !matches!(&s.header, Some((h, _)) if h == id) {
                        s.header = header_from_summary(&s.rooms, id);
                    }
                    return None;
                }
                s.header = header_from_summary(&s.rooms, id);
                s.timeline = Some((id.clone(), Vec::new()));
                // The new room's history pages in afresh.
                s.history = crate::model::HistoryPaging::default();
                s.fully_read = None;
                s.read_up_to = None;
                // The new room's subscription reports its typers afresh.
                s.typing.clear();
                s.item_ops.clear();
                s.media.clear();
                s.saves.clear();
                // A clip of the room left behind stops.
                if s.playback.leave_room().is_some() {
                    s.forwards.push(Command::StopAudio);
                }
                // So does a voice message that is being recorded.
                if s.recording.take().is_some() {
                    s.forwards.push(Command::CancelRecording);
                }
                // A voice message of the room left behind neither shows its error here nor
                // brings one in later.
                s.errors.remove(&PendingOp::SendVoice);
                s.pending.remove(&PendingOp::SendVoice);
                s.edit_history = None;
                s.pins = None;
                s.forward = None;
                s.location = None;
                s.moderation = None;
                s.moderation_dialog = None;
                s.report = None;
                s.poll_dialog = None;
                s.power_levels = None;
                s.room_settings = None;
                s.jump = None;
                // The Invite dialog and the rights belong to the room they were read for.
                s.invite = None;
                s.room_rights = None;
                if matches!(
                    s.side_panel,
                    Some(
                        SidePanel::Members
                            | SidePanel::Thread { .. }
                            | SidePanel::Threads
                            | SidePanel::Search
                    )
                ) {
                    s.side_panel = None;
                }
                // A thread and the thread list belong to the room they were opened in.
                s.thread = None;
                s.threads = None;
                s.threads_paging = crate::model::ThreadsPaging::default();
                // So does a search.
                s.room_search = None;
                s.pending.remove(&PendingOp::SearchRoom);
                identity::project_open_room(s);
                Some(cmd)
            }
            Command::OpenExplore => {
                s.select_after_create = 0;
                s.selection = Selection::Explore;
                // Show loading until the fresh PublicRooms answer arrives.
                s.explore.loaded = false;
                s.explore.term.clear();
                s.explore.server = None;
                Some(cmd)
            }
            Command::SearchExplore {
                ref term,
                ref server,
            } => {
                let term = term.trim().to_owned();
                let server = server
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                s.explore.term.clone_from(&term);
                s.explore.server.clone_from(&server);
                s.explore.loaded = false;
                s.errors.remove(&PendingOp::SearchExplore);
                s.pending.insert(PendingOp::SearchExplore);
                Some(Command::SearchExplore { term, server })
            }
            Command::BrowseSpace { space, name } => {
                s.select_after_create = 0;
                let mut trail = match &s.selection {
                    Selection::Browse(_) if s.hierarchy.rooms.iter().any(|r| r.id == space) => {
                        std::mem::take(&mut s.hierarchy.trail)
                    }
                    _ => Vec::new(),
                };
                if trail.is_empty() {
                    s.space_context = Some(space.clone());
                    s.homeserver_context = false;
                    s.selection = Selection::Browse(space.clone());
                }
                trail.push(Crumb {
                    id: space.clone(),
                    name,
                });
                s.hierarchy.restart(trail);
                Some(hierarchy_page(s, space, None))
            }
            Command::HierarchyBack => {
                let mut trail = std::mem::take(&mut s.hierarchy.trail);
                if trail.len() > 1 {
                    trail.pop();
                }
                let space = trail.last()?.id.clone();
                s.hierarchy.restart(trail);
                Some(hierarchy_page(s, space, None))
            }
            Command::HierarchyMore => {
                let space = s.hierarchy.space()?.clone();
                let from = s.hierarchy.next.clone()?;
                if s.hierarchy.pending() {
                    return None;
                }
                Some(hierarchy_page(s, space, Some(from)))
            }
            Command::HierarchyRetry => {
                if !s.hierarchy.failed() || s.hierarchy.pending() {
                    return None;
                }
                let trail = std::mem::take(&mut s.hierarchy.trail);
                let space = trail.last()?.id.clone();
                s.hierarchy.restart(trail);
                Some(hierarchy_page(s, space, None))
            }
            Command::HierarchyPage { space, from } => Some(hierarchy_page(s, space, from)),
            Command::JoinSpaceChild { ref room, .. } => {
                if s.hierarchy.joining.contains(room) || s.hierarchy.joined.contains(room) {
                    return None;
                }
                s.hierarchy.joining.insert(room.clone());
                s.hierarchy.join_errors.remove(room);
                Some(cmd)
            }
            Command::OpenProfile => {
                s.select_after_create = 0;
                s.selection = Selection::Profile;
                // The Account tab lists the emails of an account the homeserver keeps.
                if s.threepids.list.is_none()
                    && matches!(s.sign_in(), Some(SignIn::Password | SignIn::Sso))
                    && s.pending.insert(PendingOp::LoadThreePids)
                {
                    s.errors.remove(&PendingOp::LoadThreePids);
                    s.forwards.push(Command::LoadThreePids);
                }
                None
            }
            Command::SwitchAccount(ref id) => {
                if !s.accounts.iter().any(|a| a.id == *id) {
                    return None;
                }
                if s.active_account.as_ref() == Some(id) {
                    // Back out of a failed or abandoned add-account login:
                    // the account's data is still loaded, so just show it.
                    if s.auth != AuthState::Ready
                        && !s.pending.contains(&PendingOp::Login)
                        && !s.pending.contains(&PendingOp::Register)
                    {
                        s.auth = AuthState::Ready;
                        s.login_methods = None;
                    }
                    return None;
                }
                s.active_account = Some(id.clone());
                reset_account_data(s);
                s.auth = AuthState::Ready;
                s.login_methods = None;
                Some(cmd)
            }
            Command::SignOut => Some(cmd),
            Command::AskRoomOffers => s.active_account.is_some().then_some(cmd),
            Command::ChangePassword {
                ref current,
                ref new,
            } => {
                // The form follows the sign-in: an old password where the account has one.
                let fits = match s.sign_in()? {
                    SignIn::Password => current.as_ref().is_some_and(|c| !c.is_empty()),
                    SignIn::Sso => current.is_none(),
                    SignIn::OAuth => false,
                };
                if !fits || new.is_empty() || !s.pending.insert(PendingOp::ChangePassword) {
                    return None;
                }
                s.errors.remove(&PendingOp::ChangePassword);
                s.password = PasswordStep::Idle;
                Some(cmd)
            }
            Command::ManagePassword => {
                if s.sign_in()? != SignIn::OAuth || !s.pending.insert(PendingOp::ChangePassword) {
                    return None;
                }
                s.errors.remove(&PendingOp::ChangePassword);
                s.password = PasswordStep::Idle;
                Some(cmd)
            }
            Command::CancelPasswordChange => {
                if !s.pending.remove(&PendingOp::ChangePassword) {
                    return None;
                }
                s.password = PasswordStep::Idle;
                Some(cmd)
            }
            Command::SetDisplayName(ref name) => {
                s.active_account.as_ref()?;
                if display_name_problem(name).is_some()
                    || !s.pending.insert(PendingOp::SetDisplayName)
                {
                    return None;
                }
                s.errors.remove(&PendingOp::SetDisplayName);
                Some(Command::SetDisplayName(name.trim().to_owned()))
            }
            Command::PickAvatar { .. } => {
                s.active_account.as_ref()?;
                (!s.pending.contains(&PendingOp::SetAvatar)).then_some(cmd)
            }
            Command::SetAvatar { .. } | Command::RemoveAvatar => {
                s.active_account.as_ref()?;
                if !s.pending.insert(PendingOp::SetAvatar) {
                    return None;
                }
                s.errors.remove(&PendingOp::SetAvatar);
                Some(cmd)
            }
            Command::ExportData => {
                s.active_account.as_ref()?;
                if !s.pending.insert(PendingOp::ExportData) {
                    return None;
                }
                s.errors.remove(&PendingOp::ExportData);
                s.export = DataExport::Running { done: 0, total: 0 };
                Some(cmd)
            }
            Command::CancelExport => {
                if !s.pending.remove(&PendingOp::ExportData) {
                    return None;
                }
                s.export = DataExport::Idle;
                Some(cmd)
            }
            Command::OpenKeyDialog(direction) => {
                s.active_account.as_ref()?;
                // A running transfer shows again in its own dialog.
                if !s.keys.running() {
                    s.keys = crate::keys::KeyTransfer {
                        dialog: Some(direction),
                        ..Default::default()
                    };
                    s.errors.remove(&direction.op());
                } else if let crate::keys::KeyStep::Running(running) = s.keys.step {
                    s.keys.dialog = Some(running);
                }
                None
            }
            Command::CloseKeyDialog => {
                s.keys.dialog = None;
                if !s.keys.running() {
                    s.keys = crate::keys::KeyTransfer::default();
                }
                None
            }
            Command::PickKeyFile { direction, .. } => {
                (s.keys.dialog == Some(direction) && !s.keys.running()).then_some(cmd)
            }
            Command::ExportRoomKeys {
                ref path,
                ref passphrase,
            }
            | Command::ImportRoomKeys {
                ref path,
                ref passphrase,
            } => {
                s.active_account.as_ref()?;
                let direction = if matches!(cmd, Command::ExportRoomKeys { .. }) {
                    crate::keys::KeyDirection::Export
                } else {
                    crate::keys::KeyDirection::Import
                };
                if path.as_os_str().is_empty() || passphrase.is_empty() || s.keys.running() {
                    return None;
                }
                if !s.pending.insert(direction.op()) {
                    return None;
                }
                s.errors.remove(&direction.op());
                s.keys.path = Some(path.clone());
                s.keys.step = crate::keys::KeyStep::Running(direction);
                Some(cmd)
            }
            Command::DeactivateAccount { ref password, .. } => {
                if s.sign_in()? != SignIn::Password
                    || password.is_empty()
                    || !s.pending.insert(PendingOp::DeactivateAccount)
                {
                    return None;
                }
                s.errors.remove(&PendingOp::DeactivateAccount);
                Some(cmd)
            }
            Command::AskDeactivate => {
                s.sign_in()?;
                s.errors.remove(&PendingOp::DeactivateAccount);
                s.deactivate = DeactivateStep::Asking;
                None
            }
            Command::CloseDeactivate => {
                s.deactivate = DeactivateStep::Idle;
                None
            }
            Command::ManageDeactivate => {
                if s.sign_in()? != SignIn::OAuth || !s.pending.insert(PendingOp::DeactivateAccount)
                {
                    return None;
                }
                s.errors.remove(&PendingOp::DeactivateAccount);
                Some(cmd)
            }
            Command::LoadThreePids | Command::ManageThreePids => {
                // OAuth accounts keep their emails at the authorization server.
                let oauth = s.sign_in()? == SignIn::OAuth;
                if oauth != matches!(cmd, Command::ManageThreePids)
                    || !s.pending.insert(PendingOp::LoadThreePids)
                {
                    return None;
                }
                s.errors.remove(&PendingOp::LoadThreePids);
                Some(cmd)
            }
            Command::RemoveThreePid(ref id) => {
                let listed = s.threepids.list.as_ref().is_some_and(|l| l.contains(id));
                if !listed || !s.pending.insert(PendingOp::RemoveThreePid) {
                    return None;
                }
                s.errors.remove(&PendingOp::RemoveThreePid);
                Some(cmd)
            }
            Command::RequestEmailToken { ref email } => {
                let email = email.trim();
                // Adding confirms with the account password, which only a password account
                // has. An OAuth account adds at the authorization server; an SSO one cannot.
                if s.sign_in()? != SignIn::Password
                    || !email.contains('@')
                    || !s.pending.insert(PendingOp::AddEmail)
                {
                    return None;
                }
                s.errors.remove(&PendingOp::AddEmail);
                s.threepids.email = EmailStep::Idle;
                Some(Command::RequestEmailToken {
                    email: email.to_owned(),
                })
            }
            Command::AddEmail { ref password } => {
                if !matches!(s.threepids.email, EmailStep::Sent { .. })
                    || password.is_empty()
                    || !s.pending.insert(PendingOp::AddEmail)
                {
                    return None;
                }
                s.errors.remove(&PendingOp::AddEmail);
                if let EmailStep::Sent { email } = std::mem::take(&mut s.threepids.email) {
                    s.threepids.email = EmailStep::Adding { email };
                }
                Some(cmd)
            }
            Command::CancelAddEmail => {
                s.pending.remove(&PendingOp::AddEmail);
                s.errors.remove(&PendingOp::AddEmail);
                if std::mem::take(&mut s.threepids.email) == EmailStep::Idle {
                    return None;
                }
                Some(cmd)
            }
        }
    }

    /// Updates state from an adapter event and reports what changed.
    pub fn apply(&mut self, event: Event) -> Vec<Change> {
        if matches!(event, Event::RoomsBatchEnd) && !self.gone_invites.is_empty() {
            let gone = std::mem::take(&mut self.gone_invites);
            notice::forget_read(
                &mut self.state,
                |k| matches!(k, NoticeKind::Invite { room, .. } if gone.contains(room)),
            );
        }
        let active = self.state.active_account.clone();
        let mut out = self.apply_inner(event);
        self.forget_gone_invites_of_other_account(active);
        if notice::sync(&mut self.state) && !out.contains(&Change::Notices) {
            out.push(Change::Notices);
        }
        out
    }

    /// Leftovers of one account's interrupted room batch must not reach the next account.
    fn forget_gone_invites_of_other_account(&mut self, before: Option<AccountId>) {
        if self.state.active_account != before {
            self.gone_invites.clear();
        }
    }

    fn apply_inner(&mut self, event: Event) -> Vec<Change> {
        let s = &mut self.state;
        let mut out = Vec::new();
        match event {
            Event::Restoring(true) => {
                // Only from the start: a sign-in the user began, or its error, stays.
                if s.active_account.is_none()
                    && s.auth
                        == (AuthState::SignedOut {
                            pending: false,
                            error: None,
                        })
                {
                    s.auth = AuthState::Restoring;
                    out.push(Change::Auth);
                }
            }
            Event::Restoring(false) => {
                if s.auth == AuthState::Restoring {
                    s.auth = AuthState::SignedOut {
                        pending: false,
                        error: None,
                    };
                    out.push(Change::Auth);
                }
            }
            Event::SignedIn(account) => {
                s.pending.remove(&PendingOp::Login);
                s.pending.remove(&PendingOp::Register);
                let switched =
                    s.active_account.is_some() && s.active_account.as_ref() != Some(&account.id);
                s.active_account = Some(account.id.clone());
                if switched {
                    reset_account_data(s);
                }
                match s.accounts.iter_mut().find(|a| a.id == account.id) {
                    Some(slot) => *slot = account,
                    None => s.accounts.push(account),
                }
                s.auth = AuthState::Ready;
                s.login_methods = None;
                out.extend([Change::Accounts, Change::Auth, Change::Pending]);
                if let Some(w) = s.setup.as_mut()
                    && w.signed_in()
                {
                    out.push(Change::Setup);
                    if !w.again {
                        s.forwards.push(Command::SaveSetupStep(w.step));
                    }
                }
                if switched {
                    out.push(Change::Reset);
                }
            }
            Event::AccountNamed { account, name } => {
                if let Some(slot) = s.accounts.iter_mut().find(|a| a.id == account)
                    && slot.display_name.as_ref() != Some(&name)
                {
                    slot.display_name = Some(name);
                    out.push(Change::Accounts);
                }
            }
            Event::AccountAvatar { account, avatar } => {
                let known = s.accounts.iter().any(|a| a.id == account);
                let changed = match avatar {
                    Some(a) if known => s.account_avatars.insert(account, a.clone()) != Some(a),
                    Some(_) => false,
                    None => s.account_avatars.remove(&account).is_some(),
                };
                if changed {
                    out.push(Change::AccountAvatar);
                }
            }
            Event::AuthFailed(msg) => {
                fail_auth(s, msg);
                out.extend([Change::Auth, Change::Pending]);
            }
            Event::ServerDiscovered { server, methods } => {
                if matches!(&s.auth, AuthState::Discovering { server: asked } if *asked == server) {
                    s.login_methods = Some((server.clone(), methods.clone()));
                    s.auth = AuthState::Choose {
                        server,
                        methods,
                        error: None,
                    };
                    out.push(Change::Auth);
                }
            }
            Event::DiscoveryFailed { server, error } => {
                if matches!(&s.auth, AuthState::Discovering { server: asked } if *asked == server) {
                    s.login_methods = None;
                    s.auth = AuthState::SignedOut {
                        pending: false,
                        error: Some(error),
                    };
                    out.push(Change::Auth);
                }
            }
            Event::LoginBrowserUrl { flow, url, .. }
                if s.login_flow == Some(flow)
                    && s.pending.contains(&PendingOp::Register)
                    && matches!(s.auth, AuthState::Register { .. }) =>
            {
                if let AuthState::Register { step, .. } = &mut s.auth {
                    *step = SignupStep::Browser { url };
                    out.push(Change::Auth);
                }
            }
            Event::SignupStep { flow, step: next } => {
                if s.login_flow == Some(flow)
                    && s.pending.contains(&PendingOp::Register)
                    && let AuthState::Register { step, .. } = &mut s.auth
                {
                    *step = next;
                    out.push(Change::Auth);
                }
            }
            Event::LoginBrowserUrl { flow, server, url } => {
                if s.login_flow == Some(flow)
                    && s.pending.contains(&PendingOp::Login)
                    && matches!(
                        s.auth,
                        AuthState::Choose { .. } | AuthState::WaitingForBrowser { .. }
                    )
                {
                    s.auth = AuthState::WaitingForBrowser { server, url };
                    out.push(Change::Auth);
                }
            }
            Event::LoginDeviceCode {
                flow,
                server,
                user_code,
                verification_uri,
                expires_at,
            } => {
                if s.login_flow == Some(flow)
                    && s.pending.contains(&PendingOp::Login)
                    && matches!(
                        s.auth,
                        AuthState::Choose { .. } | AuthState::DeviceGrant { .. }
                    )
                {
                    s.auth = AuthState::DeviceGrant {
                        server,
                        user_code,
                        verification_uri,
                        expires_at,
                    };
                    out.push(Change::Auth);
                }
            }
            Event::LoginQrPhase { flow, phase } => {
                if s.login_flow == Some(flow)
                    && s.pending.contains(&PendingOp::Login)
                    && let Some(server) = match &s.auth {
                        AuthState::Choose { server, .. } | AuthState::QrLogin { server, .. } => {
                            Some(server.clone())
                        }
                        _ => None,
                    }
                {
                    s.auth = AuthState::QrLogin { server, phase };
                    out.push(Change::Auth);
                }
            }
            Event::LinkDevicePhase { flow, state } => {
                if s.link_flow == Some(flow) && s.link_device.is_some() {
                    if matches!(state, LinkDeviceState::Done | LinkDeviceState::Failed(_)) {
                        // The flow is over; later events from it are stale.
                        s.link_flow = None;
                    }
                    s.link_device = Some(state);
                    out.push(Change::LinkDevice);
                }
            }
            Event::LoginFailed { flow, message } => {
                if s.login_flow == Some(flow) {
                    if let AuthState::QrLogin { server, .. } = &s.auth {
                        // The failure stays on the QR screen with its reason.
                        s.pending.remove(&PendingOp::Login);
                        s.login_flow = None;
                        s.auth = AuthState::QrLogin {
                            server: server.clone(),
                            phase: QrPhase::Failed(message),
                        };
                    } else {
                        fail_auth(s, message);
                    }
                    out.extend([Change::Auth, Change::Pending]);
                }
            }
            Event::SessionEnded { account, message } => {
                s.notices.retain(|n| n.account != account);
                s.read_notices.retain(|(a, _)| a != &account);
                if s.active_account.as_ref() == Some(&account) {
                    s.login_server = s
                        .accounts
                        .iter()
                        .find(|a| a.id == account)
                        .map(|a| a.homeserver.clone());
                }
                let before = s.accounts.len();
                s.accounts.retain(|a| a.id != account);
                if s.accounts.len() != before {
                    out.push(Change::Accounts);
                }
                if s.account_avatars.remove(&account).is_some() {
                    out.push(Change::AccountAvatar);
                }
                if s.active_account.as_ref() == Some(&account) {
                    s.active_account = None;
                    reset_account_data(s);
                    s.login_methods = None;
                    s.auth = AuthState::SignedOut {
                        pending: false,
                        error: Some(message),
                    };
                    out.extend([Change::Auth, Change::Reset]);
                }
            }
            Event::SignedOut(id) => {
                s.notices.retain(|n| n.account != id);
                s.read_notices.retain(|(a, _)| a != &id);
                let before = s.accounts.len();
                s.accounts.retain(|a| a.id != id);
                if s.accounts.len() != before {
                    out.push(Change::Accounts);
                }
                if s.account_avatars.remove(&id).is_some() {
                    out.push(Change::AccountAvatar);
                }
                if s.active_account.as_ref() == Some(&id) {
                    // No fallback here: the app dispatches SwitchAccount, which
                    // forwards to the adapter because nothing is active.
                    s.active_account = None;
                    reset_account_data(s);
                    s.login_methods = None;
                    s.auth = AuthState::SignedOut {
                        pending: false,
                        error: None,
                    };
                    out.extend([Change::Auth, Change::Reset]);
                }
            }
            Event::SyncStateChanged(st) => {
                if s.sync != st {
                    s.sync = st;
                    out.push(Change::Sync);
                }
            }
            Event::SyncModeChanged(mode) => {
                if s.sync_mode != Some(mode) {
                    s.sync_mode = Some(mode);
                    out.push(Change::SyncMode);
                }
            }
            Event::QrLoginOffered(offered) => {
                if s.qr_login_offered != offered {
                    s.qr_login_offered = offered;
                    out.push(Change::QrLoginOffered);
                }
            }
            Event::KnockOffered(offered) => {
                if s.server_knock != offered {
                    s.server_knock = offered;
                    out.push(Change::ServerKnock);
                }
            }
            Event::RestrictedOffered(offered) => {
                if s.server_restricted != offered {
                    s.server_restricted = offered;
                    out.push(Change::ServerKnock);
                }
            }
            Event::SpacesChanged(diff) => {
                diff.apply(&mut s.top_spaces);
                s.spaces = crate::rail::merged_spaces(s);
                out.push(Change::Spaces(diff));
            }
            Event::SubSpacesChanged(subs) => {
                if s.sub_spaces != subs {
                    s.sub_spaces = subs;
                    s.spaces = crate::rail::merged_spaces(s);
                    out.push(Change::Spaces(ListDiff::Reset(s.spaces.clone())));
                }
            }
            Event::RoomsBatchEnd => {}
            Event::RoomTagChanged { room, tag } => {
                let before = match tag {
                    Some(tag) => s.room_tags.insert(room.clone(), tag),
                    None => s.room_tags.remove(&room),
                };
                if before != tag {
                    out.push(Change::RoomTag(room));
                }
            }
            Event::RoomNotificationModeChanged { room, mode } => {
                let before = match mode {
                    Some(mode) => s.room_modes.insert(room.clone(), mode),
                    None => s.room_modes.remove(&room),
                };
                if before != mode {
                    out.push(Change::RoomNotificationMode(room));
                }
            }
            Event::PushRulesChanged(rules) => {
                if s.push_rules.as_ref() != Some(&rules) {
                    s.push_rules = Some(rules);
                    out.push(Change::PushRules);
                }
            }
            Event::ReplacementChanged { room, replacement } => {
                let before = if replacement.is_empty() {
                    s.replacements.remove(&room)
                } else {
                    s.replacements.insert(room, replacement.clone())
                };
                if before.unwrap_or_default() != replacement {
                    out.push(Change::Replacements);
                }
            }
            Event::SuccessorJoined { room, error } => {
                if s.successor_joins.remove(&room) {
                    if let Some(e) = error {
                        s.successor_errors.insert(room, e);
                    }
                    out.push(Change::Replacements);
                }
            }
            Event::RoomsChanged(diff) => {
                let invited_before: Vec<RoomId> = s
                    .rooms
                    .iter()
                    .filter(|r| matches!(r.membership, crate::model::Membership::Invited { .. }))
                    .map(|r| r.id.clone())
                    .collect();
                diff.apply(&mut s.rooms);
                // The summary carries the power to join (`can_join_call`) and is the primary
                // source. A refusal seen at join time is only a fallback for stale summaries,
                // so a fresh summary of the room lets the user try again.
                if !s.call_denied.is_empty() {
                    let before = s.call_denied.len();
                    match &diff {
                        ListDiff::Clear | ListDiff::Reset(_) => s.call_denied.clear(),
                        ListDiff::Set { value, .. }
                        | ListDiff::Insert { value, .. }
                        | ListDiff::PushFront(value)
                        | ListDiff::PushBack(value) => {
                            s.call_denied.remove(&value.id);
                        }
                        ListDiff::Append(v) => {
                            for r in v {
                                s.call_denied.remove(&r.id);
                            }
                        }
                        _ => {}
                    }
                    if s.call_denied.len() != before {
                        out.push(Change::Calls);
                    }
                }
                // An invite that is in the list but no longer invited is settled. One that
                // is not in the list may be moved (a Remove, then an Insert), so it is only
                // noted here and forgotten at the end of the batch, if it was not added back.
                for id in &invited_before {
                    if !s.rooms.iter().any(|r| &r.id == id) {
                        self.gone_invites.insert(id.clone());
                    }
                }
                self.gone_invites
                    .retain(|id| !s.rooms.iter().any(|r| &r.id == id));
                if s.read_notices
                    .iter()
                    .any(|(_, k)| matches!(k, NoticeKind::Invite { .. }))
                {
                    let rooms = std::mem::take(&mut s.rooms);
                    notice::forget_read(s, |k| match k {
                        NoticeKind::Invite { room, .. } => rooms.iter().any(|r| {
                            &r.id == room
                                && !matches!(r.membership, crate::model::Membership::Invited { .. })
                        }),
                        _ => false,
                    });
                    s.rooms = rooms;
                }
                out.push(Change::Rooms(diff));
                // The member list goes with its room when the room leaves the list.
                if matches!(
                    s.side_panel,
                    Some(
                        SidePanel::Members
                            | SidePanel::Thread { .. }
                            | SidePanel::Threads
                            | SidePanel::Search
                    )
                ) && let Some((open, _)) = &s.timeline
                    && !s.rooms.iter().any(|r| &r.id == open)
                {
                    s.side_panel = None;
                    out.push(Change::SidePanel);
                }
                // The open room was not listed yet when it was selected.
                if s.header.is_none()
                    && let Some((open, _)) = &s.timeline
                    && let Some(h) = header_from_summary(&s.rooms, open)
                {
                    s.header = Some(h);
                    out.push(Change::Header);
                }
                let unread = dm_unread(&s.rooms);
                if unread != s.dm_unread {
                    s.dm_unread = unread;
                    out.push(Change::DmUnread);
                }
            }
            Event::TimelineChanged { room, diff } => {
                if let Some((open, items)) = &mut s.timeline
                    && *open == room
                {
                    // A new thread reply leaves the newest main item as it was and changes
                    // only its root's summary. Forget what was read, so the next MarkRead
                    // goes out and reads the reply too.
                    if let ListDiff::Set { index, value } = &diff
                        && items
                            .get(*index)
                            .is_some_and(|old| old.thread != value.thread)
                        && matches!(&s.read_up_to, Some((r, _)) if *r == room)
                    {
                        s.read_up_to = None;
                    }
                    // A message whose picture moved to another file keeps the pixels it shows:
                    // our own picture's echo names the file on this device while it uploads,
                    // and the server's echo the uploaded one. The row showed a grey box again
                    // until the uploaded copy was fetched.
                    if let ListDiff::Set { index, value } = &diff
                        && let Some(old) = items.get(*index)
                        && old.id == value.id
                        && let (Some(from), Some(to)) =
                            (shown_picture(&old.body), shown_picture(&value.body))
                        && from != to
                        && !s.media.contains_key(to)
                        && let Some(ready @ MediaState::Ready(_)) = s.media.get(from).cloned()
                    {
                        s.media.insert(to.clone(), ready);
                    }
                    diff.apply(items);
                    out.push(Change::Timeline { room, diff });
                    jump_if_loaded(s, &mut out);
                }
            }
            Event::ThreadTimelineChanged { room, root, diff } => {
                if let Some(thread) = &mut s.thread
                    && thread.room == room
                    && thread.root == root
                {
                    diff.apply(&mut thread.items);
                    out.push(Change::ThreadTimeline { room, root, diff });
                }
            }
            Event::ThreadsChanged { room, mut threads } => {
                if matches!(&s.timeline, Some((open, _)) if *open == room) {
                    threads.sort_by_key(|t| std::cmp::Reverse(t.activity_ms));
                    if s.threads.as_ref() != Some(&(room.clone(), threads.clone())) {
                        s.threads = Some((room, threads));
                        out.push(Change::Threads);
                    }
                }
            }
            Event::ThreadsPaging { room, paging } => {
                if matches!(&s.timeline, Some((open, _)) if *open == room)
                    && std::mem::replace(&mut s.threads_paging, paging) != paging
                {
                    out.push(Change::ThreadsPaging);
                }
            }
            Event::HistoryPaging { room, paging } => {
                // The SDK says Idle after a page that failed too: the failure stays until the
                // user retries, or the timeline would ask again at once, and again.
                let keeps_failure = matches!(s.history, crate::model::HistoryPaging::Failed(_))
                    && paging == crate::model::HistoryPaging::Idle;
                if matches!(&s.timeline, Some((open, _)) if *open == room)
                    && s.history != paging
                    && !keeps_failure
                {
                    s.history = paging;
                    out.push(Change::HistoryPaging);
                }
            }
            Event::PublicRooms(rooms) => {
                // The whole directory. A search the user started meanwhile keeps its place.
                if s.explore.term.is_empty() && s.explore.server.is_none() {
                    s.explore.rooms = rooms;
                    s.explore.loaded = true;
                    out.push(Change::Explore);
                }
            }
            Event::RoomSearchResults {
                room,
                term,
                from,
                local,
                hits,
                next_batch,
            } => {
                if let Some(search) = s.room_search.as_mut()
                    && search.room == room
                    && search.term == term
                {
                    match from {
                        // A first page replaces whatever showed.
                        None if !search.loaded => {
                            search.hits = hits;
                            search.next_batch = next_batch;
                        }
                        // A next page counts only once, for the page that was asked for.
                        Some(from)
                            if search.loaded && search.next_batch.as_ref() == Some(&from) =>
                        {
                            for hit in hits {
                                if !search.hits.iter().any(|h| h.event_id == hit.event_id) {
                                    search.hits.push(hit);
                                }
                            }
                            search.next_batch = next_batch;
                        }
                        _ => return out,
                    }
                    search.loaded = true;
                    // Encryption cannot be turned off: an answer that did not learn the
                    // room's state does not make an encrypted room's search a server one.
                    search.local |= local;
                    out.push(Change::RoomSearch);
                }
            }
            Event::HierarchyPage {
                space,
                from,
                rooms,
                next,
                links,
                error,
            } => {
                let page = crate::hierarchy::Page {
                    rooms,
                    next,
                    links,
                    error,
                };
                if s.hierarchy.take_page(&space, from.as_deref(), page) {
                    out.push(Change::Hierarchy);
                }
            }
            Event::SpaceChildJoined { room, error } => {
                if s.hierarchy.joining.remove(&room) {
                    match error {
                        Some(e) => {
                            s.hierarchy.join_errors.insert(room, e);
                        }
                        None => {
                            s.hierarchy.joined.insert(room);
                        }
                    }
                    out.push(Change::Hierarchy);
                }
            }
            Event::ExploreResults {
                term,
                server,
                rooms,
            } => {
                if s.explore.term == term && s.explore.server == server {
                    s.explore.rooms = rooms;
                    s.explore.loaded = true;
                    out.push(Change::Explore);
                }
            }
            Event::ItemOpFinished {
                room,
                item,
                kind,
                error,
            } => {
                let open = matches!(&s.timeline, Some((open, _)) if *open == room);
                // Only the op that is on its way: a newer one on the item took its place.
                let current = matches!(
                    s.item_ops.get(&item),
                    Some(op) if op.kind == kind && op.error.is_none()
                );
                if open && current {
                    match error {
                        Some(error) => {
                            s.item_ops.insert(
                                item.clone(),
                                ItemOp {
                                    kind,
                                    error: Some(error),
                                },
                            );
                        }
                        None => {
                            s.item_ops.remove(&item);
                        }
                    }
                    out.push(Change::ItemOp(item));
                }
            }
            Event::PollCreated { room, error } => {
                if let Some(d) = s.poll_dialog.as_mut().filter(|d| d.room == room)
                    && d.state == crate::PollDialogState::Sending
                {
                    match error {
                        Some(why) => d.state = crate::PollDialogState::Failed(why),
                        None => s.poll_dialog = None,
                    }
                    out.push(Change::PollDialog);
                }
            }
            Event::PowerLevelsLoaded { room, result } => {
                if let Some(d) = s.power_levels.as_mut().filter(|d| d.room == room)
                    && d.state == crate::PowerDialogState::Loading
                {
                    match result {
                        Ok(loaded) => {
                            d.loaded = Some(loaded);
                            d.state = crate::PowerDialogState::Editing { problem: None };
                        }
                        Err(why) => d.state = crate::PowerDialogState::LoadFailed(why),
                    }
                    out.push(Change::PowerLevels);
                }
            }
            Event::PowerLevelsSaved { room, error } => {
                if let Some(d) = s.power_levels.as_mut().filter(|d| d.room == room)
                    && d.state == crate::PowerDialogState::Saving
                {
                    match error {
                        Some(why) => d.state = crate::PowerDialogState::Failed(why),
                        None => s.power_levels = None,
                    }
                    out.push(Change::PowerLevels);
                }
            }
            Event::EditHistoryLoaded { room, item, result } => {
                // Only for the dialog still open on that message and still loading.
                if let Some(h) = s.edit_history.as_mut()
                    && h.room == room
                    && h.item == item
                    && h.state == EditHistoryState::Loading
                {
                    h.state = match result {
                        Ok(mut versions) => {
                            versions
                                .sort_by_key(|v| (std::cmp::Reverse(v.timestamp_ms), v.original));
                            EditHistoryState::Loaded(versions)
                        }
                        Err(why) => EditHistoryState::Failed(why),
                    };
                    out.push(Change::EditHistory);
                }
            }
            Event::PinsChanged { room, pins } => {
                if matches!(&s.timeline, Some((open, _)) if *open == room) {
                    let error = s
                        .pins
                        .take()
                        .filter(|p| p.room == room)
                        .and_then(|p| p.error);
                    s.pins = Some(Pins {
                        room,
                        list: pins,
                        error,
                    });
                    out.push(Change::Pins);
                }
            }
            Event::ModerationChanged(moderation) => {
                let open = matches!(&s.timeline, Some((open, _)) if *open == moderation.room);
                if open && s.moderation.as_ref() != Some(&moderation) {
                    // A dialog whose action the new levels no longer allow closes.
                    if s.moderation_dialog.as_ref().is_some_and(|d| {
                        d.state != DialogState::Sending && !moderation.allows(d.action, &d.user)
                    }) {
                        s.moderation_dialog = None;
                        out.push(Change::ModerationDialog);
                    }
                    s.moderation = Some(moderation);
                    out.push(Change::Moderation);
                }
            }
            Event::Moderated {
                room,
                user,
                action,
                result,
            } => {
                if let Some(d) = s.moderation_dialog.as_mut()
                    && d.room == room
                    && d.user == user
                    && d.action == action
                    && d.state == DialogState::Sending
                {
                    match result {
                        Ok(()) => s.moderation_dialog = None,
                        Err(why) => d.state = DialogState::Failed(why),
                    }
                    out.push(Change::ModerationDialog);
                }
            }
            Event::SpaceChildrenChanged { space, result } => {
                let state = match s.space_children.as_mut() {
                    Some(SpaceChildrenDialog::Add(d)) if d.space == space => Some(&mut d.state),
                    Some(SpaceChildrenDialog::Remove(d)) if d.space == space => Some(&mut d.state),
                    _ => None,
                };
                if let Some(state) = state
                    && *state == DialogState::Sending
                {
                    match result {
                        Ok(()) => s.space_children = None,
                        Err(why) => *state = DialogState::Failed(why),
                    }
                    out.push(Change::SpaceChildren);
                }
            }
            Event::IgnoredUsersChanged(list) => {
                let list = crate::sorted_ignored(list);
                if s.ignored_users != list {
                    s.ignored_users = list;
                    out.push(Change::IgnoredUsers);
                }
            }
            Event::IgnoreSet {
                user,
                ignore,
                result,
            } => {
                if let Some(d) = s.ignore_dialog.as_mut()
                    && d.user == user
                    && d.ignore == ignore
                    && d.state == DialogState::Sending
                {
                    match result {
                        Ok(()) => {
                            s.ignore_dialog = None;
                            // The list follows with the next sync; show the change now.
                            if ignore {
                                s.ignored_users.push(user);
                            } else {
                                s.ignored_users.retain(|u| *u != user);
                            }
                            s.ignored_users =
                                crate::sorted_ignored(std::mem::take(&mut s.ignored_users));
                            out.push(Change::IgnoredUsers);
                        }
                        Err(why) => d.state = DialogState::Failed(why),
                    }
                    out.push(Change::IgnoreDialog);
                }
            }
            Event::Reported {
                room,
                target,
                result,
            } => {
                if let Some(d) = s.report.as_mut()
                    && d.room == room
                    && d.target == target
                    && d.state == DialogState::Sending
                {
                    match result {
                        Ok(()) => s.report = None,
                        Err(why) => d.state = DialogState::Failed(why),
                    }
                    out.push(Change::Report);
                }
            }
            Event::PinFailed { room, error } => {
                if pins_error(s, room, error) {
                    out.push(Change::Pins);
                }
            }
            Event::RoomSettingsChanged { room, settings } => {
                if crate::room_settings::changed(&mut s.room_settings, &room, settings) {
                    out.push(Change::RoomSettings);
                }
            }
            Event::RoomSettingSaved { room, field, error } => {
                if crate::room_settings::saved(&mut s.room_settings, &room, field, error) {
                    out.push(Change::RoomSettings);
                }
            }
            Event::Forwarded {
                room,
                item,
                to,
                result,
            } => {
                if let Some(f) = s.forward.as_mut()
                    && f.room == room
                    && f.item == item
                    && f.state == ForwardState::Sending(to)
                {
                    match result {
                        Ok(()) => s.forward = None,
                        Err(why) => f.state = ForwardState::Failed(why),
                    }
                    out.push(Change::Forward);
                }
            }
            Event::LocationSent { room, result } => {
                if let Some(d) = s.location.as_mut()
                    && d.room == room
                    && d.state == LocationState::Sending
                {
                    match result {
                        Ok(()) => s.location = None,
                        Err(why) => d.state = LocationState::Failed(why),
                    }
                    out.push(Change::Location);
                }
            }
            Event::JumpLoaded {
                room,
                event,
                result,
            } => {
                // Only the answer to the jump that runs: a later jump replaced an earlier one.
                if let Some(jump) = s
                    .jump
                    .as_mut()
                    .filter(|j| j.room == room && j.event == event && j.error.is_none())
                {
                    match result {
                        // The messages may reach core before or after this answer.
                        Ok(()) => jump_if_loaded(s, &mut out),
                        Err(why) => {
                            jump.error = Some(why);
                            out.push(Change::Jump);
                        }
                    }
                }
            }
            Event::AvatarLoaded { mxc, result } => {
                // An account switch since the ask emptied the map and drops the answer.
                if s.avatars.get(&mxc) == Some(&MediaState::Loading) {
                    let state = match result {
                        Ok(pixels) => MediaState::Ready(pixels),
                        Err(why) => MediaState::Failed(why),
                    };
                    s.avatars.insert(mxc.clone(), state);
                    out.push(Change::Avatar(mxc));
                }
            }
            Event::MediaLoaded { media, result } => {
                // Asked for by the open room only: another room opened since drops it.
                if s.media.get(&media) == Some(&MediaState::Loading) {
                    let state = match result {
                        Ok(pixels) => MediaState::Ready(pixels),
                        Err(why) => MediaState::Failed(why),
                    };
                    s.media.insert(media.clone(), state);
                    out.push(Change::Media(media));
                }
            }
            Event::AudioLoaded { media, result } => {
                // The player starts a clip that decoded and reports it; one that did not
                // shows its error instead of the play button.
                if let Err(why) = result
                    && s.playback.ended(&media, Some(why))
                {
                    out.push(Change::Playback(media));
                }
            }
            Event::VideoLoaded { media, result } => {
                // Like a clip: the player reports the start, a failed download shows why.
                if let Err(why) = result
                    && s.playback.ended(&media, Some(why))
                {
                    out.push(Change::Playback(media));
                }
            }
            Event::AudioStarted { media, duration_ms } => {
                if s.playback.started(&media, duration_ms) {
                    out.push(Change::Playback(media));
                }
            }
            Event::AudioProgress { media, position_ms } => {
                if s.playback.progress(&media, position_ms) {
                    out.push(Change::Playback(media));
                }
            }
            Event::RecordingStarted => {
                if s.recording.as_mut().is_some_and(|r| r.started()) {
                    out.push(Change::Recording);
                }
            }
            Event::RecordingProgress { elapsed_ms } => {
                if s.recording.as_mut().is_some_and(|r| r.progress(elapsed_ms)) {
                    out.push(Change::Recording);
                }
            }
            Event::RecordingFull { elapsed_ms } => {
                if s.recording.as_mut().is_some_and(|r| r.full(elapsed_ms)) {
                    out.push(Change::Recording);
                }
            }
            Event::RecordingFailed { error } => {
                if s.recording.as_mut().is_some_and(|r| r.failed(error)) {
                    out.push(Change::Recording);
                }
            }
            Event::AudioEnded { media, error } => {
                if s.playback.ended(&media, error) {
                    out.push(Change::Playback(media));
                }
            }
            Event::AttachmentSaved { room, item, result } => {
                let open = matches!(&s.timeline, Some((open, _)) if *open == room);
                if open && s.saves.get(&item) == Some(&SaveState::Saving) {
                    let state = match result {
                        Ok(path) => SaveState::Saved(path),
                        Err(why) => SaveState::Failed(why),
                    };
                    s.saves.insert(item.clone(), state);
                    out.push(Change::Save(item));
                }
            }
            Event::LinkPreviewsLoaded(on) => {
                if s.link_previews != on {
                    s.link_previews = on;
                    out.push(Change::LinkPreviews);
                }
            }
            Event::RoomGroupsLoaded(groups) => {
                if s.room_groups != groups {
                    s.room_groups = groups;
                    out.push(Change::RoomGroups);
                }
            }
            Event::RailSettingsLoaded(rail) => {
                if s.rail != rail {
                    s.rail = rail;
                    s.spaces = crate::rail::merged_spaces(s);
                    out.push(Change::RailSettings);
                }
            }
            Event::RoomChangesLoaded(on) => {
                if s.room_changes != on {
                    s.room_changes = on;
                    out.push(Change::RoomChanges);
                }
            }
            Event::PeerVerificationLoaded(on) => {
                let changed = s.peer_verification != on;
                s.peer_verification = on;
                s.peer_verification_loaded = true;
                if refuse_peer_request(s) {
                    out.push(Change::Verification);
                }
                if changed {
                    out.push(Change::PeerVerification);
                }
            }
            event @ (Event::DefaultAudioDevices { .. }
            | Event::EchoProfilesLoaded(_)
            | Event::EchoSetupProgress(_)
            | Event::EchoSetupDone(_)
            | Event::EchoSetupFailed(_)) => crate::echo_setup::apply(s, event, &mut out),
            Event::CallVolumesLoaded(stored) => {
                let volumes: BTreeMap<_, _> = stored
                    .into_iter()
                    .map(|(user, audio, volume)| ((user, audio), volume.clamped()))
                    .filter(|(_, volume)| !volume.is_default())
                    .collect();
                if s.call_volumes != volumes {
                    s.call_volumes = volumes;
                    out.push(Change::CallVolumes);
                }
            }
            Event::PreviewLoaded { url, result } => {
                if s.previews.get(&url) == Some(&crate::PreviewState::Loading) {
                    let state = match result {
                        Ok(p) if !p.is_empty() => crate::PreviewState::Ready(p),
                        Ok(_) => crate::PreviewState::Failed(Message::new("preview.empty")),
                        Err(why) => crate::PreviewState::Failed(why),
                    };
                    s.previews.insert(url.clone(), state);
                    out.push(Change::Preview(url));
                }
            }
            Event::NotificationSettingsLoaded(settings) => {
                if s.notifications != settings {
                    s.notifications = settings;
                    out.push(Change::Notifications);
                }
            }
            // Not state: the app decides on the UI thread whether it shows.
            Event::NotifyCandidate(_) => {}
            // The app decided whether it rings before this. A call rings once.
            Event::CallStarted { room, .. } => {
                s.call_alerts.insert(room);
            }
            Event::SendTypingLoaded(on) => {
                if s.send_typing != on {
                    s.send_typing = on;
                    out.push(Change::Typing);
                }
            }
            Event::OwnPresenceLoaded(kind) => {
                if s.own_presence != kind {
                    s.own_presence = kind;
                    out.push(Change::OwnPresence);
                }
            }
            Event::PresenceChanged { user, presence } => {
                // Polls repeat a report with a last-active time a few ms off; only what the
                // dot shows counts.
                let changed = !s
                    .presence
                    .get(&user)
                    .is_some_and(|old| old.shows_same(&presence));
                let newly = !s.presence_supported;
                s.presence_supported = true;
                if changed {
                    s.presence.insert(user.clone(), presence);
                }
                if newly {
                    out.push(Change::Presence);
                } else if changed {
                    out.push(Change::PresenceOf(user));
                }
            }
            Event::PresenceSupported(on) => {
                if s.presence_supported != on {
                    s.presence_supported = on;
                    if !on {
                        s.presence.clear();
                    }
                    out.push(Change::Presence);
                }
            }
            Event::TypingChanged { room, typers } => {
                let me: Option<UserId> = s.active_account.clone().map(UserId::from);
                let typers: Vec<_> = typers
                    .into_iter()
                    .filter(|t| Some(&t.user) != me.as_ref())
                    .collect();
                let old = s.typing.get(&room).cloned().unwrap_or_default();
                if old != typers {
                    if typers.is_empty() {
                        s.typing.remove(&room);
                    } else {
                        s.typing.insert(room.clone(), typers);
                    }
                    if matches!(&s.timeline, Some((open, _)) if *open == room) {
                        out.push(Change::Typing);
                    }
                }
            }
            Event::RoomHeaderChanged { room, header } => {
                if matches!(&s.timeline, Some((open, _)) if *open == room) {
                    s.header = Some((room, header));
                    out.push(Change::Header);
                }
            }
            // Selecting the room is the caller's job: it dispatches
            // `SelectRoom` for a room in `created_unopened`. A click on
            // another room in between zeroed the count, so it wins.
            Event::RoomCreated { room, space } => {
                if s.select_after_create > 0 {
                    s.select_after_create -= 1;
                    if space {
                        s.created_spaces.push(room.clone());
                    }
                    s.created_unopened.push(room);
                }
            }
            Event::RoomRightsChanged { room, rights } => {
                if matches!(&s.timeline, Some((open, _)) if *open == room)
                    && s.room_rights.as_ref() != Some(&(room.clone(), rights))
                {
                    s.room_rights = Some((room.clone(), rights));
                    out.push(Change::RoomRights);
                }
                if let Some(l) = s.leave.as_mut().filter(|l| l.room == room)
                    && l.rights != Some(rights)
                {
                    l.rights = Some(rights);
                    out.push(Change::Leave);
                }
            }
            Event::RoomLeft { room, error } => {
                if let Some(error) = error {
                    if let Some(l) = s.leave.as_mut().filter(|l| l.room == room) {
                        l.leaving = false;
                        l.error = Some(error);
                        out.push(Change::Leave);
                    }
                    return out;
                }
                if s.leave.as_ref().is_some_and(|l| l.room == room) {
                    s.leave = None;
                    out.push(Change::Leave);
                }
                if matches!(&s.timeline, Some((open, _)) if *open == room) {
                    leave_open_room(s, &room);
                    out.push(Change::Selection);
                    out.push(Change::Header);
                    out.push(Change::SidePanel);
                    out.push(Change::InviteDialog);
                    out.push(Change::RoomRights);
                }
                // The list of a space the user left has nothing to show: the homeserver's
                // takes its place. A room open in it stays open.
                if s.space_context.as_ref() == Some(&room) {
                    s.space_context = None;
                    s.homeserver_context = true;
                    if matches!(&s.selection, Selection::Space(id) | Selection::Browse(id) if *id == room)
                    {
                        s.selection = Selection::Homeserver;
                    }
                    out.push(Change::Selection);
                }
            }
            Event::RemovedFromRoom {
                room,
                name,
                by,
                reason,
                banned,
            } => {
                notice::push(
                    s,
                    NoticeKind::RemovedFromRoom {
                        room,
                        name,
                        by,
                        reason,
                        banned,
                    },
                );
                out.push(Change::Notices);
            }
            Event::UsersFound { room, term, result } => {
                if let Some(d) = s.invite.as_mut().filter(|d| {
                    d.room == room && d.query == term && d.search == UserSearch::Searching
                }) {
                    d.search = match result {
                        Ok(found) => UserSearch::Found(found),
                        Err(e) => UserSearch::Failed(e),
                    };
                    out.push(Change::InviteDialog);
                }
            }
            Event::InviteSent { room, user, error } => {
                let Some(d) = s.invite.as_mut().filter(|d| {
                    d.room == room && d.sending && d.picked.as_ref().is_some_and(|p| p.user == user)
                }) else {
                    return out;
                };
                match error {
                    Some(e) => {
                        d.sending = false;
                        d.error = Some(e);
                    }
                    None => s.invite = None,
                }
                out.push(Change::InviteDialog);
            }
            Event::InviteAnswered { room, error } => {
                let changed = match error {
                    Some(error) => {
                        let accept = s.answering.get(&room).is_none_or(|a| a.accept);
                        let new = InviteAnswer {
                            accept,
                            error: Some(error),
                        };
                        s.answering.insert(room.clone(), new.clone()) != Some(new)
                    }
                    None => s.answering.remove(&room).is_some(),
                };
                if changed {
                    out.push(Change::Invite(room));
                }
            }
            Event::TrustChanged(part) => {
                let t = &mut s.trust;
                let changed = match part {
                    TrustPart::SessionVerified(v) => {
                        let was = (t.session_verified, t.session_unknown);
                        t.session_verified = v;
                        t.session_unknown = false;
                        was != (v, false)
                    }
                    TrustPart::SessionUnknown => {
                        let was = (t.session_verified, t.session_unknown);
                        t.session_verified = false;
                        t.session_unknown = true;
                        was != (false, true)
                    }
                    TrustPart::CrossSigning(v) => std::mem::replace(&mut t.cross_signing, v) != v,
                    TrustPart::Recovery(v) => std::mem::replace(&mut t.recovery, v) != v,
                    TrustPart::Dehydration(v) => std::mem::replace(&mut t.dehydration, v) != v,
                    TrustPart::DehydrationRotating(v) => {
                        std::mem::replace(&mut t.dehydration_rotating, v) != v
                    }
                };
                let recovered = !matches!(
                    t.recovery,
                    crate::trust::Recovery::Disabled | crate::trust::Recovery::Unknown
                );
                let verified = t.session_verified;
                if recovered {
                    notice::forget_read(s, |k| matches!(k, NoticeKind::SetUpRecovery));
                }
                if verified {
                    notice::forget_read(s, |k| matches!(k, NoticeKind::SessionNotVerified));
                }
                if changed {
                    out.push(Change::Trust);
                }
            }
            Event::SessionsChanged(sessions) => {
                let before = std::mem::take(&mut s.trust.sessions);
                s.trust.set_sessions(sessions);
                if s.trust.sessions != before {
                    out.push(Change::Sessions);
                }
            }
            Event::VerificationChanged(v) => {
                if s.trust.verification != v {
                    // A flow that ends under the user's eyes leaves a notice with the
                    // outcome, unless the user ended it themselves.
                    if let (Some(old), Some(new)) = (&s.trust.verification, &v)
                        && old.id == new.id
                        && !old.phase.is_finished()
                        && new.phase.is_finished()
                    {
                        let ours = s.cancelled_by_us.as_deref() == Some(new.id.as_str());
                        let cancelled = match &new.phase {
                            VerificationPhase::Cancelled(reason) => Some(reason.clone()),
                            _ => None,
                        };
                        if !(ours && cancelled.is_some()) {
                            notice::push(
                                s,
                                NoticeKind::VerificationEnded {
                                    user: new.other_user.clone(),
                                    self_verification: new.self_verification,
                                    cancelled,
                                },
                            );
                        }
                    }
                    // A request the user never accepted that ends (they declined it, or the
                    // other side withdrew) leaves only its notice. Nothing opens for it.
                    let unanswered_end = match (&s.trust.verification, &v) {
                        (Some(old), Some(new)) => {
                            old.id == new.id
                                && old.incoming
                                && old.phase == VerificationPhase::Requested
                                && new.phase.is_finished()
                        }
                        _ => false,
                    };
                    let had_flow = s.trust.verification.is_some();
                    // A new incoming request is a notice. A panel left on an older flow (or
                    // on a request still being sent) must not turn into that request.
                    let new_incoming_request = match (&s.trust.verification, &v) {
                        (old, Some(new)) => {
                            new.incoming
                                && new.phase == VerificationPhase::Requested
                                && old.as_ref().is_none_or(|o| o.id != new.id)
                        }
                        _ => false,
                    };
                    s.trust.verification = if unanswered_end { None } else { v };
                    // With verification with other people off, their request is cancelled
                    // as it comes in.
                    if new_incoming_request {
                        refuse_peer_request(s);
                    }
                    out.push(Change::Verification);
                    if new_incoming_request && close_flow_panel(s) {
                        out.push(Change::SidePanel);
                    }
                    // The panel goes with its flow. A flow the user closed the panel on is
                    // dropped when the end it was cancelled with arrives.
                    if s.trust.verification.is_none() && had_flow && close_flow_panel(s) {
                        out.push(Change::SidePanel);
                    }
                    if s.cancel_on_arrival
                        && let Some(f) = s.trust.verification.as_ref().filter(|f| !f.incoming)
                    {
                        s.cancel_on_arrival = false;
                        if !f.phase.is_finished() {
                            s.cancelled_by_us = Some(f.id.clone());
                            s.forwards.push(Command::CancelVerification);
                        }
                    }
                    let closed_by_us = match &s.trust.verification {
                        Some(f) => {
                            f.phase.is_finished()
                                && s.side_panel.is_none()
                                && s.cancelled_by_us.as_deref() == Some(f.id.as_str())
                        }
                        None => false,
                    };
                    if closed_by_us {
                        s.trust.verification = None;
                        s.forwards.push(Command::DismissVerification);
                    }
                }
                // The scanner serves a flow that can still take a code. When the flow moves
                // on (a scan went through, the other side scanned ours, it ended) the camera
                // closes.
                let choosing = matches!(&s.trust.verification, Some(v) if v.phase.choosing());
                if s.qr_scan == Some(QrPurpose::Verification) && !choosing {
                    s.qr_scan = None;
                    s.forwards.push(Command::StopQrScan);
                    out.push(Change::QrScan);
                }
            }
            Event::RecoveryKey(key) => {
                s.trust.recovery_key = Some(key);
                out.push(Change::RecoveryKey);
            }
            Event::IdentityWarnings {
                room,
                users,
                was_verified,
            } => {
                let before: Vec<UserId> = s.violating_users().into_iter().map(|(u, _)| u).collect();
                let new = RoomViolations {
                    users,
                    was_verified,
                };
                let changed = if new.users.is_empty() {
                    s.violations.remove(&room).is_some()
                } else {
                    s.violations.insert(room, new.clone()) != Some(new)
                };
                if changed {
                    // Forget only users who were warned before and are not any more.
                    let after: Vec<UserId> =
                        s.violating_users().into_iter().map(|(u, _)| u).collect();
                    notice::forget_read(s, |k| {
                        matches!(k, NoticeKind::IdentityChange { user, .. }
                            if before.contains(user) && !after.contains(user))
                    });
                    identity::project_open_room(s);
                    out.push(Change::IdentityWarnings);
                    out.extend(
                        identity::refresh_approval(s)
                            .into_iter()
                            .map(Change::Identity),
                    );
                }
            }
            Event::IdentityChanged { user, identity } => {
                let change = match identity {
                    Some(mut identity) => {
                        identity.needs_approval = s.identity_violation(&user) == Some(false);
                        identity
                            .devices
                            .sort_by(|a, b| a.device_id.cmp(&b.device_id));
                        s.identities.insert(user.clone(), identity.clone()) != Some(identity)
                    }
                    None => s.identities.remove(&user).is_some(),
                };
                if change {
                    out.push(Change::Identity(user));
                }
            }
            Event::MembersChanged { room, members } => {
                let open = matches!(&s.timeline, Some((open, _)) if *open == room);
                let new = Some((room, members));
                if open && s.members != new {
                    s.members = new;
                    out.push(Change::Members);
                }
            }
            Event::KnockRequestsChanged(mut list) => {
                let open = matches!(&s.timeline, Some((open, _)) if *open == list.room);
                list.requests.sort_by_cached_key(|r| {
                    (
                        r.name.clone().unwrap_or_default().to_lowercase(),
                        r.user.clone(),
                    )
                });
                let new = Some(list);
                if open && s.knock_requests != new {
                    s.knock_requests = new;
                    out.push(Change::KnockRequests);
                }
            }
            Event::Knocked { room, result } => {
                if result.is_ok() {
                    s.knocked.insert(room.clone());
                }
                if let Some(d) = s.knock.as_mut()
                    && d.room.id == room
                    && d.state == KnockState::Sending
                {
                    d.state = match result {
                        Ok(()) => KnockState::Pending,
                        Err(why) => KnockState::Failed(why),
                    };
                }
                out.push(Change::Knock);
            }
            Event::KnockedRooms(set) => {
                // The server is the source of truth. A preview whose room left the set
                // without joining it was denied (or withdrawn) and offers the request again.
                if s.knocked != set {
                    s.knocked = set;
                    if let Some(d) = s.knock.as_mut()
                        && d.state == KnockState::Pending
                        && !s.knocked.contains(&d.room.id)
                        && !s.rooms.iter().any(|r| r.id == d.room.id)
                    {
                        d.state = KnockState::Editing;
                    }
                    out.push(Change::Knock);
                }
            }
            Event::ExtensionsChanged(mut list) => {
                list.sort_by_cached_key(|e| (e.name.to_lowercase(), e.id.clone()));
                s.extensions = list;
                let before = s.panels.len();
                let exts = &s.extensions;
                s.panels.retain(|p| {
                    exts.iter().any(|e| {
                        e.id == p.extension
                            && e.status == ExtStatus::Running
                            && e.has(Capability::Panel, None)
                    })
                });
                out.push(Change::Extensions);
                if s.panels.len() != before {
                    out.push(Change::Panels);
                }
            }
            Event::ExtensionStatus { id, status } => {
                if let Some(e) = s.extensions.iter_mut().find(|e| e.id == id) {
                    let running = status == ExtStatus::Running;
                    if e.status != status {
                        e.status = status;
                        out.push(Change::Extensions);
                    }
                    if !running {
                        let before = s.panels.len();
                        s.panels.retain(|p| p.extension != id);
                        if s.panels.len() != before {
                            out.push(Change::Panels);
                        }
                    }
                }
            }
            Event::ExtensionError { id, error } => {
                if let Some(e) = s.extensions.iter_mut().find(|e| e.id == id)
                    && e.last_error != error
                {
                    e.last_error = error;
                    out.push(Change::Extensions);
                }
            }
            Event::PanelChanged { id, panel } => {
                let allowed = s
                    .extensions
                    .iter()
                    .any(|e| e.id == id && e.has(Capability::Panel, None));
                let at = s.panels.iter().position(|p| p.extension == id);
                match (panel, at) {
                    (Some(panel), _) if !allowed || panel.extension != id => {}
                    (Some(panel), Some(i)) => {
                        if s.panels[i] != panel {
                            s.panels[i] = panel;
                            out.push(Change::Panels);
                        }
                    }
                    (Some(panel), None) => {
                        s.panels.push(panel);
                        out.push(Change::Panels);
                    }
                    (None, Some(i)) => {
                        s.panels.remove(i);
                        out.push(Change::Panels);
                    }
                    (None, None) => {}
                }
            }
            Event::RoomCallsChanged { room, members } => {
                let at = s.calls.iter().position(|c| c.room == room);
                if members.is_empty() {
                    // The next call in the room rings again.
                    s.call_alerts.remove(&room);
                }
                match (members.is_empty(), at) {
                    (true, Some(i)) => {
                        s.calls.remove(i);
                        out.push(Change::Calls);
                    }
                    (false, Some(i)) => {
                        if s.calls[i].members != members {
                            s.calls[i].members = members;
                            out.push(Change::Calls);
                        }
                    }
                    (false, None) => {
                        s.calls.push(RoomCall { room, members });
                        out.push(Change::Calls);
                    }
                    (true, None) => {}
                }
            }
            Event::CallState { room, state } => {
                if let Some(call) = s.active_call.as_mut()
                    && call.room == room
                {
                    let failed = match &state {
                        CallPhase::Failed(why, kind) => Some((why.clone(), *kind)),
                        _ => None,
                    };
                    let finished = failed.is_some() || state == CallPhase::Connected;
                    if call.state != state {
                        call.state = state;
                        out.push(Change::ActiveCall);
                    }
                    if failed.is_some() {
                        call.participants.clear();
                    }
                    if finished && s.pending.remove(&PendingOp::JoinCall) {
                        out.push(Change::Pending);
                    }
                    if let Some((why, kind)) = failed {
                        if kind == CallFailure::Forbidden && s.call_denied.insert(room.clone()) {
                            out.push(Change::Calls);
                        }
                        s.errors.insert(PendingOp::JoinCall, why);
                        out.push(Change::Error);
                    }
                }
            }
            Event::CallParticipants { room, participants } => {
                if let Some(call) = s.active_call.as_mut()
                    && call.room == room
                    && call.participants != participants
                {
                    call.participants = participants;
                    out.push(Change::ActiveCall);
                }
            }
            Event::FullyRead { room, event } => {
                let open = matches!(&s.timeline, Some((open, _)) if *open == room);
                let had = s.fully_read.as_ref().is_some_and(|(r, _)| *r == room);
                if open && !had {
                    s.fully_read = Some((room, event));
                    out.push(Change::FullyRead);
                }
            }
            Event::PinnedSpaces(spaces) => {
                let mut spaces: std::collections::BTreeSet<RoomId> = spaces.into_iter().collect();
                if !s.pinned_spaces_loaded {
                    s.pinned_spaces_loaded = true;
                    // What the user did before the load still holds, on top of what was saved.
                    let edits = std::mem::take(&mut s.pin_edits);
                    let saved = spaces.clone();
                    for (space, pinned) in &edits {
                        if *pinned {
                            spaces.insert(space.clone());
                        } else {
                            spaces.remove(space);
                        }
                    }
                    // The app saved the set core knew then, without the saved pins: it saves
                    // the whole set again.
                    if let Some((space, pinned)) = edits.last().filter(|_| spaces != saved) {
                        s.forwards.push(Command::SetSpacePinned {
                            space: space.clone(),
                            pinned: *pinned,
                            all: spaces.iter().cloned().collect(),
                        });
                    }
                }
                if s.pinned_spaces != spaces {
                    s.pinned_spaces = spaces;
                    out.push(Change::PinnedSpaces);
                }
            }
            Event::ServerSpace(space) => {
                if s.server_space != space {
                    s.server_space = space;
                    out.push(Change::ServerSpace);
                }
            }
            Event::SendReadReceipts(on) => {
                // The first load also tells the UI it may now send the receipt it held back.
                if !s.read_settings_loaded || s.send_read_receipts != on {
                    s.send_read_receipts = on;
                    s.read_settings_loaded = true;
                    out.push(Change::SendReadReceipts);
                }
            }
            Event::AudioDevices(mut audio) => {
                // A settings load knows nothing about the backend: keep what was found.
                if audio.denoise_backend.is_none() {
                    audio.denoise_backend = s.audio.denoise_backend.clone();
                }
                if audio.denoise_devices.is_empty() {
                    audio.denoise_devices = s.audio.denoise_devices.clone();
                }
                if audio.denoise_fallback.is_none() {
                    audio.denoise_fallback = s.audio.denoise_fallback.clone();
                }
                // Other speakers: the clips they failed may play now.
                if s.audio.output != audio.output || s.audio.outputs != audio.outputs {
                    for media in s.playback.clear_output_failures() {
                        out.push(Change::Playback(media));
                    }
                }
                if s.audio != audio {
                    s.audio = audio;
                    out.push(Change::Audio);
                }
            }
            Event::DenoiseBackend(name) => {
                if s.audio.denoise_backend.as_ref() != Some(&name) {
                    s.audio.denoise_backend = Some(name);
                    out.push(Change::Audio);
                }
            }
            Event::DenoiseDevices(devices) => {
                if s.audio.denoise_devices != devices {
                    s.audio.denoise_devices = devices;
                    out.push(Change::Audio);
                }
            }
            Event::DenoiseFallback(reason) => {
                if s.audio.denoise_fallback != reason {
                    s.audio.denoise_fallback = reason;
                    out.push(Change::Audio);
                }
            }
            Event::VideoDevices(video) => {
                if s.video != video {
                    s.video = video;
                    out.push(Change::Video);
                }
            }
            Event::ScreenSources(sources) => {
                if s.active_call.is_none() {
                    return out;
                }
                // The picker answers the start, so the start is no longer pending.
                if sources.is_some() && s.pending.remove(&PendingOp::ScreenShare) {
                    out.push(Change::Pending);
                }
                if s.screen_sources != sources {
                    s.screen_sources = sources;
                    out.push(Change::ScreenSources);
                }
            }
            Event::ScreenShareEnded(reason) => {
                if s.pending.remove(&PendingOp::ScreenShare) {
                    out.push(Change::Pending);
                }
                if let Some(call) = s.active_call.as_mut()
                    && call.screen_sharing
                {
                    call.screen_sharing = false;
                    out.push(Change::ActiveCall);
                }
                if s.errors.insert(PendingOp::ScreenShare, reason.clone()) != Some(reason) {
                    out.push(Change::Error);
                }
            }
            Event::ParticipantVideo {
                room,
                user,
                device,
                camera,
                screen,
            } => {
                if let Some(call) = s.active_call.as_mut()
                    && call.room == room
                    && let Some(p) = call
                        .participants
                        .iter_mut()
                        .find(|p| p.user == user && p.device == device)
                    && (p.camera != camera || p.screen != screen)
                {
                    p.camera = camera;
                    p.screen = screen;
                    out.push(Change::ActiveCall);
                }
            }
            Event::CallServerAdvertised(Some(advertised)) => {
                if s.call_advertised != Some(advertised) {
                    s.call_advertised = Some(advertised);
                    out.push(Change::CallServer);
                }
            }
            // Unknown changes nothing: Join stays enabled and an earlier answer stands.
            Event::CallServerAdvertised(None) => {}
            Event::CallServerChanged(server) => {
                if s.call_server != server {
                    s.call_server = server;
                    out.push(Change::CallServer);
                }
            }
            Event::LockSettings(settings) => {
                if s.lock.settings(settings) {
                    out.push(Change::Lock);
                }
            }
            Event::Update(report) => crate::update::apply(s, report, &mut out),
            Event::StorageSettings(settings) => {
                if s.storage.settings(settings) {
                    out.push(Change::Storage);
                }
            }
            Event::StorageFailed(why) => {
                if s.storage.failed(why) {
                    out.push(Change::Storage);
                }
            }
            Event::Locked => {
                if s.lock.set_locked() {
                    out.push(Change::Lock);
                }
            }
            Event::Unlocked => {
                if s.lock.set_unlocked() {
                    out.push(Change::Lock);
                }
            }
            Event::UnlockFailed(why) => {
                if s.lock.failed(why) {
                    out.push(Change::Lock);
                }
            }
            // Not state: the app hands it to the extension host.
            Event::RoomMessage { .. } => {}
            Event::PasswordBrowserUrl { url } => {
                // A change the user cancelled, or another account's, shows nothing.
                if s.pending.contains(&PendingOp::ChangePassword) {
                    s.password = if s.sign_in() == Some(SignIn::OAuth) {
                        PasswordStep::Managed { url }
                    } else {
                        PasswordStep::Browser { url }
                    };
                    out.push(Change::Password);
                }
            }
            Event::LayoutExported(_)
            | Event::LayoutFilePicked(_)
            | Event::LogsExported(_)
            | Event::LogsLoaded(_) => {}
            Event::KeyFilePicked { direction, picked } => {
                // A dialog of the other direction (the user switched while it was open) is
                // dropped: its file is not the one this dialog asked for.
                if s.keys.dialog == Some(direction) && !s.keys.running() {
                    match picked {
                        Ok(path) => {
                            s.keys.path = Some(path);
                            s.keys.step = crate::keys::KeyStep::Idle;
                            s.errors.remove(&direction.op());
                        }
                        Err(why) => {
                            s.errors.insert(direction.op(), why);
                        }
                    }
                    out.push(Change::Keys);
                }
            }
            Event::RoomKeysImported { imported, total } => {
                if s.pending.contains(&PendingOp::ImportRoomKeys) {
                    s.keys.step = crate::keys::KeyStep::Imported { imported, total };
                    out.push(Change::Keys);
                }
            }
            Event::ExportProgress { done, total } => {
                if s.pending.contains(&PendingOp::ExportData) {
                    s.export = DataExport::Running { done, total };
                    out.push(Change::Export);
                }
            }
            Event::DataExported { path } => {
                if s.pending.contains(&PendingOp::ExportData) {
                    s.export = DataExport::Done { path };
                    out.push(Change::Export);
                }
            }
            Event::AccountPageUrl { op, url } => {
                if s.pending.contains(&op) {
                    match op {
                        PendingOp::DeactivateAccount => {
                            s.deactivate = DeactivateStep::Managed { url };
                            out.push(Change::Deactivate);
                        }
                        PendingOp::LoadThreePids => {
                            s.threepids.managed = Some(url);
                            out.push(Change::ThreePids);
                        }
                        _ => {}
                    }
                }
            }
            Event::ThreePidsLoaded { account, mut list } => {
                if s.active_account.as_ref() == Some(&account) {
                    list.sort_by(|a, b| (a.medium, &a.address).cmp(&(b.medium, &b.address)));
                    if s.threepids.list.as_ref() != Some(&list) {
                        s.threepids.list = Some(list);
                        out.push(Change::ThreePids);
                    }
                }
            }
            Event::EmailTokenSent { email } => {
                if s.pending.contains(&PendingOp::AddEmail) {
                    s.threepids.email = EmailStep::Sent { email };
                    out.push(Change::ThreePids);
                }
            }
            Event::OpFinished { op, error } => {
                let was_pending = s.pending.remove(&op);
                if was_pending {
                    out.push(Change::Pending);
                }
                match op {
                    // The answer to a change or a download the user cancelled is not news,
                    // nor a voice message's of a room the user left.
                    PendingOp::ChangePassword | PendingOp::ExportData | PendingOp::SendVoice
                        if !was_pending =>
                    {
                        return out;
                    }
                    PendingOp::ChangePassword => {
                        s.password = match (&error, std::mem::take(&mut s.password)) {
                            // The account page stays linked: the change happens there.
                            (None, PasswordStep::Managed { url }) => PasswordStep::Managed { url },
                            (None, _) => PasswordStep::Changed,
                            (Some(_), _) => PasswordStep::Idle,
                        };
                        out.push(Change::Password);
                    }
                    PendingOp::ExportData => {
                        if error.is_some() || !matches!(s.export, DataExport::Done { .. }) {
                            s.export = DataExport::Idle;
                        }
                        out.push(Change::Export);
                    }
                    // A transfer of an account that went away is not news.
                    PendingOp::ExportRoomKeys | PendingOp::ImportRoomKeys if !was_pending => {
                        return out;
                    }
                    PendingOp::ExportRoomKeys | PendingOp::ImportRoomKeys => {
                        s.keys.step = match (&error, std::mem::take(&mut s.keys.step)) {
                            (Some(_), _) => crate::keys::KeyStep::Idle,
                            (None, done @ crate::keys::KeyStep::Imported { .. }) => done,
                            (None, _) if op == PendingOp::ImportRoomKeys => {
                                crate::keys::KeyStep::Imported {
                                    imported: 0,
                                    total: 0,
                                }
                            }
                            (None, _) => crate::keys::KeyStep::Exported {
                                path: s.keys.path.clone().unwrap_or_default(),
                            },
                        };
                        out.push(Change::Keys);
                    }
                    PendingOp::AddEmail if was_pending => {
                        // A refused add keeps the link step, so the user can try again.
                        if let EmailStep::Adding { email } = &s.threepids.email {
                            s.threepids.email = match error {
                                Some(_) => EmailStep::Sent {
                                    email: email.clone(),
                                },
                                None => EmailStep::Idle,
                            };
                        }
                        out.push(Change::ThreePids);
                    }
                    PendingOp::DeactivateAccount
                    | PendingOp::LoadThreePids
                    | PendingOp::RemoveThreePid
                        if was_pending =>
                    {
                        out.push(if op == PendingOp::DeactivateAccount {
                            Change::Deactivate
                        } else {
                            Change::ThreePids
                        });
                    }
                    _ => {}
                }
                // A request that failed has no flow to show.
                if op == PendingOp::RequestVerification
                    && error.is_some()
                    && s.trust.verification.is_none()
                {
                    s.cancel_on_arrival = false;
                    let back = s.verify_from.take();
                    if close_flow_panel(s) {
                        // Back to the panel the request came from, which shows the error.
                        s.side_panel = back.map(SidePanel::User);
                        out.push(Change::SidePanel);
                    }
                }
                match (op, error) {
                    (PendingOp::Login | PendingOp::Register, Some(msg)) => {
                        fail_auth(s, msg);
                        out.push(Change::Auth);
                    }
                    (PendingOp::Login | PendingOp::Register, None) => {}
                    (op, err) => {
                        // The media layer's answer to a click that already took effect.
                        if let Some(call) = s.active_call.as_mut() {
                            match (op, err.is_some()) {
                                (PendingOp::Camera, true) if call.camera_on => {
                                    call.camera_on = false;
                                    out.push(Change::ActiveCall);
                                }
                                (PendingOp::ScreenShare, false) if !call.screen_sharing => {
                                    call.screen_sharing = true;
                                    out.push(Change::ActiveCall);
                                }
                                _ => {}
                            }
                        }
                        let changed = match err {
                            Some(msg) => s.errors.insert(op, msg.clone()) != Some(msg),
                            None => s.errors.remove(&op).is_some(),
                        };
                        if changed {
                            out.push(Change::Error);
                        }
                    }
                }
            }
        }
        out
    }
}

/// Whether a link-a-device flow is under way.
fn running_link(s: &AppState) -> bool {
    !matches!(
        s.link_device,
        None | Some(LinkDeviceState::Done | LinkDeviceState::Failed(_))
    )
}

/// Whether `room` is encrypted, as its header or its summary says.
fn room_encrypted(s: &AppState, room: &RoomId) -> bool {
    let header = matches!(&s.header, Some((r, h)) if r == room && h.encrypted);
    header || s.rooms.iter().any(|r| r.id == *room && r.encrypted)
}

/// Whether the side panel holds a verification that is running or on its way. Another panel
/// must not replace it: the flow would lose its controls. A finished flow does not count: it is
/// dismissed here and the panel moves on.
fn verification_owns_panel(s: &mut AppState) -> bool {
    if s.side_panel != Some(SidePanel::Verification) {
        return false;
    }
    if s.trust.flow_open() || s.pending.contains(&PendingOp::RequestVerification) {
        return true;
    }
    if s.trust.verification.take().is_some() {
        s.forwards.push(Command::DismissVerification);
    }
    false
}

/// Closes the side panel when it shows the verification flow. A user panel or the member
/// list has nothing to do with a flow and stays open. Returns whether it closed.
fn close_flow_panel(s: &mut AppState) -> bool {
    if s.side_panel == Some(SidePanel::Verification) {
        s.side_panel = None;
        true
    } else {
        false
    }
}

/// Cancels the open request of another person while verification with other people is off,
/// once the saved setting is known. The request leaves no notice and opens nothing. True when
/// one was cancelled.
fn refuse_peer_request(s: &mut AppState) -> bool {
    if s.peer_verification || !s.peer_verification_loaded {
        return false;
    }
    let Some(v) =
        s.trust.verification.as_ref().filter(|v| {
            v.incoming && !v.self_verification && v.phase == VerificationPhase::Requested
        })
    else {
        return false;
    };
    s.cancelled_by_us = Some(v.id.clone());
    s.trust.verification = None;
    s.forwards.push(Command::CancelVerification);
    true
}

/// Whether `space` is a joined top-level space where the user may send `m.space.child`.
fn may_add_children(s: &AppState, space: &RoomId) -> bool {
    s.spaces
        .iter()
        .any(|sp| sp.id == *space && sp.can_add_children)
}

/// Drops everything that belongs to the previously active account.
fn reset_account_data(s: &mut AppState) {
    s.presence.clear();
    s.presence_supported = false;
    s.own_presence = crate::presence::PresenceKind::Online;
    s.read_settings_loaded = false;
    s.identities.clear();
    s.fully_read = None;
    s.read_up_to = None;
    s.members = None;
    s.knock_requests = None;
    s.knock = None;
    s.knocked.clear();
    s.violations.clear();
    s.spaces.clear();
    s.top_spaces.clear();
    s.sub_spaces.clear();
    s.rail = crate::RailSettings::default();
    s.peer_verification = false;
    s.peer_verification_loaded = false;
    s.room_changes = false;
    s.pinned_spaces.clear();
    s.pinned_spaces_loaded = false;
    s.pin_edits.clear();
    s.server_space = None;
    s.rooms.clear();
    s.dm_unread = 0;
    s.selection = Selection::Dms;
    s.space_context = None;
    s.homeserver_context = false;
    s.timeline = None;
    s.edit_history = None;
    s.pins = None;
    s.forward = None;
    s.location = None;
    s.moderation = None;
    s.moderation_dialog = None;
    s.report = None;
    s.space_children = None;
    s.ignored_users.clear();
    s.ignore_dialog = None;
    s.poll_dialog = None;
    s.power_levels = None;
    s.room_settings = None;
    s.jump = None;
    s.item_ops.clear();
    s.media.clear();
    s.avatars.clear();
    // Off is the safe default until the next account's setting loads, so its links never
    // reach a homeserver early. A late PreviewLoaded finds no Loading entry and is dropped.
    s.link_previews = false;
    s.room_groups = crate::RoomGroups::default();
    s.call_volumes.clear();
    s.notifications = crate::NotifySettings::default();
    s.call_alerts.clear();
    s.previews.clear();
    s.saves.clear();
    s.header = None;
    s.explore = ExploreState::default();
    s.hierarchy = HierarchyState::default();
    s.pending.clear();
    s.errors.clear();
    s.select_after_create = 0;
    s.created_unopened.clear();
    s.created_spaces.clear();
    s.sync = SyncState::Idle;
    s.sync_mode = None;
    s.qr_login_offered = false;
    s.server_knock = false;
    s.server_restricted = true;
    s.answering.clear();
    s.trust = TrustState::default();
    s.side_panel = None;
    s.thread = None;
    s.threads = None;
    s.threads_paging = crate::model::ThreadsPaging::default();
    s.history = crate::model::HistoryPaging::default();
    s.room_search = None;
    if s.playback.leave_room().is_some() {
        s.forwards.push(Command::StopAudio);
    }
    if s.recording.take().is_some() {
        s.forwards.push(Command::CancelRecording);
    }
    s.cancel_on_arrival = false;
    s.extensions.clear();
    s.panels.clear();
    s.calls.clear();
    // The call belongs to the account that goes away. The app leaves it before it signs out
    // or switches, so this only makes sure that nothing keeps running.
    if s.active_call.take().is_some() {
        s.forwards.push(Command::LeaveCall);
    }
    s.audio.input = None;
    s.audio.output = None;
    s.video.camera = None;
    s.screen_sources = None;
    if s.qr_scan.take().is_some() {
        s.forwards.push(Command::StopQrScan);
    }
    if std::mem::take(&mut s.camera_preview) {
        s.forwards.push(Command::PreviewCamera(false));
    }
    if std::mem::take(&mut s.mic_test) {
        s.forwards.push(Command::TestMicrophone(false));
    }
    crate::echo_setup::stop(s);
    s.echo.profiles.clear();
    s.echo.run = crate::EchoSetupRun::Idle;
    s.call_server = None;
    s.call_advertised = None;
    s.call_denied.clear();
    s.room_tags.clear();
    s.room_modes.clear();
    s.push_rules = None;
    s.replacements.clear();
    s.successor_joins.clear();
    s.successor_errors.clear();
    // A grant still running belongs to the account that goes away. The
    // adapter ends it when it gets the command.
    if running_link(s) {
        s.forwards.push(Command::CancelLinkDevice);
    }
    s.link_device = None;
    s.link_flow = None;
    // The adapter stops both when the account goes away.
    s.password = PasswordStep::Idle;
    s.export = DataExport::Idle;
    s.keys = crate::keys::KeyTransfer::default();
    s.deactivate = DeactivateStep::Idle;
    s.threepids = ThreePids::default();
}

/// The open room `room` was left: the view goes to the space home it was in, else the
/// homeserver's list, else the DMs, and what belonged to the room closes.
fn leave_open_room(s: &mut AppState, room: &RoomId) {
    let dm = s.rooms.iter().any(|r| r.id == *room && r.is_dm);
    s.selection = match (&s.space_context, s.homeserver_context, dm) {
        (Some(space), _, _) => Selection::Space(space.clone()),
        (None, true, _) | (None, false, false) => Selection::Homeserver,
        (None, false, true) => Selection::Dms,
    };
    s.timeline = None;
    s.header = None;
    s.side_panel = None;
    s.thread = None;
    s.threads = None;
    s.threads_paging = crate::model::ThreadsPaging::default();
    s.history = crate::model::HistoryPaging::default();
    s.room_search = None;
    s.invite = None;
    s.room_rights = None;
    s.forward = None;
    s.edit_history = None;
    s.pins = None;
    s.jump = None;
}

fn header_from_summary(rooms: &[RoomSummary], id: &RoomId) -> Option<(RoomId, RoomHeader)> {
    let r = rooms.iter().find(|r| r.id == *id)?;
    Some((
        id.clone(),
        RoomHeader {
            name: r.name.clone(),
            topic: None,
            encrypted: r.encrypted,
            members: 0,
        },
    ))
}

fn fail_auth(s: &mut AppState, msg: Message) {
    s.pending.remove(&PendingOp::Login);
    s.pending.remove(&PendingOp::Register);
    s.login_flow = None;
    // A registration that failed goes back to its form, with the reason.
    if let AuthState::Register { step, error, .. } = &mut s.auth {
        *step = SignupStep::Form;
        *error = Some(msg);
        return;
    }
    // Inside the method choice a failure stays there, with the reason.
    if matches!(
        s.auth,
        AuthState::Choose { .. }
            | AuthState::WaitingForBrowser { .. }
            | AuthState::DeviceGrant { .. }
            | AuthState::QrLogin { .. }
    ) && let Some((server, methods)) = s.login_methods.clone()
    {
        s.auth = AuthState::Choose {
            server,
            methods,
            error: Some(msg),
        };
        return;
    }
    s.login_methods = None;
    s.auth = AuthState::SignedOut {
        pending: false,
        error: Some(msg),
    };
}

/// The methods of the last discovery, if it was for `server`.
fn offered<'a>(s: &'a AppState, server: &str) -> Option<&'a [LoginMethod]> {
    match &s.login_methods {
        Some((known, methods)) if known.trim() == server.trim() => Some(methods),
        _ => None,
    }
}

/// Marks a browser or device flow as started. False if it is not allowed or
/// another sign-in is already running. Otherwise returns the new flow's id.
fn start_flow(s: &mut AppState, allowed: bool) -> Option<u64> {
    if !allowed || s.pending.contains(&PendingOp::Login) || s.pending.contains(&PendingOp::Register)
    {
        return None;
    }
    s.pending.insert(PendingOp::Login);
    s.flow_seq += 1;
    s.login_flow = Some(s.flow_seq);
    if let AuthState::Choose { error, .. } = &mut s.auth {
        *error = None;
    }
    Some(s.flow_seq)
}

fn back_to_choose(s: &mut AppState) {
    s.pending.remove(&PendingOp::Login);
    s.login_flow = None;
    s.auth = match s.login_methods.clone() {
        Some((server, methods)) => AuthState::Choose {
            server,
            methods,
            error: None,
        },
        None => AuthState::SignedOut {
            pending: false,
            error: None,
        },
    };
}

fn dm_unread(rooms: &[RoomSummary]) -> u32 {
    rooms
        .iter()
        .filter(|r| r.is_dm)
        .fold(0u32, |acc, r| acc.saturating_add(r.unread))
}

/// Marks an edit, delete or reaction on `item` as on its way. It replaces what was there.
fn start_item_op(s: &mut AppState, item: &TimelineId, kind: ItemOpKind) {
    s.item_ops
        .insert(item.clone(), ItemOp { kind, error: None });
}

/// The items of `room`, when it is the open room.
fn open_items<'a>(s: &'a AppState, room: &RoomId) -> Option<&'a [TimelineItem]> {
    match &s.timeline {
        Some((open, items)) if open == room => Some(items),
        _ => None,
    }
}

/// A message that can be forwarded: one the server has, with words, a file or a picture.
fn can_forward(item: &TimelineItem) -> bool {
    item.is_remote()
        && matches!(
            item.body,
            TimelineBody::Text(_)
                | TimelineBody::Rich(_)
                | TimelineBody::File(_)
                | TimelineBody::Image(_)
                | TimelineBody::Audio(_)
                | TimelineBody::Video(_)
        )
}

/// The user may end the poll `item` of `room`: an open poll the server has, which the user
/// started or may redact.
pub(crate) fn can_end_poll(s: &AppState, room: &RoomId, item: &TimelineItem) -> bool {
    let TimelineBody::Poll(poll) = &item.body else {
        return false;
    };
    let may = item.own || s.rooms.iter().any(|r| r.id == *room && r.can_redact);
    item.is_remote() && !poll.ended && may
}

/// The picture a message shows in its row: a picture's or a sticker's, a video's poster.
fn shown_picture(body: &TimelineBody) -> Option<&MediaId> {
    match body {
        TimelineBody::Image(a) | TimelineBody::Sticker(a) => a.media.as_ref(),
        TimelineBody::Video(v) => v.thumbnail.as_ref(),
        _ => None,
    }
}

/// Ends the running jump once its message is in the open timeline. A failed jump stays as it
/// is: the messages that arrive later do not scroll the timeline.
fn jump_if_loaded(s: &mut AppState, out: &mut Vec<Change>) {
    let Some(jump) = s.jump.as_ref().filter(|j| j.error.is_none()) else {
        return;
    };
    let loaded = open_items(s, &jump.room).is_some_and(|items| {
        items
            .iter()
            .any(|i| i.event_id.as_ref() == Some(&jump.event))
    });
    if loaded && let Some(jump) = s.jump.take() {
        out.push(Change::Jump);
        out.push(Change::JumpTo(jump.event));
    }
}

/// Records `error` on the pinned bar of `room`, if it is the open room. Returns whether it
/// did.
fn pins_error(s: &mut AppState, room: RoomId, error: Message) -> bool {
    if !matches!(&s.timeline, Some((open, _)) if *open == room) {
        return false;
    }
    match s.pins.as_mut().filter(|p| p.room == room) {
        Some(p) => p.error = Some(error),
        None => {
            s.pins = Some(Pins {
                room,
                list: Vec::new(),
                error: Some(error),
            });
        }
    }
    true
}

/// The item `id` of `room`, when it is the open room and has it.
fn open_item<'a>(s: &'a AppState, room: &RoomId, id: &TimelineId) -> Option<&'a TimelineItem> {
    open_items(s, room)?
        .iter()
        .find(|i| i.id == *id)
        // A message of the thread panel, which left the main timeline.
        .or_else(|| {
            s.thread
                .as_ref()
                .filter(|t| t.room == *room)?
                .items
                .iter()
                .find(|i| i.id == *id)
        })
}

/// The item `id` of `room`, when it is the open room and has it in its timeline or in its
/// open thread. A thread's items have ids of their own, also for the root.
fn open_or_thread_item<'a>(
    s: &'a AppState,
    room: &RoomId,
    id: &TimelineId,
) -> Option<&'a TimelineItem> {
    open_item(s, room, id).or_else(|| {
        open_items(s, room)?;
        let thread = s.thread.as_ref().filter(|t| t.room == *room)?;
        thread.items.iter().find(|i| i.id == *id)
    })
}

/// Marks a page of `space`'s hierarchy as on its way and gives the command that asks for it.
fn hierarchy_page(s: &mut AppState, space: RoomId, from: Option<String>) -> Command {
    s.hierarchy.ask(&space, from.clone());
    Command::HierarchyPage { space, from }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::UserId;
    use crate::model::{Membership, MessageTrust, Protection, RoomHeader, SendState, TimelineBody};

    fn rid(s: &str) -> RoomId {
        RoomId::new(s).unwrap()
    }
    fn space(id: &str, name: &str) -> Space {
        Space {
            id: rid(id),
            name: name.into(),
            avatar: None,
            can_add_children: true,
            can_invite: true,
            topic: None,
            members: 0,
        }
    }
    fn room(id: &str, dm: bool, unread: u32) -> RoomSummary {
        RoomSummary {
            id: rid(id),
            name: id.into(),
            is_dm: dm,
            unread,
            highlight: 0,
            parent_spaces: vec![],
            encrypted: false,
            membership: Membership::Joined,
            dm_peer: None,
            can_join_call: true,
            marked_unread: false,
            alias: None,
            can_notify_room: false,
            can_pin: false,
            can_redact: false,
            is_call: false,
            preview: None,
            avatar: None,
        }
    }
    fn invited(id: &str, dm: bool, inviter: &str) -> RoomSummary {
        RoomSummary {
            membership: Membership::Invited {
                inviter: inviter.into(),
            },
            ..room(id, dm, 0)
        }
    }
    fn account(id: &str) -> Account {
        Account {
            id: AccountId::new(id).unwrap(),
            homeserver: "http://h".into(),
            display_name: None,
            protection: Protection::Passphrase,
            sign_in: crate::SignIn::Password,
        }
    }
    fn item(body: &str) -> TimelineItem {
        TimelineItem {
            id: TimelineId::new(body),
            send_state: SendState::Sent,
            own: false,
            trust: MessageTrust::Encrypted,
            event_id: None,
            sender: UserId::new("@a:x").unwrap(),
            sender_name: None,
            body: TimelineBody::Text(body.into()),
            timestamp_ms: 1,
            reactions: Vec::new(),
            reply_to: None,
            edited: false,
            can_edit: false,
            read_by: Vec::new(),
            mentions: Box::default(),
            mentioned: Box::default(),
            mentions_me: false,
            thread: None,
            sender_avatar: None,
        }
    }
    fn login() -> Command {
        Command::Login {
            homeserver: "h".into(),
            username: "u".into(),
            password: "p".into(),
        }
    }

    #[test]
    fn selection_is_local() {
        let mut c = Core::new();
        assert_eq!(c.dispatch(Command::SelectSpace(rid("!s:x"))), None);
        assert_eq!(c.state.selection, Selection::Space(rid("!s:x")));
        assert_eq!(c.state.space_context, Some(rid("!s:x")));
        assert_eq!(c.dispatch(Command::OpenProfile), None);
        assert_eq!(c.state.selection, Selection::Profile);
        assert_eq!(c.dispatch(Command::SelectDms), None);
        assert_eq!(c.state.selection, Selection::Dms);
        assert_eq!(c.state.space_context, None);
    }

    #[test]
    fn adapter_commands_are_forwarded() {
        let mut c = Core::new();
        let cmd = Command::SelectRoom(rid("!r:x"));
        assert_eq!(c.dispatch(cmd.clone()), Some(cmd));
        assert_eq!(c.state.timeline, Some((rid("!r:x"), vec![])));
        assert_eq!(c.dispatch(Command::OpenExplore), Some(Command::OpenExplore));
        assert_eq!(c.state.selection, Selection::Explore);
        assert_eq!(c.dispatch(Command::SignOut), Some(Command::SignOut));
    }

    #[test]
    fn the_homeserver_list_is_a_context_a_room_keeps() {
        let mut c = Core::new();
        assert_eq!(c.dispatch(Command::SelectHomeserver), None);
        assert_eq!(c.state.selection, Selection::Homeserver);
        assert!(c.state.homeserver_context);
        assert_eq!(c.state.space_context, None);
        c.dispatch(Command::SelectRoom(rid("!r:x")));
        assert!(c.state.homeserver_context);
        // A space or the direct messages take the context over.
        c.dispatch(Command::SelectSpace(rid("!s:x")));
        assert!(!c.state.homeserver_context);
        c.dispatch(Command::SelectHomeserver);
        assert_eq!(c.state.space_context, None);
        c.dispatch(Command::SelectDms);
        assert!(!c.state.homeserver_context);
    }

    #[test]
    fn room_keeps_space_context() {
        let mut c = Core::new();
        c.dispatch(Command::SelectSpace(rid("!s:x")));
        c.dispatch(Command::SelectRoom(rid("!r:x")));
        assert_eq!(c.state.space_context, Some(rid("!s:x")));
    }

    #[test]
    fn set_language_goes_to_the_app_and_changes_no_state() {
        let mut c = Core::new();
        let before = c.state.clone();
        let cmd = Command::SetLanguage("de".to_owned());
        assert_eq!(c.dispatch(cmd.clone()), Some(cmd));
        assert_eq!(c.state, before);
    }

    #[test]
    fn set_layout_goes_to_the_app_and_changes_no_state() {
        let mut c = Core::new();
        let before = c.state.clone();
        let cmd = Command::SetLayout("dark".to_owned());
        assert_eq!(c.dispatch(cmd.clone()), Some(cmd));
        assert_eq!(c.state, before);
    }

    #[test]
    fn layout_files_and_lists_go_to_the_app_and_change_no_state() {
        let mut c = Core::new();
        let before = c.state.clone();
        for cmd in [
            Command::SetLayouts("[]".to_owned()),
            Command::ExportLayout {
                name: "Mine".to_owned(),
                json: "{}".to_owned(),
            },
            Command::ImportLayout {
                title: "Import".to_owned(),
                filter: "Layouts".to_owned(),
            },
        ] {
            assert_eq!(c.dispatch(cmd.clone()), Some(cmd));
        }
        assert!(
            c.apply(Event::LayoutFilePicked(Ok("{}".to_owned())))
                .is_empty()
        );
        assert!(
            c.apply(Event::LayoutExported(Ok("/tmp/a.json".to_owned())))
                .is_empty()
        );
        assert_eq!(c.state, before);
    }

    #[test]
    fn dispatch_inserts_pending_in_same_call() {
        let mut c = Core::new();
        assert_eq!(c.dispatch(login()), Some(login()));
        assert!(c.state.pending.contains(&PendingOp::Login));
        assert_eq!(
            c.state.auth,
            AuthState::SignedOut {
                pending: true,
                error: None
            }
        );
        // duplicate click is not forwarded again
        assert_eq!(c.dispatch(login()), None);

        let mut c = Core::new();
        let r = Command::register("h", "u", "p");
        assert!(c.dispatch(r).is_some());
        assert!(c.state.pending.contains(&PendingOp::Register));

        let mut c = Core::new();
        assert!(
            c.dispatch(Command::CreateRoom(NewRoom::space("n")))
                .is_some()
        );
        assert!(
            c.dispatch(Command::Join {
                address: "#a:x".into()
            })
            .is_some()
        );
        assert_eq!(
            c.state.pending.iter().copied().collect::<Vec<_>>(),
            [PendingOp::Join, PendingOp::CreateRoom]
        );
    }

    #[test]
    fn failed_add_account_login_can_return_to_ready() {
        let mut c = Core::new();
        c.dispatch(login());
        c.apply(Event::SignedIn(account("@a:x")));
        c.apply(Event::SpacesChanged(ListDiff::PushBack(space("!s:x", "S"))));
        let a = AccountId::new("@a:x").unwrap();
        c.dispatch(login());
        c.apply(Event::AuthFailed("bad".into()));
        assert_ne!(c.state.auth, AuthState::Ready);
        assert_eq!(c.dispatch(Command::SwitchAccount(a.clone())), None);
        assert_eq!(c.state.auth, AuthState::Ready);
        assert_eq!(c.state.active_account, Some(a));
        assert_eq!(c.state.spaces.len(), 1);
    }

    #[test]
    fn auth_failure_clears_pending() {
        let mut c = Core::new();
        c.dispatch(login());
        let ch = c.apply(Event::AuthFailed("bad".into()));
        assert!(ch.contains(&Change::Auth));
        assert!(c.state.pending.is_empty());
        assert_eq!(
            c.state.auth,
            AuthState::SignedOut {
                pending: false,
                error: Some("bad".into())
            }
        );
    }

    #[test]
    fn signed_in_and_out() {
        let mut c = Core::new();
        c.dispatch(login());
        let ch = c.apply(Event::SignedIn(account("@a:x")));
        assert_eq!(ch, [Change::Accounts, Change::Auth, Change::Pending]);
        assert_eq!(c.state.auth, AuthState::Ready);
        assert_eq!(
            c.state.active_account,
            Some(AccountId::new("@a:x").unwrap())
        );
        c.apply(Event::SpacesChanged(ListDiff::PushBack(space("!s:x", "S"))));
        let ch = c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
        assert!(ch.contains(&Change::Reset));
        assert!(c.state.spaces.is_empty());
        assert!(c.state.accounts.is_empty());
        assert_eq!(
            c.state.auth,
            AuthState::SignedOut {
                pending: false,
                error: None
            }
        );
    }

    #[test]
    fn sign_out_active_then_switch_forwards() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.apply(Event::SignedIn(account("@b:x")));
        let a = AccountId::new("@a:x").unwrap();
        let b = AccountId::new("@b:x").unwrap();
        c.apply(Event::SignedOut(b.clone()));
        assert_eq!(c.state.active_account, None);
        let cmd = Command::SwitchAccount(a.clone());
        assert_eq!(c.dispatch(cmd.clone()), Some(cmd));
        assert_eq!(c.state.active_account, Some(a));
    }

    #[test]
    fn signed_in_other_account_resets() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.apply(Event::SpacesChanged(ListDiff::PushBack(space("!s:x", "S"))));
        let ch = c.apply(Event::SignedIn(account("@b:x")));
        assert!(ch.contains(&Change::Reset));
        assert!(c.state.spaces.is_empty());
        assert_eq!(
            c.state.active_account,
            Some(AccountId::new("@b:x").unwrap())
        );
        // same account again does not reset
        c.apply(Event::SpacesChanged(ListDiff::PushBack(space("!t:x", "T"))));
        let ch = c.apply(Event::SignedIn(account("@b:x")));
        assert!(!ch.contains(&Change::Reset));
        assert_eq!(c.state.spaces.len(), 1);
    }

    #[test]
    fn a_late_name_after_a_switch_keeps_the_new_account_active() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.apply(Event::SignedIn(account("@b:x")));
        let a = AccountId::new("@a:x").unwrap();
        let b = AccountId::new("@b:x").unwrap();
        c.dispatch(Command::SwitchAccount(a.clone()));
        // The adapter still had b active when b's name arrived.
        let ch = c.apply(Event::AccountNamed {
            account: b.clone(),
            name: "Bob".into(),
        });
        assert_eq!(c.state.active_account, Some(a));
        assert!(!ch.contains(&Change::Reset));
        assert!(ch.contains(&Change::Accounts));
        let bob = c.state.accounts.iter().find(|x| x.id == b).unwrap();
        assert_eq!(bob.display_name.as_deref(), Some("Bob"));
        // A name for an account core does not know is ignored.
        let ch = c.apply(Event::AccountNamed {
            account: AccountId::new("@c:x").unwrap(),
            name: "Cy".into(),
        });
        assert!(ch.is_empty());
    }

    #[test]
    fn switch_account_resets_locally() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.apply(Event::SignedIn(account("@b:x")));
        c.apply(Event::SpacesChanged(ListDiff::PushBack(space("!s:x", "S"))));
        let a = AccountId::new("@a:x").unwrap();
        let cmd = Command::SwitchAccount(a.clone());
        assert_eq!(c.dispatch(cmd.clone()), Some(cmd.clone()));
        assert!(c.state.spaces.is_empty());
        assert_eq!(c.state.active_account, Some(a));
        assert_eq!(c.dispatch(cmd), None);
        let unknown = Command::SwitchAccount(AccountId::new("@z:x").unwrap());
        assert_eq!(c.dispatch(unknown), None);
    }

    #[test]
    fn apply_gives_patch_level_changes() {
        let mut c = Core::new();
        let d = ListDiff::Append(vec![space("!a:x", "A"), space("!b:x", "B")]);
        assert_eq!(
            c.apply(Event::SpacesChanged(d.clone())),
            [Change::Spaces(d)]
        );
        let d = ListDiff::Set {
            index: 1,
            value: space("!b:x", "B2"),
        };
        assert_eq!(
            c.apply(Event::SpacesChanged(d.clone())),
            [Change::Spaces(d)]
        );
        assert_eq!(c.state.spaces[1].name, "B2");
    }

    #[test]
    fn dm_unread_is_derived() {
        let mut c = Core::new();
        let ch = c.apply(Event::RoomsChanged(ListDiff::Append(vec![
            room("!a:x", true, 2),
            room("!b:x", false, 5),
            room("!c:x", true, 3),
        ])));
        assert_eq!(c.state.dm_unread, 5);
        assert!(ch.contains(&Change::DmUnread));
        let ch = c.apply(Event::RoomsChanged(ListDiff::Set {
            index: 1,
            value: room("!b:x", false, 9),
        }));
        assert_eq!(ch.len(), 1);
        assert_eq!(c.state.dm_unread, 5);
    }

    #[test]
    fn timeline_only_for_open_room() {
        let mut c = Core::new();
        let d = ListDiff::PushBack(item("hi"));
        let stray = Event::TimelineChanged {
            room: rid("!r:x"),
            diff: d.clone(),
        };
        assert!(c.apply(stray.clone()).is_empty());
        c.dispatch(Command::SelectRoom(rid("!r:x")));
        let ch = c.apply(stray);
        assert_eq!(
            ch,
            [Change::Timeline {
                room: rid("!r:x"),
                diff: d
            }]
        );
        assert_eq!(c.state.timeline.as_ref().unwrap().1.len(), 1);
        let other = Event::TimelineChanged {
            room: rid("!o:x"),
            diff: ListDiff::Clear,
        };
        assert!(c.apply(other).is_empty());
    }

    #[test]
    fn sync_mode_is_kept_and_reset_with_the_account() {
        let mut c = Core::new();
        assert_eq!(c.state().sync_mode, None, "unknown until the adapter says");
        assert_eq!(
            c.apply(Event::SyncModeChanged(SyncMode::V2)),
            [Change::SyncMode]
        );
        assert!(c.apply(Event::SyncModeChanged(SyncMode::V2)).is_empty());
        assert_eq!(c.state().sync_mode, Some(SyncMode::V2));
        c.apply(Event::SignedIn(account("@a:x")));
        c.apply(Event::SignedIn(account("@c:x")));
        assert_eq!(c.state().sync_mode, None);
    }

    #[test]
    fn the_qr_offer_is_kept_and_reset_with_the_account() {
        let mut c = Core::new();
        assert!(!c.state().qr_login_offered);
        assert_eq!(
            c.apply(Event::QrLoginOffered(true)),
            [Change::QrLoginOffered]
        );
        assert!(c.apply(Event::QrLoginOffered(true)).is_empty());
        assert!(c.state().qr_login_offered);
        c.apply(Event::SignedIn(account("@a:x")));
        c.apply(Event::SignedIn(account("@c:x")));
        assert!(!c.state().qr_login_offered);
    }

    #[test]
    fn sync_and_explore() {
        let mut c = Core::new();
        assert_eq!(
            c.apply(Event::SyncStateChanged(SyncState::Syncing)),
            [Change::Sync]
        );
        assert!(
            c.apply(Event::SyncStateChanged(SyncState::Syncing))
                .is_empty()
        );
        let pr = PublicRoom {
            id: rid("!p:x"),
            alias: None,
            name: Some("P".into()),
            topic: None,
            members: 3,
            is_space: false,
            knock: false,
        };
        assert_eq!(c.apply(Event::PublicRooms(vec![pr])), [Change::Explore]);
        assert!(c.state.explore.loaded);
    }

    #[test]
    fn op_finished() {
        let mut c = Core::new();
        c.dispatch(Command::Join {
            address: "#a:x".into(),
        });
        let ch = c.apply(Event::OpFinished {
            op: PendingOp::Join,
            error: Some("nope".into()),
        });
        assert_eq!(ch, [Change::Pending, Change::Error]);
        assert!(c.state.pending.is_empty());
        assert_eq!(
            c.state.error_of(PendingOp::Join),
            Some(&Message::new("nope"))
        );
        // login failure routes to auth
        c.dispatch(login());
        c.apply(Event::OpFinished {
            op: PendingOp::Login,
            error: Some("bad".into()),
        });
        assert_eq!(
            c.state.auth,
            AuthState::SignedOut {
                pending: false,
                error: Some("bad".into())
            }
        );
    }

    #[test]
    fn reselecting_open_room_keeps_timeline() {
        let mut core = Core::new();
        let room = RoomId::new("!r:x").unwrap();
        assert!(core.dispatch(Command::SelectRoom(room.clone())).is_some());
        assert!(core.dispatch(Command::SelectRoom(room)).is_none());
    }

    #[test]
    fn open_explore_marks_loading() {
        let mut core = Core::new();
        core.apply(Event::PublicRooms(Vec::new()));
        assert!(core.dispatch(Command::OpenExplore).is_some());
        assert!(!core.state().explore.loaded);
    }
    fn open_room(c: &mut Core, id: &str) {
        c.apply(Event::SignedIn(account("@a:x")));
        c.dispatch(Command::SelectRoom(rid(id)));
    }

    #[test]
    fn send_text_needs_open_room_and_body() {
        let mut c = Core::new();
        let send = |room: &str, body: &str| Command::SendText {
            room: rid(room),
            body: body.into(),
        };
        assert_eq!(c.dispatch(send("!r:x", "hi")), None);
        open_room(&mut c, "!r:x");
        assert_eq!(c.dispatch(send("!other:x", "hi")), None);
        assert_eq!(c.dispatch(send("!r:x", "  \n")), None);
        assert_eq!(c.dispatch(send("!r:x", "hi")), Some(send("!r:x", "hi")));
        // No pending op: the local echo comes from the timeline.
        assert!(c.state().pending.is_empty());
        // Sending twice is fine.
        assert!(c.dispatch(send("!r:x", "again")).is_some());
    }

    #[test]
    fn retry_forwards_for_open_room_only() {
        let mut c = Core::new();
        let retry = |room: &str| Command::RetrySend {
            room: rid(room),
            item: TimelineId::new("t1"),
        };
        assert_eq!(c.dispatch(retry("!r:x")), None);
        open_room(&mut c, "!r:x");
        assert_eq!(c.dispatch(retry("!r:x")), Some(retry("!r:x")));
        assert_eq!(c.dispatch(retry("!o:x")), None);
    }

    #[test]
    fn discard_forwards_for_open_room_only() {
        let mut c = Core::new();
        let discard = |room: &str| Command::DiscardSend {
            room: rid(room),
            item: TimelineId::new("t1"),
        };
        assert_eq!(c.dispatch(discard("!r:x")), None);
        open_room(&mut c, "!r:x");
        assert_eq!(c.dispatch(discard("!r:x")), Some(discard("!r:x")));
        assert_eq!(c.dispatch(discard("!o:x")), None);
    }

    #[test]
    fn create_dm_and_room_pend_in_same_call() {
        let mut c = Core::new();
        let dm = Command::CreateDm {
            user: UserId::new("@b:x").unwrap(),
        };
        assert_eq!(c.dispatch(dm.clone()), Some(dm.clone()));
        assert!(c.state().pending.contains(&PendingOp::CreateDm));
        assert_eq!(c.dispatch(dm), None);
        let room = Command::CreateRoom(NewRoom::room("general", Some(rid("!s:x"))));
        assert_eq!(c.dispatch(room.clone()), Some(room.clone()));
        assert!(c.state().pending.contains(&PendingOp::CreateRoom));
        assert_eq!(c.dispatch(room), None);
        let blank = Command::CreateRoom(NewRoom::room("  ", None));
        c.state.pending.clear();
        assert_eq!(c.dispatch(blank), None);
        assert!(c.state().pending.is_empty());
    }

    #[test]
    fn create_failure_reports_error_and_clears_pending() {
        let mut c = Core::new();
        c.dispatch(Command::CreateDm {
            user: UserId::new("@b:x").unwrap(),
        });
        let ch = c.apply(Event::OpFinished {
            op: PendingOp::CreateDm,
            error: Some("no such user".into()),
        });
        assert!(ch.contains(&Change::Error));
        assert!(c.state().pending.is_empty());
        assert_eq!(
            c.state().error_of(PendingOp::CreateDm),
            Some(&Message::new("no such user"))
        );
        assert_eq!(c.state().error_of(PendingOp::CreateRoom), None);
    }

    #[test]
    fn created_room_is_left_to_the_select_command() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.dispatch(Command::CreateDm {
            user: UserId::new("@b:x").unwrap(),
        });
        assert_eq!(c.state().select_after_create, 1);
        c.apply(Event::RoomCreated {
            room: rid("!n:x"),
            space: false,
        });
        // Core does not select by itself; the caller dispatches SelectRoom.
        assert_eq!(c.state().selection, Selection::Dms);
        assert_eq!(c.state().created_unopened, [rid("!n:x")]);
        let fwd = c.dispatch(Command::SelectRoom(rid("!n:x")));
        assert_eq!(fwd, Some(Command::SelectRoom(rid("!n:x"))));
        assert!(c.state().created_unopened.is_empty());
        assert_eq!(c.state().timeline, Some((rid("!n:x"), vec![])));
        c.apply(Event::TimelineChanged {
            room: rid("!n:x"),
            diff: ListDiff::Append(vec![item("hello")]),
        });
        assert_eq!(c.state().timeline.as_ref().unwrap().1.len(), 1);
        c.apply(Event::OpFinished {
            op: PendingOp::CreateDm,
            error: None,
        });
        assert!(c.state().pending.is_empty());
        assert_eq!(c.state().selection, Selection::Room(rid("!n:x")));
    }

    #[test]
    fn a_created_space_is_opened_with_select_space() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.dispatch(Command::CreateRoom(NewRoom::space("Space")));
        assert_eq!(c.state().select_after_create, 1);
        c.apply(Event::RoomCreated {
            room: rid("!s:x"),
            space: true,
        });
        assert_eq!(c.state().created_unopened, [rid("!s:x")]);
        assert_eq!(c.state().created_spaces, [rid("!s:x")]);
        // The caller opens it as a space: not a click, and no timeline.
        assert_eq!(c.dispatch(Command::SelectSpace(rid("!s:x"))), None);
        assert_eq!(c.state().selection, Selection::Space(rid("!s:x")));
        assert_eq!(c.state().space_context, Some(rid("!s:x")));
        assert!(c.state().created_unopened.is_empty());
        assert!(c.state().created_spaces.is_empty());
    }

    #[test]
    fn a_room_created_beside_a_space_create_is_a_room_when_the_event_says_so() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.apply(Event::RoomsChanged(ListDiff::Append(vec![invited(
            "!r:x", false, "Room",
        )])));
        c.dispatch(Command::CreateRoom(NewRoom::space("Space")));
        c.apply(Event::RoomCreated {
            room: rid("!r:x"),
            space: false,
        });
        assert!(c.state().created_spaces.is_empty());
        assert_eq!(c.state().created_unopened, [rid("!r:x")]);
    }

    #[test]
    fn a_space_made_beside_a_dm_is_a_space_and_the_dm_is_not() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.dispatch(Command::CreateDm {
            user: UserId::new("@b:x").unwrap(),
        });
        c.dispatch(Command::CreateRoom(NewRoom::space("Space")));
        // The DM answers last, with nothing in the lists: only the flag says what each is.
        c.apply(Event::RoomCreated {
            room: rid("!s:x"),
            space: true,
        });
        c.apply(Event::RoomCreated {
            room: rid("!d:x"),
            space: false,
        });
        assert_eq!(c.state().created_spaces, [rid("!s:x")]);
        assert_eq!(c.state().created_unopened, [rid("!s:x"), rid("!d:x")]);
    }

    #[test]
    fn a_select_between_create_and_created_wins() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.dispatch(Command::CreateDm {
            user: UserId::new("@b:x").unwrap(),
        });
        c.dispatch(Command::SelectRoom(rid("!other:x")));
        c.apply(Event::RoomCreated {
            room: rid("!n:x"),
            space: false,
        });
        assert_eq!(c.state().select_after_create, 0);
        assert!(c.state().created_unopened.is_empty());
        assert_eq!(c.state().selection, Selection::Room(rid("!other:x")));
    }

    #[test]
    fn two_concurrent_creates_both_open() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.dispatch(Command::CreateDm {
            user: UserId::new("@b:x").unwrap(),
        });
        c.dispatch(Command::CreateRoom(NewRoom::room("Room", None)));
        assert_eq!(c.state().select_after_create, 2);
        c.apply(Event::RoomCreated {
            room: rid("!a:x"),
            space: false,
        });
        assert!(c.dispatch(Command::SelectRoom(rid("!a:x"))).is_some());
        // Opening the first one was not a click: the second still opens.
        assert_eq!(c.state().select_after_create, 1);
        c.apply(Event::RoomCreated {
            room: rid("!b:x"),
            space: false,
        });
        assert!(c.dispatch(Command::SelectRoom(rid("!b:x"))).is_some());
        assert_eq!(c.state().selection, Selection::Room(rid("!b:x")));
        assert_eq!(c.state().select_after_create, 0);
    }

    #[test]
    fn a_click_between_two_creates_cancels_both() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.dispatch(Command::CreateDm {
            user: UserId::new("@b:x").unwrap(),
        });
        c.dispatch(Command::CreateRoom(NewRoom::room("Room", None)));
        c.dispatch(Command::SelectDms);
        c.apply(Event::RoomCreated {
            room: rid("!a:x"),
            space: false,
        });
        c.apply(Event::RoomCreated {
            room: rid("!b:x"),
            space: false,
        });
        assert!(c.state().created_unopened.is_empty());
    }

    #[test]
    fn resetting_account_data_clears_answering() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.apply(Event::RoomsChanged(ListDiff::Append(vec![invited(
            "!i:x", true, "Bob",
        )])));
        c.dispatch(Command::AcceptInvite { room: rid("!i:x") });
        assert!(!c.state().answering.is_empty());
        c.apply(Event::SignedIn(account("@c:x")));
        assert!(c.state().answering.is_empty());
        assert_eq!(c.state().select_after_create, 0);
    }

    #[test]
    fn errors_are_kept_per_operation() {
        let mut c = Core::new();
        c.dispatch(Command::CreateDm {
            user: UserId::new("@b:x").unwrap(),
        });
        c.apply(Event::OpFinished {
            op: PendingOp::CreateDm,
            error: Some("no such user".into()),
        });
        c.dispatch(Command::CreateRoom(NewRoom::room("r", None)));
        // Starting another operation leaves the first one's error alone.
        assert_eq!(
            c.state().error_of(PendingOp::CreateDm),
            Some(&Message::new("no such user"))
        );
        c.apply(Event::OpFinished {
            op: PendingOp::CreateRoom,
            error: Some("denied".into()),
        });
        assert_eq!(
            c.state().error_of(PendingOp::CreateRoom),
            Some(&Message::new("denied"))
        );
        assert_eq!(
            c.state().error_of(PendingOp::CreateDm),
            Some(&Message::new("no such user"))
        );
        // A new submit of the same operation clears its own error.
        c.dispatch(Command::CreateDm {
            user: UserId::new("@b:x").unwrap(),
        });
        assert_eq!(c.state().error_of(PendingOp::CreateDm), None);
        assert_eq!(
            c.state().error_of(PendingOp::CreateRoom),
            Some(&Message::new("denied"))
        );
    }

    #[test]
    fn invites_forward_only_for_invited_rooms() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
            invited("!i:x", true, "Bob"),
            room("!j:x", true, 0),
        ])));
        assert_eq!(
            c.state().rooms[0].membership,
            Membership::Invited {
                inviter: "Bob".into()
            }
        );
        let accept = Command::AcceptInvite { room: rid("!i:x") };
        assert_eq!(c.dispatch(accept.clone()), Some(accept));
        c.apply(Event::InviteAnswered {
            room: rid("!i:x"),
            error: None,
        });
        let decline = Command::DeclineInvite { room: rid("!i:x") };
        assert_eq!(c.dispatch(decline.clone()), Some(decline));
        // A joined or unknown room is not an invite.
        assert_eq!(
            c.dispatch(Command::AcceptInvite { room: rid("!j:x") }),
            None
        );
        assert_eq!(
            c.dispatch(Command::DeclineInvite { room: rid("!z:x") }),
            None
        );
        // Accepting shows up as a Set to Joined.
        c.apply(Event::RoomsChanged(ListDiff::Set {
            index: 0,
            value: room("!i:x", true, 0),
        }));
        assert!(!c.state().rooms[0].is_invited());
    }

    #[test]
    fn invite_answers_are_pending_once_and_report_errors() {
        let mut c = Core::default();
        c.apply(Event::SignedIn(account("@a:x")));
        c.apply(Event::RoomsChanged(ListDiff::Reset(vec![invited(
            "!i:x", true, "Bob",
        )])));
        let accept = Command::AcceptInvite { room: rid("!i:x") };
        assert_eq!(c.dispatch(accept.clone()), Some(accept.clone()));
        let a = c.state().answering.get(&rid("!i:x")).unwrap();
        assert!(a.accept && a.error.is_none());
        // A second click, or the other button, is refused while in flight.
        assert_eq!(c.dispatch(accept.clone()), None);
        assert_eq!(
            c.dispatch(Command::DeclineInvite { room: rid("!i:x") }),
            None
        );
        let ch = c.apply(Event::InviteAnswered {
            room: rid("!i:x"),
            error: Some("gone".into()),
        });
        assert_eq!(ch, [Change::Invite(rid("!i:x"))]);
        let a = c.state().answering.get(&rid("!i:x")).unwrap();
        assert_eq!(a.error.as_ref(), Some(&Message::new("gone")));
        // After a refusal the user may try again.
        assert_eq!(c.dispatch(accept.clone()), Some(accept));
        assert!(c.state().answering[&rid("!i:x")].error.is_none());
        let ch = c.apply(Event::InviteAnswered {
            room: rid("!i:x"),
            error: None,
        });
        assert_eq!(ch, [Change::Invite(rid("!i:x"))]);
        assert!(c.state().answering.is_empty());
    }

    #[test]
    fn header_is_filled_from_the_summary_when_the_room_is_listed_later() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.dispatch(Command::SelectRoom(rid("!r:x")));
        assert_eq!(c.state().header, None);
        let ch = c.apply(Event::RoomsChanged(ListDiff::Append(vec![RoomSummary {
            encrypted: true,
            name: "Room".into(),
            ..room("!r:x", false, 0)
        }])));
        assert!(ch.contains(&Change::Header));
        let (id, h) = c.state().header.clone().unwrap();
        assert_eq!(id, rid("!r:x"));
        assert_eq!(h.name, "Room");
        assert!(h.encrypted);
        // A later list change does not overwrite a live header.
        let live = RoomHeader {
            name: "Live".into(),
            topic: None,
            encrypted: true,
            members: 2,
        };
        c.apply(Event::RoomHeaderChanged {
            room: rid("!r:x"),
            header: live.clone(),
        });
        let ch = c.apply(Event::RoomsChanged(ListDiff::Append(vec![room(
            "!s:x", false, 0,
        )])));
        assert!(!ch.contains(&Change::Header));
        assert_eq!(c.state().header, Some((rid("!r:x"), live)));
    }

    #[test]
    fn header_follows_open_room() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.apply(Event::RoomsChanged(ListDiff::Reset(vec![RoomSummary {
            encrypted: true,
            ..room("!r:x", false, 0)
        }])));
        let h = RoomHeader {
            name: "R".into(),
            topic: Some("t".into()),
            encrypted: true,
            members: 3,
        };
        // Not open: ignored.
        assert!(
            c.apply(Event::RoomHeaderChanged {
                room: rid("!r:x"),
                header: h.clone()
            })
            .is_empty()
        );
        c.dispatch(Command::SelectRoom(rid("!r:x")));
        let from_list = c.state().header.clone().unwrap().1;
        assert!(from_list.encrypted);
        assert_eq!(from_list.members, 0);
        let ch = c.apply(Event::RoomHeaderChanged {
            room: rid("!r:x"),
            header: h.clone(),
        });
        assert_eq!(ch, vec![Change::Header]);
        assert_eq!(c.state().header, Some((rid("!r:x"), h)));
        c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
        assert_eq!(c.state().header, None);
    }

    #[test]
    fn header_survives_reselecting_open_room() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.apply(Event::RoomsChanged(ListDiff::Reset(vec![room(
            "!r:x", false, 0,
        )])));
        c.dispatch(Command::SelectRoom(rid("!r:x")));
        let h = RoomHeader {
            name: "R".into(),
            topic: Some("t".into()),
            encrypted: false,
            members: 3,
        };
        c.apply(Event::RoomHeaderChanged {
            room: rid("!r:x"),
            header: h.clone(),
        });
        c.dispatch(Command::SelectDms);
        // Updates for the still-open timeline are kept while elsewhere.
        let h2 = RoomHeader {
            members: 4,
            ..h.clone()
        };
        c.apply(Event::RoomHeaderChanged {
            room: rid("!r:x"),
            header: h2.clone(),
        });
        assert_eq!(c.state().header, Some((rid("!r:x"), h2.clone())));
        assert_eq!(c.dispatch(Command::SelectRoom(rid("!r:x"))), None);
        assert_eq!(c.state().header, Some((rid("!r:x"), h2)));
    }

    #[test]
    fn a_set_diff_turns_a_warning_into_encrypted() {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.dispatch(Command::SelectRoom(rid("!r:x")));
        let mut warned = item("x");
        warned.trust = MessageTrust::Warning("Unable to decrypt".into());
        warned.body = TimelineBody::Encrypted;
        c.apply(Event::TimelineChanged {
            room: rid("!r:x"),
            diff: ListDiff::Append(vec![item("a"), warned.clone()]),
        });
        let mut fixed = warned.clone();
        fixed.trust = MessageTrust::Encrypted;
        fixed.body = TimelineBody::Text("x".into());
        let ch = c.apply(Event::TimelineChanged {
            room: rid("!r:x"),
            diff: ListDiff::Set {
                index: 1,
                value: fixed.clone(),
            },
        });
        assert!(matches!(ch.as_slice(), [Change::Timeline { .. }]));
        let items = &c.state().timeline.as_ref().unwrap().1;
        assert_eq!(items.len(), 2);
        assert_eq!(items[1], fixed);
        assert_eq!(items[1].id, warned.id);
        assert_eq!(items[1].trust, MessageTrust::Encrypted);
    }

    fn space_core(can_add: bool) -> Core {
        let mut c = Core::new();
        c.apply(Event::SignedIn(account("@a:x")));
        c.apply(Event::SpacesChanged(ListDiff::PushBack(Space {
            can_add_children: can_add,
            can_invite: false,
            ..space("!s:x", "S")
        })));
        let inside = RoomSummary {
            parent_spaces: vec![rid("!s:x")],
            ..room("!in:x", false, 0)
        };
        c.apply(Event::RoomsChanged(ListDiff::Append(vec![
            inside,
            room("!a:x", false, 0),
            room("!b:x", false, 0),
            room("!dm:x", true, 0),
            invited("!inv:x", false, "@z:x"),
        ])));
        c
    }

    #[test]
    fn space_picker_offers_joined_rooms_outside_the_space() {
        let c = space_core(true);
        let ids: Vec<_> = crate::model::space_candidates(&c.state.rooms, &rid("!s:x"), "")
            .iter()
            .map(|r| r.id.as_str().to_owned())
            .collect();
        assert_eq!(ids, ["!a:x", "!b:x"]);
        let ids: Vec<_> = crate::model::space_candidates(&c.state.rooms, &rid("!s:x"), " !B")
            .iter()
            .map(|r| r.id.as_str().to_owned())
            .collect();
        assert_eq!(ids, ["!b:x"]);
    }

    #[test]
    fn add_to_space_sends_the_ticked_rooms_once() {
        let mut c = space_core(true);
        let space = rid("!s:x");
        assert!(
            c.dispatch(Command::OpenAddToSpace {
                space: space.clone()
            })
            .is_none()
        );
        c.dispatch(Command::ToggleAddToSpace { room: rid("!a:x") });
        c.dispatch(Command::ToggleAddToSpace { room: rid("!b:x") });
        c.dispatch(Command::ToggleAddToSpace { room: rid("!b:x") });
        // Not offered: already inside, or a DM.
        c.dispatch(Command::ToggleAddToSpace { room: rid("!in:x") });
        c.dispatch(Command::ToggleAddToSpace { room: rid("!dm:x") });
        let out = c.dispatch(Command::AddToSpace {
            space: space.clone(),
            rooms: vec![],
        });
        assert_eq!(
            out,
            Some(Command::AddToSpace {
                space: space.clone(),
                rooms: vec![rid("!a:x")],
            })
        );
        // A second click while sending goes nowhere.
        assert!(
            c.dispatch(Command::AddToSpace {
                space: space.clone(),
                rooms: vec![],
            })
            .is_none()
        );
        let ch = c.apply(Event::SpaceChildrenChanged {
            space: space.clone(),
            result: Err(Message::new("err.unknown_space")),
        });
        assert!(ch.contains(&Change::SpaceChildren));
        assert!(matches!(
            &c.state.space_children,
            Some(SpaceChildrenDialog::Add(d)) if matches!(d.state, DialogState::Failed(_))
        ));
        assert!(
            c.dispatch(Command::AddToSpace {
                space: space.clone(),
                rooms: vec![],
            })
            .is_some()
        );
        c.apply(Event::SpaceChildrenChanged {
            space,
            result: Ok(()),
        });
        assert!(c.state.space_children.is_none());
    }

    #[test]
    fn space_children_need_power() {
        let mut c = space_core(false);
        let space = rid("!s:x");
        c.dispatch(Command::OpenAddToSpace {
            space: space.clone(),
        });
        c.dispatch(Command::OpenRemoveFromSpace {
            space: space.clone(),
            room: rid("!in:x"),
        });
        assert!(c.state.space_children.is_none());
        assert!(
            c.dispatch(Command::RemoveFromSpace {
                space,
                room: rid("!in:x"),
            })
            .is_none()
        );
    }

    #[test]
    fn remove_from_space_needs_a_room_inside_and_the_confirm() {
        let mut c = space_core(true);
        let space = rid("!s:x");
        let remove = Command::RemoveFromSpace {
            space: space.clone(),
            room: rid("!in:x"),
        };
        assert!(c.dispatch(remove.clone()).is_none());
        c.dispatch(Command::OpenRemoveFromSpace {
            space: space.clone(),
            room: rid("!a:x"),
        });
        assert!(c.state.space_children.is_none());
        c.dispatch(Command::OpenRemoveFromSpace {
            space: space.clone(),
            room: rid("!in:x"),
        });
        assert_eq!(c.dispatch(remove.clone()), Some(remove.clone()));
        assert!(c.dispatch(remove).is_none());
        c.apply(Event::SpaceChildrenChanged {
            space,
            result: Ok(()),
        });
        assert!(c.state.space_children.is_none());
    }
}
