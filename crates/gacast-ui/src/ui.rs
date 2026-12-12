//! The UI handle: owns `Core`, mirrors it into signals and keyed lists, and
//! swaps the few regions whose structure changes.
//!
//! Three kinds of update, cheapest first:
//!
//! 1. Text and flags that change in place (pending, errors, the DM badge, the
//!    sync line) are signals read by dynamic widgets.
//! 2. Lists (servers, rooms, timeline, explore) are [`KeyedList`]s. A
//!    `Change::Spaces(diff)` becomes `insert`, `remove` and `refresh` calls on
//!    the sidebar list, so the rows that stay keep their widgets.
//! 3. Regions (login or shell, the room list column, the main pane, dialogs)
//!    are rebuilt by [`Ui::sync`] when their key changed. Their key is a small
//!    value derived from state, so an unrelated change rebuilds nothing.
//!
//! Nothing here is async and nothing blocks. Clicks call `Core::dispatch`,
//! refresh the mirrors, then hand the command to the [`CommandSink`].

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use gacast_core::{
    Access, Account, AccountId, AppState, AudioSettings, AuthState, CallParticipant, CallPhase,
    Capability, Change, Command, Core, CrossSigning, DataExport, Dehydration, Event, ExtensionInfo,
    Identity, InviteAnswer, LinkDeviceState, MediaId, Membership, Message, MicMeter, MicTestPhase,
    NewRoom, NoticeId, NoticeKind, Panel, PasswordStep, PendingOp, PublicRoom, QrPhase, QrPurpose,
    Recovery, RoomField, RoomId, RoomKind, RoomSummary, ScreenSource, Selection, Session,
    SidePanel, SignIn, Space, SyncMode, SyncState, TimelineId, TimelineItem, UserId, Verification,
    VerificationPhase, VideoSettings, default_access, default_encrypted,
};
use schnellui::a11y::Role;
use schnellui::localization::Locale;
use schnellui::raw_keyboard::{Key, NamedKey};
use schnellui::scene::ComponentRef;
use schnellui::signal::{Signal, create_signal};
use schnellui::widgets::{AnyView, Stack, View};
use schnellui::{
    App, ColorScheme, FocusedClipboardEvent, FocusedInputEvent, FocusedInputResult, RawInputState,
    RawKeyEvent, SubtreeReplacement, WindowUpdate,
};
use zeroize::{Zeroize, Zeroizing};

use crate::format::host;
use crate::i18n::{self, Language};
use crate::keyed::{KeyedList, PatchStats};
use crate::pictures::{Picture, PictureSpot, Pictures};
use crate::sink::CommandSink;
use crate::theme::size;
use crate::theme::{self, Layout, LayoutId};
use crate::views;

mod account_settings;
mod autostart;
pub use autostart::Autostart;
pub(crate) mod audio;
pub(crate) mod avatars;
mod composer;
mod forward_pins;
mod layout_edit;
mod leave_invite;
mod logs;
pub(crate) use account_settings::{DeactivateKey, ThreePidKey};
pub(crate) use leave_invite::{InviteKey, InviteRowsKey};
mod message_ops;
mod polls;
mod power_levels;
pub(crate) use message_ops::short_path;
pub(crate) use power_levels::{POWER_BACK, PowerKey};
mod room_list;
mod room_settings;
pub use room_list::RoomGroup;
pub(crate) use room_list::{EXPLORE_SEARCH_FOCUS, ROOM_FILTER_FOCUS, group_head};
pub(crate) use room_settings::{RoomSettingsDrafts, RoomSettingsKey, RoomSettingsPage};
mod paste;
mod search;
mod settings_nav;
pub(crate) use paste::{PASTE_SEND, PasteKey};
mod shortcuts;
mod switcher;
pub(crate) use switcher::{SWITCH_FOCUS, SwitchRowsKey};
mod threads;
pub(crate) use composer::{
    COMPOSER_INPUT, ComposerKey, ComposerMode, EMOJI_SEARCH, EmojiGridKey, MentionField,
};
pub use layout_edit::LayoutChoice;
pub(crate) use layout_edit::{LayoutAsk, LayoutNote};
pub(crate) use logs::{
    LOG_LEVELS, LOG_ROWS_MOST, LOG_SPANS, LogMenu, LogNote, LogRowsKey, LogViewKey, LogViewState,
    log_level_name, log_span_name,
};
pub(crate) use settings_nav::LicensesKey;
pub use settings_nav::{Crumb, NavPlace, RoomListContext, SettingsPlace};
pub(crate) use settings_nav::{NAV_BACK, NAV_FORWARD, NavKey, NavUsed};
pub(crate) use threads::THREAD_INPUT;

/// How the passphrase dialog asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassphraseMode {
    /// The app has no storage passphrase yet: ask twice, and offer Skip.
    Create,
    /// The storage passphrase opens the accounts: ask once.
    Unlock,
    /// The last storage passphrase was wrong.
    Retry,
    /// Like `Unlock`, with Start over: no account uses the storage passphrase any more.
    UnlockStartOver,
    /// Like `Retry`, with Start over.
    RetryStartOver,
    /// An account from before the app-wide passphrase still has its own. The request names it.
    Legacy,
    /// The last passphrase of that account was wrong.
    LegacyRetry,
}

/// What the user did with the passphrase dialog.
pub enum PassphraseAnswer {
    /// The passphrase typed.
    Passphrase(Zeroizing<String>),
    /// Skip: no passphrase. Only the Create dialog has the button.
    Skip,
    /// Start over: forget the old storage passphrase. Only the Start over dialogs have the
    /// button.
    StartOver,
    /// The dialog was closed.
    Cancel,
}

/// A request to show the passphrase dialog. The app builds it from its
/// `PassphrasePrompt` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassphraseRequest {
    /// The account that still has its own passphrase, for the legacy modes. The storage
    /// passphrase belongs to the whole app, so the other modes name no account.
    pub account: Option<Message>,
    pub mode: PassphraseMode,
}

type PassphraseDone = Box<dyn FnOnce(PassphraseAnswer)>;

pub(crate) struct PassphraseState {
    pub request: PassphraseRequest,
    pub serial: u64,
    done: Option<PassphraseDone>,
}

/// Kept controls of the New room dialog that take the keyboard back after a rebuild.
pub(crate) const ROOM_FOCUS_SPACE: &str = "new-room-space";
/// The founder field: after a founder is added or removed it takes the next id.
pub(crate) const ROOM_FOCUS_FOUNDER: &str = "new-room-founder";
/// The first field of a dialog, which has the keyboard when the dialog opens.
pub(crate) const DIALOG_FOCUS_ROOM_NAME: &str = "dialog-room-name";
pub(crate) const DIALOG_FOCUS_DM_USER: &str = "dialog-dm-user";
pub(crate) const DIALOG_FOCUS_ADD_ADDRESS: &str = "dialog-add-address";
/// Cancel in the Leave question: the keyboard starts on the way out, not on Leave.
pub(crate) const DIALOG_FOCUS_LEAVE_CANCEL: &str = "dialog-leave-cancel";
/// The call card's theater mode button.
pub(crate) const CALL_THEATER_FOCUS: &str = "call-theater";
/// Theater mode's button that shows or hides the chat.
pub(crate) const CALL_CHAT_FOCUS: &str = "call-chat";
/// The call card's button that lets the focused tile fill the window.
pub(crate) const CALL_FULL_FOCUS: &str = "call-full";
/// The button that gives the window back from a tile that fills it.
pub(crate) const CALL_FULL_LEAVE_FOCUS: &str = "call-full-leave";

/// The choices of the New room form that change what it shows. A change rebuilds the dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RoomShape {
    pub kind: RoomKind,
    pub access: Access,
    pub parent: Option<RoomId>,
    pub advanced: bool,
    pub encrypted: bool,
    pub federate: bool,
    pub founders: Vec<UserId>,
    /// The In space dropdown's list shows.
    pub spaces_open: bool,
}

/// The New room form: its shape and what the user has settled, so a default follows a choice
/// only until the user made that choice themselves.
#[derive(Debug, Clone)]
pub(crate) struct RoomForm {
    pub shape: RoomShape,
    pub access_set: bool,
    pub encrypted_set: bool,
    /// The form was submitted since it opened, so core's problem is about this form.
    pub attempted: bool,
}

impl Default for RoomForm {
    fn default() -> Self {
        RoomForm::new(RoomKind::Room, None)
    }
}

impl RoomForm {
    fn new(kind: RoomKind, parent: Option<RoomId>) -> Self {
        let access = default_access(parent.as_ref());
        RoomForm {
            shape: RoomShape {
                kind,
                access,
                parent,
                advanced: false,
                encrypted: default_encrypted(kind, access),
                federate: true,
                founders: Vec::new(),
                spaces_open: false,
            },
            access_set: false,
            encrypted_set: false,
            attempted: false,
        }
    }
}

/// What the New room dialog is built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RoomKey {
    pub shape: RoomShape,
    /// The joined spaces the room can go in, by name.
    pub spaces: Vec<(RoomId, String)>,
    /// The server of the signed-in user, shown after the address.
    pub server: String,
    /// The server has a room version with the knock join rule.
    pub knock: bool,
    /// The server has restricted rooms, which Space members needs.
    pub restricted: bool,
    /// The signed-in user, who is always a founder.
    pub me: String,
}

/// Text typed into forms. Plain strings, nothing secret is logged.
#[derive(Default)]
pub(crate) struct Forms {
    /// The keyword typed into Settings, Notifications.
    pub keyword: String,
    pub homeserver: String,
    pub username: String,
    pub password: String,
    pub address: String,
    pub pass1: String,
    pub pass2: String,
    pub composer: String,
    /// The draft in the open thread's composer.
    pub thread_composer: String,
    /// Bumped by a send from the thread composer or a picked pill, so the panel is built
    /// again with the draft the form holds.
    pub thread_serial: u64,
    /// The pills picked into the thread composer's draft: their words and what they point at.
    pub thread_pills: Vec<(String, gacast_core::MentionTarget)>,
    pub dm_user: String,
    /// The search typed in Explore, before it is sent.
    pub explore_term: String,
    /// The search typed in the open room's search panel.
    pub room_search: String,
    /// The server typed in Explore whose directory to search. Empty for the homeserver.
    pub explore_server: String,
    pub room_name: String,
    pub room_topic: String,
    /// The create-poll dialog: the question, one string per answer row, and whether the
    /// results stay hidden until the poll ends.
    pub poll_question: String,
    pub poll_answers: Vec<String>,
    pub poll_undisclosed: bool,
    /// The power levels editor: the member's level as typed, whether its role is Custom,
    /// each requirement as typed, and whether the form was filled from the loaded levels.
    pub power_member: String,
    pub power_custom: bool,
    /// Whether the room's requirements show under a member's role. A dialog opened for a
    /// member starts with them folded away.
    pub power_rules_open: bool,
    pub power_requirements: Vec<(gacast_core::PowerField, String)>,
    pub power_filled: bool,
    /// The requirements whose role choice is Custom, so their number field shows.
    pub power_custom_fields: Vec<gacast_core::PowerField>,
    /// The requirement whose role choice is open.
    pub power_open: Option<gacast_core::PowerField>,
    /// The local part of a public address, typed after the `#`.
    pub room_alias: String,
    /// The user id typed to add a founder.
    pub founder_input: String,
    pub signout_password: String,
    pub recovery_input: String,
    /// The two digits typed for a QR sign-in or a device link.
    pub check_code: String,
    /// The folder typed for Add extension.
    pub extension_path: String,
    /// The Call server field of Profile, Audio and calls.
    pub call_server: String,
    /// The lock passphrase typed on the lock screen.
    pub lock_pass: String,
    /// The new lock passphrase and its confirmation, typed in Security.
    pub lock_new: String,
    pub lock_confirm: String,
    /// The Storage card of Security: the current passphrase, the new one and its confirmation.
    pub storage_current: String,
    pub storage_new: String,
    pub storage_confirm: String,
    /// The Password card of Account: the old password, the new one and its confirmation.
    pub pw_current: String,
    pub pw_new: String,
    pub pw_confirm: String,
    /// The display name typed in Account. `None` until the card fills it with the confirmed
    /// name.
    pub profile_name: Option<String>,
    /// The confirmed name `profile_name` was last filled with. While the field still holds
    /// it, the user has not edited the field, and a new confirmed name replaces it.
    pub profile_name_from: Option<String>,
    /// The registration form, besides the username and password it shares with the sign-in:
    /// the password again, the invite code, the email address and the accepted terms.
    pub signup_confirm: String,
    pub signup_token: String,
    pub signup_email: String,
    pub signup_terms: bool,
}

impl Forms {
    /// Forgets what the registration form holds beyond the username.
    pub(crate) fn clear_signup(&mut self) {
        self.password.clear();
        self.signup_confirm.clear();
        self.signup_token.clear();
        self.signup_email.clear();
        self.signup_terms = false;
    }
}

/// Signals the dynamic widgets read. All `Copy`.
#[derive(Clone, Copy)]
pub(crate) struct Sig {
    /// The layout the window shows. The app's theme binding reads it.
    pub layout: Signal<Layout>,
    /// Counts the editor's changes, for the parts that follow a draft without a rebuild.
    pub editor_rev: Signal<u64>,
    pub login_pending: Signal<bool>,
    pub login_error: Signal<String>,
    pub login_local: Signal<Option<Message>>,
    /// A hint about the check code typed for a device link.
    pub link_local: Signal<Option<Message>>,
    /// How long the device code is still good, in words.
    pub device_left: Signal<String>,
    pub join_pending: Signal<bool>,
    /// How many steps of [`crate::theme::MIC_FILL_STEPS`] the microphone control's level ring
    /// is thick.
    pub mic_level: Signal<u8>,
    /// The user's own voice is over the speaking threshold.
    pub mic_speaking: Signal<bool>,
    /// Seconds the call has been connected, `None` outside a connected call.
    pub call_clock: Signal<Option<u32>>,
    /// How many steps of [`crate::theme::MIC_FILL_STEPS`] the voice recording's meter lights.
    pub record_level: Signal<u8>,
    /// The microphone meter of Settings, Audio and calls, each level in percent: what the
    /// microphone picks up, what the voice gate judges, and what the others hear.
    pub meter_input: Signal<u8>,
    pub meter_voice: Signal<u8>,
    pub meter_output: Signal<u8>,
    /// The voice gate lets the voice through.
    pub meter_open: Signal<bool>,
    /// Where the voice gate opens, in percent of the meter. `None` while it is off.
    pub meter_mark: Signal<Option<u8>>,
    /// What the microphone test's replay does. `None` while no test runs.
    pub meter_replay: Signal<Option<MicTestPhase>>,
    /// Milliseconds played of the active audio clip. Its row's seek bar, time and waveform
    /// follow it without a rebuild.
    pub clip_position: Signal<u64>,
    /// Error of the last Add dialog or Join submit.
    pub last_error: Signal<String>,
    /// Errors of the last New message and New room submits, each its own.
    pub dm_error: Signal<String>,
    /// What the New message field holds, so its list of people follows each key.
    pub dm_text: Signal<String>,
    pub room_error: Signal<String>,
    /// The first problem core found with the New room form and the field it belongs to. Empty
    /// until the form was submitted once.
    pub room_problem: Signal<(Option<RoomField>, String)>,
    /// Why the founder typed in the Founders field cannot be added.
    pub founder_local: Signal<Option<Message>>,
    pub dm_unread: Signal<u32>,
    /// Unread messages in the rooms of each space, for the space's rail entry. A space with
    /// none is left out.
    pub space_unread: Signal<Vec<(gacast_core::RoomId, u32)>>,
    /// Unread notices of the active account, for the home entry.
    pub notices_unread: Signal<u32>,
    pub sync: Signal<String>,
    pub explore_loaded: Signal<bool>,
    pub rooms_shown: Signal<usize>,
    /// The room list is narrowed by the filter field.
    pub rooms_filtered: Signal<bool>,
    /// Whether the member list is the open side panel: the header's Members button shows it.
    pub members_open: Signal<bool>,
    /// Whether the thread list is the open side panel: the header's Threads button shows it.
    pub threads_open: Signal<bool>,
    /// The space's room browser fills the main pane: its button in the list header is on.
    pub browse_open: Signal<bool>,
    /// Whether the search is the open side panel: the header's Search button shows it.
    pub search_open: Signal<bool>,
    pub explore_pending: Signal<bool>,
    pub explore_error: Signal<String>,
    pub timeline_len: Signal<usize>,
    pub passphrase_error: Signal<Option<Message>>,
    pub dm_pending: Signal<bool>,
    pub room_pending: Signal<bool>,
    /// Why the composer cannot send right now. Empty when it can.
    pub composer_block: Signal<String>,
    /// The composer holds no text, so there is nothing to send.
    pub composer_empty: Signal<bool>,
    /// The keyboard is in the composer, so its frame has the focus color.
    pub composer_focus: Signal<bool>,
    /// The keyboard is in the thread composer: Enter sends the thread reply.
    pub thread_focus: Signal<bool>,
    /// The list key of the message row the keyboard is in, with the pointer elsewhere: that
    /// row has a ring in the focus color, so it reads apart from a row under the pointer.
    pub message_ring: Signal<Option<u64>>,
    /// Counts the edits to the permission fields, so the role beside each number follows.
    pub power_typed: Signal<u64>,
    /// A refusal the dialogs found before sending anything.
    pub dialog_local: Signal<Option<Message>>,
    /// Counts the edits to the location dialog's paste field, so the line that says what
    /// it reads follows.
    pub location_typed: Signal<u64>,
    /// The strength hint of the passphrase typed into the room key export dialog.
    pub key_strength: Signal<gacast_core::Strength>,
    /// Whether the key dialog's passphrase fields (both, for an export) have text.
    pub key_filled: Signal<bool>,
    /// The person whose request to join the user is denying: their row holds the reason
    /// field and the Deny that sends it.
    pub knock_denying: Signal<Option<gacast_core::UserId>>,
    /// Whether the thread composer holds no words, so its Send waits.
    pub thread_empty: Signal<bool>,
    /// The room picked in the Forward dialog; Forward sends there.
    pub forward_pick: Signal<Option<RoomId>>,
    /// Whether the Forward dialog's filter leaves any room: with none there is nothing to
    /// pick, and "Pick a room first" would ask the impossible.
    pub forward_matches: Signal<bool>,
    /// Whether the room search field holds words, so Search has something to look for.
    pub search_typed: Signal<bool>,
    /// How many rooms the "Add existing rooms" picker has ticked: Add has work above none.
    pub space_chosen: Signal<u64>,
    /// The row of the "Add existing rooms" picker under the pointer, counted from 1. 0 for
    /// none.
    pub space_row_hover: Signal<u64>,
    /// Whether the add-email address and its password hold text, so their buttons have work.
    pub email_filled: Signal<(bool, bool)>,
    /// Whether the display name field holds something other than the saved name.
    pub profile_changed: Signal<bool>,
    /// "Copied" or why the clipboard refused, under the recovery key.
    pub copy_note: Signal<Option<Message>>,
    pub signout_pending: Signal<bool>,
    pub signout_error: Signal<String>,
    pub recover_pending: Signal<bool>,
    pub recover_error: Signal<String>,
    /// A refusal of the lock passphrase form in Security.
    pub lock_local: Signal<Option<Message>>,
    /// A refusal of the Storage card in Security, found before anything was sent.
    pub storage_local: Signal<Option<Message>>,
    /// Every field of the Password form in Account has something in it.
    pub password_ready: Signal<bool>,
    /// The username and password of the sign-in form both have text: Sign in waits for it.
    pub login_ready: Signal<bool>,
    /// The username as the sign-up form holds it, for the id shown under the field.
    pub signup_name: Signal<String>,
    /// What is typed in the room settings' new address field, for the address under it.
    pub alias_draft: Signal<String>,
    /// The address field of Add a space has text: Join waits for it.
    pub add_typed: Signal<bool>,
    /// The new room's founder field has text, so Add founder has something to add.
    pub founder_typed: Signal<bool>,
    /// The call server field differs from the saved server, so Save has something to save.
    pub call_server_changed: Signal<bool>,
    /// The folder field of Add an extension has text: Add extension waits for it.
    pub ext_typed: Signal<bool>,
    /// The fields of the passphrase dialog have text: its Unlock or Set waits for it.
    pub passphrase_ready: Signal<bool>,
    /// The passphrase fields of the Lock card both have text: its button waits for it.
    pub lock_ready: Signal<bool>,
    /// Every passphrase field of the Storage card has text: its button waits for it.
    pub storage_ready: Signal<bool>,
    /// The password field of the Deactivate dialog has text: Deactivate waits for it.
    pub deactivate_filled: Signal<bool>,
    /// Whether the homeserver field of the sign-in page has text: Continue waits for it.
    pub server_typed: Signal<bool>,
    /// The screen or window chosen in gacast's own picker, before Share sends it.
    pub screen_choice: Signal<Option<gacast_core::ScreenSourceId>>,
    /// A refusal of the Password form in Account, found before anything was sent.
    pub password_local: Signal<Option<Message>>,
    pub password_pending: Signal<bool>,
    pub password_error: Signal<String>,
    /// A refusal of the display name in Account, found before anything was sent.
    pub profile_name_local: Signal<Option<Message>>,
}

/// What the banners at the top of a room list show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListBannerKey {
    /// This session is not verified, and the list is the DM list.
    pub unverified: bool,
    /// Who asks to verify, and whether it is a session of the own account. For a session of
    /// the own account, its name and id, or nothing while the request does not say which.
    pub request: Option<(String, bool)>,
}

/// Which list the room list column shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ListKey {
    /// No list (Explore, Profile). `in_call` keeps a column for the call bar, so Mute and Leave
    /// stay within reach on those screens.
    Hidden {
        in_call: bool,
    },
    /// Settings in a window that has room for the list column and a room's whole column, or
    /// during a call: the settings tab list where the rooms stand, over the call bar if there is
    /// a call. The settings pane
    /// then has no tab list of its own, and its page stands where a room's column does.
    SettingsTabs,
    Dms,
    /// The spaces of the homeserver and the rooms in no joined space, under the
    /// homeserver's host.
    Homeserver {
        host: String,
        /// The main space of the homeserver, if it has one. The list has its name, and its
        /// rooms are among the rooms. See `gacast_core::main_space`.
        main: Option<HomeSpace>,
        /// The spaces listed over the rooms.
        spaces: Vec<HomeSpace>,
    },
    Space {
        id: RoomId,
        name: String,
        /// The user may add rooms to the space and remove them.
        can_add: bool,
        /// Whether the user pinned the space to the sidebar. `None` for a space of another
        /// server, which is always in the sidebar.
        pinned: Option<bool>,
    },
}

/// What the main pane lists while a server or a space is open and no room is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OverviewKey {
    /// What is open: the space's id, or the host of the homeserver.
    pub id: String,
    /// The host of the homeserver or the name of the space.
    pub title: String,
    /// The spaces of the homeserver. Empty in a space.
    pub spaces: Vec<HomeSpace>,
    /// The joined rooms of the open list, in its order, narrowed by its filter.
    pub rooms: Vec<OverviewRoom>,
    /// How many joined rooms the open list has before its filter: the head counts these.
    pub all_rooms: usize,
    /// What the list's filter holds, trimmed. Empty with no filter.
    pub filter: String,
    /// The open space and whether it is pinned to the sidebar, where the user may change
    /// that: not on the homeserver, and not in a space of another server.
    pub pin: Option<(RoomId, bool)>,
    /// How wide a row is: the page column, or what a narrow pane leaves.
    pub width: u32,
    /// The room list stands beside the page: the page does not list the rooms again.
    pub list_beside: bool,
    /// What the head says about the open server or space.
    pub head: OverviewHead,
    pub back: bool,
    pub forward: bool,
}

/// The head of the overview: what the open space is and what the user may do with it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct OverviewHead {
    /// The open space. `None` on the homeserver.
    pub space: Option<RoomId>,
    pub avatar: Option<gacast_core::Thumbnail>,
    pub topic: Option<String>,
    /// How many people are in the space. 0 when not known.
    pub members: u64,
    /// The user may add rooms to the space.
    pub can_add: bool,
    /// The user may invite people to the space.
    pub can_invite: bool,
}

/// A room as the overview shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OverviewRoom {
    pub id: RoomId,
    pub name: String,
    pub avatar: Option<gacast_core::Thumbnail>,
    pub unread: u32,
    /// How many people are in the room's call.
    pub in_call: usize,
    /// What was said last, and when.
    pub line: Option<String>,
    pub time: Option<String>,
    /// The room's main address, `#name:server`.
    pub alias: Option<String>,
    pub encrypted: bool,
    /// The user marked it as unread.
    pub marked: bool,
    /// The user muted it: the row shows the struck bell, as the list beside the page does.
    pub muted: bool,
}

/// A space as the homeserver's list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HomeSpace {
    pub id: RoomId,
    pub name: String,
    pub avatar: Option<gacast_core::Thumbnail>,
    /// The user pinned it to the sidebar.
    pub pinned: bool,
    /// The user may add rooms to it.
    pub can_add: bool,
    /// The user may invite people to it.
    pub can_invite: bool,
    /// The notification mode its rooms share.
    pub mode: gacast_core::SpaceMode,
    /// Unread messages in its rooms.
    pub unread: u32,
    /// How many people are in it. 0 when not known.
    pub members: u64,
}

/// Where an open side panel sits in the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DockPlace {
    /// A column of its own right of the main pane.
    Beside,
    /// In the main pane's place, with all the width the columns left of it leave.
    Alone,
}

/// A window width under which a column gives its place to the open docked panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Breakpoint {
    /// `size::NARROW`
    Narrow,
    /// `size::list_alone()`
    ListAlone,
    /// `size::pane_fits()`
    PaneFits,
    /// `size::dock_beside()`
    DockBeside,
    /// `theme::room_beside()`
    RoomBeside,
    /// `theme::page_beside()`
    PageBeside,
    /// `theme::list_folds()`
    ListFolds,
}

impl Breakpoint {
    pub(crate) fn width(self) -> f32 {
        use crate::theme::size;
        match self {
            Breakpoint::Narrow => size::NARROW,
            Breakpoint::ListAlone => size::list_alone(),
            Breakpoint::PaneFits => size::pane_fits(),
            Breakpoint::DockBeside => size::dock_beside(),
            Breakpoint::RoomBeside => crate::theme::room_beside(),
            Breakpoint::PageBeside => crate::theme::page_beside(),
            Breakpoint::ListFolds => crate::theme::list_folds(),
        }
    }
}

/// The room list column and the window width under which it steps aside for an open docked
/// panel. Beside a room that is under `size::NARROW`, where the panel takes the room's place
/// too. Above that the list stays, and a panel that has no room as a column lies over the
/// room. With no room open the list is what the user works in, and it stays down to
/// `size::list_alone()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListSlot {
    pub key: ListKey,
    pub yields: Option<Breakpoint>,
}

/// The main pane and whether it steps aside: a narrow window with the docked panel open gives
/// the whole width beside the lists to the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MainSlot {
    pub key: MainKey,
    pub yields: Option<Breakpoint>,
}

/// What the main pane shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MainKey {
    /// No room is open. `dms` is true in direct messages, where the panel asks for a chat.
    /// `empty` is true while the list beside it has no room at all, so the pane says how to
    /// start rather than asking for a pick.
    Welcome {
        dms: bool,
        empty: bool,
        back: bool,
        forward: bool,
    },
    /// A server or a space is open and no room is: its spaces and rooms, to pick from.
    Overview(OverviewKey),
    /// The home page: notices and accounts.
    Home(HomeKey),
    /// Keyed by the id and by how the pane lays out the room's call: a header change must not
    /// rebuild the pane, or the composer would lose focus. The header is its own region.
    /// The flag is whether the user is in this room's call, so its card stands over the
    /// timeline: the timeline's top edge fades less under the card (see `views::timeline`).
    Room(RoomId, RoomLayout, bool),
    Explore {
        back: bool,
        forward: bool,
    },
    /// Browse rooms of a space, keyed by everything it shows.
    Hierarchy(crate::views::hierarchy::HierarchyKey),
    /// Keyed by the account and the sync protocol its adapter reported, if
    /// it has. The trust and extension parts are regions of their own, so a
    /// last-seen update keeps the pane's scroll offset and focus.
    /// The second field counts the times something opened a settings tab on
    /// purpose, so the tab list follows a link even when Settings is open.
    /// The third field is whether the tab list stands in the list column (see
    /// `ListKey::SettingsTabs`), so a call that starts or ends or a window that crosses
    /// `theme::page_beside_list()` moves it.
    Profile(Option<(Account, Option<SyncMode>)>, u32, bool),
    /// The panel of a running extension, opened from Profile. Keyed by what
    /// the panel shows, so a changed panel rebuilds the pane.
    ExtensionPanel {
        extension: String,
        name: String,
        /// The extension's version and description, for the head of its panel.
        version: String,
        about: String,
        panel: Option<Panel>,
    },
}

/// A tab of Settings. The order is the order of the tab list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    General,
    #[default]
    Account,
    Security,
    /// The lock screen and the storage passphrase: what keeps this computer's copy closed.
    /// They stood under Security, where the page held seven cards and was hard to find in.
    Lock,
    Notifications,
    Audio,
    Extensions,
    /// The app's log: how far back, show, copy or save.
    Logs,
    Changelog,
    Licenses,
}

impl SettingsTab {
    /// Every tab, top to bottom.
    pub const ALL: [SettingsTab; 10] = [
        SettingsTab::General,
        SettingsTab::Account,
        SettingsTab::Security,
        SettingsTab::Lock,
        SettingsTab::Notifications,
        SettingsTab::Audio,
        SettingsTab::Extensions,
        SettingsTab::Logs,
        SettingsTab::Changelog,
        SettingsTab::Licenses,
    ];

    /// The tab's English label, which is also its accessible name in English. The views take
    /// the label from the catalog: see `Ui::tab_label`.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            SettingsTab::General => "General",
            SettingsTab::Account => "Account",
            SettingsTab::Security => "Security",
            SettingsTab::Lock => "App lock",
            SettingsTab::Notifications => "Notifications",
            SettingsTab::Audio => "Audio and calls",
            SettingsTab::Extensions => "Extensions",
            SettingsTab::Logs => "Logs",
            SettingsTab::Changelog => "Changelog",
            SettingsTab::Licenses => "Licenses",
        }
    }

    /// The tab's id in the message files: `settings.tab.<key>`.
    pub(crate) fn key(self) -> &'static str {
        match self {
            SettingsTab::General => "general",
            SettingsTab::Account => "account",
            SettingsTab::Security => "security",
            SettingsTab::Lock => "app",
            SettingsTab::Notifications => "notifications",
            SettingsTab::Audio => "audio",
            SettingsTab::Extensions => "extensions",
            SettingsTab::Logs => "logs",
            SettingsTab::Changelog => "changelog",
            SettingsTab::Licenses => "licenses",
        }
    }
}

/// One trust action as its own button shows it: what it waits for, or why it
/// failed. Nothing else shows the same words.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Action {
    /// The message id of the busy line.
    pub busy: Option<&'static str>,
    pub error: Option<Message>,
}

/// The last verification request the user started, and how it is going. The
/// pending op is one for all requests, so the target says whose button owns
/// the words.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct VerifyStatus {
    pub target: Option<String>,
    pub busy: bool,
    pub error: Option<Message>,
}

impl VerifyStatus {
    /// What the button for `target` shows.
    pub fn of(&self, target: &str) -> Action {
        if self.target.as_deref() != Some(target) {
            return Action::default();
        }
        Action {
            busy: self.busy.then_some("trust.busy_request"),
            error: self.error.clone(),
        }
    }
}

/// Target names of the verification buttons.
pub(crate) fn verify_target_self() -> String {
    "self".to_owned()
}
pub(crate) fn verify_target_device(device: &str) -> String {
    format!("{VERIFY_TARGET_DEVICE}{device}")
}
pub(crate) fn verify_target_user(user: &UserId) -> String {
    format!("{VERIFY_TARGET_USER}{}", user.as_str())
}
/// What starts the target name of a session's and of a person's Verify button.
pub(crate) const VERIFY_TARGET_DEVICE: &str = "device:";
pub(crate) const VERIFY_TARGET_USER: &str = "user:";

/// The unverified-session card on the profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CardKey {
    pub shown: bool,
    pub verify: VerifyStatus,
}

/// The Lock card of Security.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LockKey {
    pub enabled: bool,
    pub idle_minutes: u32,
    pub method: Option<Message>,
    pub has_passphrase: bool,
    /// Counts submits of the passphrase form: a new value empties the fields.
    pub serial: u64,
}

/// The Storage card of Security.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StorageKey {
    /// The app keeps account keys under its own storage key. No card without it.
    pub used: bool,
    pub has_passphrase: bool,
    /// Why the app refused the last change.
    pub error: Option<Message>,
    /// Counts submits: a new value empties the fields.
    pub serial: u64,
}

/// The Password card of Account. A running change and a refusal reach the card through
/// signals, so the fields keep what was typed until the password is changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PasswordKey {
    pub sign_in: SignIn,
    pub step: PasswordStep,
}

/// The Name and picture card of Account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IdentityKey {
    /// The confirmed display name, empty when the account has none.
    pub name: String,
    /// The name the initials come from and the seed of their color, for no picture.
    pub label: String,
    pub seed: String,
    pub has_avatar: bool,
    pub avatar: Option<gacast_core::Thumbnail>,
    pub name_pending: bool,
    pub avatar_pending: bool,
    pub name_error: Option<Message>,
    pub avatar_error: Option<Message>,
}

/// The Your data card of Account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExportKey {
    pub state: DataExport,
    pub error: Option<Message>,
}

/// The Sessions list on the profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionsKey {
    pub sessions: Vec<Session>,
    pub verify: VerifyStatus,
}

/// What the profile's recovery section shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecoveryKey {
    pub recovery: Recovery,
    pub cross_signing: CrossSigning,
    pub unverified: bool,
    pub setup: Action,
    pub reset: Action,
    /// Some trust request is in flight: its buttons wait.
    pub locked: bool,
    /// The dehydrated device's switch, shown once recovery is set up.
    pub dehydration: Dehydration,
    /// This session keeps the device fresh. Off after a restart until the key is entered.
    pub rotating: bool,
    pub dehydrate: Action,
    /// The recovery key dialog is open to turn the device on. The switch
    /// shows on while it asks, and the card rebuilds when it closes, so a
    /// cancel puts the switch back to the real state.
    pub asking: bool,
}

/// What the Link a new device section shows: the link's state and a hint
/// about the typed check code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkKey {
    /// The account's server offers QR login.
    pub offered: bool,
    pub state: Option<LinkDeviceState>,
    pub message: String,
    /// The camera view that reads the new device's code, while it is open.
    pub scan: Option<ScanKey>,
}

/// A camera view that looks for a QR code: the cameras to pick from and why the last try
/// failed. The picture itself is a live image and is not part of the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScanKey {
    pub video: VideoSettings,
    /// The camera would not open.
    pub error: Option<Message>,
    /// The code was read but is not one this flow can use.
    pub refusal: Option<Message>,
}

/// The Join call button of a room's header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JoinKey {
    /// How many devices are in the room's call. Zero when no call runs.
    pub members: usize,
    /// Why the button is disabled. `None` when the user can join.
    pub blocked: Option<CallBlock>,
    /// The user is in this room's call, or joining it: the slot keeps a mark that says so,
    /// so the buttons beside it do not jump.
    pub here: bool,
    /// The first people in the room's call, as their name and user id, for the faces beside
    /// Join call.
    pub faces: Vec<(String, String)>,
    /// How many people besides the user are in the room's call.
    pub people: usize,
}

/// The call the user is in, as the call bar shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BarCall {
    pub room_name: String,
    pub state: CallPhase,
    pub muted: bool,
    pub deafened: bool,
    pub camera_on: bool,
    pub sharing: bool,
    /// A screen share is starting, so Share screen waits.
    pub share_pending: bool,
    pub camera_error: Option<Message>,
    pub share_error: Option<Message>,
}

/// The call bar at the bottom of the room list column. `None` when the user is in no call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CallBarKey {
    pub call: Option<BarCall>,
    /// The open room's call card shows, with the call's controls: the bar keeps the call's
    /// name and time, and leaves the controls to the card. Two rows of the same buttons,
    /// each with its red Leave, read as two calls, and controls that moved between the card
    /// and the bar as the window changed size were never where the hand went.
    pub in_card: bool,
}

/// The participants of the call of the open room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PanelCall {
    pub state: CallPhase,
    pub participants: Vec<CallParticipant>,
    /// Our own camera is on, so the grid shows the mirrored preview.
    pub camera_on: bool,
    /// We share a screen.
    pub sharing: bool,
    /// Our user id, so the grid leaves our own entry to the preview.
    pub me: Option<String>,
    /// This session's device id, once the session list knows it. Our other devices are
    /// participants like anyone else's.
    pub me_device: Option<String>,
    /// The box the tiles get while the chat sits beside the call. `None` while the call is
    /// stacked over the chat.
    pub stage: Option<(u32, u32)>,
    /// The box the tiles get while the call is stacked over the chat: the card's width, and
    /// its share of the pane's height (`stage::stacked_box`).
    pub stacked: (u32, u32),
    /// Height of the card beside the chat, so it ends where the composer ends; 0 in the other
    /// layouts.
    pub beside_high: u32,
    /// Whether the call's controls have their words under them: everywhere but in a theater
    /// call over a chat that needs the height, and over a picture that fills a low window
    /// (`stage::theater_labels`, `stage::full_labels`).
    pub labels: bool,
    /// Width of the chat's column beside the call (`stage::beside_split`); 0 in the other
    /// layouts.
    pub beside_chat: u32,
    /// The tile the user clicked, shown larger than the rest.
    pub focus: Option<TileId>,
    /// How the room's pane lays the call out.
    pub layout: RoomLayout,
    /// The call's controls for the card, which has them in every layout: under its tiles, or
    /// on the line under its title while it is folded. The call bar keeps the call's name
    /// and time.
    pub bar: Option<BarCall>,
    /// The call bar in the room list column shows: it has the call's time.
    pub docked: bool,
    /// How loud the user hears the people of the call, where it is not the default.
    pub volumes: std::collections::BTreeMap<
        (gacast_core::UserId, gacast_core::CallAudio),
        gacast_core::Volume,
    >,
}

impl PanelCall {
    /// How loud the user hears `audio` of `user`.
    pub fn volume(
        &self,
        user: &gacast_core::UserId,
        audio: gacast_core::CallAudio,
    ) -> gacast_core::Volume {
        self.volumes
            .get(&(user.clone(), audio))
            .copied()
            .unwrap_or_default()
    }
}

/// One tile of the call's grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TileId {
    /// Our own tile: our camera, or our avatar while it is off.
    Own,
    /// A person's camera, or their avatar while it is off.
    Person { user: String, device: String },
    /// A person's shared screen.
    Screen { user: String, device: String },
}

impl TileId {
    /// Whether `call` has this tile now. A tile whose person left, or whose screen share
    /// ended, is gone.
    fn in_call(
        &self,
        call: &gacast_core::ActiveCall,
        me: Option<&str>,
        me_device: Option<&str>,
    ) -> bool {
        let mine = |p: &CallParticipant| is_own_device(me, me_device, p);
        match self {
            TileId::Own => call.camera_on || call.participants.iter().any(mine),
            TileId::Person { user, device } => call
                .participants
                .iter()
                .any(|p| !mine(p) && p.user.as_str() == user && p.device == *device),
            TileId::Screen { user, device } => call
                .participants
                .iter()
                .any(|p| !mine(p) && p.screen && p.user.as_str() == user && p.device == *device),
        }
    }

    /// The kept control of the tile's button, so the keyboard stays on it when the card is
    /// built again.
    pub(crate) fn kept_key(&self) -> String {
        match self {
            TileId::Own => "call-tile-own".to_owned(),
            TileId::Person { user, device } => format!("call-tile-person-{user}-{device}"),
            TileId::Screen { user, device } => format!("call-tile-screen-{user}-{device}"),
        }
    }

    /// Whether the tile shows a picture in `call`, not an avatar.
    fn has_picture(&self, call: &gacast_core::ActiveCall) -> bool {
        match self {
            TileId::Own => call.camera_on,
            TileId::Person { user, device } => call
                .participants
                .iter()
                .any(|p| p.camera && p.user.as_str() == user && p.device == *device),
            TileId::Screen { .. } => true,
        }
    }
}

/// How the open room's pane lays out its call and its chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RoomLayout {
    /// The call card over the chat, or no call.
    Stacked,
    /// A wide window: the call has the middle and the chat a column at the right.
    Beside,
    /// Theater mode: the call fills the window right of the rail, the chat under it while
    /// `chat`.
    Theater { chat: bool },
    /// One tile fills the window right of the rail.
    Full,
}

impl RoomLayout {
    /// Whether the pane shows the chat.
    pub(crate) fn chat(self) -> bool {
        !matches!(self, RoomLayout::Theater { chat: false } | RoomLayout::Full)
    }

    /// Whether the call fills the window right of the rail.
    pub(crate) fn fills(self) -> bool {
        matches!(self, RoomLayout::Theater { .. } | RoomLayout::Full)
    }
}

/// Whether `p` is this device of ours. Another device of the same user is a participant like
/// any other. While our device is not known, the user decides.
pub(crate) fn is_own_device(
    me: Option<&str>,
    me_device: Option<&str>,
    p: &gacast_core::CallParticipant,
) -> bool {
    me == Some(p.user.as_str()) && me_device.is_none_or(|d| d == p.device)
}

/// The participant list above the open room's timeline. `None` when the user is not in this
/// room's call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CallPanelKey {
    pub call: Option<PanelCall>,
    /// The user folded the card to its title line, so the chat under it has the room, or
    /// opened it. `None` until they do.
    pub folded: Option<bool>,
    /// The window is too low for the tiles over the chat: until the user opens it, the card
    /// starts folded.
    pub short: bool,
}

/// One of the device dropdowns of Audio and calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DevicePick {
    Input,
    Output,
    Camera,
}

/// What Settings, Notifications shows: the server's push settings, `None` until read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NotificationsKey {
    pub rules: Option<gacast_core::PushRules>,
}

/// What Profile, Audio and calls shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AudioKey {
    /// The device dropdown whose list shows.
    pub open: Option<DevicePick>,
    pub audio: AudioSettings,
    pub video: VideoSettings,
    /// The live camera preview is on.
    pub preview: bool,
    /// The microphone test is on.
    pub mic_test: bool,
    /// The test's microphone would not open.
    pub mic_test_error: Option<Message>,
    /// A call has the microphone open, so there is no test to start.
    pub call_mic: bool,
    /// The meter shows: the test runs, or a call is up.
    pub meter: bool,
    /// The preview's camera would not open.
    pub preview_error: Option<Message>,
    pub call_server: Option<String>,
    /// Whether the homeserver advertises a call server, once known.
    pub advertised: Option<bool>,
    /// The echo profile of the devices in use, and whether the echo setup runs.
    pub echo_profile: Option<gacast_core::EchoProfile>,
    pub echo_running: bool,
}

/// What the page of the echo setup shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EchoKey {
    /// The microphone and the speakers in use by name, once known.
    pub devices: Option<(String, String)>,
    /// Their profile, if the setup made one.
    pub profile: Option<gacast_core::EchoProfile>,
    /// The account's profiles for other microphones and speakers.
    pub others: Vec<gacast_core::EchoProfile>,
    pub run: gacast_core::EchoSetupRun,
    /// A call has the devices, so the setup cannot start.
    pub call: bool,
    /// What the setup measured shows under the profile's verdict.
    pub details: bool,
}

impl EchoKey {
    pub(crate) fn running(&self) -> bool {
        matches!(self.run, gacast_core::EchoSetupRun::Running { .. })
    }
}

/// How wide the buttons of the room header are: the person's button of a direct message,
/// Search, Threads, Members with its count, Invite, the menu and the call's button, a small
/// gap between each two. Those folded into the room's menu (`folded`, `crowded`) count
/// nothing. The call's button with people in the call has their count beside it, about two
/// buttons wide.
fn header_actions(key: &HeaderKey) -> f32 {
    use crate::theme::{size, space};
    let room = key.peer.is_some() || key.members.is_some();
    let mut widths = Vec::new();
    if key.list_folded {
        widths.push(size::ACTION);
    }
    if key.peer.is_some() && !key.crowded {
        widths.push(size::ACTION);
    }
    if room && !key.folded {
        widths.push(size::ACTION);
        if !key.no_threads {
            widths.push(size::ACTION);
        }
    }
    if let Some(count) = key.members.filter(|_| !key.crowded) {
        let digits = if count == 0 {
            0
        } else {
            count.to_string().len()
        };
        widths.push(crate::theme::counted_action(digits));
        if key.can_invite {
            widths.push(size::ACTION);
        }
    }
    if room {
        widths.push(size::ACTION);
    }
    match &key.join {
        Some(join) if join.members > 0 && !join.here => {
            widths.push(2.0 * crate::theme::button_min());
        }
        Some(_) => widths.push(size::ACTION),
        None => {}
    }
    let gaps = widths.len().saturating_sub(1) as f32 * space::s();
    widths.iter().sum::<f32>() + gaps
}

/// What the open room's header shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeaderKey {
    pub name: String,
    /// `None` until core knows the room's header.
    pub encrypted: Option<bool>,
    /// The other person of a direct message, from the room summary: id and
    /// the name to show.
    pub peer: Option<(UserId, String)>,
    /// The member count of the room, 0 until its header is live: the Members button. `None`
    /// when no room is open.
    pub members: Option<u64>,
    /// The mark of the DM's other person.
    pub peer_mark: IdentityMark,
    /// The Join call button. `None` while the user is in this room's call, or no room is open.
    pub join: Option<JoinKey>,
    /// The power levels let the user invite: the Invite button.
    pub can_invite: bool,
    /// The pane is narrow: Search and Threads are entries of the room's menu.
    pub folded: bool,
    /// The pane is a little narrow: Threads is an entry of the room's menu, and Search
    /// stays in the bar. `folded` takes both.
    pub no_threads: bool,
    /// The pane is narrower still: Members, Invite and a direct message's person button are
    /// entries of the room's menu too.
    pub crowded: bool,
    /// Even then the name would not keep its least width: Back and Forward give way too.
    /// The mouse's back and forward buttons still go through the history.
    pub no_nav: bool,
    /// A panel open beside the room leaves room for Back but not for Forward: Forward alone
    /// gives way, so the header keeps a way back while the panel is open.
    pub no_forward: bool,
    /// The room list folded away in this window: the header has a button that shows it.
    pub list_folded: bool,
    /// How many other rooms of that folded list have something new: the button carries their
    /// count.
    pub list_news: u32,
    /// The open room, its tag and its notification mode: the entries of the room's menu.
    pub room: Option<gacast_core::RoomId>,
    pub tag: Option<gacast_core::RoomTag>,
    pub mode: Option<gacast_core::NotificationMode>,
    /// The user marked the open room unread: its menu offers Mark as read.
    pub marked_unread: bool,
    pub back: bool,
    pub forward: bool,
}

/// The banners under the room header: the unverified session and identity
/// warnings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct RoomBannerKey {
    pub unverified: bool,
    /// Users whose identity changed, with the name to show and whether we
    /// had verified them (they get "Withdraw verification", the rest "OK").
    pub warnings: Vec<(UserId, String, bool)>,
    /// Why OK (pinning) or Withdraw verification failed.
    pub acknowledge_error: Option<Message>,
    pub withdraw_error: Option<Message>,
    /// How Verify again goes.
    pub verify: VerifyStatus,
    /// The person whose panel is open beside the room, if one is.
    pub panel_user: Option<UserId>,
}

/// What the Extensions section on the profile shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtensionsKey {
    pub extensions: Vec<ExtensionInfo>,
    /// Names of the rooms the grants mention, for the words under each row.
    pub rooms: Vec<(RoomId, String)>,
    /// Extensions that have a panel to open.
    pub panels: Vec<String>,
    /// Add extension: what it waits for, or why it failed.
    pub add: Action,
    /// Counts finished adds. A new one rebuilds the folder field empty.
    pub serial: u64,
}

/// The room picker of one room-scoped capability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickerKey {
    pub extension: String,
    pub name: String,
    pub capability: Capability,
    /// How many joined rooms the picker offers with no filter.
    pub offered: usize,
    /// How many of them have the capability, also those the filter hides.
    pub chosen: u64,
}

/// The rooms the room picker lists under its filter. A region of their own, so typing in the
/// filter keeps the caret in the field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickerRowsKey {
    pub extension: String,
    pub capability: Capability,
    /// The joined rooms whose name holds the filter, with whether the capability is granted
    /// for each and whether it is a direct message. Direct messages come first.
    pub rooms: Vec<(RoomId, String, bool, bool)>,
    /// How many joined rooms there are with no filter.
    pub offered: usize,
}

/// A grant the user is asked to confirm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConfirmKey {
    pub extension: String,
    pub name: String,
    pub capability: Capability,
    pub room: Option<(RoomId, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeadKey {
    pub host: String,
    /// The main space of the homeserver, whose name and picture its entry has.
    pub main: Option<gacast_core::Space>,
    pub user: String,
    pub dms_selected: bool,
    /// The list of the rooms in no space is the open one.
    pub rooms_selected: bool,
    /// The home page is open, so the home entry is the selected one.
    pub home: bool,
    /// Unread notices. The home entry's name and badge carry the count.
    pub unread: u32,
    /// The other signed-in accounts with their hosts: one rail entry each, under the home
    /// entry. A click switches to that account.
    pub others: Vec<(AccountId, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TailKey {
    /// The servers the sidebar leaves out as empty servers, with their names.
    pub hidden: Vec<(RoomId, String)>,
    /// The hidden server that is open, if one is.
    pub hidden_open: Option<RoomId>,
    pub explore: bool,
    pub profile: bool,
    pub add_open: bool,
    pub initials_of: String,
    /// The picture of the active account, once the server confirmed one.
    pub avatar: Option<gacast_core::Thumbnail>,
    /// The active account's user id: the profile entry takes that person's color.
    pub account: String,
    /// What the quick settings of a right click on the profile entry show.
    pub quick: QuickKey,
}

/// The quick settings a right click on the profile entry opens: the status, the microphone
/// and the speakers with their volumes, and the accounts to switch to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuickKey {
    /// The own status, `None` where the server has no presence.
    pub presence: Option<gacast_core::PresenceKind>,
    pub inputs: Vec<String>,
    pub input: Option<String>,
    pub input_level: u16,
    pub outputs: Vec<String>,
    pub output: Option<String>,
    pub output_level: u16,
    /// Every signed-in account with its homeserver's host, and whether it is the active one.
    pub accounts: Vec<(AccountId, String, bool)>,
}

/// One account row of the home page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HomeAccount {
    pub id: AccountId,
    pub active: bool,
}

/// One card of the home page's Notifications section. Whether it was read is not part of
/// it: the page marks everything read when it opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HomeNotice {
    pub id: NoticeId,
    pub kind: NoticeKind,
    /// For an identity change, a verification request or an ended verification: the name to
    /// show, or the user id when no name is known.
    pub name: String,
    /// For an invite: the answer in flight or refused.
    pub answer: Option<InviteAnswer>,
    /// Why the card's action failed.
    pub error: Option<Message>,
}

/// What the home page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HomeKey {
    pub notices: Vec<HomeNotice>,
    /// Verification with other people is on: an identity change offers Verify again.
    pub peer_verification: bool,
    pub accounts: Vec<HomeAccount>,
    pub back: bool,
    pub forward: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OverlayKey {
    pub add_open: bool,
    pub dm_open: bool,
    /// The Go to dialog.
    pub switcher: bool,
    pub room: Option<RoomKey>,
    pub passphrase: Option<u64>,
    /// The session whose Sign out dialog is open.
    pub sign_out: Option<String>,
    /// The Enter recovery key dialog.
    pub recover_open: bool,
    /// A fresh recovery key is on screen. The key itself stays out of the key.
    pub recovery_key: bool,
    /// The room picker of an extension capability.
    pub ext_picker: Option<PickerKey>,
    /// A grant waiting for the user's yes.
    pub ext_confirm: Option<ConfirmKey>,
    /// gacast's own picker for a screen share, with what it lists.
    pub screen_picker: Option<Vec<ScreenSource>>,
    /// A question about a layout.
    pub layout_ask: Option<LayoutAsk>,
    /// The Delete question about a message of the open room.
    pub delete_message: Option<DeleteAsk>,
    /// The edit history dialog of a message of the open room.
    pub edit_history: Option<EditHistoryKey>,
    /// The picture or the video of a message of the open room, made bigger.
    pub enlarged: Option<EnlargedKey>,
    /// The Forward dialog of a message of the open room.
    pub forward: Option<ForwardKey>,
    /// A picture pasted into a composer, waiting for Send.
    pub paste: Option<PasteKey>,
    /// The Send location dialog of the open room.
    pub location: Option<crate::views::LocationKey>,
    /// The Kick, Ban or Unban dialog of a member of the open room.
    pub moderation: Option<crate::views::ModerationKey>,
    /// The Report dialog of a message or the open room.
    pub report: Option<crate::views::ReportKey>,
    /// The "Add existing rooms" picker of a space or the "Remove from space" confirm.
    pub space_children: Option<crate::views::SpaceChildrenKey>,
    /// The Ignore or Unignore dialog of a person.
    pub ignore: Option<crate::views::IgnoreKey>,
    /// The create-poll dialog of the open room.
    pub poll: Option<PollKey>,
    /// The power levels editor.
    pub power: Option<PowerKey>,
    /// The Ask to join preview of a knock room.
    pub knock: Option<crate::views::KnockKey>,
    /// The Leave question about a joined room.
    pub leave: Option<gacast_core::LeaveDialog>,
    /// The Invite dialog of the open room.
    pub invite: Option<InviteKey>,
    /// The settings dialog of the open room.
    pub room_settings: Option<RoomSettingsKey>,
    /// The room key export or import dialog.
    pub keys: Option<crate::views::KeyDialogKey>,
    /// The Deactivate account dialog.
    pub deactivate: Option<DeactivateKey>,
    /// The log viewer of Settings > General.
    pub logs: Option<LogViewKey>,
    /// The app is locked: no dialog shows.
    pub locked: bool,
    /// The window's size while a dialog is open: a dialog stands a share of its height under
    /// the window's top, in the middle of its width, and the forms of some (new room, room
    /// settings, roles) grow with its height.
    pub window: Option<(u32, u32)>,
}

/// The edit history dialog: the message, whose it is, and how far its versions loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EditHistoryKey {
    pub item: TimelineId,
    pub sender: String,
    pub state: gacast_core::EditHistoryState,
    /// Spoilers revealed in the dialog, so a click on one rebuilds it.
    pub spoilers_shown: usize,
}

/// The viewer of a picture or a video: the message, and how far the pixels it shows came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EnlargedKey {
    pub item: TimelineItem,
    /// Where the pixels of the picture, or of the video's poster, are: the viewer is built
    /// again when they come. Their kind only, so no frame compares the pixels themselves.
    pub pixels: Option<std::mem::Discriminant<gacast_core::MediaState>>,
    /// What the clip of the video does and how long it is, for its controls. Its position is
    /// a signal the controls read.
    pub clip: Option<(gacast_core::ClipPhase, Option<u64>)>,
    /// The video did not play.
    pub failed: bool,
    /// The sound of videos is off: the bar's mute button shows it.
    pub muted: bool,
}

/// The create-poll dialog: where it is, how many answer rows it has and the chosen kind. The
/// words typed stay in `Forms`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PollKey {
    pub state: gacast_core::PollDialogState,
    pub answers: usize,
    pub kind: gacast_core::PollKind,
}

/// The Forward dialog: the message, the start of what it says, and where the send is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ForwardKey {
    pub item: TimelineId,
    /// [`Inner::forward_filter_serial`]: the field is built again empty after a clear.
    pub filter_serial: u64,
    pub excerpt: String,
    /// Who sent the message, and what their name's color comes from.
    pub sender: Option<(String, String)>,
    pub state: gacast_core::ForwardState,
}

/// The rooms the Forward dialog offers under its filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ForwardRowsKey {
    /// Joined rooms whose name holds the filter: id, name, whether the room is encrypted and
    /// whether it is a direct message, and what its avatar's hue comes from: the person's id
    /// for a direct message, as everywhere else, the room's id otherwise. Direct messages
    /// come first.
    pub rooms: Vec<(RoomId, String, bool, bool, String)>,
    /// A copy is on its way: the rows take no click.
    pub busy: bool,
    /// The room picked to get the copy.
    pub picked: Option<RoomId>,
}

/// One pin of the pinned bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PinRow {
    /// The message a click scrolls to: the pin, or its thread root.
    pub target: gacast_core::EventId,
    /// The pinned message itself, which Unpin takes off.
    pub event: gacast_core::EventId,
    /// Who said what in one line, as the row's accessible name has it.
    pub line: String,
    /// Who sent it. `None` while it is not loaded.
    pub sender: Option<String>,
    /// What picks the colour of the sender's name and badge: the user id, as in the timeline.
    pub seed: String,
    /// What it says, on one line.
    pub said: String,
    /// When it was sent, as short as a room row has it.
    pub time: Option<String>,
}

/// The pinned bar of the open room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PinsKey {
    /// Newest pin first.
    pub pins: Vec<PinRow>,
    /// The user may unpin: each row offers it.
    pub can_pin: bool,
    /// How wide the bar is: the chat column's width. A row's button takes it.
    pub width: u32,
    /// The pin a failed jump went to, for Try again.
    pub retry: Option<gacast_core::EventId>,
    /// Every pin shows, not only the newest.
    pub expanded: bool,
    /// Older messages load to reach a pinned one.
    pub loading: bool,
    /// The pin whose message those older messages are for: its row has the spinner.
    pub jumping: Option<gacast_core::EventId>,
    /// The window's height, which caps the opened list's.
    pub window_h: u32,
    /// Why the last pin or unpin failed, or the jump to a pin.
    pub error: Option<Message>,
    /// The error is the jump's, not a pin's or an unpin's.
    pub jump_failed: bool,
    /// The user took a pin off a moment ago: the bar says so and offers Undo.
    pub undo: bool,
}

/// The message the Delete question is about, and the start of what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeleteAsk {
    pub item: TimelineId,
    pub excerpt: String,
}

/// What the docked panel on the right shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DockKey {
    /// Nothing: the main pane has the room.
    Closed,
    /// The verification flow.
    Verification(Box<VerifyDock>),
    /// One person: identity, devices and actions.
    User(Box<UserDock>),
    /// The members of the open room.
    Members(Box<MembersDock>),
    /// One thread of the open room: its messages and its composer.
    Thread(Box<ThreadDock>),
    /// The threads of the open room.
    Threads(Box<ThreadsDock>),
    /// The search in the open room.
    Search(Box<SearchDock>),
}

/// The search of the open room in the dock. The field's text is not part of it, so typing
/// does not build the panel again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SearchDock {
    pub search: Option<gacast_core::RoomSearch>,
    pub pending: bool,
    pub error: Option<Message>,
    /// A hit's older messages are loading so the timeline can show it.
    pub jumping: bool,
    pub jump_error: Option<Message>,
    /// The hit the jump goes to: its card carries the wait or the failure.
    pub jump_event: Option<gacast_core::EventId>,
    pub place: DockPlace,
    pub room: u32,
    /// The room's name, for the title: the search is of this room only.
    pub room_name: Option<String>,
}

/// The open thread in the dock. Its messages have a region of their own, so a new one does
/// not build the composer again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThreadDock {
    pub room_id: RoomId,
    pub root: gacast_core::EventId,
    /// [`Forms::thread_serial`]: a send empties the composer.
    pub serial: u64,
    pub place: DockPlace,
    /// The width the rows have inside the panel's padding, in whole pixels.
    pub room: u32,
    /// The room was replaced: the thread takes no replies, as the room's composer.
    pub replaced: bool,
    /// The emoji picker shows above the thread's composer.
    pub emoji: bool,
    /// The thread's composer sends its next reply or file as a spoiler.
    pub spoiler: bool,
    /// The room's name, while the panel has taken the room's place and its header with it.
    pub room_name: Option<String>,
    /// The voice message the thread's composer records, its time in whole seconds: the bar
    /// shows it in the field's place.
    pub recording: Option<gacast_core::VoiceRecording>,
}

/// The thread list in the dock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThreadsDock {
    /// `None` until the adapter listed them. Newest activity first.
    pub rows: Option<Vec<gacast_core::ThreadRow>>,
    /// Whether more threads can load, are loading, failed or are all in.
    pub paging: gacast_core::ThreadsPaging,
    pub place: DockPlace,
    pub room: u32,
    /// The room's name, while the panel has taken the room's place and its header with it.
    pub room_name: Option<String>,
}

/// How a person's identity shows beside their name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum IdentityMark {
    /// Not verified, or not known: no mark.
    #[default]
    None,
    /// Their identity is verified by this account.
    Verified,
    /// They were verified and their identity changed.
    Changed,
}

/// What the user panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UserDock {
    pub user: UserId,
    pub name: String,
    /// Verification with other people is on: the panel offers Verify.
    pub peer_verification: bool,
    /// The panel is about the account's own user: nothing to verify or message.
    pub own: bool,
    pub mark: IdentityMark,
    /// `None` while the adapter loads it.
    pub identity: Option<Identity>,
    /// `Some(true)` for a verification violation, `Some(false)` for a pin violation.
    pub violation: Option<bool>,
    /// Verify is on its way, or failed.
    pub verify: Action,
    /// Some verification request is on its way: Verify waits.
    pub busy: bool,
    pub withdraw_error: Option<Message>,
    pub pin_error: Option<Message>,
    /// The account ignores them.
    pub ignored: bool,
    pub place: DockPlace,
    /// The width inside the panel's padding: its buttons are as wide.
    pub room: u32,
    /// The dot and last-active line, when the server reports presence.
    pub presence: Option<gacast_core::Presence>,
    /// The minute "active N ago" was told in, so the line follows the clock. Zero without
    /// presence.
    pub minute: u64,
    /// Their picture, once loaded.
    pub avatar: Option<gacast_core::Thumbnail>,
    /// The account's level in the open room may change this person's role: above theirs
    /// (or, for the own panel, above the default). True until the room's levels are known.
    pub may_change_role: bool,
}

/// One row of the member list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MemberRow {
    pub user: UserId,
    pub name: String,
    pub mark: IdentityMark,
    /// Creator, Admin, Moderator or a custom level; `None` at the room's default.
    pub role: Option<gacast_core::Role>,
    /// What the power levels let the user do to this member, in menu order.
    pub actions: Vec<gacast_core::ModerationAction>,
    /// The dot, when the server reports presence.
    pub presence: Option<gacast_core::Presence>,
    /// The signed-in user's own row.
    pub own: bool,
}

/// What the member list shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MembersDock {
    /// `None` until the adapter listed them.
    pub members: Option<Vec<MemberRow>>,
    /// The banned members, for the Banned section.
    pub banned: Vec<MemberRow>,
    /// The requests to join, when someone knocked.
    pub requests: Option<crate::views::RequestsKey>,
    pub place: DockPlace,
    /// The width the rows have inside the panel's padding, in whole pixels.
    pub room: u32,
    /// The user may invite: the Invite button above the filter.
    pub can_invite: bool,
    /// The room's name, while the panel has taken the room's place and its header with it.
    pub room_name: Option<String>,
}

/// The member list's row for `m`: name, identity mark, role and moderation actions.
fn member_row(s: &AppState, m: &gacast_core::Member) -> MemberRow {
    let moderation = s.moderation.as_ref();
    MemberRow {
        user: m.user.clone(),
        name: m
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| m.user.as_str().to_owned()),
        mark: identity_mark(s, &m.user),
        role: moderation
            .filter(|md| !md.is_banned(&m.user))
            .and_then(|md| md.role(&m.user)),
        actions: moderation.map(|md| md.actions(&m.user)).unwrap_or_default(),
        presence: gacast_core::presence_of(s, &m.user).copied(),
        own: s
            .active_account
            .as_ref()
            .is_some_and(|a| a.as_str() == m.user.as_str()),
    }
}

/// The mark for `user`: a verified identity, or a verification violation. Someone who is
/// merely not verified has none.
pub(crate) fn identity_mark(s: &AppState, user: &UserId) -> IdentityMark {
    let identity = s.identity(user);
    if s.user_violation(user) == Some(true) {
        IdentityMark::Changed
    } else if identity.is_some_and(|i| i.verified) {
        IdentityMark::Verified
    } else {
        IdentityMark::None
    }
}

/// What the verification panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VerifyDock {
    /// The flow, or `None` while the request is on its way.
    pub flow: Option<Verification>,
    /// The panel shows our QR code.
    pub show_qr: bool,
    /// The panel looks through the camera for their code.
    pub scan: Option<ScanKey>,
    /// Beside the main pane, over it, or in its place with all the width the rail and the
    /// list leave.
    pub place: DockPlace,
    /// The width the panel's content has, in whole pixels and at most what the widest step
    /// needs. The QR code and the camera view shrink to it.
    pub room: u32,
    /// The whole width inside the panel's padding: the answers of a step are this wide.
    pub span: u32,
}

impl DockKey {
    /// Whether the panel shows.
    pub(crate) fn is_open(&self) -> bool {
        !matches!(self, DockKey::Closed)
    }
}

impl OverlayKey {
    /// No dialog, for a locked app.
    fn locked() -> OverlayKey {
        OverlayKey {
            add_open: false,
            dm_open: false,
            switcher: false,
            room: None,
            passphrase: None,
            sign_out: None,
            recover_open: false,
            recovery_key: false,
            ext_picker: None,
            ext_confirm: None,
            screen_picker: None,
            layout_ask: None,
            delete_message: None,
            edit_history: None,
            enlarged: None,
            forward: None,
            paste: None,
            location: None,
            moderation: None,
            report: None,
            space_children: None,
            ignore: None,
            poll: None,
            power: None,
            knock: None,
            leave: None,
            invite: None,
            room_settings: None,
            keys: None,
            deactivate: None,
            logs: None,
            locked: true,
            window: None,
        }
    }

    /// A dialog that must take keyboard focus when it appears.
    fn wants_focus(&self) -> bool {
        self.sign_out.is_some()
            || self.ext_confirm.is_some()
            || self.recover_open
            || self.recovery_key
            || self.layout_ask.is_some()
            || self.delete_message.is_some()
            || self.edit_history.is_some()
            || self.enlarged.is_some()
            || self.forward.is_some()
            || self.location.is_some()
            || self.moderation.is_some()
            || self.report.is_some()
            || self.space_children.is_some()
            || self.ignore.is_some()
            || self.poll.is_some()
            || self.power.is_some()
            || self.knock.is_some()
            || self.leave.is_some()
            || self.invite.is_some()
            || self.room_settings.is_some()
            || self.keys.is_some()
            || self.logs.is_some()
    }
}

type UrlOpener = Box<dyn Fn(&str)>;

/// The screen of the root region.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RootKey {
    Shell,
    /// The stored accounts are opening: a quiet wait in place of the sign-in.
    Starting,
    /// The lock screen. It replaces everything, whoever is signed in.
    Lock {
        method: Option<Message>,
        /// The passphrase field shows.
        passphrase: bool,
        /// A passphrase is set, so the fallback is offered.
        has_passphrase: bool,
        checking: bool,
        error: Option<Message>,
    },
    /// The setup wizard. It replaces the sign-in screens and the shell, but not the lock.
    Setup {
        step: gacast_core::SetupStep,
        again: bool,
        /// The active account, as the Sign in and Done steps name it.
        account: Option<String>,
        /// The sign-in page the Sign in step embeds. `None` when the step has none to show:
        /// another step, or an account is signed in.
        auth: Option<Box<RootKey>>,
    },
    /// Step 1 of the sign-in: the homeserver. `message` is the error or hint
    /// line and `pending` a check in flight; the lines exist only when set.
    Server {
        message: String,
        pending: bool,
    },
    /// A sign-in page under the storage passphrase prompt: the page stays empty, so the
    /// sign-in card does not stick out around the dialog as if it were asked for too.
    Veiled,
    /// Step 2: the methods the server offers. `starting` is a browser or
    /// device flow that has not shown its page yet.
    Methods {
        server: String,
        methods: Vec<gacast_core::LoginMethod>,
        starting: bool,
        message: String,
        pending: bool,
    },
    Waiting {
        server: String,
        url: String,
    },
    Device {
        server: String,
        user_code: String,
        verification_uri: String,
        expires_at: u64,
    },
    /// The registration form, or the wait for the email or browser stage of a registration
    /// under way. `message` is the error or hint line, `pending` a request in flight.
    Register {
        server: String,
        signup: gacast_core::Signup,
        step: gacast_core::SignupStep,
        message: String,
        pending: bool,
    },
    /// Signing in with a QR code. `message` is a hint about the typed check
    /// code.
    Qr {
        server: String,
        phase: QrPhase,
        message: String,
        /// The camera view that reads the other device's code, while it is open.
        scan: Option<ScanKey>,
    },
}

fn system_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// One replaceable region: a component ref plus the key it was built for.
pub(crate) struct Region<K> {
    cref: Cell<Option<ComponentRef>>,
    key: RefCell<Option<K>>,
    /// The next `update` replaces the region whatever its key says.
    stale: Cell<bool>,
    /// The ref the next `begin` attaches, handed out before the build by `reserve`.
    next: Cell<Option<ComponentRef>>,
}

impl<K: PartialEq + Clone> Region<K> {
    fn new() -> Self {
        Self {
            cref: Cell::new(None),
            key: RefCell::new(None),
            stale: Cell::new(false),
            next: Cell::new(None),
        }
    }

    /// The ref the region's next build will carry, for a replacement that puts the keyboard
    /// in it once it is mounted: a view built lazily calls `begin` only then.
    pub(crate) fn reserve(&self) -> ComponentRef {
        let reference = self.next.get().unwrap_or_default();
        self.next.set(Some(reference));
        reference
    }

    /// Makes the next `update` replace the region, for a change the key does not hold, as
    /// the language.
    pub(crate) fn mark_stale(&self) {
        self.stale.set(true);
    }

    /// Starts a build for `key`. Returns the ref to attach to the new view.
    pub(crate) fn begin(&self, key: K) -> ComponentRef {
        let reference = self.next.take().unwrap_or_default();
        self.cref.set(Some(reference));
        *self.key.borrow_mut() = Some(key);
        // This build is already in the current language.
        self.stale.set(false);
        reference
    }

    /// If the built key differs from `key`, records `key` and returns the ref
    /// to replace. The ref stays the same: `replace_subtree` re-attaches it to
    /// the new root.
    fn update(&self, key: &K) -> Option<ComponentRef> {
        let reference = self.cref.get()?;
        let mut built = self.key.borrow_mut();
        if self.stale.replace(false) {
            *built = Some(key.clone());
            return Some(reference);
        }
        match &*built {
            Some(old) if old != key => {
                *built = Some(key.clone());
                Some(reference)
            }
            _ => None,
        }
    }
}

/// A password field that can show its text. The field is built by `build(shown)`, and a click
/// on the show box of its group builds it again in the other form, so the text typed stays.
pub(crate) struct SecretField {
    region: Region<bool>,
    group: String,
    label: String,
    build: Box<dyn Fn(bool) -> AnyView>,
}

/// The password fields on screen and which groups of them show their text.
#[derive(Default)]
pub(crate) struct SecretFields {
    fields: RefCell<HashMap<String, Rc<SecretField>>>,
    shown: RefCell<HashMap<String, bool>>,
    groups: RefCell<HashMap<String, String>>,
}

impl Ui {
    /// Whether the password fields of `group` show their text.
    pub(crate) fn secret_shown(&self, group: &str) -> bool {
        self.inner
            .secret
            .shown
            .borrow()
            .get(group)
            .copied()
            .unwrap_or(false)
    }

    /// Shows or hides the text of the password fields of `group`.
    pub(crate) fn set_secret_shown(&self, group: &str, on: bool) {
        self.inner
            .secret
            .shown
            .borrow_mut()
            .insert(group.to_owned(), on);
    }

    /// A form starts a group again: the fields it registers next replace the old ones.
    pub(crate) fn clear_secret_group(&self, group: &str) {
        let groups = self.inner.secret.groups.borrow();
        self.inner
            .secret
            .fields
            .borrow_mut()
            .retain(|id, _| groups.get(id).map(String::as_str) != Some(group));
    }

    /// The password field `id` of `group`, built by `build(shown)`.
    pub(crate) fn secret_field(
        &self,
        id: impl Into<String>,
        group: impl Into<String>,
        label: String,
        build: impl Fn(bool) -> AnyView + 'static,
    ) -> AnyView {
        let (id, group) = (id.into(), group.into());
        let shown = self.secret_shown(&group);
        let field = Rc::new(SecretField {
            region: Region::new(),
            group: group.clone(),
            label,
            build: Box::new(build),
        });
        let reference = field.region.begin(shown);
        let view = crate::views::common::with_label((field.build)(shown), field.label.clone());
        self.inner
            .secret
            .fields
            .borrow_mut()
            .insert(id.clone(), field);
        self.inner.secret.groups.borrow_mut().insert(id, group);
        Box::new(AnyViewRef::new(
            reference,
            schnellui::widgets::Column::new()
                .align(schnellui::widgets::Align::Stretch)
                .child(view),
        ))
    }

    /// The password fields whose show box was clicked, built again.
    fn secret_updates(&self, out: &mut Vec<SubtreeReplacement>) {
        let fields: Vec<Rc<SecretField>> = self
            .inner
            .secret
            .fields
            .borrow()
            .values()
            .cloned()
            .collect();
        for field in fields {
            let shown = self.secret_shown(&field.group);
            if let Some(reference) = field.region.update(&shown) {
                out.push(SubtreeReplacement::new(
                    reference,
                    schnellui::widgets::Column::new()
                        .align(schnellui::widgets::Align::Stretch)
                        .child(crate::views::common::with_label(
                            (field.build)(shown),
                            field.label.clone(),
                        )),
                    "gacast password field",
                ));
            }
        }
    }
}

pub(crate) struct Regions {
    pub root: Region<RootKey>,
    pub head: Region<HeadKey>,
    pub tail: Region<TailKey>,
    /// The rail itself, keyed by whether it is hidden: one tile of a call that fills the
    /// window has the rail's width too.
    pub rail: Region<bool>,
    pub list: Region<ListSlot>,
    pub main: Region<MainSlot>,
    /// The open room's header, keyed by name and encryption state.
    pub header: Region<HeaderKey>,
    /// The composer, keyed by its mode and a counter that a send bumps to empty it.
    pub composer: Region<ComposerKey>,
    /// The grid of the emoji picker, keyed by the search words and the picked-out cell.
    pub emoji_grid: Region<EmojiGridKey>,
    /// The composer's Send button: it alone is built again when the draft goes from empty to
    /// not, so the field keeps its caret.
    pub send: Region<(bool, bool, bool, bool)>,
    /// Attach, Location and Poll in the composer, or the one menu that holds them.
    pub composer_tools: Region<(bool, bool, bool)>,
    /// The line above the composer that says who else is typing, keyed by its words.
    pub typing: Region<String>,
    /// The mention list above the composer, keyed by its rows and the row the keys are on.
    pub mentions: Region<composer::MentionKey>,
    pub overlay: Region<OverlayKey>,
    /// A stand-in in the overlay that, rebuilt once after a dialog is laid out, notes where each
    /// open dialog stands (see `views::common::DialogPin`). Keyed by the overlay's build and
    /// whether that build was measured.
    pub dialog_pin: Region<(u64, bool)>,
    /// The docked panel on the right of the shell.
    pub dock: Region<DockKey>,
    /// The banners at the top of a room list: an incoming verification request, and on the DM
    /// list the unverified session.
    pub list_banner: Region<ListBannerKey>,
    /// The filter field of the room list, keyed by a counter that a clear bumps to empty it.
    pub filter_field: Region<u64>,
    /// The button that clears the filter, keyed by whether the field holds text.
    pub filter_clear: Region<bool>,
    /// The rows of the member list, keyed by the filter typed above them.
    /// The filter, and the minute the presence words were last told in.
    pub member_rows: Region<(String, u64)>,
    /// The member list's filter field, keyed by a counter that a clear bumps to empty it.
    pub member_filter_field: Region<u64>,
    /// The button that clears the member filter, keyed by whether the field holds text.
    pub member_filter_clear: Region<bool>,
    /// The rooms of the Forward dialog, keyed by the rooms its filter leaves.
    pub forward_rows: Region<ForwardRowsKey>,
    /// The lines of the log viewer, keyed by the load and the filter over it.
    pub log_rows: Region<LogRowsKey>,
    /// The people the Invite dialog found, keyed by the search and whether an invite goes.
    pub invite_rows: Region<InviteRowsKey>,
    /// The people the New message field finds, keyed by what it holds.
    pub dm_people: Region<String>,
    /// The rooms of the Go to dialog, keyed by what its field finds and the pick.
    pub switch_rows: Region<SwitchRowsKey>,
    /// The rooms of the "Add existing rooms" picker, keyed by what its filter leaves.
    pub space_rows: Region<crate::views::SpaceRowsKey>,
    /// The rooms of an extension's room picker, keyed by what its filter leaves.
    pub ext_rows: Region<PickerRowsKey>,
    /// The pinned messages at the top of the open room.
    pub pinned_bar: Region<PinsKey>,
    /// The replaced-room banner and the link to the older room, keyed by what they show.
    pub tombstone_bar: Region<crate::views::tombstone::TombstoneKey>,
    /// What stands in the middle of a timeline with no rows: nothing, the empty room's
    /// words, or the line that says its messages are on their way.
    pub timeline_empty: Region<crate::views::timeline::EmptyKey>,
    /// The messages of the open thread, keyed by them and by a counter that a change they
    /// do not hold bumps, such as a revealed spoiler or a loaded picture.
    pub thread_rows: Region<(Vec<TimelineItem>, u64)>,
    /// The mention list above the thread composer, keyed like the room composer's.
    pub thread_mentions: Region<composer::MentionKey>,
    /// The thread composer's Send, keyed by whether it is off: built again when the draft goes
    /// from empty to not, as the room composer's is. A Send whose off state followed a signal
    /// drew its tooltip as a stray "Send" over the field.
    pub thread_send: Region<(bool, bool, bool)>,
    /// The search fields of Explore, keyed by a counter and by whether a search is on.
    pub explore_search: Region<(u64, bool, u32)>,
    /// The spinner line of Explore while it loads, searches or joins: its words, or `None`.
    pub explore_loading: Region<Option<String>>,
    /// The trust and identity banners under the room header.
    pub room_banner: Region<RoomBannerKey>,
    /// The unverified-session card on the profile, keyed by whether it shows.
    pub profile_card: Region<CardKey>,
    pub profile_sessions: Region<SessionsKey>,
    pub profile_recovery: Region<RecoveryKey>,
    /// The Link a new device section, keyed by the link's state.
    pub profile_link: Region<LinkKey>,
    /// The Lock card of Security.
    pub profile_lock: Region<LockKey>,
    /// The Updates card of General.
    pub settings_update: Region<gacast_core::UpdateState>,
    pub profile_storage: Region<StorageKey>,
    /// The Password card of Account.
    pub profile_password: Region<PasswordKey>,
    /// The Your data card of Account.
    pub profile_export: Region<ExportKey>,
    pub profile_identity: Region<IdentityKey>,
    /// The Ignored users card of Account.
    pub profile_ignored: Region<Vec<UserId>>,
    /// The Email and phone card of Account.
    pub profile_threepids: Region<ThreePidKey>,
    /// The In a call controls of the lock screen, keyed by `Some(muted)` in a call. They have
    /// their own region so a mute change leaves the unlock controls and their focus alone.
    pub lock_call: Region<Option<bool>>,
    /// The Extensions section.
    pub profile_extensions: Region<ExtensionsKey>,
    /// The library list of Licenses, keyed by the filter and the open groups. The filter
    /// field lies outside it, so typing never replaces the field.
    pub profile_licenses: Region<settings_nav::LicensesKey>,
    /// The settings tab list, keyed by the selected tab.
    pub settings_tabs: Region<SettingsTab>,
    /// The page of the selected settings tab.
    /// Keyed by the tab, whether the layout editor is narrow, and whether the tab's page
    /// under it shows (the echo setup's under Audio and calls).
    pub settings_page: Region<(SettingsTab, bool, bool)>,
    /// Back, Forward and the breadcrumb above the page.
    pub settings_nav: Region<NavKey>,
    /// The editor's preview, keyed by the editor's revision.
    pub layout_preview: Region<(u64, bool)>,
    /// Profile, Audio and calls.
    pub profile_audio: Region<AudioKey>,
    /// The page of the echo setup, under Audio and calls.
    pub echo_setup: Region<EchoKey>,
    /// Settings, Notifications.
    pub profile_notifications: Region<NotificationsKey>,
    /// The call bar at the bottom of the room list column.
    pub call_bar: Region<CallBarKey>,
    /// The participant list above the open room's timeline.
    pub call_panel: Region<CallPanelKey>,
}

/// An open dialog's title, its top in the dialog layer and the window size it was measured
/// in.
pub type DialogTop = (String, f32, (u32, u32));

pub(crate) struct Inner {
    pub core: RefCell<Core>,
    pub sink: Box<dyn CommandSink>,
    /// The language the user chose, and what the system says it speaks. See `Ui::locale`.
    pub language: Cell<Language>,
    pub system_locale: RefCell<Option<String>>,
    /// The language the views are built in now: the choice, resolved.
    pub locale: RefCell<Locale>,
    /// The language switch rebuilds the root on the next `updates` and keeps the keyboard on
    /// the radio of the chosen language.
    pub language_switched: Cell<bool>,
    /// The layout the user chose. The theme module reads it for the thread (see `Ui::layout`).
    pub layout: Cell<LayoutId>,
    /// The size the user chose. It goes with the built-in colors; a layout of the user's has
    /// sizes of its own.
    pub size: Cell<theme::SizeId>,
    /// The layout switch rebuilds the root on the next `updates` and keeps the keyboard on the
    /// radio of the chosen layout.
    pub layout_switched: Cell<bool>,
    /// The id of the custom layout in use, if the choice is one.
    pub custom_active: RefCell<Option<String>>,
    /// The user's own layouts.
    pub customs: RefCell<Vec<crate::layouts::CustomLayout>>,
    /// The layout editor, while it is open.
    pub editor: RefCell<Option<crate::layouts::Editor>>,
    /// What the last export or import said.
    pub layout_note: RefCell<LayoutNote>,
    /// The Logs card: how far back, and what the last copy or save said.
    pub log_span: Cell<u32>,
    pub log_note: RefCell<logs::LogNote>,
    /// The log viewer, while it is open.
    pub log_view: RefCell<Option<logs::LogView>>,
    /// What writes the Autostart setting, where this system has one.
    pub autostart: RefCell<Option<std::rc::Rc<dyn autostart::Autostart>>>,
    /// Why the last change of the Autostart switch failed.
    pub autostart_error: RefCell<Option<String>>,
    /// A question about layouts waiting for the user.
    pub layout_ask: RefCell<Option<LayoutAsk>>,
    /// A slider of the layout in use moved and the window has not followed yet.
    pub slider_pending: RefCell<Option<(std::time::Instant, String)>>,
    /// The kept control that gets the keyboard back after the next rebuild of the editor.
    pub focus_key: RefCell<Option<String>>,
    /// The fixture window the editor's preview draws its views from.
    pub preview: RefCell<Option<Ui>>,
    /// The kept control of the New room dialog that gets the keyboard back after the next
    /// rebuild, for a change that removes the control that had it.
    pub room_focus: Cell<Option<&'static str>>,
    /// Where the settings page and the home page are scrolled to, as their scroll areas last
    /// said. A rebuild for a language switch starts them there.
    pub page_scroll: Cell<f32>,
    /// The settings tab `page_scroll` belongs to, and whether it is the tab's page under it.
    pub page_tab: Cell<Option<(SettingsTab, bool)>>,
    pub home_scroll: Cell<f32>,
    /// Where the overview of a server or space is scrolled to, and whose it is.
    pub overview_scroll: Cell<f32>,
    pub overview_of: RefCell<String>,
    /// Whether the platform shows a dark window, as the window's color scheme observer last
    /// said. The Appearance list names it in the Follow the system radio. Unknown until then.
    pub platform_dark: Cell<Option<bool>>,
    /// 1: the switch has been made and the next root build starts the pages at their scroll
    /// positions. 2: that build is under way. The call of `updates` after it ends it.
    pub scroll_restore: Cell<u8>,
    /// The item, phase and length of the active audio clip when its row was last built. A
    /// position report that leaves them as they were only moves `sig.clip_position`.
    pub clip_shape: RefCell<Option<(gacast_core::TimelineId, gacast_core::ClipPhase, Option<u64>)>>,
    pub sig: Sig,
    pub forms: RefCell<Forms>,
    pub add_open: Cell<bool>,
    /// The window's size in logical pixels, as the host last reported it.
    pub window: Cell<(f32, f32)>,
    /// Where each open dialog stands, by its title: its top in the dialog layer and the window
    /// size it was measured in. A dialog opens in the middle of the window. Built again while it
    /// is open, it keeps the top it opened at, so a line that appears in it grows it downward and
    /// does not move its title or its buttons.
    pub dialog_tops: RefCell<Vec<DialogTop>>,
    /// Counts the overlay's builds with a dialog in them, for `Regions::dialog_pin`.
    pub overlay_builds: Cell<u64>,
    /// The width of the side panel beside the pane: it grows in a wide window
    /// (`theme::dock_for`).
    pub dock_w: Signal<f32>,
    /// Width of the chat beside a call (`stage::beside_split`), which follows the call's tiles
    /// without a rebuild of the room's pane.
    pub beside_chat: Signal<f32>,
    /// The device dropdown of Audio and calls whose list shows.
    pub device_open: Cell<Option<DevicePick>>,
    /// The home page fills the main pane.
    pub home_open: Cell<bool>,
    pub add_submitted: Cell<bool>,
    pub dm_open: Cell<bool>,
    pub dm_submitted: Cell<bool>,
    /// The Go to dialog shows, with what its field holds and the row Enter opens.
    pub switcher_open: Cell<bool>,
    pub switch_filter: RefCell<String>,
    pub switch_pick: Cell<usize>,
    /// A picture pasted into a composer that waits for Send, and how many pastes there were.
    pub pasting: RefCell<Option<paste::Pasting>>,
    pub paste_serial: Cell<u64>,
    /// The room's and the thread's composer send their next message or file as a spoiler.
    /// Off at the start and after each send.
    pub composer_spoiler: Cell<bool>,
    pub thread_spoiler: Cell<bool>,
    pub room_open: Cell<bool>,
    pub room_form: RefCell<RoomForm>,
    pub room_submitted: Cell<bool>,
    pub composer_serial: Cell<u64>,
    /// What the filter field of the room list holds.
    pub room_filter: RefCell<String>,
    /// The filter and the open groups of the library list of Licenses.
    pub licenses_view: RefCell<settings_nav::LicensesKey>,
    /// What the filter field of the member list holds.
    pub member_filter: RefCell<String>,
    /// Bumped by a clear of the member filter, so its field is built again empty.
    pub member_filter_serial: Cell<u64>,
    /// Bumped to empty the filter field.
    pub room_filter_serial: Cell<u64>,
    /// The list the filter was typed in. Another list starts with no filter.
    pub room_filter_list: RefCell<Option<ListKey>>,
    /// Bumped to rebuild the search fields of Explore.
    pub explore_serial: Cell<u64>,
    /// The selected room once it has shown up in the room list. A room that
    /// was just created is not listed yet, which is not the same as left.
    pub room_listed: RefCell<Option<RoomId>>,
    /// The session whose Sign out dialog is open.
    pub sign_out: RefCell<Option<String>>,
    pub sign_out_submitted: Cell<bool>,
    /// The message whose actions show beside it.
    pub message_actions: RefCell<Option<TimelineId>>,
    /// The message whose reaction picker shows.
    pub reaction_picker: RefCell<Option<TimelineId>>,
    /// The spoilers the user revealed, by message and spoiler index.
    pub spoilers_shown: RefCell<std::collections::HashSet<(TimelineId, u16)>>,
    /// The message the Delete question is about.
    pub delete_ask: RefCell<Option<TimelineId>>,
    /// The message whose picture or video the viewer shows bigger.
    pub enlarged: RefCell<Option<TimelineId>>,
    /// What the filter of the Forward dialog holds.
    pub forward_filter: RefCell<String>,
    /// Counts the times the Forward dialog's filter was emptied by its button, so the dialog
    /// is built again with an empty field.
    pub forward_filter_serial: Cell<u64>,
    /// What the user typed into the Send location dialog.
    pub location_form: RefCell<crate::views::LocationForm>,
    /// What the user typed into the room key dialog. Zeroized when it closes or sends.
    pub key_form: RefCell<crate::views::KeyForm>,
    /// The reason typed into the Kick, Ban or Unban dialog.
    pub moderation_reason: RefCell<String>,
    /// The reason typed into the Report dialog.
    pub report_reason: RefCell<String>,
    /// What the user typed for knocking: a knock's reason and a denial's reason.
    pub knock_form: RefCell<crate::views::KnockForm>,
    /// The knock rooms in Explore the user holds an invite to, as their rows last showed.
    pub knock_invites: RefCell<BTreeSet<RoomId>>,
    /// What the field of the Invite dialog holds.
    pub invite_text: RefCell<String>,
    /// What was typed into the Deactivate account dialog and the Email and phone card.
    pub account_forms: account_settings::AccountForms,
    /// What the room settings dialog holds that is not saved.
    pub room_settings_drafts: RefCell<RoomSettingsDrafts>,
    /// The pinned bar lists every pin, not only the newest.
    pub pins_expanded: Cell<bool>,
    /// The pin failure the user dismissed: the bar hides it until the failure is gone.
    pub pins_dismissed: RefCell<Option<Message>>,
    /// The pin the user took off last, in its room, for the bar's Undo: when it left the
    /// list, by the clock, once it has.
    pub pins_unpinned: RefCell<Option<(gacast_core::RoomId, gacast_core::EventId, Option<u64>)>>,
    /// Pictures the rows built since the last frame want loaded.
    pub media_wanted: RefCell<Vec<MediaId>>,
    /// Asks the window for another frame. `mount` points it at the window's redraw signal.
    pub frame_wake: RefCell<Option<Rc<dyn Fn()>>>,
    /// The first loaded message came into view since the last frame: older ones are asked for.
    pub older_wanted: Cell<bool>,
    /// Link previews the rows built since the last frame want loaded, by URL.
    pub previews_wanted: RefCell<Vec<String>>,
    /// Pictures of people and rooms the views built since the last frame want loaded, by
    /// `mxc://` uri.
    pub avatars_wanted: RefCell<Vec<String>>,
    /// The message the composer answers.
    pub composing_reply: RefCell<Option<TimelineId>>,
    /// The message whose row has the tint of the composer's reply or edit, so the row is
    /// built again when the composer lets go of it.
    pub composer_target_shown: RefCell<Option<TimelineId>>,
    /// The own message the composer changes.
    pub composing_edit: RefCell<Option<TimelineId>>,
    /// What the user was typing before an edit took the field over.
    pub edit_stash: RefCell<Option<String>>,
    /// The emoji picker shows above the composer.
    pub emoji_open: Cell<bool>,
    /// The message the picker's next emoji is a reaction to. None while it writes into the
    /// draft.
    pub emoji_for: RefCell<Option<TimelineId>>,
    /// The picker was opened from the thread composer: it shows above that field and its
    /// emoji goes into the thread's draft.
    pub emoji_thread: Cell<bool>,
    /// Where the caret of the thread composer's field was while the picker was closed.
    pub thread_caret: Cell<Option<(usize, usize)>>,
    /// The words in the picker's search field.
    pub emoji_query: RefCell<String>,
    /// The cell of the picker's grid the arrow keys are on.
    pub emoji_cursor: Cell<Option<usize>>,
    /// The group of the picker that shows.
    pub emoji_group: Cell<usize>,
    /// The emoji picked last, newest first. Kept while the app runs.
    pub emoji_recent: RefCell<Vec<String>>,
    /// Where the caret of the composer's field was when the app last looked: the two ends of
    /// its selection, as byte offsets into the draft. A picked emoji goes there.
    pub composer_caret: Cell<Option<(usize, usize)>>,
    /// The word after `@` (false) or `#` (true) at the end of the draft, while the mention
    /// list is open.
    pub mention_query: RefCell<Option<(bool, String)>>,
    /// The row of the mention list the arrow keys are on.
    pub mention_cursor: Cell<usize>,
    /// The pills picked into the draft: their words and what they point at.
    pub mention_pills: RefCell<Vec<(String, gacast_core::MentionTarget)>>,
    /// The composer the mention list was opened from.
    pub mention_field: Cell<MentionField>,
    /// Bumped to build the thread panel's rows again: [`Regions::thread_rows`].
    pub thread_rows_gen: Cell<u64>,
    /// How far down the picker's grid is scrolled.
    pub emoji_scroll: Cell<f32>,
    /// Bumped when the arrow keys move the grid's view, so the grid is built at the new place.
    pub emoji_scroll_serial: Cell<u64>,
    /// The list key of the message row the pointer is on.
    pub message_hover: Cell<Option<u64>>,
    /// The list key of the message whose floating actions the pointer is on. They reach over
    /// the row before, so the pointer on them is outside their own row.
    pub actions_hover: Cell<Option<u64>>,
    /// Alive while the actions that last said the pointer came onto them are built. Built
    /// again, they hear nothing of a pointer that leaves them, so `actions_hover` is stale.
    pub actions_alive: RefCell<std::rc::Weak<()>>,
    /// The list key of the message row the keyboard focus was last in.
    pub message_focus: Cell<Option<u64>>,
    /// Where the keyboard goes in the actions of a message once its row is built again: to
    /// the first entry of the menu that just opened (`true`), or back to More when Escape
    /// closed the menu (`false`).
    pub menu_focus: RefCell<Option<(TimelineId, bool)>>,
    /// The list key of the row last built with its actions shown, so with the kept
    /// reference `menu_focus` builds again.
    pub toolbar_built: Cell<Option<u64>>,
    /// The keyboard moved last, not the pointer: the focused row shows its actions even with
    /// the pointer resting on another row.
    pub keyboard_led: Cell<bool>,
    /// The list key of the message the rows were last built as hovered for.
    pub hover_shown: Cell<Option<u64>>,
    /// The side panel and whether a dialog was open when the keyboard came into a message
    /// row. The keyboard leaving the row for what it opened keeps the row's actions.
    pub message_scene: RefCell<Option<(Option<gacast_core::SidePanel>, bool)>>,
    /// The failed message whose reason shows.
    pub send_details: RefCell<Option<TimelineId>>,
    /// The poll whose End poll asks whether to end it.
    pub poll_end_ask: RefCell<Option<TimelineId>>,
    /// How many messages were unread when the open room was opened, until its messages are
    /// there to count.
    pub unread_pending: Cell<u32>,
    /// The first message that was unread when the open room was opened.
    pub unread_from: RefCell<Option<TimelineId>>,
    /// The fully-read line was placed for this opening, so later messages leave it alone.
    pub marker_resolved: Cell<bool>,
    /// The window has the keyboard focus. Read receipts wait for it.
    pub window_focused: Cell<bool>,
    /// The bottom of the open room's timeline shows.
    pub timeline_at_end: Cell<bool>,
    /// A read receipt is being dispatched, so the dispatch does not start another.
    pub marking: Cell<bool>,
    pub recover_open: Cell<bool>,
    pub recover_submitted: Cell<bool>,
    /// The Enter recovery key dialog turns on the dehydrated device instead of
    /// restoring this session.
    pub recover_dehydrate: Cell<bool>,
    /// The person panel was opened from the member list: its arrow goes back there, and the
    /// Members button keeps its open look.
    pub user_from_members: Cell<bool>,
    /// The lock screen shows the passphrase field although a platform method exists.
    pub lock_pass_open: Cell<bool>,
    /// The call card above the timeline shows only its title line. `None` until the user
    /// folds or opens it: until then a low window folds it.
    pub call_folded: Cell<Option<bool>>,
    /// The room whose call is in theater mode. It counts while that room is open and its
    /// call is the user's.
    pub call_theater: RefCell<Option<RoomId>>,
    /// Theater mode shows the chat under the call.
    pub theater_chat: Cell<bool>,
    /// The tile of the call shown larger than the rest.
    pub call_focus: RefCell<Option<TileId>>,
    /// The focused tile fills the window right of the rail.
    pub call_full: Cell<bool>,
    /// When the clock first saw the call connected, in its milliseconds.
    pub call_since: Cell<Option<u64>>,
    /// The kept control that gets the keyboard after the pane is built again for a new
    /// layout of the call.
    pub call_view_focus: RefCell<Option<String>>,
    /// Counts submits of the lock passphrase form, so the rebuilt form is empty.
    pub lock_serial: Cell<u64>,
    /// Counts submits of the Storage card: a new value empties its fields.
    pub storage_serial: Cell<u64>,
    /// Remove passphrase was clicked once and waits for its confirmation.
    pub storage_confirm_remove: Cell<bool>,
    /// The settings tab shown last. Opens on Account after a restart.
    pub settings_tab: Cell<SettingsTab>,
    /// The app was built with extensions. Without them Settings has no Extensions tab.
    pub extensions_available: Cell<bool>,
    /// The page of the echo setup shows under Audio and calls.
    pub echo_page: Cell<bool>,
    /// The echo profile's details are open on that page.
    pub echo_details: Cell<bool>,
    /// The places visited in the shell (rooms, spaces, Home, Explore, Settings), for Back and
    /// Forward.
    pub nav_history: RefCell<settings_nav::NavHistory>,
    /// True while a Back/Forward/Close step is replaying commands, so it does not push onto
    /// `nav_history`.
    pub navigating: Cell<bool>,
    /// The control of the Back, Forward and breadcrumb bar used since the last update.
    pub nav_used: Cell<Option<NavUsed>>,
    /// One reference per control that keeps the keyboard when its region is rebuilt, by key.
    /// A replaced region hands focus to the control with the same reference.
    pub kept: RefCell<HashMap<String, ComponentRef>>,
    /// Counts the times a link opened a settings tab.
    pub settings_opened: Cell<u32>,
    /// The extension whose panel fills the main pane.
    pub open_panel: RefCell<Option<String>>,
    /// The room picker: extension id and capability.
    pub ext_picker: RefCell<Option<(String, Capability)>>,
    /// What the room picker's filter holds.
    pub ext_picker_filter: RefCell<String>,
    /// A grant waiting for a yes: extension id, capability, room.
    pub ext_confirm: RefCell<Option<(String, Capability, Option<RoomId>)>>,
    pub ext_add_submitted: Cell<bool>,
    pub ext_add_serial: Cell<u64>,
    /// The verification dialog shows our QR code instead of the choice of methods.
    pub qr_shown: Cell<bool>,
    /// Where the pictures of video come from. Set by the app.
    pub pictures: RefCell<Option<Rc<dyn Pictures>>>,
    /// The verification button the user pressed last.
    pub verify_target: RefCell<Option<String>>,
    pub clipboard: RefCell<Box<dyn crate::clipboard::Clipboard>>,
    /// Opens a sign-in address in the system browser. Set by the app.
    pub opener: RefCell<UrlOpener>,
    /// Shows a saved file in the system's file manager, off the UI thread. Set by the app.
    pub folder_opener: RefCell<UrlOpener>,
    /// Restart now was clicked: the app stops and starts this program again.
    pub restart_requested: Cell<bool>,
    /// Milliseconds since the Unix epoch.
    pub clock: RefCell<Box<dyn Fn() -> u64>>,
    /// How far the time zone the window shows times in is ahead of UTC at a timestamp, in
    /// milliseconds. UTC until the app sets the machine's zone.
    pub zone: RefCell<Box<dyn Fn(u64) -> i64>>,
    pub passphrase: RefCell<Option<PassphraseState>>,
    pub passphrase_serial: Cell<u64>,
    pub servers: KeyedList<RoomId, Space>,
    pub rooms: KeyedList<RoomId, RoomSummary>,
    /// Whether the voice rooms and the rooms for chat showed folded when the room rows were
    /// last built. A row keeps its view while its room is the same, so a change of either
    /// builds the rows again.
    pub room_folds: Cell<(bool, bool)>,
    pub timeline: KeyedList<u64, TimelineItem>,
    pub timeline_room: RefCell<Option<RoomId>>,
    pub explore: KeyedList<RoomId, PublicRoom>,
    pub regions: Regions,
    pub secret: SecretFields,
    /// What each room's row showed of its call when the room rows were last refreshed: how
    /// many devices are in it, whether the user is, and why the user cannot join.
    pub call_counts: RefCell<std::collections::BTreeMap<RoomId, CallRow>>,
    /// The minute the direct messages' presence words were last told in.
    pub presence_minute: Cell<u64>,
    /// The call server core last reported, so the field follows core only when it changes.
    pub call_server_seen: RefCell<Option<String>>,
    selected_space: RefCell<Option<RoomId>>,
    selected_room: RefCell<Option<RoomId>>,
}

/// The handle the app keeps. Cheap to clone, not `Send`.
#[derive(Clone)]
pub struct Ui {
    pub(crate) inner: Rc<Inner>,
}

impl Ui {
    /// Wraps `core` (usually `Core::new()`, or a core with restored state).
    pub fn new(core: Core, sink: impl CommandSink + 'static) -> Ui {
        let sig = Sig {
            login_pending: create_signal(false),
            login_error: create_signal(String::new()),
            login_local: create_signal(None),
            link_local: create_signal(None),
            device_left: create_signal(String::new()),
            join_pending: create_signal(false),
            mic_level: create_signal(0),
            call_clock: create_signal(None),
            record_level: create_signal(0),
            mic_speaking: create_signal(false),
            meter_input: create_signal(0),
            meter_voice: create_signal(0),
            meter_output: create_signal(0),
            meter_open: create_signal(true),
            meter_mark: create_signal(None),
            meter_replay: create_signal(None),
            clip_position: create_signal(0),
            last_error: create_signal(String::new()),
            dm_error: create_signal(String::new()),
            dm_text: create_signal(String::new()),
            room_error: create_signal(String::new()),
            room_problem: create_signal((None, String::new())),
            founder_local: create_signal(None),
            dm_unread: create_signal(0),
            space_unread: create_signal(Vec::new()),
            layout: create_signal(Layout::of(LayoutId::System)),
            editor_rev: create_signal(0),
            notices_unread: create_signal(0),
            sync: create_signal(String::new()),
            explore_loaded: create_signal(false),
            rooms_shown: create_signal(0),
            rooms_filtered: create_signal(false),
            members_open: create_signal(false),
            threads_open: create_signal(false),
            browse_open: create_signal(false),
            search_open: create_signal(false),
            explore_pending: create_signal(false),
            explore_error: create_signal(String::new()),
            timeline_len: create_signal(0),
            passphrase_error: create_signal(None),
            dm_pending: create_signal(false),
            room_pending: create_signal(false),
            composer_block: create_signal(String::new()),
            composer_empty: create_signal(true),
            composer_focus: create_signal(false),
            thread_focus: create_signal(false),
            message_ring: create_signal(None),
            power_typed: create_signal(0),
            dialog_local: create_signal(None),
            location_typed: create_signal(0),
            key_strength: create_signal(gacast_core::Strength::Empty),
            key_filled: create_signal(false),
            knock_denying: create_signal(None),
            thread_empty: create_signal(true),
            forward_pick: create_signal(None),
            forward_matches: create_signal(true),
            search_typed: create_signal(false),
            space_chosen: create_signal(0),
            space_row_hover: create_signal(0),
            email_filled: create_signal((false, false)),
            profile_changed: create_signal(false),
            copy_note: create_signal(None),
            signout_pending: create_signal(false),
            signout_error: create_signal(String::new()),
            recover_pending: create_signal(false),
            recover_error: create_signal(String::new()),
            lock_local: create_signal(None),
            storage_local: create_signal(None),
            screen_choice: create_signal(None),
            password_ready: create_signal(false),
            login_ready: create_signal(false),
            signup_name: create_signal(String::new()),
            alias_draft: create_signal(String::new()),
            add_typed: create_signal(false),
            founder_typed: create_signal(false),
            call_server_changed: create_signal(false),
            ext_typed: create_signal(false),
            passphrase_ready: create_signal(false),
            lock_ready: create_signal(false),
            storage_ready: create_signal(false),
            deactivate_filled: create_signal(false),
            server_typed: create_signal(false),
            password_local: create_signal(None),
            password_pending: create_signal(false),
            password_error: create_signal(String::new()),
            profile_name_local: create_signal(None),
        };
        let counter = Cell::new(0u64);
        let initial_place = settings_nav::initial_nav_place(&core.state, SettingsTab::Account);
        let inner = Inner {
            core: RefCell::new(core),
            sink: Box::new(sink),
            language: Cell::new(Language::System),
            system_locale: RefCell::new(None),
            locale: RefCell::new(i18n::resolve(Language::System, None)),
            language_switched: Cell::new(false),
            layout: Cell::new(LayoutId::System),
            size: Cell::new(theme::SizeId::Standard),
            layout_switched: Cell::new(false),
            custom_active: RefCell::new(None),
            customs: RefCell::new(Vec::new()),
            editor: RefCell::new(None),
            layout_note: RefCell::new(LayoutNote::None),
            log_span: Cell::new(logs::LOG_SPAN_DEFAULT),
            log_note: RefCell::new(logs::LogNote::None),
            log_view: RefCell::new(None),
            autostart: RefCell::new(None),
            autostart_error: RefCell::new(None),
            layout_ask: RefCell::new(None),
            slider_pending: RefCell::new(None),
            focus_key: RefCell::new(None),
            preview: RefCell::new(None),
            room_focus: Cell::new(None),
            page_scroll: Cell::new(0.0),
            page_tab: Cell::new(None),
            home_scroll: Cell::new(0.0),
            overview_scroll: Cell::new(0.0),
            overview_of: RefCell::new(String::new()),
            platform_dark: Cell::new(None),
            scroll_restore: Cell::new(0),
            clip_shape: RefCell::new(None),
            sig,
            forms: RefCell::new(Forms::default()),
            add_open: Cell::new(false),
            device_open: Cell::new(None),
            window: Cell::new((0.0, 0.0)),
            dialog_tops: RefCell::new(Vec::new()),
            overlay_builds: Cell::new(0),
            dock_w: create_signal(size::dock()),
            beside_chat: create_signal(size::chat_side()),
            home_open: Cell::new(false),
            add_submitted: Cell::new(false),
            dm_open: Cell::new(false),
            dm_submitted: Cell::new(false),
            switcher_open: Cell::new(false),
            pasting: RefCell::new(None),
            paste_serial: Cell::new(0),
            composer_spoiler: Cell::new(false),
            thread_spoiler: Cell::new(false),
            switch_filter: RefCell::new(String::new()),
            switch_pick: Cell::new(0),
            room_open: Cell::new(false),
            room_form: RefCell::new(RoomForm::default()),
            room_submitted: Cell::new(false),
            composer_serial: Cell::new(0),
            room_filter: RefCell::new(String::new()),
            licenses_view: RefCell::default(),
            member_filter: RefCell::new(String::new()),
            member_filter_serial: Cell::new(0),
            room_filter_serial: Cell::new(0),
            room_filter_list: RefCell::new(None),
            explore_serial: Cell::new(0),
            room_listed: RefCell::new(None),
            sign_out: RefCell::new(None),
            sign_out_submitted: Cell::new(false),
            message_actions: RefCell::new(None),
            reaction_picker: RefCell::new(None),
            spoilers_shown: RefCell::new(std::collections::HashSet::new()),
            delete_ask: RefCell::new(None),
            enlarged: RefCell::new(None),
            forward_filter: RefCell::new(String::new()),
            forward_filter_serial: Cell::new(0),
            location_form: RefCell::default(),
            key_form: RefCell::default(),
            moderation_reason: RefCell::default(),
            report_reason: RefCell::default(),
            knock_form: RefCell::default(),
            knock_invites: RefCell::default(),
            invite_text: RefCell::new(String::new()),
            account_forms: account_settings::AccountForms::default(),
            room_settings_drafts: RefCell::new(RoomSettingsDrafts::default()),
            pins_expanded: Cell::new(false),
            pins_dismissed: RefCell::new(None),
            pins_unpinned: RefCell::new(None),
            media_wanted: RefCell::new(Vec::new()),
            frame_wake: RefCell::new(None),
            older_wanted: Cell::new(false),
            avatars_wanted: RefCell::new(Vec::new()),
            previews_wanted: RefCell::new(Vec::new()),
            composing_reply: RefCell::new(None),
            composer_target_shown: RefCell::new(None),
            composing_edit: RefCell::new(None),
            edit_stash: RefCell::new(None),
            emoji_open: Cell::new(false),
            emoji_for: RefCell::new(None),
            emoji_thread: Cell::new(false),
            thread_caret: Cell::new(None),
            emoji_query: RefCell::new(String::new()),
            emoji_cursor: Cell::new(None),
            emoji_group: Cell::new(0),
            emoji_recent: RefCell::new(Vec::new()),
            composer_caret: Cell::new(None),
            mention_query: RefCell::new(None),
            mention_cursor: Cell::new(0),
            mention_pills: RefCell::new(Vec::new()),
            mention_field: Cell::new(MentionField::Room),
            thread_rows_gen: Cell::new(0),
            emoji_scroll: Cell::new(0.0),
            emoji_scroll_serial: Cell::new(0),
            message_hover: Cell::new(None),
            actions_hover: Cell::new(None),
            actions_alive: RefCell::new(std::rc::Weak::new()),
            message_focus: Cell::new(None),
            menu_focus: RefCell::new(None),
            toolbar_built: Cell::new(None),
            keyboard_led: Cell::new(false),
            hover_shown: Cell::new(None),
            message_scene: RefCell::new(None),
            send_details: RefCell::new(None),
            poll_end_ask: RefCell::new(None),
            unread_pending: Cell::new(0),
            unread_from: RefCell::new(None),
            marker_resolved: Cell::new(false),
            window_focused: Cell::new(true),
            timeline_at_end: Cell::new(true),
            marking: Cell::new(false),
            recover_open: Cell::new(false),
            recover_submitted: Cell::new(false),
            recover_dehydrate: Cell::new(false),
            user_from_members: Cell::new(false),
            lock_pass_open: Cell::new(false),
            call_folded: Cell::new(None),
            call_theater: RefCell::new(None),
            theater_chat: Cell::new(true),
            call_focus: RefCell::new(None),
            call_full: Cell::new(false),
            call_since: Cell::new(None),
            call_view_focus: RefCell::new(None),
            lock_serial: Cell::new(0),
            storage_serial: Cell::new(0),
            storage_confirm_remove: Cell::new(false),
            settings_tab: Cell::new(SettingsTab::Account),
            extensions_available: Cell::new(true),
            echo_page: Cell::new(false),
            echo_details: Cell::new(false),
            nav_history: RefCell::new(settings_nav::NavHistory::new(initial_place)),
            navigating: Cell::new(false),
            nav_used: Cell::new(None),
            kept: RefCell::new(HashMap::new()),
            settings_opened: Cell::new(0),
            open_panel: RefCell::new(None),
            ext_picker: RefCell::new(None),
            ext_picker_filter: RefCell::new(String::new()),
            ext_confirm: RefCell::new(None),
            ext_add_submitted: Cell::new(false),
            ext_add_serial: Cell::new(0),
            qr_shown: Cell::new(false),
            pictures: RefCell::new(None),
            verify_target: RefCell::new(None),
            clipboard: RefCell::new(Box::new(crate::clipboard::SystemClipboard::default())),
            opener: RefCell::new(Box::new(|_| {})),
            folder_opener: RefCell::new(Box::new(|_| {})),
            restart_requested: Cell::new(false),
            clock: RefCell::new(Box::new(system_millis)),
            zone: RefCell::new(Box::new(|_| 0)),
            passphrase: RefCell::new(None),
            passphrase_serial: Cell::new(0),
            servers: KeyedList::new(size::row_estimate(), |_, s: &Space| s.id.clone()),
            rooms: KeyedList::new(size::row_estimate(), |_, r: &RoomSummary| r.id.clone()),
            room_folds: Cell::new((false, false)),
            timeline: KeyedList::new(size::row_estimate(), move |prev, _| match prev {
                Some(key) => *key,
                None => {
                    counter.set(counter.get() + 1);
                    counter.get()
                }
            }),
            timeline_room: RefCell::new(None),
            explore: KeyedList::new(size::row_estimate(), |_, r: &PublicRoom| r.id.clone()),
            secret: SecretFields::default(),
            regions: Regions {
                root: Region::new(),
                head: Region::new(),
                tail: Region::new(),
                rail: Region::new(),
                list: Region::new(),
                main: Region::new(),
                header: Region::new(),
                composer: Region::new(),
                emoji_grid: Region::new(),
                send: Region::new(),
                composer_tools: Region::new(),
                typing: Region::new(),
                mentions: Region::new(),
                overlay: Region::new(),
                dialog_pin: Region::new(),
                dock: Region::new(),
                settings_tabs: Region::new(),
                settings_page: Region::new(),
                settings_nav: Region::new(),
                layout_preview: Region::new(),
                list_banner: Region::new(),
                filter_field: Region::new(),
                filter_clear: Region::new(),
                member_rows: Region::new(),
                member_filter_field: Region::new(),
                member_filter_clear: Region::new(),
                forward_rows: Region::new(),
                log_rows: Region::new(),
                invite_rows: Region::new(),
                dm_people: Region::new(),
                switch_rows: Region::new(),
                space_rows: Region::new(),
                ext_rows: Region::new(),
                pinned_bar: Region::new(),
                tombstone_bar: Region::new(),
                timeline_empty: Region::new(),
                thread_rows: Region::new(),
                thread_mentions: Region::new(),
                thread_send: Region::new(),
                explore_search: Region::new(),
                explore_loading: Region::new(),
                room_banner: Region::new(),
                profile_card: Region::new(),
                profile_sessions: Region::new(),
                profile_recovery: Region::new(),
                profile_link: Region::new(),
                profile_lock: Region::new(),
                settings_update: Region::new(),
                profile_storage: Region::new(),
                profile_password: Region::new(),
                profile_export: Region::new(),
                profile_identity: Region::new(),
                profile_ignored: Region::new(),
                profile_threepids: Region::new(),
                lock_call: Region::new(),
                profile_extensions: Region::new(),
                profile_licenses: Region::new(),
                profile_audio: Region::new(),
                echo_setup: Region::new(),
                profile_notifications: Region::new(),
                call_bar: Region::new(),
                call_panel: Region::new(),
            },
            call_counts: RefCell::new(std::collections::BTreeMap::new()),
            presence_minute: Cell::new(0),
            call_server_seen: RefCell::new(None),
            selected_space: RefCell::new(None),
            selected_room: RefCell::new(None),
        };
        let ui = Ui {
            inner: Rc::new(inner),
        };
        ui.reload_all();
        // A core that already has a call server shows it in the field from the start.
        let server = ui.with_state(|s| s.call_server.clone());
        ui.inner.forms.borrow_mut().call_server = server.clone().unwrap_or_default();
        *ui.inner.call_server_seen.borrow_mut() = server;
        ui
    }

    /// Sets the language before the first frame, or in a test. `system` is the operating
    /// system's language as it writes it (`de_DE.UTF-8`), which only `Language::System` reads.
    /// Nothing is stored. The regions that are built rebuild on the next [`Ui::updates`].
    pub fn set_language(&self, language: Language, system: Option<&str>) {
        let inner = &self.inner;
        inner.language.set(language);
        *inner.system_locale.borrow_mut() = system.map(str::to_owned);
        let locale = i18n::resolve(language, system);
        if *inner.locale.borrow() != locale {
            *inner.locale.borrow_mut() = locale;
            // The root builds every region of the window. The overlay is the only one beside it.
            inner.regions.root.mark_stale();
            inner.regions.overlay.mark_stale();
            inner.scroll_restore.set(1);
            // Texts the signals hold were said in the old language.
            self.reload_scalars();
        }
    }

    /// Sets the layout before the first frame, or in a test. Nothing is stored. The regions that
    /// are built rebuild on the next [`Ui::updates`], and a mounted app follows the colors.
    ///
    /// `Compact` and `Large` are the light colors at that size, as they were stored before the
    /// size was a choice of its own. Any other id sets the colors and keeps the size.
    pub fn set_layout(&self, id: LayoutId) {
        let (colors, size) = id.split();
        self.inner.layout.set(colors);
        if !id.is_colors() {
            self.inner.size.set(size);
        }
        *self.inner.custom_active.borrow_mut() = None;
        self.apply_layout();
    }

    /// Records whether the platform shows a dark window. The Follow the system radio names it.
    /// A window that follows the system rebuilds for the new colors anyway; with another
    /// layout in use only the Appearance list changes, so the window is rebuilt for it.
    ///
    /// The first report comes while the app mounts, with the window already built, and changes
    /// nothing a view has shown yet, except the wizard's Appearance step, which draws its
    /// previews from it. Only that step is rebuilt, and only when the platform is dark.
    fn platform_scheme(&self, dark: bool) {
        let inner = &self.inner;
        let before = inner.platform_dark.replace(Some(dark));
        if before == Some(dark) {
            return;
        }
        if before.is_none() {
            let wizard_appearance = matches!(
                &*inner.regions.root.key.borrow(),
                Some(RootKey::Setup {
                    step: gacast_core::SetupStep::Appearance,
                    ..
                })
            );
            if dark && wizard_appearance {
                inner.regions.root.mark_stale();
            }
            return;
        }
        if self.layout_choice() != LayoutChoice::Builtin(LayoutId::System) {
            inner.regions.root.mark_stale();
            inner.scroll_restore.set(1);
        }
    }

    /// Shows the layout [`Ui::layout`] says now. A change rebuilds the window on the next
    /// [`Ui::updates`] and keeps scroll.
    pub(crate) fn apply_layout(&self) {
        let inner = &self.inner;
        let layout = self.layout();
        if inner.sig.layout.get() != layout {
            inner.regions.root.mark_stale();
            inner.regions.overlay.mark_stale();
            inner.scroll_restore.set(1);
            inner.sig.layout.set(layout);
        }
        theme::install(layout);
    }

    /// The Appearance radio list: switches the layout now and sends `SetLayout`, which the app
    /// stores. The window rebuilds on the next [`Ui::updates`], and focus and scroll stay.
    pub fn choose_layout(&self, id: LayoutId) {
        if self.layout_choice() == LayoutChoice::Builtin(id) {
            return;
        }
        self.set_layout(id);
        self.inner.layout_switched.set(true);
        self.dispatch(Command::SetLayout(self.layout_code()));
    }

    /// The Size radio list: switches the size now and keeps the colors, and sends `SetLayout`
    /// with both, which the app stores.
    pub fn choose_size(&self, size: theme::SizeId) {
        if self.size() == size {
            return;
        }
        self.inner.size.set(size);
        self.apply_layout();
        self.inner.layout_switched.set(true);
        // The radio of the size just chosen keeps the keyboard, not the one of the colors.
        *self.inner.focus_key.borrow_mut() = Some(views::size_focus(self, size));
        self.dispatch(Command::SetLayout(self.layout_code()));
    }

    /// The size the user chose for the built-in colors.
    #[must_use]
    pub fn size(&self) -> theme::SizeId {
        self.inner.size.get()
    }

    /// What the app stores under `ui.layout`: the colors, and the size when it is not the
    /// standard one.
    pub(crate) fn layout_code(&self) -> String {
        theme::layout_code(&self.layout_choice().code(), self.size())
    }

    /// The built-in layout the user chose, or the one a custom layout was copied from.
    #[must_use]
    pub fn layout_id(&self) -> LayoutId {
        match self.custom_layout_now() {
            Some(custom) => custom.layout.id,
            None => self.inner.layout.get(),
        }
    }

    /// The layout the window shows. While the editor is open on the layout in use, this is the
    /// draft.
    #[must_use]
    pub fn layout(&self) -> Layout {
        if let Some(editor) = self.inner.editor.borrow().as_ref()
            && self.inner.custom_active.borrow().as_deref() == Some(editor.id.as_str())
        {
            return editor.draft.layout;
        }
        match self.custom_layout_now() {
            Some(custom) => custom.layout,
            None => Layout::of(self.inner.layout.get()).sized(self.size()),
        }
    }

    /// A settings page is about to be built for `tab`. The scroll position belongs to one tab:
    /// another tab starts at the top.
    pub(crate) fn start_settings_page(&self, tab: SettingsTab) {
        let page = Some((tab, self.echo_page()));
        if self.inner.page_tab.replace(page) != page {
            self.inner.page_scroll.set(Self::TOP);
        }
    }

    /// The scroll offset of a page at its top.
    const TOP: f32 = 0.0;

    /// Where a page whose scroll area is `tracked` starts: where it was scrolled to when the
    /// window is rebuilt for a language switch, at the top otherwise.
    pub(crate) fn scroll_start(&self, tracked: &Cell<f32>) -> f32 {
        if self.inner.scroll_restore.get() == 0 {
            0.0
        } else {
            tracked.get()
        }
    }

    /// The Language radio list: switches the language now and sends `SetLanguage`, which the
    /// app stores. The window rebuilds on the next [`Ui::updates`].
    pub fn choose_language(&self, language: Language) {
        if language == self.language() {
            return;
        }
        let system = self.inner.system_locale.borrow().clone();
        self.set_language(language, system.as_deref());
        // The choice can resolve to the language in use and still change what the list shows.
        self.inner.regions.root.mark_stale();
        // The rebuild keeps the scroll position, also when the locale did not change.
        self.inner.scroll_restore.set(1);
        self.inner.language_switched.set(true);
        self.dispatch(Command::SetLanguage(language.code().to_owned()));
    }

    /// The language the user chose.
    #[must_use]
    pub fn language(&self) -> Language {
        self.inner.language.get()
    }

    /// The language the window is in: the choice, resolved against the system's.
    #[must_use]
    pub fn locale(&self) -> Locale {
        self.inner.locale.borrow().clone()
    }

    /// The message `id` in the language of the window.
    #[must_use]
    pub fn t(&self, id: &str) -> String {
        i18n::text(&self.inner.locale.borrow(), id)
    }

    /// The message `id` with its `{name}` placeholders filled.
    #[must_use]
    pub fn f(&self, id: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
        i18n::format(&self.inner.locale.borrow(), id, args)
    }

    /// `timestamp_ms` moved by the offset of the window's time zone, so the UTC arithmetic of
    /// [`crate::format`] reads the wall clock there.
    #[must_use]
    pub(crate) fn wall_ms(&self, timestamp_ms: u64) -> u64 {
        let offset = (self.inner.zone.borrow())(timestamp_ms);
        timestamp_ms.saturating_add_signed(offset)
    }

    /// Sets the time zone times and dates are shown in, as its offset from UTC in
    /// milliseconds at a given timestamp. The app passes the machine's zone; tests and stills
    /// keep UTC.
    pub fn set_zone(&self, offset_ms: impl Fn(u64) -> i64 + 'static) {
        *self.inner.zone.borrow_mut() = Box::new(offset_ms);
    }

    /// Whether `item` is a room change the app has no words for ("Alice changed the room")
    /// while Show other room changes is off: the timeline leaves it out.
    #[must_use]
    pub fn hidden_notice(&self, item: &TimelineItem) -> bool {
        matches!(&item.body, gacast_core::TimelineBody::Notice(words) if words.id() == "timeline.notice.room")
            && !self.with_state(|s| s.room_changes)
    }

    /// Whether two Matrix timestamps fall on the same day in the window's time zone.
    #[must_use]
    pub fn same_day(&self, a_ms: u64, b_ms: u64) -> bool {
        crate::format::same_day(self.wall_ms(a_ms), self.wall_ms(b_ms))
    }

    /// A time of day in the language of the window and its time zone.
    #[must_use]
    pub fn clock(&self, timestamp_ms: u64) -> String {
        crate::format::clock(self.wall_ms(timestamp_ms))
    }

    /// A date and time in words, in the language of the window and its time zone, as the
    /// timeline's day lines have the date: "28 May 2026, 14:05", in German "28. Mai 2026,
    /// 14:05".
    #[must_use]
    pub fn date_time(&self, timestamp_ms: u64) -> String {
        let (year, month, day) = crate::format::day_parts(self.wall_ms(timestamp_ms));
        let month = self.t(&format!("date.month.{month}"));
        self.f(
            "date.day_time",
            &[
                ("day", &day),
                ("month", &month),
                ("year", &year),
                ("time", &self.clock(timestamp_ms)),
            ],
        )
    }

    /// The day of a Matrix timestamp in words, in the language of the window and its time
    /// zone: "Thursday, 28 May 2026".
    #[must_use]
    pub fn day_line(&self, timestamp_ms: u64) -> String {
        let wall = self.wall_ms(timestamp_ms);
        let (year, month, day) = crate::format::day_parts(wall);
        let weekday = self.t(&format!("date.weekday.{}", crate::format::weekday(wall)));
        let month = self.t(&format!("date.month.{month}"));
        self.f(
            "timeline.day",
            &[
                ("weekday", &weekday),
                ("day", &day),
                ("month", &month),
                ("year", &year),
            ],
        )
    }

    /// A number with one decimal in the language of the window: `3.9`, or in German `3,9`.
    #[must_use]
    pub fn decimal(&self, value: f32) -> String {
        let style = crate::format::DateStyle::of(&self.inner.locale.borrow());
        crate::format::one_decimal(value, style)
    }

    /// A number with the digits it needs, in the language of the window: `1.25`, or in German
    /// `1,25`.
    #[must_use]
    pub fn number(&self, value: f32) -> String {
        let style = crate::format::DateStyle::of(&self.inner.locale.borrow());
        crate::format::number(value, style)
    }

    /// A typed message of core, the adapters or the app, in the language of the window.
    #[must_use]
    pub fn m(&self, message: &Message) -> String {
        i18n::render(&self.inner.locale.borrow(), message)
    }

    /// `message` as a sentence of its own: with a full stop when it has no closing mark. A
    /// reason that stands on its line reads as a sentence, not as a fragment cut off.
    #[must_use]
    pub fn why(&self, message: &Message) -> String {
        crate::views::common::full_stop(&self.m(message))
    }

    /// The plural message `id`: `id.one` for a count of 1, `id.other` otherwise. `{count}` is
    /// filled in beside `args`.
    #[must_use]
    pub fn n(&self, id: &str, count: u64, args: &[(&str, &dyn std::fmt::Display)]) -> String {
        i18n::plural(&self.inner.locale.borrow(), id, count, args)
    }

    /// The label of an idle choice, as `gacast_core::idle_message` names it, in the language of
    /// the window.
    pub(crate) fn idle_label(&self, minutes: u32) -> String {
        self.m(&gacast_core::idle_message(minutes))
    }

    /// The sync state in the language of the window.
    pub(crate) fn sync_text(&self, state: &SyncState) -> String {
        match state {
            SyncState::Idle => self.t("sync.idle"),
            SyncState::Syncing => self.t("sync.syncing"),
            SyncState::Error(message) => self.f("sync.error", &[("message", &self.m(message))]),
        }
    }

    /// A server's refusal as its plain words and, apart, what the server said in its own.
    /// `None` for a message that is no server error with a Matrix code.
    pub(crate) fn refusal_parts(&self, message: &Message) -> Option<(String, Option<String>)> {
        i18n::server_error_parts(&self.inner.locale.borrow(), message)
    }

    /// The text of an optional message, empty for none.
    pub(crate) fn said(&self, message: Option<&Message>) -> String {
        message.map(|m| self.m(m)).unwrap_or_default()
    }

    /// How long a device code is still good, in words. Whole minutes round down, so the text
    /// never promises more time than is left.
    pub(crate) fn expires_in(&self, left_ms: u64) -> String {
        match left_ms / 60_000 {
            _ if left_ms == 0 => self.t("login.code_expired"),
            0 => self.t("login.code_soon"),
            n => self.n("login.code_minutes", n, &[]),
        }
    }

    /// The name of a settings tab in the language of the window.
    #[must_use]
    pub fn tab_label(&self, tab: SettingsTab) -> String {
        self.t(&format!("settings.tab.{}", tab.key()))
    }

    /// Mounts the UI into an app that follows the OS light or dark setting.
    pub fn mount(&self, width: u32, height: u32, scale: f32) -> App {
        self.set_window_size(width as f32, height as f32);
        theme::install(self.layout());
        let ui = self.clone();
        let mut app = App::mount_themed_with_size_scaled(
            self.layout().colors,
            move || ui.root_view(),
            width,
            height,
            scale,
        );
        // A layout switch changes the colors of the running window at once. Light, Dark and
        // the follow-the-system pair keep following the platform's own switch.
        let layout = self.inner.sig.layout;
        app.bind_theme_mode(move || layout.get().colors);
        // A row built in a frame asks for its picture, preview or avatar with the next
        // `updates`. The window sleeps between events, so the row wakes it for that frame.
        let redraw = app.redraw_signal();
        self.set_frame_wake(move || redraw.request_redraw());
        // Under this the room pane was cut at the window's edge.
        let (min_w, min_h) = crate::theme::window_min();
        app.set_min_window_size(min_w, min_h);
        // The Follow the system radio names what the platform shows, also while a fixed layout
        // is in use, and keeps up when the platform switches.
        let ui = self.clone();
        app.on_color_scheme(move |scheme| ui.platform_scheme(scheme == ColorScheme::Dark));
        // Read receipts follow the window's focus, whichever widget has the keyboard.
        let ui = self.clone();
        app.on_window_focus(move |focused| ui.set_window_focused(focused));
        // Enter sends and Shift+Enter falls through to the text area, which
        // inserts a newline. Only the raw key event carries the shift state.
        let ui = self.clone();
        app.register_focused_input_handler(
            Role::MultilineTextInput,
            // No name: the composer's name is its placeholder, which follows
            // the language. The read-only recovery key field is the only other
            // multiline input, so the handler steps aside while it is shown.
            None,
            move |event| match event {
                FocusedInputEvent::Key(key)
                    if ui.with_state(|s| s.trust.recovery_key.is_none()) =>
                {
                    // The thread composer is multiline too: Enter sends where the keyboard is.
                    let sig = ui.inner.sig;
                    let thread = sig.thread_focus.peek(|v| *v)
                        && !sig.composer_focus.peek(|v| *v)
                        && ui.open_thread_target().is_some();
                    let field = if thread {
                        MentionField::Thread
                    } else {
                        MentionField::Room
                    };
                    // The mention list takes the arrows, Enter and Tab while it shows.
                    if ui.mention_key_pressed(field, &key) {
                        return FocusedInputResult::Handled;
                    }
                    // Ctrl+V (Cmd+V) with a picture and no text on the clipboard asks to send it.
                    let m = &key.modifiers;
                    if (m.control || m.super_key)
                        && !m.alt
                        && !m.shift
                        && matches!(&key.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("v"))
                        && key.state == RawInputState::Pressed
                        && !key.repeat
                        && ui.paste_picture(thread)
                    {
                        return FocusedInputResult::Handled;
                    }
                    // Up in the empty room composer changes the newest own message.
                    if !thread
                        && is_plain(&key, NamedKey::ArrowUp)
                        && key.state == RawInputState::Pressed
                        && ui.edit_last_own()
                    {
                        return FocusedInputResult::Handled;
                    }
                    if !is_plain_enter(&key) {
                        return FocusedInputResult::Ignored;
                    }
                    if key.state == RawInputState::Pressed && !key.repeat {
                        if thread {
                            ui.send_thread_reply();
                        } else {
                            ui.send_composer();
                        }
                    }
                    FocusedInputResult::Handled
                }
                // Ctrl+Shift+V: the window hands over the clipboard's picture itself.
                FocusedInputEvent::Clipboard(FocusedClipboardEvent::PasteImage(image)) => {
                    let sig = ui.inner.sig;
                    let thread = sig.thread_focus.peek(|v| *v)
                        && !sig.composer_focus.peek(|v| *v)
                        && ui.open_thread_target().is_some();
                    let picture = crate::clipboard::ClipboardPicture {
                        width: u32::try_from(image.width).unwrap_or_default(),
                        height: u32::try_from(image.height).unwrap_or_default(),
                        rgba: image.rgba,
                    };
                    if ui.offer_picture(picture, thread) {
                        FocusedInputResult::Handled
                    } else {
                        FocusedInputResult::Ignored
                    }
                }
                _ => FocusedInputResult::Ignored,
            },
        );
        // Escape closes a wizard that was opened again from Settings. The first-run wizard has
        // no way out, so Escape does nothing there. Open dialogs take Escape first.
        let ui = self.clone();
        app.register_escape_handler(move || {
            // The composer first: the emoji picker closes, then a reply or an edit ends.
            if ui.close_mention() || ui.close_emoji() || ui.cancel_composing() {
                return true;
            }
            // The actions or the quick reactions of a message, opened with the keyboard. The
            // keyboard goes back to More, as it does when a menu closes.
            let open = ui.inner.message_actions.borrow().clone();
            if ui.close_message_actions() {
                if let Some(id) = open {
                    *ui.inner.menu_focus.borrow_mut() = Some((id, false));
                }
                return true;
            }
            // A filtered room list first: Escape shows every room again.
            if ui.clear_room_filter() {
                return true;
            }
            // A tile that fills the window, then theater mode, give the window back.
            if ui.escape_call_view() {
                return true;
            }
            // Settings: Escape goes back to what showed before, like the Close button.
            if ui.with_state(|s| s.setup.is_none()) && ui.escape_settings() {
                return true;
            }
            let again = ui.with_state(|s| s.setup.is_some_and(|w| w.again));
            if again {
                // A sign-in on its way keeps the wizard where it is, like its buttons.
                if crate::views::setup::signing_in(&ui) {
                    return true;
                }
                // An added account's sign-in page inside the wizard is backed out of first, so
                // Settings shows and not the page.
                if ui.with_state(|s| s.active_account.is_some() && s.auth != AuthState::Ready) {
                    crate::views::setup::leave_add_account(&ui);
                }
                ui.dispatch(Command::CloseSetup);
            }
            again
        });
        // In the emoji picker the keyboard stays in the search field: the arrows move over
        // the grid and Enter takes a cell. No name: the field's name follows the language.
        let ui = self.clone();
        app.register_focused_key_handler(Role::TextInput, None, move |key| ui.emoji_key(&key));
        // The Go to dialog's field leaves Up and Down to its rows.
        let ui = self.clone();
        app.register_focused_key_handler(Role::TextInput, None, move |key| ui.switch_key(&key));
        // The thread composer's mention list takes the arrows, Enter and Tab while it shows,
        // as the room composer's does.
        let ui = self.clone();
        app.register_focused_key_handler(Role::TextInput, None, move |key| {
            ui.thread_mention_key(&key)
        });
        // The mouse's back and forward buttons, the keyboard's browser keys, and Ctrl/Cmd+[ / ]
        // step through the places opened across chats, rooms, spaces, Home, Explore and Settings.
        let ui = self.clone();
        app.register_navigation_handler(move |navigation| ui.navigate(navigation));
        let ui = self.clone();
        app.register_shortcut_if(schnellui::Shortcut::command('['), move || {
            ui.navigate(schnellui::Navigation::Back)
        });
        let ui = self.clone();
        app.register_shortcut_if(schnellui::Shortcut::command(']'), move || {
            ui.navigate(schnellui::Navigation::Forward)
        });
        // Ctrl+L (Cmd+L on macOS) locks at once. Nothing happens while the lock is off.
        let ui = self.clone();
        app.register_shortcut(schnellui::Shortcut::command('l'), move || {
            ui.dispatch(Command::Lock);
        });
        // Alt+Up and Alt+Down open the room before or after the open one in the list; with
        // Shift, the next room with something new, in any list.
        for (key, forward) in [
            (schnellui::ShortcutKey::Up, false),
            (schnellui::ShortcutKey::Down, true),
        ] {
            for news in [false, true] {
                let ui = self.clone();
                app.register_shortcut_if(
                    schnellui::Shortcut::key(key, false, news, true),
                    move || ui.step_room(forward, news),
                );
            }
        }
        // Ctrl+K (Cmd+K) opens Go to, which finds any room or direct message by name.
        let ui = self.clone();
        app.register_shortcut_if(schnellui::Shortcut::command('k'), move || {
            ui.toggle_switcher()
        });
        // Ctrl+F (Cmd+F) searches the open room.
        let ui = self.clone();
        app.register_shortcut_if(schnellui::Shortcut::command('f'), move || {
            ui.open_room_search()
        });
        // Ctrl+Shift+M (Cmd+Shift+M) turns the call's microphone off and on from anywhere.
        let ui = self.clone();
        app.register_shortcut_if(
            schnellui::Shortcut::new('m', true, true, false),
            move || ui.toggle_call_mute(),
        );
        // Ctrl+Z and Ctrl+Shift+Z step through the layout editor's history while it is open.
        let ui = self.clone();
        app.register_shortcut_if(
            schnellui::Shortcut::new('z', true, false, false),
            move || {
                // Away from the Edit layout page the chord goes to the focused text field's own undo.
                let open = ui.editor_page_showing();
                if open {
                    ui.editor_undo();
                }
                open
            },
        );
        let ui = self.clone();
        app.register_shortcut_if(
            schnellui::Shortcut::new('z', true, true, false),
            move || {
                let open = ui.editor_page_showing();
                if open {
                    ui.editor_redo();
                }
                open
            },
        );
        // The first sign-in page asks for one thing: the keyboard starts in its field, with
        // no ring until a key is pressed, as a field a dialog focuses on opening.
        // An open room's composer takes it the same way.
        match self.root_key() {
            RootKey::Server { pending: false, .. } => {
                app.focus_ref_without_ring(self.kept_ref(views::LOGIN_FOCUS_SERVER));
            }
            RootKey::Shell if matches!(self.main_slot().key, MainKey::Room(..)) => {
                app.focus_ref_without_ring(self.kept_ref(COMPOSER_INPUT));
            }
            _ => {}
        }
        app
    }

    /// The root view. [`Ui::mount`] calls this again when the theme changes.
    pub fn root_view(&self) -> impl View + use<> {
        let ui = self.clone();
        let root_key = self.root_key();
        let reference = self.inner.regions.root.begin(root_key.clone());
        let overlay_key = self.overlay_key();
        let overlay_ref = self.inner.regions.overlay.begin(overlay_key.clone());
        let overlay_ui = self.clone();
        let root = views::root(&ui, &root_key);
        // This build is the rebuild a layout or language switch asked for (the theme binding
        // got to it before `Ui::updates`). Left set, the next page would restore the old
        // scroll offsets and take the focus of the switch.
        if self.inner.scroll_restore.get() == 1 {
            self.inner.scroll_restore.set(0);
            self.inner.layout_switched.set(false);
            self.inner.language_switched.set(false);
            self.inner.focus_key.borrow_mut().take();
        }
        Stack::new()
            .fill()
            .child(AnyViewRef::new(reference, root))
            .child(AnyViewRef::new(
                overlay_ref,
                views::overlay(&overlay_ui, &overlay_key),
            ))
    }

    /// Reads the current state.
    pub fn with_state<R>(&self, f: impl FnOnce(&AppState) -> R) -> R {
        f(&self.inner.core.borrow().state)
    }

    /// Runs a user command: `Core::dispatch`, refresh the mirrors, then the sink.
    pub fn dispatch(&self, command: Command) {
        let answered = match &command {
            Command::AcceptInvite { room } | Command::DeclineInvite { room } => Some(room.clone()),
            _ => None,
        };
        if matches!(command, Command::CloseSidePanel) {
            self.inner.qr_shown.set(false);
        }
        // Core joins and leaves at once, without a change: the rows' call controls follow.
        let call_command = matches!(command, Command::JoinCall { .. } | Command::LeaveCall);
        // Core turns verification with other people on or off without a change either: the
        // messages' "sender is not verified" follows.
        let peer_verification_command = matches!(command, Command::SetPeerVerification(_));
        // The room changes the app has no words for come and go in the timeline.
        let room_changes_command = matches!(command, Command::SetRoomChanges(_));
        let target = match &command {
            Command::RequestSelfVerification => Some(verify_target_self()),
            Command::RequestDeviceVerification { device } => Some(verify_target_device(device)),
            Command::RequestUserVerification { user } => Some(verify_target_user(user)),
            _ => None,
        };
        let switching_account = matches!(
            &command,
            Command::SwitchAccount(id)
                if self.with_state(|s| s.active_account.as_ref() != Some(id))
        ) || matches!(command, Command::SignOut);
        let nav_command = matches!(
            command,
            Command::SelectSpace(_)
                | Command::SelectDms
                | Command::SelectHomeserver
                | Command::SelectRoom(_)
                | Command::OpenExplore
                | Command::BrowseSpace { .. }
                | Command::OpenProfile
        ) || (matches!(command, Command::SwitchAccount(_))
            && !switching_account
            && self.inner.home_open.get());
        if matches!(
            command,
            Command::SelectSpace(_)
                | Command::SelectDms
                | Command::SelectHomeserver
                | Command::SelectRoom(_)
                | Command::OpenExplore
                | Command::BrowseSpace { .. }
                | Command::OpenProfile
                | Command::SwitchAccount(_)
                | Command::AddAccount
                | Command::SignOut
        ) {
            // Leaving Settings for elsewhere, or entering Settings afresh from outside, starts
            // on the tab rather than on a sub-page like Echo setup.
            let stays_in_settings = matches!(command, Command::OpenProfile)
                && !self.extension_panel_is_open()
                && !self.inner.home_open.get()
                && self.with_state(|s| s.selection == Selection::Profile);
            self.close_extension_views();
            if !stays_in_settings && !self.inner.navigating.get() {
                self.inner.echo_page.set(false);
            }
            self.inner.home_open.set(false);
            self.inner.device_open.set(None);
        }
        let (forward, extra) = {
            let mut core = self.inner.core.borrow_mut();
            let forward = core.dispatch(command);
            (forward, core.take_forwards())
        };
        if let Some(target) = target
            && forward.is_some()
        {
            *self.inner.verify_target.borrow_mut() = Some(target);
        }
        if let Some(room) = answered
            && forward.is_some()
        {
            self.inner.rooms.refresh(&room);
        }
        self.reload_scalars();
        self.reconcile_lists();
        if call_command {
            self.refresh_call_rows();
        }
        if (peer_verification_command || room_changes_command) && forward.is_some() {
            self.refresh_senders(None);
        }
        if switching_account {
            self.reset_nav_history();
        } else if nav_command {
            self.visit_nav(self.nav_place());
        }
        // What core queued ends work of the account this call leaves, so it
        // goes before the command itself.
        for command in extra {
            self.inner.sink.dispatch(command);
        }
        if let Some(command) = forward {
            self.inner.sink.dispatch(command);
        }
        self.end_preview_off_profile();
    }

    /// Applies an adapter event and patches the mirrors by its changes.
    pub fn apply_event(&self, event: Event) -> Vec<Change> {
        match event {
            Event::LogsExported(result) => {
                self.logs_exported(result);
                Vec::new()
            }
            Event::LogsLoaded(result) => {
                self.logs_loaded(result);
                Vec::new()
            }
            Event::LayoutExported(result) => {
                self.layout_exported(result);
                Vec::new()
            }
            Event::LayoutFilePicked(result) => {
                self.layout_file_picked(result);
                Vec::new()
            }
            Event::OpFinished {
                op: PendingOp::AddEmail,
                error: None,
            } if self.with_state(|s| {
                matches!(s.threepids.email, gacast_core::EmailStep::Adding { .. })
            }) =>
            {
                // The address was added: the field starts empty for the next one.
                self.email_added();
                self.apply_event_inner(event)
            }
            Event::OpFinished {
                op: PendingOp::RemoveThreePid,
                ..
            } => {
                self.cancel_remove_threepid();
                self.apply_event_inner(event)
            }
            event => self.apply_event_inner(event),
        }
    }

    fn apply_event_inner(&self, event: Event) -> Vec<Change> {
        let created = match &event {
            Event::RoomCreated { room, .. } => Some(room.clone()),
            _ => None,
        };
        let (changes, extra) = {
            let mut core = self.inner.core.borrow_mut();
            let changes = core.apply(event);
            (changes, core.take_forwards())
        };
        self.patch(&changes);
        for command in extra {
            self.inner.sink.dispatch(command);
        }
        // New messages in the open room are read at once when the user can see them.
        if changes.iter().any(|c| matches!(c, Change::Timeline { .. })) {
            self.mark_read_if_seen();
        }
        // Core leaves opening a new room or space to the normal select path, and reports
        // only those the user did not click away from.
        if let Some(room) = created
            && self.with_state(|s| s.created_unopened.contains(&room))
        {
            if self.with_state(|s| s.created_spaces.contains(&room)) {
                self.dispatch(Command::SelectSpace(room));
            } else {
                self.dispatch(Command::SelectRoom(room));
            }
        }
        changes
    }

    /// Patches the mirrors from changes core already reported.
    pub fn patch(&self, changes: &[Change]) {
        let inner = &self.inner;
        for change in changes {
            match change {
                // The sidebar shows some of the spaces, so the diff's indexes are not its own.
                Change::Spaces(_) | Change::PinnedSpaces | Change::ServerSpace => {
                    self.sync_servers()
                }
                Change::Timeline { room, diff } => {
                    if inner.timeline_room.borrow().as_ref() == Some(room) {
                        inner.timeline.apply(diff);
                    }
                }
                // The first message has the line over it that says where the history stands.
                Change::HistoryPaging => self.refresh_first_message(),
                // The dock region's key carries the search.
                Change::RoomSearch => {}
                // A thread that shows in the panel is read as it grows.
                Change::ThreadTimeline { .. } => self.mark_thread_read(),
                Change::FullyRead => {
                    self.place_unread();
                }
                // The setting arrived: a receipt held back until now can go out, in the room
                // and in the open thread.
                Change::SendReadReceipts => {
                    self.mark_read_if_seen();
                    self.mark_thread_read();
                }
                // The main pane's key carries the hierarchy.
                Change::Hierarchy => {}
                Change::Explore => {
                    let rooms = self.with_state(|s| s.explore.rooms.clone());
                    inner.explore.reset(&rooms);
                }
                // A knock room's row says Requested; the overlay key carries the preview. The
                // rooms themselves did not change, so their rows are rebuilt by key.
                Change::Knock => {
                    let knock_rooms: Vec<RoomId> = self.with_state(|s| {
                        s.explore
                            .rooms
                            .iter()
                            .filter(|p| p.knock)
                            .map(|p| p.id.clone())
                            .collect()
                    });
                    for id in &knock_rooms {
                        inner.explore.refresh(id);
                    }
                }
                // The room list reads its own diffs. A knock room's row in Explore offers
                // the invite once a member let the user in, and is a plain row once joined.
                Change::Rooms(_) => {
                    let invites: BTreeSet<RoomId> = self.with_state(|s| {
                        s.explore
                            .rooms
                            .iter()
                            .filter(|p| p.knock)
                            .filter(|p| s.rooms.iter().any(|r| r.id == p.id && r.is_invited()))
                            .map(|p| p.id.clone())
                            .collect()
                    });
                    let before = inner.knock_invites.replace(invites.clone());
                    for id in before.symmetric_difference(&invites) {
                        inner.explore.refresh(id);
                    }
                }
                Change::Reset => {
                    inner.forms.borrow_mut().password.clear();
                    inner.servers.reset(&[]);
                    inner.rooms.reset(&[]);
                    inner.call_counts.borrow_mut().clear();
                    inner.forms.borrow_mut().call_server.clear();
                    *inner.call_server_seen.borrow_mut() = None;
                    inner.timeline.reset(&[]);
                    *inner.timeline_room.borrow_mut() = None;
                    inner.explore.reset(&[]);
                    inner.add_open.set(false);
                    inner.add_submitted.set(false);
                    inner.dm_open.set(false);
                    inner.dm_submitted.set(false);
                    inner.switcher_open.set(false);
                    inner.pasting.borrow_mut().take();
                    inner.room_open.set(false);
                    inner.room_submitted.set(false);
                    {
                        let mut forms = inner.forms.borrow_mut();
                        forms.composer.clear();
                        forms.thread_composer.clear();
                        forms.thread_pills.clear();
                    }
                    self.reset_composing();
                    inner.home_open.set(false);
                    self.close_trust_dialogs();
                    self.close_extension_views();
                    self.reset_nav_history();
                    inner.ext_add_submitted.set(false);
                    inner.forms.borrow_mut().extension_path.clear();
                    self.clear_password_form();
                    inner.sig.password_local.set(None);
                    inner.forms.borrow_mut().profile_name = None;
                    inner.forms.borrow_mut().profile_name_from = None;
                    inner.sig.profile_name_local.set(None);
                }
                Change::Invite(room) => inner.rooms.refresh(room),
                Change::Presence | Change::PresenceOf(_) => {
                    // The direct messages show their person's dot: every one when support
                    // changed, else only those with this person.
                    let only = match change {
                        Change::PresenceOf(user) => Some(user),
                        _ => None,
                    };
                    let dms: Vec<_> = inner
                        .rooms
                        .values()
                        .into_iter()
                        .filter(|r| {
                            r.is_dm
                                && only.is_none_or(|u| r.dm_peer.as_ref() == Some(u))
                        })
                        .map(|r| r.id.clone())
                        .collect();
                    for room in dms {
                        inner.rooms.refresh(&room);
                    }
                }
                // The Status card shows the choice; the page's key does not carry it.
                Change::OwnPresence => inner.regions.settings_page.mark_stale(),
                // The marks beside the sender names follow the identity.
                Change::Identity(user) => self.refresh_senders(Some(user)),
                Change::IdentityWarnings => self.refresh_senders(None),
                Change::Pending | Change::Error => {
                    self.finish_add_if_done();
                    self.finish_create_if_done();
                    self.finish_trust_dialogs_if_done();
                    self.finish_extension_add_if_done();
                }
                Change::Verification | Change::SidePanel => self.follow_verification(),
                Change::Notices => {
                    // What arrives while the page is open is seen at once.
                    if inner.home_open.get() {
                        inner.core.borrow_mut().dispatch(Command::OpenNotices);
                    }
                }
                Change::Auth => {
                    // Drop the password once signed in. While signed out the field still
                    // shows it, so the form keeps it for a retry.
                    if self.with_state(|s| s.auth == AuthState::Ready) {
                        inner.forms.borrow_mut().clear_signup();
                    }
                    if self.with_state(|s| matches!(s.auth, AuthState::QrLogin { .. })) {
                        inner.sig.login_local.set(None);
                        inner.forms.borrow_mut().check_code.clear();
                    }
                }
                Change::LinkDevice => {
                    // A new step starts without the last step's hint or digits.
                    inner.sig.link_local.set(None);
                    inner.forms.borrow_mut().check_code.clear();
                }
                Change::Accounts
                // The rail and the Account card read the picture into their keys.
                | Change::AccountAvatar
                | Change::Sync
                | Change::SyncMode
                | Change::QrLoginOffered
                | Change::ServerKnock
                | Change::DmUnread
                // The dock's key carries the dots of the member list and the user panel.
                | Change::Header
                // The typing line's key carries its words.
                | Change::Typing
                // The switches of the Notifications card keep their own state.
                | Change::Notifications
                | Change::Selection
                // The trust views read state when their region is built, and
                // the region keys carry what they show.
                | Change::Trust
                | Change::Sessions
                | Change::RecoveryKey
                // The dock region's key carries the member list and the user panel.
                | Change::Members
                // The member list's key carries the requests to join.
                | Change::KnockRequests
                // The extension regions read state when they are built, and
                // their keys carry what they show.
                | Change::Extensions
                | Change::Panels
                // The call regions read state when they are built, and their keys carry what
                // they show.
                | Change::CallVolumes
                | Change::Audio
                | Change::EchoSetup
                | Change::Video
                | Change::ScreenSources
                // The Account cards read state when they are built, and their keys carry
                // what they show.
                | Change::Password
                | Change::Export
                // The overlay key carries the dialog, the card's key its list.
                | Change::Deactivate
                | Change::ThreePids
                | Change::QrScan
                // The dock region's key carries the thread list and its paging.
                | Change::Threads
                | Change::ThreadsPaging
                // The composer's key carries the recording.
                | Change::Recording => {}
                // The row of the message shows the state of its edit, delete, reaction or
                // save, and a picture shows in every row that has it.
                Change::ItemOp(item) | Change::Save(item) => self.refresh_message(item),
                Change::Media(media) => self.refresh_media_rows(media),
                Change::Avatar(mxc) => self.avatar_loaded(mxc),
                Change::Playback(media) => self.playback_changed(media),
                Change::Preview(url) => self.refresh_preview_rows(Some(url)),
                Change::LinkPreviews => self.refresh_preview_rows(None),
                // The groups' order and folds move the captions.
                Change::RoomGroups => self.refresh_room_rows(),
                // The lists follow core when the command or event ends; the Settings page's,
                // the dock's and the home page's keys carry the switches.
                Change::RailSettings => {}
                Change::RoomChanges => self.refresh_senders(None),
                // A message's "sender is not verified" shows only while verification is on.
                Change::PeerVerification => self.refresh_senders(None),
                // The overlay key carries the dialog's state.
                Change::EditHistory | Change::Forward | Change::Location | Change::PollDialog => {}
                // The overlay key carries the moderation and report dialogs, the dock's key
                // the roles and the banned members.
                Change::Moderation | Change::ModerationDialog | Change::Report => {}
                Change::PowerLevels => self.fill_power_form(),
                // The overlay key carries the Leave question and the Invite dialog; the header
                // key carries the right to invite.
                Change::Leave | Change::InviteDialog | Change::RoomRights => {}
                Change::RoomSettings => {}
                Change::SpaceChildren => {}
                // The overlay key carries the Ignore dialog, the dock's key and the Account
                // tab's region the list.
                Change::IgnoredUsers | Change::IgnoreDialog => {}
                // The overlay key carries the room key dialog.
                Change::Keys => {}
                // The bar's region key carries the pins; a row's actions say Pin or Unpin.
                Change::Pins => self.refresh_all_messages(),
                // The pinned bar's and the search panel's keys carry the jump.
                Change::Jump => {}
                Change::JumpTo(event) => {
                    self.show_message(event);
                }
                // The call regions' keys carry the call; a room for calls has its control at
                // the end of its row, which joins or leaves as the user is in its call or not.
                Change::Calls | Change::ActiveCall => self.refresh_call_rows(),
                // The row's menu says what a click does. The captions of the tags' groups
                // stand over the first room of each group, which may be another row now.
                Change::RoomTag(_) => {
                    for room in self.inner.rooms.keys() {
                        self.inner.rooms.refresh(&room);
                    }
                }
                // The row shows the muted mark and its menu marks the room's mode. Every row
                // keeps the mark's room while any room is muted, so all rows follow.
                // The menu of a space checks the mode its rooms share.
                Change::RoomNotificationMode(room) => {
                    for row in self.inner.rooms.keys() {
                        self.inner.rooms.refresh(&row);
                    }
                    let parents = self.with_state(|s| {
                        s.rooms
                            .iter()
                            .find(|r| r.id == *room)
                            .map(|r| r.parent_spaces.clone())
                            .unwrap_or_default()
                    });
                    for space in &parents {
                        self.inner.servers.refresh(space);
                    }
                }
                // The Notifications page's key carries the rules. A keyword the server took
                // leaves the field.
                Change::PushRules => {
                    let kept = self.with_state(|s| {
                        s.push_rules.as_ref().map(|p| p.keywords.clone())
                    });
                    let mut forms = inner.forms.borrow_mut();
                    if let Some(words) = kept
                        && gacast_core::clean_keyword(&forms.keyword)
                            .is_some_and(|k| words.contains(&k))
                    {
                        forms.keyword.clear();
                    }
                }
                // The list compares its rows and the tombstone bar's key carries the links.
                Change::Replacements => {}
                // The root screen is derived from `setup`.
                Change::Setup => {}
                // The Updates card's key is the update state.
                Change::Update => {}
                Change::Storage => {
                    // The card shows the result, and what was typed does not stay.
                    inner.storage_confirm_remove.set(false);
                    self.clear_storage_form();
                }
                Change::Lock => {
                    // A failed or finished check leaves no passphrase text behind, and an
                    // unlocked app forgets the fallback choice.
                    let (locked, failed) =
                        self.with_state(|s| (s.lock.locked, s.lock.error.is_some()));
                    if !locked {
                        inner.lock_pass_open.set(false);
                    }
                    if !locked || failed {
                        inner.forms.borrow_mut().lock_pass.zeroize();
                    }
                }
                Change::CallServer => {
                    // Without a call server the rows' call controls cannot join.
                    self.refresh_call_rows();
                    let server = self.with_state(|s| s.call_server.clone());
                    let mut seen = inner.call_server_seen.borrow_mut();
                    if *seen != server {
                        inner.forms.borrow_mut().call_server = server.clone().unwrap_or_default();
                        *seen = server;
                    }
                }
            }
        }
        self.reload_scalars();
        self.reconcile_lists();
        self.end_preview_off_profile();
    }

    /// Opens the Add dialog (the Add button does this).
    pub fn open_add(&self) {
        self.inner.room_focus.set(Some(DIALOG_FOCUS_ADD_ADDRESS));
        self.inner.add_open.set(true);
        self.inner.add_submitted.set(false);
    }

    /// Closes the Add dialog.
    pub fn close_add(&self) {
        self.inner.add_open.set(false);
        self.inner.add_submitted.set(false);
    }

    pub fn add_is_open(&self) -> bool {
        self.inner.add_open.get()
    }

    /// Opens the New message dialog.
    pub fn open_new_dm(&self) {
        let inner = &self.inner;
        inner.forms.borrow_mut().dm_user.clear();
        inner.sig.dm_text.set(String::new());
        inner.sig.dialog_local.set(None);
        inner.dm_submitted.set(false);
        inner.room_focus.set(Some(DIALOG_FOCUS_DM_USER));
        inner.dm_open.set(true);
    }

    pub fn close_new_dm(&self) {
        self.inner.dm_open.set(false);
        self.inner.dm_submitted.set(false);
    }

    /// Opens the New room dialog for a room in the open space.
    pub fn open_new_room(&self) {
        self.open_room_form(RoomKind::Room);
    }

    /// Opens the same dialog with Space chosen, for the Add dialog's Create a space.
    pub fn open_new_space(&self) {
        self.open_room_form(RoomKind::Space);
    }

    fn open_room_form(&self, kind: RoomKind) {
        let inner = &self.inner;
        {
            let mut forms = inner.forms.borrow_mut();
            forms.room_name.clear();
            forms.room_topic.clear();
            forms.room_alias.clear();
            forms.founder_input.clear();
        }
        // A room goes in the open space, if the user may add rooms there. A new space starts at
        // the top level.
        let parent = match kind {
            RoomKind::Room => self
                .with_state(|s| match list_context(s) {
                    ListCtx::Space(id) => Some(id),
                    _ => None,
                })
                .filter(|id| self.may_add_children(id)),
            RoomKind::Space => None,
        };
        *inner.room_form.borrow_mut() = RoomForm::new(kind, parent);
        inner.sig.dialog_local.set(None);
        inner.sig.founder_local.set(None);
        inner.sig.room_problem.set((None, String::new()));
        inner.room_submitted.set(false);
        // Most rooms need only a name, so the keyboard starts in it.
        inner.room_focus.set(Some(DIALOG_FOCUS_ROOM_NAME));
        inner.room_open.set(true);
        // A request for the server's room versions that failed at sign-in is not final.
        self.dispatch(Command::AskRoomOffers);
    }

    pub fn close_new_room(&self) {
        self.inner.room_open.set(false);
        self.inner.room_submitted.set(false);
    }

    /// Changes the shape of the New room form. `change` sees the form and may use the
    /// defaults of `default_access` and `default_encrypted` for what the user has not set.
    fn edit_room_form(&self, change: impl FnOnce(&mut RoomForm)) {
        let mut form = self.inner.room_form.borrow_mut();
        change(&mut form);
        let shape = &mut form.shape;
        if shape.access == Access::SpaceMembers && shape.parent.is_none() {
            shape.access = Access::Private;
        }
        // The switch holds the user's choice. A space ignores it when the form is submitted.
        if !form.encrypted_set {
            form.shape.encrypted = default_encrypted(form.shape.kind, form.shape.access);
        }
    }

    /// The user may add rooms to the space `id`.
    fn may_add_children(&self, id: &RoomId) -> bool {
        self.with_state(|s| s.spaces.iter().any(|x| &x.id == id && x.can_add_children))
    }

    pub(crate) fn set_room_access(&self, access: Access) {
        self.edit_room_form(|f| {
            f.shape.access = access;
            f.access_set = true;
        });
    }

    pub(crate) fn set_room_parent(&self, parent: Option<RoomId>) {
        self.inner.room_focus.set(Some(ROOM_FOCUS_SPACE));
        self.edit_room_form(|f| {
            f.shape.parent = parent;
            f.shape.spaces_open = false;
            if !f.access_set {
                f.shape.access = default_access(f.shape.parent.as_ref());
            }
        });
    }

    pub(crate) fn toggle_room_spaces(&self) {
        self.edit_room_form(|f| f.shape.spaces_open = !f.shape.spaces_open);
    }

    pub(crate) fn toggle_room_advanced(&self) {
        self.edit_room_form(|f| f.shape.advanced = !f.shape.advanced);
    }

    pub(crate) fn set_room_encrypted(&self, on: bool) {
        self.edit_room_form(|f| {
            f.shape.encrypted = on;
            f.encrypted_set = true;
        });
    }

    pub(crate) fn set_room_federate(&self, on: bool) {
        self.edit_room_form(|f| f.shape.federate = on);
    }

    /// Adds the user id typed in the Founders field to the founders.
    pub(crate) fn add_founder(&self) {
        let inner = &self.inner;
        let raw = inner.forms.borrow().founder_input.trim().to_owned();
        if raw.is_empty() {
            return;
        }
        let local = |message: Message| inner.sig.founder_local.set(Some(message));
        let Ok(user) = UserId::new(raw) else {
            local(Message::new("create.room.founder_bad"));
            return;
        };
        let me = self.with_state(|s| s.active_account.clone().map(UserId::from));
        if me.as_ref() == Some(&user) {
            local(Message::new("room.err.founder_is_you"));
            return;
        }
        if inner.room_form.borrow().shape.founders.contains(&user) {
            local(Message::new("room.err.founder_twice").with("user", user.as_str()));
            return;
        }
        inner.sig.founder_local.set(None);
        inner.forms.borrow_mut().founder_input.clear();
        inner.room_focus.set(Some(ROOM_FOCUS_FOUNDER));
        self.edit_room_form(|f| f.shape.founders.push(user));
    }

    pub(crate) fn remove_founder(&self, user: &UserId) {
        // The Remove button that had the keyboard is gone, so it goes to the founder field.
        self.inner.room_focus.set(Some(ROOM_FOCUS_FOUNDER));
        self.edit_room_form(|f| f.shape.founders.retain(|u| u != user));
    }

    /// What the New room dialog is built from, while it is open.
    fn room_key(&self) -> Option<RoomKey> {
        if !self.inner.room_open.get() {
            return None;
        }
        let mut shape = self.inner.room_form.borrow().shape.clone();
        Some(self.with_state(|s| {
            // Space members is not offered without restricted rooms, so Private stands in.
            if shape.access == Access::SpaceMembers && !s.server_restricted {
                shape.access = Access::Private;
            }
            let me = s.active_account.as_ref().map(|a| a.as_str().to_owned());
            RoomKey {
                shape,
                spaces: s
                    .spaces
                    .iter()
                    .filter(|x| x.can_add_children)
                    .map(|x| (x.id.clone(), x.name.clone()))
                    .collect(),
                knock: s.server_knock,
                restricted: s.server_restricted,
                server: me
                    .as_deref()
                    .and_then(|m| m.split_once(':'))
                    .map(|(_, server)| server.to_owned())
                    .unwrap_or_default(),
                me: me.unwrap_or_default(),
            }
        }))
    }

    /// Validates the New message form and sends `CreateDm`.
    pub fn submit_new_dm(&self) {
        let inner = &self.inner;
        let raw = inner.forms.borrow().dm_user.trim().to_owned();
        // A name rather than an id starts the chat with the first person it finds among
        // those the account knows, as Enter does in the list under the field.
        let raw = match crate::views::new_dm_pick(self, &raw) {
            Some(user) if UserId::new(raw.clone()).is_err() => user.as_str().to_owned(),
            _ => raw,
        };
        if raw.is_empty() {
            inner
                .sig
                .dialog_local
                .set(Some(Message::new("create.dm.need_user")));
            return;
        }
        let Ok(user) = UserId::new(raw) else {
            inner
                .sig
                .dialog_local
                .set(Some(Message::new("create.dm.bad_user")));
            return;
        };
        inner.sig.dialog_local.set(None);
        inner.dm_submitted.set(true);
        self.dispatch(Command::CreateDm { user });
    }

    /// Sends `CreateRoom` for the New room form. Core checks the options and shows the first
    /// problem next to its field.
    pub fn submit_new_room(&self) {
        let inner = &self.inner;
        let mut shape = {
            let mut form = inner.room_form.borrow_mut();
            form.attempted = true;
            form.shape.clone()
        };
        if shape.access == Access::SpaceMembers && !self.with_state(|s| s.server_restricted) {
            shape.access = Access::Private;
        }
        let forms = inner.forms.borrow();
        let topic = forms.room_topic.trim();
        let alias = forms.room_alias.trim().trim_start_matches('#');
        let new = NewRoom {
            kind: shape.kind,
            name: forms.room_name.trim().to_owned(),
            topic: (!topic.is_empty()).then(|| topic.to_owned()),
            access: shape.access,
            alias: (shape.access == Access::Public).then(|| alias.to_owned()),
            encrypted: shape.encrypted && shape.kind == RoomKind::Room,
            federate: shape.federate,
            founders: shape.founders,
            // A space the user lost the power in since the dialog opened is not a parent.
            parent: shape.parent.filter(|id| self.may_add_children(id)),
        };
        drop(forms);
        inner.sig.dialog_local.set(None);
        self.dispatch(Command::CreateRoom(new));
        // Core refuses a form with a problem before anything is pending.
        inner
            .room_submitted
            .set(self.with_state(|s| s.pending.contains(&PendingOp::CreateRoom)));
    }

    /// Opens the Sign out dialog for another session.
    pub fn open_sign_out(&self, device: &str) {
        let inner = &self.inner;
        inner.forms.borrow_mut().signout_password.zeroize();
        inner.sig.dialog_local.set(None);
        inner.sign_out_submitted.set(false);
        *inner.sign_out.borrow_mut() = Some(device.to_owned());
    }

    /// Closes the Sign out dialog and forgets the typed password.
    pub fn close_sign_out(&self) {
        let inner = &self.inner;
        inner.forms.borrow_mut().signout_password.zeroize();
        inner.sign_out_submitted.set(false);
        *inner.sign_out.borrow_mut() = None;
    }

    pub fn sign_out_is_open(&self) -> bool {
        self.inner.sign_out.borrow().is_some()
    }

    /// Sends `SignOutSession` with the typed password.
    pub fn submit_sign_out(&self) {
        let inner = &self.inner;
        let Some(device) = inner.sign_out.borrow().clone() else {
            return;
        };
        let password = Zeroizing::new(inner.forms.borrow().signout_password.clone());
        if password.is_empty() {
            inner
                .sig
                .dialog_local
                .set(Some(Message::new("trust.need_password")));
            return;
        }
        inner.sig.dialog_local.set(None);
        inner.sign_out_submitted.set(true);
        self.dispatch(Command::SignOutSession { device, password });
    }

    /// Opens the Enter recovery key dialog.
    pub fn open_recover(&self) {
        self.open_recover_for(false);
    }

    fn open_recover_for(&self, dehydrate: bool) {
        let inner = &self.inner;
        inner.forms.borrow_mut().recovery_input.zeroize();
        inner.sig.dialog_local.set(None);
        inner.recover_submitted.set(false);
        inner.recover_dehydrate.set(dehydrate);
        inner.recover_open.set(true);
    }

    /// Whether the open recovery key dialog turns on the dehydrated device.
    pub fn recover_dehydrates(&self) -> bool {
        self.inner.recover_dehydrate.get()
    }

    /// The "Receive messages while signed out" switch. On asks for the
    /// recovery key first, since the device's key lives in Secret Storage.
    pub fn set_dehydration(&self, on: bool) {
        if on {
            self.open_recover_for(true);
        } else {
            self.dispatch(Command::SetDehydration {
                enabled: false,
                key: Zeroizing::new(String::new()),
            });
        }
    }

    pub fn close_recover(&self) {
        let inner = &self.inner;
        inner.forms.borrow_mut().recovery_input.zeroize();
        inner.recover_submitted.set(false);
        inner.recover_open.set(false);
    }

    pub fn recover_is_open(&self) -> bool {
        self.inner.recover_open.get()
    }

    /// Sends `EnterRecoveryKey` with the typed key.
    pub fn submit_recover(&self) {
        let inner = &self.inner;
        let key = Zeroizing::new(inner.forms.borrow().recovery_input.trim().to_owned());
        if key.is_empty() {
            inner
                .sig
                .dialog_local
                .set(Some(Message::new("trust.need_key")));
            return;
        }
        inner.sig.dialog_local.set(None);
        inner.recover_submitted.set(true);
        if inner.recover_dehydrate.get() {
            self.dispatch(Command::SetDehydration { enabled: true, key });
        } else {
            self.dispatch(Command::EnterRecoveryKey { key });
        }
    }

    /// The recovery key dialog's "I saved it": core drops the key.
    pub fn dismiss_recovery_key(&self) {
        self.inner.sig.copy_note.set(None);
        self.dispatch(Command::DismissRecoveryKey);
    }

    /// Swaps the clipboard "Copy" writes to. Tests and scenarios use
    /// [`crate::MemoryClipboard`].
    pub fn set_clipboard(&self, clipboard: impl crate::clipboard::Clipboard + 'static) {
        *self.inner.clipboard.borrow_mut() = Box::new(clipboard);
    }

    /// Copies the open recovery key and says how it went.
    pub fn copy_recovery_key(&self) {
        let key: Option<Zeroizing<String>> = self.with_state(|s| {
            s.trust
                .recovery_key
                .as_ref()
                .map(|k| Zeroizing::new(k.as_str().to_owned()))
        });
        let Some(key) = key else { return };
        let note = match self.inner.clipboard.borrow().write_text(&key) {
            Ok(()) => Message::new("trust.copied"),
            Err(e) => Message::with_error("trust.copy_failed", e),
        };
        self.inner.sig.copy_note.set(Some(note));
    }

    /// Opens the home page in the main pane (the home server entry does this) and marks the
    /// notices read.
    pub fn open_home(&self) {
        self.inner.home_open.set(true);
        self.dispatch(Command::OpenNotices);
        self.visit_nav(NavPlace::Home);
    }

    /// Whether the home page fills the main pane.
    pub fn home_is_open(&self) -> bool {
        self.inner.home_open.get()
    }

    /// Opens the panel of extension `id` in the main pane.
    pub fn open_extension_panel(&self, id: &str) {
        if self.with_state(|s| s.panels.iter().any(|p| p.extension == id)) {
            *self.inner.open_panel.borrow_mut() = Some(id.to_owned());
            self.visit_settings(SettingsPlace::Panel(id.to_owned()));
        }
    }

    /// The settings tab that shows now or opens next.
    pub fn settings_tab(&self) -> SettingsTab {
        self.inner.settings_tab.get()
    }

    /// Shows `tab` in Settings. The tab list and the page follow on the next
    /// update.
    /// Says whether the app can run extensions. When it cannot, Settings leaves out the
    /// Extensions tab. Call it before the first frame.
    pub fn set_extensions_available(&self, available: bool) {
        self.inner.extensions_available.set(available);
    }

    /// Whether Settings shows the Extensions tab.
    #[must_use]
    pub fn extensions_available(&self) -> bool {
        self.inner.extensions_available.get()
    }

    pub fn select_settings_tab(&self, tab: SettingsTab) {
        // The list also stands beside an extension's panel: a tab picked there leaves it.
        *self.inner.open_panel.borrow_mut() = None;
        self.inner.settings_tab.set(tab);
        self.inner.echo_page.set(false);
        self.inner.device_open.set(None);
        self.visit_settings(SettingsPlace::Tab(tab));
        // A tab that leaves the camera picture behind ends the preview now, not at the next
        // event.
        self.end_preview_off_profile();
    }

    /// Opens Settings on `tab`, from anywhere: a banner, a hint under a
    /// button.
    pub fn open_settings(&self, tab: SettingsTab) {
        self.inner.settings_tab.set(tab);
        self.inner.echo_page.set(false);
        self.inner.device_open.set(None);
        let opened = &self.inner.settings_opened;
        opened.set(opened.get().wrapping_add(1));
        self.dispatch(Command::OpenProfile);
        // From inside Settings this is a step Back undoes. From elsewhere the steps have
        // just started over at `tab`.
        self.visit_settings(SettingsPlace::Tab(tab));
    }

    /// Leaves the extension panel for the settings tab it was opened from.
    pub fn close_extension_panel(&self) {
        if self.extension_panel_is_open() {
            self.go_to_settings_place(SettingsPlace::Tab(self.settings_tab()));
        }
    }

    pub fn extension_panel_is_open(&self) -> bool {
        self.inner.open_panel.borrow().is_some()
    }

    /// Closes the panel, the room picker and the confirmation.
    fn close_extension_views(&self) {
        *self.inner.open_panel.borrow_mut() = None;
        *self.inner.ext_picker.borrow_mut() = None;
        *self.inner.ext_confirm.borrow_mut() = None;
    }

    /// Opens the room picker of a room-scoped capability.
    pub fn open_room_picker(&self, id: &str, capability: Capability) {
        *self.inner.ext_picker.borrow_mut() = Some((id.to_owned(), capability));
        self.inner.ext_picker_filter.borrow_mut().clear();
    }

    /// Lists only the rooms of the room picker whose name holds `text`.
    pub fn set_room_picker_filter(&self, text: &str) {
        *self.inner.ext_picker_filter.borrow_mut() = text.to_owned();
    }

    pub(crate) fn room_picker_filter(&self) -> String {
        self.inner.ext_picker_filter.borrow().clone()
    }

    pub fn close_room_picker(&self) {
        *self.inner.ext_picker.borrow_mut() = None;
        *self.inner.ext_confirm.borrow_mut() = None;
    }

    /// Asks the user to confirm a grant. Nothing is granted until
    /// [`Ui::allow_grant`].
    pub fn ask_grant(&self, id: &str, capability: Capability, room: Option<RoomId>) {
        *self.inner.ext_confirm.borrow_mut() = Some((id.to_owned(), capability, room));
    }

    /// The user said no.
    pub fn cancel_grant(&self) {
        *self.inner.ext_confirm.borrow_mut() = None;
    }

    pub fn grant_is_asked(&self) -> bool {
        self.inner.ext_confirm.borrow().is_some()
    }

    /// The user said yes: sends the grant.
    pub fn allow_grant(&self) {
        let asked = self.inner.ext_confirm.borrow_mut().take();
        if let Some((id, capability, room)) = asked {
            self.dispatch(Command::GrantCapability {
                id,
                capability,
                room,
            });
        }
    }

    /// Sends `AddExtension` for the typed folder.
    pub fn submit_add_extension(&self) {
        let path = self.inner.forms.borrow().extension_path.trim().to_owned();
        if path.is_empty() {
            return;
        }
        self.inner.ext_add_submitted.set(true);
        self.dispatch(Command::AddExtension { path });
    }

    /// Empties the folder field once an add went through.
    fn finish_extension_add_if_done(&self) {
        let inner = &self.inner;
        if !inner.ext_add_submitted.get() {
            return;
        }
        let (busy, failed) = self.with_state(|s| {
            (
                s.pending.contains(&PendingOp::AddExtension),
                s.error_of(PendingOp::AddExtension).is_some(),
            )
        });
        if !busy {
            inner.ext_add_submitted.set(false);
            if !failed {
                inner.forms.borrow_mut().extension_path.clear();
                inner.ext_add_serial.set(inner.ext_add_serial.get() + 1);
            }
        }
    }

    /// Shows the passphrase dialog. `done` gets the passphrase on submit, Skip, or Cancel. A new
    /// request replaces an unanswered one, which is answered with Cancel.
    pub fn prompt_passphrase(
        &self,
        request: PassphraseRequest,
        done: impl FnOnce(PassphraseAnswer) + 'static,
    ) {
        let inner = &self.inner;
        let previous = inner.passphrase.borrow_mut().take();
        if let Some(mut old) = previous
            && let Some(done) = old.done.take()
        {
            done(PassphraseAnswer::Cancel);
        }
        let serial = inner.passphrase_serial.get() + 1;
        inner.passphrase_serial.set(serial);
        {
            let mut forms = inner.forms.borrow_mut();
            forms.pass1.zeroize();
            forms.pass2.zeroize();
        }
        let message = match request.mode {
            PassphraseMode::Retry
            | PassphraseMode::RetryStartOver
            | PassphraseMode::LegacyRetry => Some(Message::new("passphrase.retry")),
            PassphraseMode::Create
            | PassphraseMode::Unlock
            | PassphraseMode::UnlockStartOver
            | PassphraseMode::Legacy => None,
        };
        inner.sig.passphrase_error.set(message);
        *inner.passphrase.borrow_mut() = Some(PassphraseState {
            request,
            serial,
            done: Some(Box::new(done)),
        });
    }

    /// Answers the open passphrase dialog. Used by its buttons.
    pub(crate) fn answer_passphrase(&self, answer: PassphraseAnswer) {
        let state = self.inner.passphrase.borrow_mut().take();
        if let Some(mut state) = state
            && let Some(done) = state.done.take()
        {
            done(answer);
        }
        let mut forms = self.inner.forms.borrow_mut();
        forms.pass1.zeroize();
        forms.pass2.zeroize();
    }

    /// Answers the open passphrase dialog, if any, with Cancel. A
    /// host calls it before it shuts down what is waiting for the answer.
    pub fn cancel_passphrase(&self) {
        self.answer_passphrase(PassphraseAnswer::Cancel);
    }

    pub fn passphrase_is_open(&self) -> bool {
        self.inner.passphrase.borrow().is_some()
    }

    /// What the patching lists did so far. For tests.
    pub fn server_stats(&self) -> PatchStats {
        self.inner.servers.stats()
    }

    /// Applies [`Ui::updates`] to an app. For tests and the simulator; a
    /// window host returns `updates()` from its update callback instead.
    pub fn sync(&self, app: &mut App) {
        let size = app.size();
        self.set_window_size(size.width, size.height);
        self.note_composer_caret(app);
        theme::install(self.layout());
        if let Some(WindowUpdate::Subtrees(list)) = self.updates() {
            for replacement in list {
                let _ = app.apply_subtree_replacement(replacement);
            }
        }
    }

    /// The region replacements needed since the last call, or `None` when no
    /// region key changed. Pass it to schnellui's windowed loop:
    /// `app.run_windowed_with_viewport_updates("gacast", move |_| ui.updates())`.
    pub fn updates(&self) -> Option<WindowUpdate> {
        let inner = &self.inner;
        self.settle_message_hover();
        self.flush_slider_edits(false);
        self.flush_media_wanted();
        self.flush_older_wanted();
        self.flush_previews_wanted();
        self.flush_avatars_wanted();
        theme::install(self.layout());
        let mut out: Vec<SubtreeReplacement> = Vec::new();
        out.extend(self.message_menu_focus());
        let root_key = self.root_key();
        self.refresh_countdown();
        self.refresh_presence_minute();
        if inner.scroll_restore.get() == 2 {
            inner.scroll_restore.set(0);
        }
        if let Some(reference) = inner.regions.root.update(&root_key) {
            if inner.scroll_restore.get() == 1 {
                inner.scroll_restore.set(2);
            }
            // Building the root re-begins the shell regions with the current
            // keys, so they need no replacement in this batch.
            let view = views::root(self, &root_key);
            let mut replacement = SubtreeReplacement::new(reference, view, "gacast root");
            if let RootKey::Lock { passphrase, .. } = &root_key {
                // The lock screen takes the keyboard: Enter unlocks.
                replacement = replacement.with_focus_after(self.kept_ref(if *passphrase {
                    views::LOCK_FOCUS_PASSPHRASE
                } else {
                    views::LOCK_FOCUS_UNLOCK
                }));
            } else if let RootKey::Methods { message, .. } = &root_key
                && !message.is_empty()
            {
                // A sign-in that failed: the password field takes the keyboard. A server
                // without a password form has no such field, and nothing moves.
                replacement =
                    replacement.with_focus_after(self.kept_ref(views::LOGIN_FOCUS_PASSWORD));
            } else if let RootKey::Methods { .. } = &root_key {
                // The password form asks for the name first: the keyboard starts there. A
                // server with no password form has no such field, and nothing moves.
                replacement =
                    replacement.with_focus_after(self.kept_ref(views::LOGIN_FOCUS_USERNAME));
            } else if let RootKey::Qr {
                phase: QrPhase::EnterCheckCode,
                ..
            } = &root_key
            {
                // The step asks for the two digits only: the keyboard starts in their field.
                replacement =
                    replacement.with_focus_after(self.kept_ref(views::LOGIN_FOCUS_CHECK_CODE));
            } else if let RootKey::Server { pending: false, .. } = &root_key {
                // The first sign-in page asks for one thing: the keyboard starts in its field.
                replacement =
                    replacement.with_focus_after(self.kept_ref(views::LOGIN_FOCUS_SERVER));
            } else if inner.language_switched.replace(false) {
                // The radio of the language just chosen keeps the keyboard. Where no such
                // radio is on screen, nothing moves.
                replacement = replacement
                    .with_focus_after(self.kept_ref(&views::language_focus(self, self.language())));
            } else if inner.layout_switched.replace(false) {
                // The radio of the layout just chosen, or the editor control just used, keeps
                // the keyboard.
                let key = inner
                    .focus_key
                    .borrow_mut()
                    .take()
                    .unwrap_or_else(|| views::layout_focus(self, &self.layout_choice()));
                replacement = replacement.with_focus_after(self.kept_ref(&key));
            }
            out.push(replacement);
        } else if root_key == RootKey::Shell {
            self.shell_updates(&mut out);
        } else if matches!(root_key, RootKey::Lock { .. }) {
            let call = self.lock_call_key();
            if let Some(reference) = inner.regions.lock_call.update(&call) {
                let view = views::lock_call(self, call);
                out.push(SubtreeReplacement::new(reference, view, "gacast lock call"));
            }
        }
        self.secret_updates(&mut out);
        // A dialog laid out once has its place noted, before the overlay may be built again in
        // this batch: the build then keeps that place.
        let pin = *inner.regions.dialog_pin.key.borrow();
        if let Some((serial, false)) = pin
            && let Some(reference) = inner.regions.dialog_pin.update(&(serial, true))
        {
            out.push(SubtreeReplacement::new(
                reference,
                views::dialog_pin(self),
                "gacast dialog places",
            ));
        }
        let overlay_key = self.overlay_key();
        if let Some(reference) = inner.regions.overlay.update(&overlay_key) {
            let view = views::overlay(self, &overlay_key);
            let mut replacement = SubtreeReplacement::new(reference, view, "gacast overlay");
            if overlay_key.room_settings.is_some()
                && let Some(field) = self.room_settings_focus()
            {
                // The room settings' name or topic keeps the keyboard when the dialog is built
                // again while it is typed in, as when Enter saves it.
                replacement = replacement.with_focus_after(field);
            } else if overlay_key.power.is_some()
                && let Some(back) = self.power_focus()
            {
                replacement = replacement.with_focus_after(back);
            } else if overlay_key.wants_focus() {
                // A trust dialog takes keyboard focus the moment it appears.
                replacement = replacement.with_focus_after(reference);
            } else if (overlay_key.room.is_some()
                || overlay_key.add_open
                || overlay_key.dm_open
                || overlay_key.switcher
                || overlay_key.paste.is_some()
                || overlay_key.leave.is_some())
                && let Some(focus) = inner.room_focus.take()
            {
                replacement = replacement.with_focus_after(self.kept_ref(focus));
            } else if overlay_key.passphrase.is_some() {
                // The passphrase dialog asks for one thing: the keyboard starts in its field.
                replacement = replacement.with_focus_after(self.kept_ref(views::PASSPHRASE_FOCUS));
            }
            out.push(replacement);
        }
        // The Forward dialog's rooms follow its filter without the dialog being built again,
        // so the field keeps the caret.
        if overlay_key.forward.is_some() {
            let rows = self.forward_rows_key();
            if let Some(reference) = inner.regions.forward_rows.update(&rows) {
                out.push(SubtreeReplacement::new(
                    reference,
                    views::forward_rows(self, &rows),
                    "gacast forward rows",
                ));
            }
        }
        // The log viewer's lines follow its filter the same way.
        if overlay_key.logs.is_some() {
            let rows = self.log_rows_key();
            if let Some(reference) = inner.regions.log_rows.update(&rows) {
                out.push(SubtreeReplacement::new(
                    reference,
                    views::log_rows(self, &rows),
                    "gacast log rows",
                ));
            }
        }
        // The Invite dialog's people follow the search without the dialog being built again,
        // so the field keeps the caret.
        if overlay_key.invite.is_some() {
            let rows = self.invite_rows_key();
            if let Some(reference) = inner.regions.invite_rows.update(&rows) {
                out.push(SubtreeReplacement::new(
                    reference,
                    views::invite_rows(self, &rows),
                    "gacast invite rows",
                ));
            }
        }
        // The Go to dialog's rooms follow its field and the arrow keys the same way.
        if overlay_key.switcher {
            let rows = self.switch_rows_key();
            if let Some(reference) = inner.regions.switch_rows.update(&rows) {
                out.push(SubtreeReplacement::new(
                    reference,
                    views::switch_rows(self, &rows),
                    "gacast switch rows",
                ));
            }
        }
        // The New message dialog's people follow the field the same way.
        if overlay_key.dm_open {
            let typed = inner.sig.dm_text.get();
            if let Some(reference) = inner.regions.dm_people.update(&typed) {
                out.push(SubtreeReplacement::new(
                    reference,
                    views::dm_people(self, &typed),
                    "gacast dm people",
                ));
            }
        }
        if overlay_key.ext_picker.is_some()
            && let Some(rows) = self.picker_rows_key()
            && let Some(reference) = inner.regions.ext_rows.update(&rows)
        {
            out.push(SubtreeReplacement::new(
                reference,
                views::ext_rows(self, &rows),
                "gacast extension picker rows",
            ));
        }
        // The picker's rooms follow its filter and ticks the same way.
        if overlay_key.space_children.is_some() {
            let rows = self.space_rows_key();
            if inner.sig.space_chosen.peek(|was| *was != rows.chosen) {
                inner.sig.space_chosen.set(rows.chosen);
            }
            if let Some(reference) = inner.regions.space_rows.update(&rows) {
                out.push(SubtreeReplacement::new(
                    reference,
                    views::space_rows(self, &rows),
                    "gacast space rows",
                ));
            }
        }
        // The frame that follows takes every patch made so far.
        inner.servers.end_frame();
        inner.explore.end_frame();
        inner.rooms.end_frame();
        inner.timeline.end_frame();
        (!out.is_empty()).then(|| WindowUpdate::Subtrees(out))
    }

    /// The open settings page: a changed tab replaces the tab list and the
    /// page, anything else patches the sections of the page that shows.
    fn settings_updates(&self, out: &mut Vec<SubtreeReplacement>, nav_focus: Option<&str>) {
        let inner = &self.inner;
        let tab = self.settings_tab();
        let page_key = self.settings_page_key();
        let tabs = inner.regions.settings_tabs.update(&tab);
        let page = inner.regions.settings_page.update(&page_key);
        let nav_key = self.settings_nav_key();
        // The bar goes last: the focus of the last replacement wins, so Back keeps the
        // keyboard over the tab list.
        let nav = inner
            .regions
            .settings_nav
            .update(&nav_key)
            .map(|reference| {
                let view = views::settings_nav(self, &nav_key);
                let replacement = SubtreeReplacement::new(reference, view, "gacast settings bar");
                match nav_focus {
                    Some(key) => replacement.with_focus_after(self.kept_ref(key)),
                    None => replacement,
                }
            });
        if tabs.is_some() || page.is_some() {
            if let Some(reference) = tabs {
                // The list keeps the keyboard where it was: on the tab that is
                // selected now.
                let focus = ComponentRef::new();
                let view = views::settings_tabs(self, tab, Some(focus));
                out.push(
                    SubtreeReplacement::new(reference, view, "gacast settings tabs")
                        .with_focus_after(focus),
                );
            }
            if let Some(reference) = page {
                let view = views::settings_page(self, tab);
                let mut replacement =
                    SubtreeReplacement::new(reference, view, "gacast settings page");
                if let Some(key) = inner.focus_key.borrow_mut().take() {
                    replacement = replacement.with_focus_after(self.kept_ref(&key));
                }
                out.push(replacement);
            }
            out.extend(nav);
            return;
        }
        out.extend(nav);
        if let Some(key) = self.preview_key()
            && let Some(reference) = inner.regions.layout_preview.update(&key)
        {
            let view = views::layout_preview(self, key.1);
            out.push(SubtreeReplacement::new(
                reference,
                view,
                "gacast layout preview",
            ));
        }
        match tab {
            SettingsTab::Account => {
                let Some(password) = self.password_key() else {
                    return;
                };
                if let Some(reference) = inner.regions.profile_password.update(&password) {
                    let view = views::profile_password(self, &password);
                    out.push(SubtreeReplacement::new(reference, view, "gacast password"));
                }
                if let Some(identity) = self.identity_key()
                    && let Some(reference) = inner.regions.profile_identity.update(&identity)
                {
                    let view = views::profile_identity(self, &identity);
                    out.push(SubtreeReplacement::new(
                        reference,
                        view,
                        "gacast name and picture",
                    ));
                }
                let export = self.export_key();
                if let Some(reference) = inner.regions.profile_export.update(&export) {
                    let view = views::profile_export(self, &export);
                    out.push(SubtreeReplacement::new(
                        reference,
                        view,
                        "gacast data download",
                    ));
                }
                let ignored = self.with_state(|s| s.ignored_users.clone());
                if let Some(reference) = inner.regions.profile_ignored.update(&ignored) {
                    let view = views::ignored_region(self, &ignored);
                    out.push(SubtreeReplacement::new(
                        reference,
                        view,
                        "gacast ignored users",
                    ));
                }
                if let Some(threepids) = self.threepid_key()
                    && let Some(reference) = inner.regions.profile_threepids.update(&threepids)
                {
                    let view = views::profile_threepids(self, &threepids);
                    out.push(SubtreeReplacement::new(reference, view, "gacast threepids"));
                }
            }
            SettingsTab::Security => {
                let card = self.card_key();
                if let Some(reference) = inner.regions.profile_card.update(&card) {
                    let view = views::profile_card(self, &card);
                    out.push(SubtreeReplacement::new(
                        reference,
                        view,
                        "gacast unverified card",
                    ));
                }
                let sessions = self.sessions_key();
                if let Some(reference) = inner.regions.profile_sessions.update(&sessions) {
                    let view = views::profile_sessions(self, &sessions);
                    out.push(SubtreeReplacement::new(reference, view, "gacast sessions"));
                }
                let link = self.link_key();
                if let Some(reference) = inner.regions.profile_link.update(&link) {
                    let view = views::profile_link(self, &link);
                    let mut replacement =
                        SubtreeReplacement::new(reference, view, "gacast link device");
                    if matches!(
                        link.state,
                        Some(gacast_core::LinkDeviceState::EnterCheckCode)
                    ) {
                        // The step asks for the two digits only: the keyboard goes to their
                        // field.
                        replacement = replacement
                            .with_focus_after(self.kept_ref(views::LOGIN_FOCUS_CHECK_CODE));
                    }
                    out.push(replacement);
                }
                let recovery = self.recovery_key();
                if let Some(reference) = inner.regions.profile_recovery.update(&recovery) {
                    let view = views::profile_recovery(self, &recovery);
                    out.push(SubtreeReplacement::new(reference, view, "gacast recovery"));
                }
            }
            SettingsTab::Lock => {
                let lock = self.lock_key();
                if let Some(reference) = inner.regions.profile_lock.update(&lock) {
                    let view = views::profile_lock(self, &lock);
                    out.push(SubtreeReplacement::new(reference, view, "gacast lock"));
                }
                let storage = self.storage_key();
                if let Some(reference) = inner.regions.profile_storage.update(&storage) {
                    let view = views::profile_storage(self, &storage);
                    out.push(SubtreeReplacement::new(reference, view, "gacast storage"));
                }
            }
            // The layout editor takes the place of the cards.
            SettingsTab::General if self.editing() => {}
            SettingsTab::General => {
                let update = self.update_key();
                if let Some(reference) = inner.regions.settings_update.update(&update) {
                    let view = views::settings_update(self, &update);
                    out.push(SubtreeReplacement::new(reference, view, "gacast updates"));
                }
            }
            SettingsTab::Logs | SettingsTab::Changelog => {}
            SettingsTab::Licenses => {
                let licenses = self.licenses_key();
                if let Some(reference) = inner.regions.profile_licenses.update(&licenses) {
                    let view = views::profile_licenses(self, &licenses);
                    let mut replacement =
                        SubtreeReplacement::new(reference, view, "gacast licenses");
                    // A group that was opened or closed keeps the keyboard on its row.
                    if let Some(key) = inner.focus_key.borrow_mut().take() {
                        replacement = replacement.with_focus_after(self.kept_ref(&key));
                    }
                    out.push(replacement);
                }
            }
            SettingsTab::Notifications => {
                let key = self.notifications_key();
                if let Some(reference) = inner.regions.profile_notifications.update(&key) {
                    let view = views::profile_notifications(self, &key);
                    let mut replacement =
                        SubtreeReplacement::new(reference, view, "gacast notifications");
                    if let Some(key) = inner.focus_key.borrow_mut().take() {
                        replacement = replacement.with_focus_after(self.kept_ref(&key));
                    }
                    out.push(replacement);
                }
            }
            SettingsTab::Audio if self.echo_page() => {
                let key = self.echo_key();
                if let Some(reference) = inner.regions.echo_setup.update(&key) {
                    let view = views::echo_setup(self, &key);
                    out.push(SubtreeReplacement::new(
                        reference,
                        view,
                        "gacast echo setup",
                    ));
                }
            }
            SettingsTab::Audio => {
                let audio = self.audio_key();
                if let Some(reference) = inner.regions.profile_audio.update(&audio) {
                    // The focused control keeps the keyboard through its kept reference.
                    let view = views::profile_audio(self, &audio);
                    out.push(SubtreeReplacement::new(reference, view, "gacast audio"));
                }
            }
            SettingsTab::Extensions => {
                let extensions = self.extensions_key();
                if let Some(reference) = inner.regions.profile_extensions.update(&extensions) {
                    let view = views::profile_extensions(self, &extensions);
                    out.push(SubtreeReplacement::new(
                        reference,
                        view,
                        "gacast extensions",
                    ));
                }
            }
        }
    }

    /// The reference of the control `key` names, the same one on every build. A control
    /// that carries it keeps the keyboard when its region is replaced.
    pub(crate) fn kept_ref(&self, key: &str) -> ComponentRef {
        *self
            .inner
            .kept
            .borrow_mut()
            .entry(key.to_owned())
            .or_default()
    }

    /// Whether the rail is gone: one tile of a call fills the window.
    pub(crate) fn rail_hidden(&self) -> bool {
        self.room_layout() == RoomLayout::Full
    }

    fn shell_updates(&self, out: &mut Vec<SubtreeReplacement>) {
        let inner = &self.inner;
        // A rail that comes back begins its head and its tail afresh, and a hidden one has
        // neither to update.
        let rail_hidden = self.rail_hidden();
        let rail_built = inner.regions.rail.update(&rail_hidden);
        if let Some(reference) = rail_built {
            let view = views::rail(self, rail_hidden);
            out.push(SubtreeReplacement::new(reference, view, "gacast rail"));
        }
        let rail_as_built = !rail_hidden && rail_built.is_none();
        let head = self.head_key();
        if rail_as_built && let Some(reference) = inner.regions.head.update(&head) {
            let view = views::sidebar_head(self, &head);
            // The home entry and Direct messages carry kept references, so the keyboard stays
            // on whichever held it when a background event renames the entry.
            let replacement = SubtreeReplacement::new(reference, view, "gacast sidebar head");
            out.push(replacement);
        }
        let tail = self.tail_key();
        if rail_as_built && let Some(reference) = inner.regions.tail.update(&tail) {
            let view = views::sidebar_tail(self, &tail);
            out.push(SubtreeReplacement::new(
                reference,
                view,
                "gacast sidebar tail",
            ));
        }
        let slot = self.list_slot();
        let list = slot.key.clone();
        if let Some(reference) = inner.regions.list.update(&slot) {
            let view = views::list_column(self, &slot);
            out.push(SubtreeReplacement::new(reference, view, "gacast room list"));
        } else {
            // A rebuilt column begins its banner and its call bar afresh, so only an untouched
            // column needs these.
            if !matches!(list, ListKey::Hidden { .. } | ListKey::SettingsTabs)
                && let Some(reference) = inner.regions.list_banner.update(&self.list_banner_key())
            {
                let view = views::list_banner(self);
                out.push(SubtreeReplacement::new(
                    reference,
                    view,
                    "gacast trust banner",
                ));
            }
            if !matches!(list, ListKey::Hidden { .. } | ListKey::SettingsTabs) {
                self.filter_updates(out);
            }
            // A hidden list without a call has no bar. A call starting or ending there changes
            // the key and rebuilds the column.
            if !matches!(list, ListKey::Hidden { in_call: false }) {
                let bar = self.call_bar_key();
                if let Some(reference) = inner.regions.call_bar.update(&bar) {
                    let view = views::call_bar(self, &bar);
                    out.push(SubtreeReplacement::new(reference, view, "gacast call bar"));
                }
            }
        }
        let dock = self.dock_key();
        let was_open = inner
            .regions
            .dock
            .key
            .borrow()
            .as_ref()
            .is_some_and(DockKey::is_open);
        let thread_redrafted = matches!(
            (&*inner.regions.dock.key.borrow(), &dock),
            (Some(DockKey::Thread(old)), DockKey::Thread(new))
                if old.root == new.root && (old.serial != new.serial || old.emoji != new.emoji)
        );
        // The member list's rows follow its filter without the panel being built again, so
        // the field keeps the caret. A panel that is not the member list forgets the filter.
        match &dock {
            DockKey::Members(members) => {
                let filter = self.member_rows_key(members);
                if let Some(reference) = inner.regions.member_rows.update(&filter) {
                    out.push(SubtreeReplacement::new(
                        reference,
                        views::member_rows(self, members),
                        "gacast member rows",
                    ));
                }
                let serial = inner.member_filter_serial.get();
                if let Some(reference) = inner.regions.member_filter_field.update(&serial) {
                    out.push(SubtreeReplacement::new(
                        reference,
                        views::member_filter_field(self, members),
                        "gacast member filter",
                    ));
                }
                let filled = !inner.member_filter.borrow().is_empty();
                if let Some(reference) = inner.regions.member_filter_clear.update(&filled) {
                    out.push(SubtreeReplacement::new(
                        reference,
                        views::member_filter_clear(self, filled),
                        "gacast member filter clear",
                    ));
                }
            }
            DockKey::Thread(thread) => {
                if let Some(reference) = inner.regions.thread_rows.update(&self.thread_rows_key()) {
                    out.push(SubtreeReplacement::new(
                        reference,
                        views::thread_rows(self, thread),
                        "gacast thread rows",
                    ));
                }
                let key = self.thread_send_key(thread.replaced);
                if let Some(reference) = inner.regions.thread_send.update(&key) {
                    out.push(SubtreeReplacement::new(
                        reference,
                        views::thread_send(self, key),
                        "gacast thread send",
                    ));
                }
                let mentions = self.mention_key_in(MentionField::Thread);
                if let Some(reference) = inner.regions.thread_mentions.update(&mentions) {
                    out.push(SubtreeReplacement::new(
                        reference,
                        views::mention_list(self, MentionField::Thread),
                        "gacast thread mention list",
                    ));
                }
                inner.member_filter.borrow_mut().clear();
            }
            _ => inner.member_filter.borrow_mut().clear(),
        }
        if let Some(reference) = inner.regions.dock.update(&dock) {
            // A panel that takes the list's place gives the room's header the button that
            // shows the list. The header is built again first, while the keyboard is still on
            // the button that opened the panel: it moves to that button's new self, and Escape
            // in the panel finds it there.
            if dock.is_open()
                && let MainKey::Room(_, layout, _) = self.main_slot().key
                && layout != RoomLayout::Full
            {
                let header = self.header_key();
                if let Some(reference) = inner.regions.header.update(&header) {
                    out.push(SubtreeReplacement::new(
                        reference,
                        views::header(self, &header),
                        "gacast room header",
                    ));
                }
            }
            let view = views::dock_view(self, &dock);
            let mut replacement = SubtreeReplacement::new(reference, view, "gacast side panel");
            if dock.is_open() {
                // Escape in the panel goes back to where the keyboard was. It traps nothing. A
                // panel that appears takes the keyboard. One that changes step keeps it where it
                // was.
                replacement = replacement.with_escape_return();
                // A notice's Accept goes with its card, and then the opener is gone: Escape
                // goes to the homeserver entry. Elsewhere it goes into the main pane, which
                // yields to the panel in a window too small for both, so the entry takes it
                // there too.
                let fallback = if self.inner.home_open.get() || self.main_gone() {
                    inner.regions.head.cref.get()
                } else {
                    inner.regions.main.cref.get()
                };
                if let Some(fallback) = fallback {
                    replacement = replacement.with_escape_fallback(fallback);
                }
                let search =
                    self.with_state(|s| s.side_panel == Some(gacast_core::SidePanel::Search));
                let members =
                    self.with_state(|s| s.side_panel == Some(gacast_core::SidePanel::Members));
                if !was_open && search {
                    // The search panel opens to be typed into: the keyboard goes to its field.
                    replacement =
                        replacement.with_focus_after(self.kept_ref(crate::views::SEARCH_INPUT));
                } else if !was_open && members {
                    // The member list opens on its filter, with the caret in it: on the panel's
                    // Close the keyboard was nowhere to see after a click, and the composer had
                    // lost its caret. The panel builds its field once mounted, so the ref is
                    // reserved for that build.
                    replacement =
                        replacement.with_focus_after(inner.regions.member_filter_field.reserve());
                } else if !was_open {
                    replacement = replacement.with_focus_after(reference);
                } else if thread_redrafted {
                    // A send or a picked pill or emoji built the thread composer again: the
                    // keyboard stays in it. An emoji picker that opened over it takes the
                    // keyboard on its search.
                    let field = if self.emoji_open() && inner.emoji_thread.get() {
                        EMOJI_SEARCH
                    } else {
                        THREAD_INPUT
                    };
                    replacement = replacement.with_focus_after(self.kept_ref(field));
                }
            }
            out.push(replacement);
        }
        let slot = self.main_slot();
        let main = slot.key.clone();
        // Back, Forward or a crumb replaced what shows: the bar keeps the keyboard.
        let nav_focus = inner
            .nav_used
            .take()
            .and_then(|used| self.nav_focus_key(used));
        let has_nav_buttons = |key: &MainKey| {
            !matches!(
                key,
                MainKey::Room(_, RoomLayout::Full, _)
                    | MainKey::Welcome {
                        back: false,
                        forward: false,
                        ..
                    }
            )
        };
        if let Some(reference) = inner.regions.main.update(&slot) {
            let view = views::main_pane(self, &slot);
            let mut replacement = SubtreeReplacement::new(reference, view, "gacast main pane");
            if let Some(key) = nav_focus.filter(|_| has_nav_buttons(&main)) {
                replacement = replacement.with_focus_after(self.kept_ref(key));
            } else if let Some(kept) = inner
                .call_view_focus
                .take()
                .filter(|_| matches!(main, MainKey::Room(..)))
            {
                // A new layout of the call: the keyboard stays on the control that made it.
                replacement = replacement.with_focus_after(self.kept_ref(&kept));
            } else if matches!(main, MainKey::Room(_, layout, _) if layout.chat())
                && !self.emoji_open()
            {
                // A room that opens is opened to write in: the keyboard goes to its composer.
                replacement = replacement.with_focus_after(self.kept_ref(COMPOSER_INPUT));
            }
            out.push(replacement);
        } else if matches!(main, MainKey::Explore { .. }) {
            self.explore_updates(out);
        } else if matches!(main, MainKey::Profile(Some(_), ..)) {
            self.settings_updates(out, nav_focus);
        } else if let MainKey::Room(_, layout, _) = main {
            // One tile filling the window has no room bar and no chat: only the call.
            let header = self.header_key();
            if layout != RoomLayout::Full
                && let Some(reference) = inner.regions.header.update(&header)
            {
                let view = views::header(self, &header);
                let mut replacement =
                    SubtreeReplacement::new(reference, view, "gacast room header");
                if let Some(key) = nav_focus {
                    replacement = replacement.with_focus_after(self.kept_ref(key));
                }
                out.push(replacement);
            }
            let panel = self.call_panel_key();
            if let Some(reference) = inner.regions.call_panel.update(&panel) {
                let view = views::call_panel(self, &panel);
                let mut replacement =
                    SubtreeReplacement::new(reference, view, "gacast call participants");
                // A click on a tile builds the card again: the keyboard stays on that tile.
                if let Some(kept) = inner.call_view_focus.take() {
                    replacement = replacement.with_focus_after(self.kept_ref(&kept));
                }
                out.push(replacement);
            }
            if !layout.chat() {
                return;
            }
            let banner = self.room_banner_key();
            if let Some(reference) = inner.regions.room_banner.update(&banner) {
                let view = views::room_banner(self, &banner);
                out.push(SubtreeReplacement::new(
                    reference,
                    view,
                    "gacast room banner",
                ));
            }
            let empty = self.timeline_empty_key();
            if let Some(reference) = inner.regions.timeline_empty.update(&empty) {
                out.push(SubtreeReplacement::new(
                    reference,
                    views::timeline_empty(self, empty),
                    "gacast empty timeline",
                ));
            }
            let tombstone = self.tombstone_key();
            if let Some(reference) = inner.regions.tombstone_bar.update(&tombstone) {
                out.push(SubtreeReplacement::new(
                    reference,
                    views::tombstone_bar(self, &tombstone),
                    "gacast tombstone bar",
                ));
            }
            let pins = self.pins_key();
            if let Some(reference) = inner.regions.pinned_bar.update(&pins) {
                out.push(SubtreeReplacement::new(
                    reference,
                    views::pinned_bar(self, &pins),
                    "gacast pinned bar",
                ));
            }
            if let Some(reference) = inner.regions.composer.update(&self.composer_key()) {
                let view = views::composer(self);
                // The keyboard goes to the field, or to the search of the picker that opened.
                let focus = if self.emoji_open() {
                    EMOJI_SEARCH
                } else {
                    COMPOSER_INPUT
                };
                out.push(
                    SubtreeReplacement::new(reference, view, "gacast composer")
                        .with_focus_after(self.kept_ref(focus)),
                );
            } else if self.emoji_open()
                && let Some(reference) = inner.regions.emoji_grid.update(&self.emoji_grid_key())
            {
                // The search field is outside the grid, so it keeps the keyboard and its text.
                let view = views::emoji_grid(self);
                out.push(SubtreeReplacement::new(
                    reference,
                    view,
                    "gacast emoji grid",
                ));
            }
            if let Some(reference) = inner
                .regions
                .mentions
                .update(&self.mention_key_in(MentionField::Room))
            {
                out.push(SubtreeReplacement::new(
                    reference,
                    views::mention_list(self, MentionField::Room),
                    "gacast mention list",
                ));
            }
            if let Some(reference) = inner.regions.typing.update(&self.typing_key()) {
                out.push(SubtreeReplacement::new(
                    reference,
                    views::typing_line(self),
                    "gacast typing line",
                ));
            }
            let tools = self.composer_tools_key();
            if let Some(reference) = inner.regions.composer_tools.update(&tools) {
                out.push(SubtreeReplacement::new(
                    reference,
                    views::composer_tools(self, tools),
                    "gacast composer tools",
                ));
            }
            if let Some(reference) = inner.regions.send.update(&self.send_key()) {
                out.push(SubtreeReplacement::new(
                    reference,
                    views::send_button(self),
                    "gacast send button",
                ));
            }
        }
    }

    // ---- keys derived from state ----

    /// Which screen the root region shows.
    pub(crate) fn root_key(&self) -> RootKey {
        let sig = self.inner.sig;
        let message = {
            let error = sig.login_error.get();
            if error.is_empty() {
                self.said(sig.login_local.get().as_ref())
            } else {
                error
            }
        };
        let pending = sig.login_pending.get();
        let pass_open = self.inner.lock_pass_open.get();
        let veiled = self.inner.passphrase.borrow().is_some();
        self.with_state(|s| {
            let auth = |message: String| match &s.auth {
                AuthState::Ready => RootKey::Shell,
                AuthState::Restoring => RootKey::Starting,
                AuthState::SignedOut { .. } | AuthState::Discovering { .. } => {
                    RootKey::Server { message, pending }
                }
                AuthState::Choose {
                    server, methods, ..
                } => RootKey::Methods {
                    server: server.clone(),
                    methods: methods.clone(),
                    starting: s.login_flow.is_some() && s.pending.contains(&PendingOp::Login),
                    message,
                    pending,
                },
                AuthState::WaitingForBrowser { server, url } => RootKey::Waiting {
                    server: server.clone(),
                    url: url.clone(),
                },
                AuthState::DeviceGrant {
                    server,
                    user_code,
                    verification_uri,
                    expires_at,
                } => RootKey::Device {
                    server: server.clone(),
                    user_code: user_code.clone(),
                    verification_uri: verification_uri.clone(),
                    expires_at: *expires_at,
                },
                AuthState::QrLogin { server, phase } => RootKey::Qr {
                    server: server.clone(),
                    phase: phase.clone(),
                    message: self.said(sig.login_local.get().as_ref()),
                    scan: scan_key(s, QrPurpose::Login),
                },
                AuthState::Register {
                    server,
                    signup,
                    step,
                    ..
                } => RootKey::Register {
                    server: server.clone(),
                    signup: signup.clone(),
                    step: step.clone(),
                    message,
                    pending,
                },
            };
            if s.lock.locked {
                // The lock comes first: nothing of the account shows while it is up.
                return RootKey::Lock {
                    method: s.lock.method.clone(),
                    passphrase: s.lock.has_passphrase && (s.lock.method.is_none() || pass_open),
                    has_passphrase: s.lock.has_passphrase,
                    checking: s.lock.checking,
                    error: s.lock.error.clone(),
                };
            }
            if let Some(w) = s.setup {
                // The user id names the account for sure; the display name alone ("Alice")
                // did not say which server the account is on.
                let account = active_account(s).map(|a| {
                    match a.display_name.clone().filter(|n| !n.trim().is_empty()) {
                        Some(name) => format!("{name} ({})", a.id),
                        None => a.id.to_string(),
                    }
                });
                let page = (w.step == gacast_core::SetupStep::SignIn)
                    .then(|| auth(message))
                    .filter(|key| *key != RootKey::Shell)
                    .map(Box::new);
                return RootKey::Setup {
                    step: w.step,
                    again: w.again,
                    account,
                    auth: page,
                };
            }
            let page = auth(message);
            if veiled && page != RootKey::Shell {
                return RootKey::Veiled;
            }
            page
        })
    }

    /// The clock's minute, which "active N ago" is told in.
    pub(crate) fn presence_minute(&self) -> u64 {
        (self.inner.clock.borrow())() / 60_000
    }

    /// The member rows' key: the filter, and the minute when any row shows presence, so
    /// "active N ago" follows the clock without the field losing its caret.
    pub(crate) fn member_rows_key(&self, members: &MembersDock) -> (String, u64) {
        let filter = self.inner.member_filter.borrow().clone();
        let shown = members
            .members
            .iter()
            .flatten()
            .chain(&members.banned)
            .any(|m| m.presence.is_some());
        (filter, if shown { self.presence_minute() } else { 0 })
    }

    /// Refreshes the direct messages that show presence once a minute, so their
    /// "active N ago" follows the clock.
    fn refresh_presence_minute(&self) {
        let inner = &self.inner;
        let minute = self.presence_minute();
        if inner.presence_minute.replace(minute) == minute {
            return;
        }
        let dms: Vec<RoomId> = self.with_state(|s| {
            inner
                .rooms
                .values()
                .into_iter()
                .filter(|r| {
                    r.is_dm
                        && r.dm_peer
                            .as_ref()
                            .is_some_and(|u| gacast_core::presence_of(s, u).is_some())
                })
                .map(|r| r.id.clone())
                .collect()
        });
        for room in dms {
            inner.rooms.refresh(&room);
        }
    }

    /// Refreshes the room rows whose call changed, so the call marker and the call control at
    /// the end of a room for calls follow: its member count, the user joining or leaving it,
    /// or a reason the user cannot join.
    fn refresh_call_rows(&self) {
        let inner = &self.inner;
        let now: std::collections::BTreeMap<RoomId, CallRow> = self.with_state(|s| {
            let mut rooms: std::collections::BTreeSet<&RoomId> =
                s.calls.iter().map(|c| &c.room).collect();
            rooms.extend(s.rooms.iter().filter(|r| r.is_call).map(|r| &r.id));
            rooms.extend(s.active_call.iter().map(|c| &c.room));
            rooms
                .into_iter()
                .map(|room| {
                    let members = s
                        .calls
                        .iter()
                        .find(|c| c.room == *room)
                        .map_or(0, |c| c.members.len());
                    let here = matches!(&s.active_call, Some(c) if c.room == *room);
                    let blocked = if here { None } else { call_block(s, room) };
                    (room.clone(), (members, here, blocked))
                })
                .collect()
        });
        let mut before = inner.call_counts.borrow_mut();
        let changed: Vec<RoomId> = before
            .keys()
            .chain(now.keys())
            .filter(|room| before.get(*room) != now.get(*room))
            .cloned()
            .collect();
        *before = now;
        drop(before);
        for room in changed {
            inner.rooms.refresh(&room);
        }
    }

    /// Updates how long the call has run, for the call dock and the call card. The time
    /// counts from the first look that finds the call connected and runs on through a
    /// reconnect. The host asks for a frame a second while [`Self::shows_call_clock`].
    pub(crate) fn refresh_call_clock(&self) {
        let running = self.with_state(|s| {
            s.active_call.as_ref().map(|c| match c.state {
                CallPhase::Connected => Some(true),
                CallPhase::Reconnecting => Some(false),
                CallPhase::Connecting | CallPhase::Failed(..) => None,
            })
        });
        let now = (self.inner.clock.borrow())();
        let since = match running.flatten() {
            Some(true) => Some(self.inner.call_since.get().unwrap_or(now)),
            Some(false) => self.inner.call_since.get(),
            None => None,
        };
        self.inner.call_since.set(since);
        let seconds = since.map(|since| (now.saturating_sub(since) / 1000) as u32);
        set_if(self.inner.sig.call_clock, seconds);
    }

    /// Whether the user is in a call, so its clock needs a frame a second.
    #[must_use]
    pub fn shows_call_clock(&self) -> bool {
        self.with_state(|s| s.active_call.is_some())
    }

    /// Says the call connected at `at`, in the clock's milliseconds: for a still of a call
    /// that has run a while.
    pub fn set_call_since(&self, at: u64) {
        self.inner.call_since.set(Some(at));
        self.refresh_call_clock();
    }

    /// Updates the "expires in" line of the device code screen.
    pub(crate) fn refresh_countdown(&self) {
        self.refresh_call_clock();
        let expires = self.with_state(|s| match &s.auth {
            AuthState::DeviceGrant { expires_at, .. } => Some(*expires_at),
            _ => None,
        });
        if let Some(expires) = expires {
            let now = (self.inner.clock.borrow())();
            set_if(
                self.inner.sig.device_left,
                self.expires_in(expires.saturating_sub(now)),
            );
        }
    }

    /// Sets the function that opens a sign-in address in the system browser.
    /// Asks the app to restart: it stops and starts this program again.
    pub fn restart_app(&self) {
        self.inner.restart_requested.set(true);
    }

    /// Whether Restart now was clicked since the last call. The app reads it each frame.
    pub fn take_restart_request(&self) -> bool {
        self.inner.restart_requested.replace(false)
    }

    pub fn set_url_opener(&self, opener: impl Fn(&str) + 'static) {
        *self.inner.opener.borrow_mut() = Box::new(opener);
    }

    /// Sets the clock the device code countdown reads (milliseconds since the
    /// Unix epoch).
    pub fn set_clock(&self, clock: impl Fn() -> u64 + 'static) {
        *self.inner.clock.borrow_mut() = Box::new(clock);
        self.refresh_countdown();
    }

    pub(crate) fn signed_in(&self) -> bool {
        self.with_state(|s| s.auth == AuthState::Ready)
    }

    pub(crate) fn head_key(&self) -> HeadKey {
        self.with_state(|s| HeadKey {
            host: active_account(s)
                .map(|a| host(&a.homeserver).to_owned())
                .unwrap_or_default(),
            main: gacast_core::main_space(s).cloned(),
            user: active_account(s)
                .map(|a| a.id.as_str().to_owned())
                .unwrap_or_default(),
            dms_selected: !self.inner.home_open.get() && matches!(list_context(s), ListCtx::Dms),
            // A space with no entry of its own was opened from the homeserver's list, so
            // that entry stays the selected one.
            rooms_selected: !self.inner.home_open.get()
                && match list_context(s) {
                    ListCtx::Homeserver => true,
                    ListCtx::Space(id) => !gacast_core::on_rail(s, &id),
                    _ => false,
                },
            home: self.inner.home_open.get(),
            unread: s.unread_notices(),
            others: {
                let active = active_account(s).map(|a| &a.id);
                s.accounts
                    .iter()
                    .filter(|a| Some(&a.id) != active)
                    .map(|a| (a.id.clone(), host(&a.homeserver).to_owned()))
                    .collect()
            },
        })
    }

    pub(crate) fn tail_key(&self) -> TailKey {
        let add_open = self.inner.add_open.get();
        let open = self.selected_space();
        self.with_state(|s| TailKey {
            hidden: gacast_core::hidden_servers(s)
                .into_iter()
                .map(|space| (space.id, space.name))
                .collect(),
            hidden_open: open.filter(|id| {
                gacast_core::hidden_servers(s)
                    .iter()
                    .any(|space| space.id == *id)
            }),
            explore: s.selection == Selection::Explore,
            profile: s.selection == Selection::Profile,
            add_open,
            initials_of: active_account(s).map(profile_label).unwrap_or_default(),
            avatar: own_thumbnail(s),
            account: active_account(s)
                .map(|a| a.id.as_str().to_owned())
                .unwrap_or_default(),
            quick: QuickKey {
                presence: s.presence_supported.then_some(s.own_presence),
                inputs: s.audio.inputs.clone(),
                input: s.audio.input.clone(),
                input_level: s.audio.input_level,
                outputs: s.audio.outputs.clone(),
                output: s.audio.output.clone(),
                output_level: s.audio.output_level,
                accounts: s
                    .accounts
                    .iter()
                    .map(|a| {
                        (
                            a.id.clone(),
                            crate::format::host(&a.homeserver).to_owned(),
                            s.active_account.as_ref() == Some(&a.id),
                        )
                    })
                    .collect(),
            },
        })
    }

    pub(crate) fn list_slot(&self) -> ListSlot {
        ListSlot {
            key: self.list_key(),
            // A window that has the width keeps its list built, so focus in it survives the
            // panel opening.
            yields: self
                .list_yields()
                .filter(|under| self.inner.window.get().0 < under.width()),
        }
    }

    /// Whether the settings tab list stands in the list column. During a call that column is
    /// there anyway for the call bar, and a tab list beside it would be a second sidebar. From
    /// `theme::page_beside_list()` it stands there with no call too, and the page has a room's
    /// whole column beside it: inside the pane the tab list and the page stood as one block in
    /// the pane's middle, so Settings began about 250 pixels left of where a room's column does
    /// at 1600 and looked lopsided at 2560. In a narrower window the list column would take a
    /// hundred pixels more than the tab list in the pane, from a page that is short of width.
    pub(crate) fn settings_tabs_in_list(&self) -> bool {
        let wide = self.inner.window.get().0 >= crate::theme::page_beside_list();
        !self.inner.home_open.get()
            && !self.room_layout().fills()
            && self.inner.open_panel.borrow().is_none()
            && self.with_state(|s| {
                s.selection == Selection::Profile
                    && (wide || s.active_call.is_some())
                    && active_account(s).is_some()
            })
    }

    pub(crate) fn list_key(&self) -> ListKey {
        // The home page has the window to itself: the notices already say what the list's
        // banner would, and a list next to them would look like part of the page.
        if self.inner.home_open.get() {
            return ListKey::Hidden {
                in_call: self.with_state(|s| s.active_call.is_some()),
            };
        }
        // A call that fills the window has the call bar's controls in its own card.
        if self.room_layout().fills() {
            return ListKey::Hidden { in_call: false };
        }
        if self.settings_tabs_in_list() {
            return ListKey::SettingsTabs;
        }
        self.with_state(|s| match list_context(s) {
            ListCtx::Hidden => ListKey::Hidden {
                in_call: s.active_call.is_some(),
            },
            ListCtx::Dms => ListKey::Dms,
            ListCtx::Homeserver => {
                let unread = space_unread(s);
                let listed = |space: gacast_core::Space| HomeSpace {
                    pinned: gacast_core::is_pinned_space(s, &space.id),
                    can_add: space.can_add_children,
                    can_invite: space.can_invite,
                    mode: gacast_core::space_mode(s, &space.id),
                    unread: unread
                        .iter()
                        .find(|(id, _)| *id == space.id)
                        .map_or(0, |(_, count)| *count),
                    avatar: space.avatar.and_then(|a| a.thumbnail),
                    members: space.members,
                    name: space.name,
                    id: space.id,
                };
                ListKey::Homeserver {
                    host: active_account(s)
                        .map(|a| host(&a.homeserver).to_owned())
                        .unwrap_or_default(),
                    main: gacast_core::main_space(s).cloned().map(&listed),
                    spaces: gacast_core::home_spaces(s)
                        .into_iter()
                        .map(&listed)
                        .collect(),
                }
            }
            ListCtx::Space(id) => {
                let space = s.spaces.iter().find(|sp| sp.id == id);
                let name = space.map(|sp| sp.name.clone()).unwrap_or_default();
                let can_add = space.is_some_and(|sp| sp.can_add_children);
                // The main space has no entry to pin: the homeserver's stands for it.
                let pinned = (space.is_some()
                    && !gacast_core::is_foreign_space(s, &id)
                    && !gacast_core::is_main_space(s, &id))
                .then(|| gacast_core::is_pinned_space(s, &id));
                ListKey::Space {
                    id,
                    name,
                    can_add,
                    pinned,
                }
            }
        })
    }

    pub(crate) fn home_key(&self) -> HomeKey {
        let (back, forward) = (self.can_back(), self.can_forward());
        self.with_state(|s| {
            let active = active_account(s).map(|a| a.id.clone());
            HomeKey {
                peer_verification: s.peer_verification,
                notices: s
                    .active_notices()
                    .map(|n| HomeNotice {
                        id: n.id,
                        kind: n.kind.clone(),
                        name: match &n.kind {
                            NoticeKind::IdentityChange { user, .. }
                            | NoticeKind::VerificationRequest { user, .. }
                            | NoticeKind::VerificationEnded { user, .. } => {
                                display_name_of(s, user)
                            }
                            _ => String::new(),
                        },
                        answer: match &n.kind {
                            NoticeKind::Invite { room, .. } => s.answering.get(room).cloned(),
                            _ => None,
                        },
                        error: match &n.kind {
                            NoticeKind::IdentityChange {
                                was_verified: true, ..
                            } => s.error_of(PendingOp::WithdrawVerification).cloned(),
                            NoticeKind::IdentityChange { .. } => {
                                s.error_of(PendingOp::PinIdentity).cloned()
                            }
                            NoticeKind::SessionNotVerified => {
                                s.error_of(PendingOp::RequestVerification).cloned()
                            }
                            _ => None,
                        },
                    })
                    .collect(),
                accounts: s
                    .accounts
                    .iter()
                    .map(|a| HomeAccount {
                        id: a.id.clone(),
                        active: active.as_ref() == Some(&a.id),
                    })
                    .collect(),
                back,
                forward,
            }
        })
    }

    /// Whether the main pane shows nothing of its own: a list is selected and no room is open.
    /// Then the list is the column the user works in.
    fn main_is_idle(&self) -> bool {
        !self.inner.home_open.get()
            && self.with_state(|s| {
                matches!(
                    s.selection,
                    Selection::Dms | Selection::Homeserver | Selection::Space(_)
                )
            })
    }

    /// Whether the call bar at the foot of the room list column is on screen. Where it is not
    /// (a call that fills the window, a list that gave its place away), the call's card has
    /// the controls, so mute and leave are in reach at every width.
    pub(crate) fn call_bar_shown(&self) -> bool {
        let slot = self.list_slot();
        !matches!(slot.key, ListKey::Hidden { in_call: false }) && slot.yields.is_none()
    }

    /// Whether the main pane shows a room.
    fn room_is_open(&self) -> bool {
        !self.inner.home_open.get()
            && self.with_state(|s| matches!(s.selection, Selection::Room(_)))
    }

    /// The window width under which the room list gives its place, `None` where it keeps it.
    /// A room in a narrow window takes the list's place: beside the list its lines wrapped
    /// after a few words. The room's Back and the server's entry in the rail bring the list
    /// back. Beside a room and an open panel the list goes first, so the room keeps
    /// `size::main_comfortable()` beside the panel. Elsewhere the list gives way only to an
    /// open panel.
    fn list_yields(&self) -> Option<Breakpoint> {
        self.list_yields_docked(self.dock_key().is_open())
    }

    /// [`Ui::list_yields`] with a side panel open or not.
    fn list_yields_docked(&self, docked: bool) -> Option<Breakpoint> {
        if self.main_is_idle() {
            if docked {
                Some(Breakpoint::ListAlone)
            } else {
                self.overview_has_list().then_some(Breakpoint::ListFolds)
            }
        } else if self.room_is_open() {
            Some(if docked {
                Breakpoint::DockBeside
            } else {
                Breakpoint::ListFolds
            })
        } else {
            docked.then_some(Breakpoint::Narrow)
        }
    }

    /// Whether the pane's overview of a server lists all that its room list does, so the list
    /// may fold away in a narrow window: at 628 the list beside the overview left the page about
    /// 300 pixels and cut its header. Not while the list holds what the overview does not show:
    /// an invite, which is answered in the list, a filter, typed in the list, or a call, whose
    /// controls are at the list's foot.
    fn overview_has_list(&self) -> bool {
        self.room_filter().trim().is_empty()
            && self.with_state(|s| {
                matches!(s.selection, Selection::Homeserver | Selection::Space(_))
                    && s.active_call.is_none()
                    && !visible_rooms(s).iter().any(RoomSummary::is_invited)
            })
    }

    /// The width the room list takes in this window: none where it gave its place away.
    fn list_taken(&self) -> f32 {
        self.list_taken_docked(self.dock_key().is_open())
    }

    /// [`Ui::list_taken`] with a side panel open or not.
    fn list_taken_docked(&self, docked: bool) -> f32 {
        use crate::theme::{size, space};
        let width = self.inner.window.get().0;
        // A page that has the window to itself (Explore, Settings, Home) has no list at all.
        if matches!(self.list_key(), ListKey::Hidden { in_call: false })
            || self
                .list_yields_docked(docked)
                .is_some_and(|under| width < under.width())
        {
            space::none()
        } else {
            size::room_list()
        }
    }

    /// The width the room list takes in this window with no panel open: the room's header
    /// plans its buttons on it, so a panel that opens does not fold away the button that
    /// opened it.
    fn list_taken_bare(&self) -> f32 {
        use crate::theme::{size, space};
        if self.room_is_open() && self.inner.window.get().0 < crate::theme::list_folds() {
            space::none()
        } else {
            size::room_list()
        }
    }

    /// Where an open side panel sits in this window. Beside a room it needs
    /// `theme::room_beside()`, beside a page `theme::page_beside()`. Under that it takes the pane's place and the room list stays.
    pub(crate) fn dock_place(&self) -> DockPlace {
        if self.main_gone() {
            DockPlace::Alone
        } else {
            DockPlace::Beside
        }
    }

    /// The window width under which the main pane gives its place to an open docked panel.
    fn main_yields(&self) -> Breakpoint {
        if self.main_is_idle() {
            Breakpoint::PaneFits
        } else if self.room_is_open() {
            // The list gave its place first (`list_yields`).
            Breakpoint::RoomBeside
        } else {
            // A page (Settings, a space's overview) keeps its narrower least width beside the
            // panel: at the room's it gave way to the panel in a window of 1100.
            Breakpoint::PageBeside
        }
    }

    /// Whether an open docked panel has taken the main pane's place in this window.
    fn main_gone(&self) -> bool {
        self.inner.window.get().0 < self.main_yields().width()
    }

    /// The width inside the docked panel's padding, floored to whole pixels and capped at what
    /// the widest step (the camera view in its ring) needs. It follows the layout of the shell:
    /// `DOCK` beside the main pane, and all the width the rail and the list leave once the
    /// panel has replaced the pane.
    fn dock_room(&self) -> u32 {
        use crate::theme::{ringed, size};
        self.dock_inner(ringed(size::scan_w()))
    }

    /// About how wide the main pane is: the window less the rail, the room list and a docked
    /// panel beside the pane.
    pub(crate) fn main_pane_width(&self) -> f32 {
        use crate::theme::size;
        let width = self.inner.window.get().0;
        let dock = if self.dock_key().is_open() && !self.main_gone() {
            crate::theme::dock_for(width)
        } else {
            0.0
        };
        width - size::sidebar() - self.list_taken() - dock
    }

    /// How wide a mention suggestion row of `field` may be: the picker's width, and in the
    /// thread panel no wider than the panel.
    pub(crate) fn mention_width(&self, field: MentionField) -> f32 {
        use crate::theme::space;
        let most = crate::theme::dialog_form();
        let room = match field {
            MentionField::Room => most.min(self.main_pane_width()),
            MentionField::Thread => most.min(self.dock_span() as f32),
        };
        // Less the list's own padding on both sides.
        room - 2.0 * space::xs()
    }

    /// The width inside the docked panel's padding with no cap: a list in the panel has rows
    /// as wide as the panel, so a mark at a row's end sits at the panel's edge.
    fn dock_span(&self) -> u32 {
        self.dock_inner(f32::MAX)
    }

    fn dock_inner(&self, cap: f32) -> u32 {
        use crate::theme::{size, space};
        let width = self.inner.window.get().0;
        // Only an open panel has a width inside it.
        let dock = if self.main_gone() {
            width - size::sidebar() - self.list_taken_docked(true)
        } else {
            crate::theme::dock_for(width)
        };
        // The panel's rule down its left edge takes its width too.
        let inner = (dock - size::RULE - 2.0 * space::l()).clamp(space::none(), cap);
        inner.floor() as u32
    }

    pub(crate) fn main_slot(&self) -> MainSlot {
        MainSlot {
            key: self.main_key(),
            // Likewise the pane: a panel that fits beside it must not rebuild it, or the
            // composer would lose the keyboard.
            yields: Some(self.main_yields())
                .filter(|under| self.inner.window.get().0 < under.width())
                .filter(|_| self.dock_key().is_open()),
        }
    }

    pub(crate) fn main_key(&self) -> MainKey {
        if self.inner.home_open.get() {
            return MainKey::Home(self.home_key());
        }
        let layout = self.room_layout();
        if self.with_state(|s| matches!(s.selection, Selection::Homeserver | Selection::Space(_)))
            && let Some(key) = self.overview_key()
        {
            return MainKey::Overview(key);
        }
        let (back, forward) = (self.can_back(), self.can_forward());
        let tabs_in_list = self.settings_tabs_in_list();
        self.with_state(|s| match &s.selection {
            Selection::Explore => MainKey::Explore { back, forward },
            Selection::Browse(_) => {
                MainKey::Hierarchy(crate::views::hierarchy::HierarchyKey::of(s, back, forward))
            }
            Selection::Profile => {
                if let Some(id) = self.inner.open_panel.borrow().as_ref() {
                    let info = s.extensions.iter().find(|e| e.id == *id);
                    return MainKey::ExtensionPanel {
                        extension: id.clone(),
                        name: info.map_or_else(|| id.clone(), |e| e.name.clone()),
                        version: info.map(|e| e.version.clone()).unwrap_or_default(),
                        about: info.map(|e| e.description.clone()).unwrap_or_default(),
                        panel: s.panels.iter().find(|p| p.extension == *id).cloned(),
                    };
                }
                MainKey::Profile(
                    active_account(s).cloned().map(|a| (a, s.sync_mode)),
                    self.inner.settings_opened.get(),
                    tabs_in_list,
                )
            }
            Selection::Room(id) => MainKey::Room(
                id.clone(),
                layout,
                s.active_call.as_ref().is_some_and(|c| c.room == *id),
            ),
            Selection::Dms => MainKey::Welcome {
                dms: true,
                empty: visible_rooms(s).is_empty(),
                back,
                forward,
            },
            Selection::Homeserver | Selection::Space(_) => MainKey::Welcome {
                dms: false,
                empty: visible_rooms(s).is_empty(),
                back,
                forward,
            },
        })
    }

    /// The overview of the open server or space, when it has something to list.
    fn overview_key(&self) -> Option<OverviewKey> {
        let (id, title, spaces, pin) = match self.list_key() {
            // The main space gives the homeserver its name. Its pin takes it out of the
            // homeserver's entry and gives it one of its own.
            ListKey::Homeserver { host, main, spaces } => {
                let pin = main.as_ref().map(|main| (main.id.clone(), false));
                let title = main
                    .map(|main| main.name)
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| host.clone());
                (host, title, spaces, pin)
            }
            ListKey::Space {
                id, name, pinned, ..
            } => (
                id.as_str().to_owned(),
                name,
                Vec::new(),
                pinned.map(|pinned| (id, pinned)),
            ),
            _ => return None,
        };
        // The joined rooms of the list, narrowed by its filter as the column is. An invite is
        // answered in the column, where its buttons are. The head counts them all.
        let visible = self.with_state(visible_rooms);
        let all_rooms = visible.iter().filter(|r| !r.is_invited()).count();
        let rooms = self.filtered_rooms(visible);
        let filter = self.inner.room_filter.borrow().trim().to_owned();
        let (rooms, calls) = self.with_state(|s| {
            let rooms: Vec<RoomSummary> = rooms.into_iter().filter(|r| !r.is_invited()).collect();
            let calls: Vec<(RoomId, usize)> = s
                .calls
                .iter()
                .map(|c| (c.room.clone(), c.members.len()))
                .collect();
            (rooms, calls)
        });
        // A homeserver with nothing on it keeps the welcome, which says how to start. An
        // empty space says so and still has its pin.
        if spaces.is_empty() && all_rooms == 0 && pin.is_none() {
            return None;
        }
        let width = {
            use crate::theme::{size, space};
            let column = crate::theme::page_column();
            let pane = self.main_pane_width() - size::GUTTER - 2.0 * space::l();
            // No window yet: the column's own width.
            if self.inner.window.get().0 > 0.0 {
                column.min(pane).max(size::room_list()).floor() as u32
            } else {
                column as u32
            }
        };
        let rooms = rooms
            .iter()
            .map(|room| OverviewRoom {
                id: room.id.clone(),
                name: room.name.clone(),
                avatar: self.avatar_pixels(room.avatar.as_deref()),
                unread: room.unread,
                in_call: calls
                    .iter()
                    .find(|(id, _)| *id == room.id)
                    .map_or(0, |(_, members)| *members),
                line: self.preview_line(room),
                time: room
                    .preview
                    .as_deref()
                    .map(|preview| self.preview_time(preview.timestamp_ms)),
                alias: room.alias.clone(),
                encrypted: room.encrypted,
                marked: room.marked_unread,
                muted: self.with_state(|s| {
                    gacast_core::room_mode(s, &room.id) == Some(gacast_core::NotificationMode::Mute)
                }),
            })
            .collect();
        // The head is the open space's, or on the homeserver its main space's.
        let head = self.with_state(|s| {
            let open = match list_context(s) {
                ListCtx::Space(id) => Some(id),
                ListCtx::Homeserver => gacast_core::main_space(s).map(|main| main.id.clone()),
                _ => None,
            };
            open.and_then(|open| s.spaces.iter().find(|sp| sp.id == open))
                .map(|sp| OverviewHead {
                    space: Some(sp.id.clone()),
                    avatar: sp.avatar.as_ref().and_then(|a| a.thumbnail.clone()),
                    topic: sp.topic.clone(),
                    members: sp.members,
                    can_add: sp.can_add_children,
                    can_invite: sp.can_invite,
                })
                .unwrap_or_default()
        });
        let (back, forward) = (self.can_back(), self.can_forward());
        // No window yet (a test of the bare tree): the list counts as beside the page.
        let list_beside = self.inner.window.get().0 <= 0.0 || self.list_taken_docked(false) > 0.0;
        Some(OverviewKey {
            id,
            title,
            spaces,
            rooms,
            all_rooms,
            filter,
            pin,
            width,
            list_beside,
            head,
            back,
            forward,
        })
    }

    /// The name and encryption state of the open room, from its header, else
    /// from the room list.
    pub(crate) fn header_key(&self) -> HeaderKey {
        let (back, forward) = (self.can_back(), self.can_forward());
        // No window yet: nothing folds.
        let pane = (self.inner.window.get().0 > 0.0).then(|| self.main_pane_width());
        let folded = pane.is_some_and(|pane| pane < crate::theme::size::header_fold());
        // The pane as wide as it is with no side panel open: opening the search or member
        // panel must not fold away the button that opened it.
        let bare = pane.map(|_| {
            use crate::theme::size;
            self.inner.window.get().0 - size::sidebar() - self.list_taken_bare()
        });
        // Whenever the list is off screen beside the room, the header has the button that
        // shows it: the window folded it, it gave its place to an open side panel (at 1100
        // with Members open the only way to another room was closing the panel first), or a
        // call fills a narrow window. The header plans its buttons as if that button were there
        // wherever a panel could take the list's place, so the panel opening does not fold away
        // the button that opened it.
        let list_gone = |docked: bool| match self.list_key() {
            ListKey::Hidden { .. } => {
                self.room_layout().fills() && self.inner.window.get().0 < crate::theme::list_folds()
            }
            _ => self.list_taken_docked(docked) <= 0.0,
        };
        let dock = self.dock_key();
        let dock_open = dock.is_open();
        let person_open = matches!(dock, DockKey::Members(_) | DockKey::User(_));
        let list_folded = pane.is_some() && list_gone(dock_open);
        let list_planned = pane.is_some() && (list_gone(false) || list_gone(true));
        self.with_state(|s| {
            let Selection::Room(id) = &s.selection else {
                return HeaderKey {
                    name: String::new(),
                    encrypted: None,
                    peer: None,
                    members: None,
                    peer_mark: IdentityMark::None,
                    join: None,
                    can_invite: false,
                    folded: false,
                    no_threads: false,
                    crowded: false,
                    no_nav: false,
                    no_forward: false,
                    list_folded: false,
                    list_news: 0,
                    room: None,
                    tag: None,
                    mode: None,
                    marked_unread: false,
                    back,
                    forward,
                };
            };
            let header = s.header.as_ref().filter(|(room, _)| room == id);
            let mut key = HeaderKey {
                name: header.map(|(_, h)| h.name.clone()).unwrap_or_else(|| {
                    s.rooms
                        .iter()
                        .find(|r| r.id == *id)
                        .map(|r| r.name.clone())
                        .unwrap_or_default()
                }),
                encrypted: header.map(|(_, h)| h.encrypted),
                peer: dm_peer(s, id),
                peer_mark: dm_peer(s, id).map_or(IdentityMark::None, |(u, _)| identity_mark(s, &u)),
                members: header.map(|(_, h)| h.members),
                join: join_key(s, id),
                can_invite: s
                    .room_rights
                    .as_ref()
                    .is_some_and(|(r, rights)| r == id && rights.can_invite),
                folded,
                no_threads: false,
                crowded: false,
                no_nav: false,
                no_forward: false,
                list_folded,
                list_news: if list_folded { list_news(s, id) } else { 0 },
                room: Some(id.clone()),
                tag: gacast_core::tag_of(s, id),
                mode: gacast_core::room_mode(s, id),
                marked_unread: s.rooms.iter().any(|r| r.id == *id && r.marked_unread),
                back,
                forward,
            };
            // Search and Threads fold into the room's menu too where the buttons would leave
            // the name less than its least width: in a narrow pane a direct message with a
            // call and its person's button showed its name as "...".
            let planned = |key: &HeaderKey| {
                crate::theme::header_keeps(header_actions(&HeaderKey {
                    list_folded: list_planned,
                    ..key.clone()
                }))
            };
            // The person's button, Members and Invite fold first, then Threads, then Search:
            // at 760 a call's room folded Search with room to spare, and finding a message
            // took a trip through the menu. Last, Back and Forward give way, so the name never
            // shrinks to "...". All on the bare pane as well: a panel that opens must not take
            // away the button that opened it.
            if let Some(bare) = bare {
                key.crowded = bare < planned(&key);
                key.no_threads = bare < planned(&key);
            }
            key.folded |= bare.is_some_and(|pane| pane < planned(&key));
            if let Some(bare) = bare {
                key.no_nav = bare < planned(&key);
            }
            // A panel open beside the room leaves the pane narrower than that plan: at 1100
            // with the search open the name was cut to "gene...". Forward gives way first
            // there, then Back, so the button that opened the panel stays under the pointer,
            // then Members and Invite, unless their panel or a person's is the open one. Back
            // stays where it fits: with both arrows gone the name jumped 90 pixels left and
            // the header lost its way back just because a panel opened.
            if let Some(pane) = pane.filter(|_| dock_open) {
                if !key.no_nav && pane < planned(&key) {
                    if pane
                        >= planned(&key)
                            - crate::theme::header_forward()
                            - crate::theme::header_docked_slack()
                    {
                        key.no_forward = true;
                    } else {
                        key.no_nav = true;
                    }
                }
                let nav = if key.no_nav {
                    crate::theme::header_nav()
                } else if key.no_forward {
                    // The name gives up its slack for Back, not for Members as well.
                    crate::theme::header_forward() + crate::theme::header_docked_slack()
                } else {
                    crate::theme::space::none()
                };
                if !person_open {
                    key.crowded |= pane < planned(&key) - nav;
                }
            }
            // With the room list folded the header starts with the button that shows it. A
            // Forward with nowhere to go made three buttons before the name; it comes back
            // as soon as there is a page to go forward to.
            if key.list_folded && !key.forward {
                key.no_forward = true;
            }
            key
        })
    }

    pub(crate) fn call_bar_key(&self) -> CallBarKey {
        // The card of the open call has the controls in every layout, so they do not move
        // between the card and the bar when the window changes size.
        let in_card =
            self.open_call_room().is_some() && !(self.dock_key().is_open() && self.main_gone());
        self.with_state(|s| CallBarKey {
            in_card,
            call: s.active_call.as_ref().map(|c| BarCall {
                room_name: room_name_of(s, &c.room),
                state: c.state.clone(),
                muted: c.muted,
                deafened: c.deafened,
                camera_on: c.camera_on,
                sharing: c.screen_sharing,
                share_pending: s.pending.contains(&PendingOp::ScreenShare),
                camera_error: s.error_of(PendingOp::Camera).cloned(),
                share_error: s.error_of(PendingOp::ScreenShare).cloned(),
            }),
        })
    }

    /// Shows how loud the microphone is on the call bar's microphone control, with `percent`
    /// from 0 to 100, and whether the user counts as speaking. Only the ring changes: nothing
    /// is rebuilt, so the host may call this every frame.
    pub fn set_mic_level(&self, percent: u8, speaking: bool) {
        let steps = u16::from(crate::theme::MIC_FILL_STEPS);
        let lit = (u16::from(percent.min(100)) * steps + 50) / 100;
        set_if(self.inner.sig.mic_level, lit as u8);
        set_if(self.inner.sig.mic_speaking, speaking && lit > 0);
    }

    /// Shows the microphone meter of Settings, Audio and calls. Only the bars change: nothing
    /// is rebuilt, so the host may call this every frame.
    pub fn set_mic_meter(&self, meter: MicMeter) {
        let sig = &self.inner.sig;
        set_if(sig.meter_input, meter.input.min(100));
        // The gate's meter runs on its slider's scale, so the mark where the gate opens
        // stands right over the Opens at thumb, and a voice at the threshold fills the bar
        // to the thumb.
        set_if(sig.meter_voice, crate::theme::gate_scale(meter.voice));
        set_if(sig.meter_output, meter.output.min(100));
        set_if(sig.meter_open, meter.open);
        set_if(sig.meter_mark, meter.opens_at.map(crate::theme::gate_scale));
        set_if(sig.meter_replay, meter.replay);
    }

    /// Whether the microphone meter shows: Settings is on Audio and calls, and the test runs
    /// or a call is up. The host draws at the level's pace while it does.
    #[must_use]
    pub fn shows_mic_meter(&self) -> bool {
        self.settings_tab() == SettingsTab::Audio
            && self.with_state(|s| s.selection == Selection::Profile && meter_live(s))
    }

    /// Whether the microphone's level shows: a call is joined and the microphone is open. The
    /// host draws at the level's pace while it does.
    #[must_use]
    pub fn shows_mic_level(&self) -> bool {
        self.with_state(|s| {
            s.active_call.as_ref().is_some_and(|c| !c.muted)
                || s.recording
                    .as_ref()
                    .is_some_and(|r| r.phase == gacast_core::RecordPhase::Recording)
        })
    }

    /// Sets the voice recording's meter from the microphone's level in percent.
    pub fn set_record_level(&self, percent: u8) {
        let steps = u16::from(crate::theme::MIC_FILL_STEPS);
        let lit = (u16::from(percent.min(100)) * steps + 50) / 100;
        set_if(self.inner.sig.record_level, lit as u8);
    }

    /// Tells the views how large the window is. The call's layout follows it.
    pub fn set_window_size(&self, width: f32, height: f32) {
        self.inner.window.set((width, height));
        set_if(self.inner.dock_w, crate::theme::dock_for(width));
        if crate::theme::note_window_width(width) {
            self.refresh_all_messages();
        }
    }

    /// The room of the user's call, while that room is open in the pane.
    fn open_call_room(&self) -> Option<RoomId> {
        if self.inner.home_open.get() {
            return None;
        }
        self.with_state(|s| match (&s.selection, &s.active_call) {
            (Selection::Room(open), Some(c)) if *open == c.room => Some(open.clone()),
            _ => None,
        })
    }

    /// The tile the user clicked to show larger, while it is still in the open call.
    pub(crate) fn focused_tile(&self) -> Option<TileId> {
        let focus = self.inner.call_focus.borrow().clone()?;
        self.open_call_room()?;
        self.with_state(|s| {
            let call = s.active_call.as_ref()?;
            let (me, me_device) = own_ids(s);
            focus
                .in_call(call, me.as_deref(), me_device.as_deref())
                .then_some(focus)
        })
    }

    /// How the open room's pane lays out its call and its chat. One tile fills the window
    /// only while it shows a picture: a camera that turns off gives the call back its grid.
    pub(crate) fn room_layout(&self) -> RoomLayout {
        let Some(room) = self.open_call_room() else {
            return RoomLayout::Stacked;
        };
        if self.inner.call_full.get()
            && let Some(tile) = self.focused_tile()
            && self.with_state(|s| s.active_call.as_ref().is_some_and(|c| tile.has_picture(c)))
        {
            return RoomLayout::Full;
        }
        let window = self.inner.window.get();
        if self.inner.call_theater.borrow().as_ref() == Some(&room)
            && crate::stage::theater_fits(window)
        {
            return RoomLayout::Theater {
                chat: self.inner.theater_chat.get() && crate::stage::theater_chat_fits(window),
            };
        }
        // A side panel beside the room takes its width first: the chat goes beside the call
        // only while the rest is as wide as a window that puts it there without the panel.
        if crate::stage::beside(window.0 - self.dock_taken()) {
            RoomLayout::Beside
        } else {
            RoomLayout::Stacked
        }
    }

    /// Width the docked panel takes beside the main pane, 0 while it is closed or has the
    /// pane's place.
    fn dock_taken(&self) -> f32 {
        if self.dock_key().is_open() && !self.main_gone() {
            crate::theme::dock_for(self.inner.window.get().0)
        } else {
            0.0
        }
    }

    pub(crate) fn call_panel_key(&self) -> CallPanelKey {
        let layout = self.room_layout();
        let window = self.inner.window.get();
        // Beside the chat the box follows the tiles too: see `stage::beside_split`.
        let stage = match layout {
            RoomLayout::Beside => None,
            RoomLayout::Theater { chat } => {
                Some(crate::stage::theater_box(window, self.dock_taken(), chat))
            }
            RoomLayout::Full => Some(crate::stage::full_box(window, self.dock_taken())),
            RoomLayout::Stacked => None,
        };
        let docked = self.call_bar_shown();
        // The card has the controls in every layout.
        let bar = self.call_bar_key().call;
        let pane = self.main_pane_width();
        let stacked = crate::stage::stacked_box(window, pane);
        let focus = self.focused_tile();
        self.with_state(|s| {
            let call = match (&s.selection, &s.active_call) {
                (Selection::Room(open), Some(c)) if *open == c.room => {
                    let (me, me_device) = own_ids(s);
                    let mut participants = c.participants.clone();
                    // Our own row follows the Mute button at once; the media layer confirms.
                    for p in &mut participants {
                        if is_own_device(me.as_deref(), me_device.as_deref(), p) {
                            p.muted = c.muted;
                        }
                    }
                    // Only the people in the call: someone else's change redraws nothing.
                    let volumes = s
                        .call_volumes
                        .iter()
                        .filter(|((user, _), _)| participants.iter().any(|p| p.user == *user))
                        .map(|(key, volume)| (key.clone(), *volume))
                        .collect();
                    Some(PanelCall {
                        state: c.state.clone(),
                        participants,
                        camera_on: c.camera_on,
                        sharing: c.screen_sharing,
                        me,
                        me_device,
                        stage,
                        stacked,
                        beside_high: if layout == RoomLayout::Beside {
                            crate::stage::beside_card(window)
                        } else {
                            0
                        },
                        labels: match layout {
                            RoomLayout::Theater { chat } => {
                                crate::stage::theater_labels(window, chat)
                            }
                            RoomLayout::Full => crate::stage::full_labels(window),
                            RoomLayout::Stacked | RoomLayout::Beside => true,
                        },
                        beside_chat: 0,
                        focus,
                        layout,
                        bar,
                        docked,
                        volumes,
                    })
                }
                _ => None,
            };
            let call = call.map(|mut call| {
                if layout == RoomLayout::Beside {
                    let (tiles, large) = crate::views::tile_counts(&call);
                    let split = crate::stage::beside_split(window, pane, tiles, large);
                    call.stage = Some(split.stage);
                    call.beside_chat = split.chat;
                    set_if(self.inner.beside_chat, split.chat as f32);
                }
                call
            });
            let short = layout == RoomLayout::Stacked && crate::stage::stacked_short(window);
            CallPanelKey {
                call,
                folded: self.inner.call_folded.get(),
                short,
            }
        })
    }

    /// Folds the call card above the timeline to its title line, or opens it again.
    pub(crate) fn fold_call(&self, folded: bool) {
        self.inner.call_folded.set(Some(folded));
    }

    /// Puts the open room's call in theater mode, or takes it out.
    pub(crate) fn set_theater(&self, on: bool) {
        *self.inner.call_theater.borrow_mut() = if on { self.open_call_room() } else { None };
        *self.inner.call_view_focus.borrow_mut() = Some(CALL_THEATER_FOCUS.to_owned());
    }

    /// Shows the chat under the call in theater mode, or hides it.
    pub(crate) fn show_theater_chat(&self, shown: bool) {
        self.inner.theater_chat.set(shown);
        *self.inner.call_view_focus.borrow_mut() = Some(CALL_CHAT_FOCUS.to_owned());
    }

    /// Shows `tile` larger than the rest. A click on the tile that already is gives every
    /// tile its own size again.
    pub(crate) fn focus_tile(&self, tile: TileId) {
        let again = self.focused_tile().as_ref() == Some(&tile);
        *self.inner.call_view_focus.borrow_mut() = Some(tile.kept_key());
        if again {
            *self.inner.call_focus.borrow_mut() = None;
            self.inner.call_full.set(false);
        } else {
            *self.inner.call_focus.borrow_mut() = Some(tile);
        }
    }

    /// Lets the focused tile fill the window right of the rail, or gives the call back.
    pub(crate) fn set_call_full(&self, on: bool) {
        self.inner.call_full.set(on);
        *self.inner.call_view_focus.borrow_mut() = Some(
            if on {
                CALL_FULL_LEAVE_FOCUS
            } else {
                CALL_FULL_FOCUS
            }
            .to_owned(),
        );
    }

    /// Escape: a tile that fills the window gives it back, then theater mode ends.
    fn escape_call_view(&self) -> bool {
        match self.room_layout() {
            RoomLayout::Full => {
                self.set_call_full(false);
                true
            }
            RoomLayout::Theater { .. } => {
                self.set_theater(false);
                true
            }
            RoomLayout::Stacked | RoomLayout::Beside => false,
        }
    }

    pub(crate) fn notifications_key(&self) -> NotificationsKey {
        self.with_state(|s| NotificationsKey {
            rules: s.push_rules.clone(),
        })
    }

    pub(crate) fn audio_key(&self) -> AudioKey {
        let open = self.inner.device_open.get();
        self.with_state(|s| AudioKey {
            open,
            audio: s.audio.clone(),
            video: s.video.clone(),
            preview: s.camera_preview,
            preview_error: s.error_of(PendingOp::CameraPreview).cloned(),
            mic_test: s.mic_test,
            mic_test_error: s.error_of(PendingOp::MicTest).cloned(),
            call_mic: s.call_holds_mic(),
            meter: meter_live(s),
            call_server: s.call_server.clone(),
            advertised: s.call_advertised,
            echo_profile: s.echo_profile().cloned(),
            echo_running: s.echo_setup_running(),
        })
    }

    pub(crate) fn echo_key(&self) -> EchoKey {
        self.with_state(|s| EchoKey {
            devices: s.echo_devices(),
            profile: s.echo_profile().cloned(),
            others: s.other_echo_profiles().cloned().collect(),
            run: s.echo.run.clone(),
            call: s.call_holds_mic(),
            details: self.inner.echo_details.get(),
        })
    }

    /// Shows or hides what the echo setup measured under the profile's verdict.
    pub(crate) fn toggle_echo_details(&self) {
        let open = self.inner.echo_details.get();
        self.inner.echo_details.set(!open);
    }

    /// Whether the page of the echo setup shows in place of Audio and calls.
    pub(crate) fn echo_page(&self) -> bool {
        self.inner.echo_page.get()
            && self.settings_tab() == SettingsTab::Audio
            && self.inner.open_panel.borrow().is_none()
    }

    /// Opens the page of the echo setup, a step under Audio and calls.
    pub fn open_echo_setup(&self) {
        self.go_to_settings_place(SettingsPlace::EchoSetup);
    }

    /// What the top of the room list says: a verification request nobody answered yet, and on
    /// the DM list that this session is not verified.
    pub(crate) fn list_banner_key(&self) -> ListBannerKey {
        self.with_state(|s| ListBannerKey {
            unverified: s.selection == gacast_core::Selection::Dms && s.trust.session_unverified(),
            // Once the panel is open the request is being answered there.
            request: if s.side_panel == Some(gacast_core::SidePanel::Verification) {
                None
            } else {
                s.active_notices().find_map(|n| match &n.kind {
                    NoticeKind::VerificationRequest {
                        user,
                        self_verification,
                    } if *self_verification => Some((
                        s.trust
                            .verification
                            .as_ref()
                            .and_then(|v| v.other_device.as_deref())
                            .map(|id| crate::views::session_label(s, id))
                            .unwrap_or_default(),
                        true,
                    )),
                    NoticeKind::VerificationRequest { user, .. } => {
                        Some((display_name_of(s, user), false))
                    }
                    _ => None,
                })
            },
        })
    }

    /// Whether this session lacks the trust of an existing identity.
    pub(crate) fn session_unverified(&self) -> bool {
        self.with_state(|s| s.trust.session_unverified())
    }

    /// The last verification request and how it is going.
    pub(crate) fn verify_status(&self) -> VerifyStatus {
        let target = self.inner.verify_target.borrow().clone();
        self.with_state(|s| VerifyStatus {
            target,
            busy: s.pending.contains(&PendingOp::RequestVerification),
            error: s.error_of(PendingOp::RequestVerification).cloned(),
        })
    }

    /// The app is locked: only the lock screen shows.
    pub(crate) fn locked(&self) -> bool {
        self.with_state(|s| s.lock.locked)
    }

    /// `Some(muted)` while a call is joined.
    pub(crate) fn lock_call_key(&self) -> Option<bool> {
        self.with_state(|s| s.active_call.as_ref().map(|c| c.muted))
    }

    pub(crate) fn update_key(&self) -> gacast_core::UpdateState {
        self.with_state(|s| s.update.clone())
    }

    pub(crate) fn lock_key(&self) -> LockKey {
        self.with_state(|s| LockKey {
            enabled: s.lock.enabled,
            idle_minutes: s.lock.idle_minutes,
            method: s.lock.method.clone(),
            has_passphrase: s.lock.has_passphrase,
            serial: self.inner.lock_serial.get(),
        })
    }

    pub(crate) fn storage_key(&self) -> StorageKey {
        self.with_state(|s| StorageKey {
            used: s.storage.used,
            has_passphrase: s.storage.has_passphrase,
            error: s.storage.error.clone(),
            serial: self.inner.storage_serial.get(),
        })
    }

    /// Refuses a change of the lock with `why` and rebuilds the card, so the switch shows what
    /// is true.
    pub(crate) fn refuse_lock(&self, why: Message) {
        self.inner.sig.lock_local.set(Some(why));
        self.inner.lock_serial.set(self.inner.lock_serial.get() + 1);
    }

    /// Shows or hides the passphrase field of the lock screen.
    pub(crate) fn set_lock_pass_open(&self, open: bool) {
        self.inner.lock_pass_open.set(open);
        self.inner.forms.borrow_mut().lock_pass.clear();
    }

    /// Sends the passphrase typed on the lock screen.
    pub(crate) fn submit_unlock_passphrase(&self) {
        let typed = Zeroizing::new(std::mem::take(&mut self.inner.forms.borrow_mut().lock_pass));
        if typed.is_empty() {
            return;
        }
        self.dispatch(Command::UnlockWithPassphrase(typed));
    }

    /// Checks the two fields of Security and sends the new lock passphrase.
    pub(crate) fn submit_lock_passphrase(&self) {
        let inner = &self.inner;
        let (one, two) = {
            let forms = inner.forms.borrow();
            (
                Zeroizing::new(forms.lock_new.clone()),
                Zeroizing::new(forms.lock_confirm.clone()),
            )
        };
        let local = &inner.sig.lock_local;
        if one.is_empty() {
            local.set(Some(Message::new("lock.need_passphrase")));
        } else if one.chars().count() < size::MIN_PASSPHRASE {
            local.set(Some(
                Message::new("passphrase.short").with("min", size::MIN_PASSPHRASE),
            ));
        } else if one != two {
            local.set(Some(Message::new("passphrase.differ")));
        } else {
            local.set(None);
            self.clear_lock_form();
            self.dispatch(Command::SetLockPassphrase(Some(one)));
        }
    }

    /// Removes the lock passphrase.
    pub(crate) fn remove_lock_passphrase(&self) {
        self.inner.sig.lock_local.set(None);
        self.clear_lock_form();
        self.dispatch(Command::SetLockPassphrase(None));
    }

    /// Sets the storage passphrase where there is none, or changes it. Checks the fields first.
    pub(crate) fn submit_storage_passphrase(&self) {
        let inner = &self.inner;
        let (current, one, two) = {
            let forms = inner.forms.borrow();
            (
                Zeroizing::new(forms.storage_current.clone()),
                Zeroizing::new(forms.storage_new.clone()),
                Zeroizing::new(forms.storage_confirm.clone()),
            )
        };
        let has_passphrase = self.with_state(|s| s.storage.has_passphrase);
        let local = &inner.sig.storage_local;
        if has_passphrase && current.is_empty() {
            local.set(Some(Message::new("storage.need_current")));
        } else if one.is_empty() {
            local.set(Some(Message::new("passphrase.need")));
        } else if one.chars().count() < size::MIN_PASSPHRASE {
            local.set(Some(
                Message::new("passphrase.short").with("min", size::MIN_PASSPHRASE),
            ));
        } else if one != two {
            local.set(Some(Message::new("passphrase.differ")));
        } else {
            local.set(None);
            self.clear_storage_form();
            self.dispatch(if has_passphrase {
                Command::ChangeStoragePassphrase { current, new: one }
            } else {
                Command::SetStoragePassphrase(one)
            });
        }
    }

    /// Removes the storage passphrase. The first click asks to confirm, the second sends it.
    pub(crate) fn remove_storage_passphrase(&self) {
        let inner = &self.inner;
        let current = Zeroizing::new(inner.forms.borrow().storage_current.clone());
        let local = &inner.sig.storage_local;
        if current.is_empty() {
            local.set(Some(Message::new("storage.need_current")));
        } else if !inner.storage_confirm_remove.get() {
            // The card is not rebuilt, so what was typed stays in the field.
            local.set(Some(Message::new("storage.confirm_remove")));
            inner.storage_confirm_remove.set(true);
        } else {
            local.set(None);
            inner.storage_confirm_remove.set(false);
            self.clear_storage_form();
            self.dispatch(Command::RemoveStoragePassphrase { current });
        }
    }

    /// Empties the Storage card's fields and rebuilds it.
    fn clear_storage_form(&self) {
        let mut forms = self.inner.forms.borrow_mut();
        forms.storage_current.zeroize();
        forms.storage_new.zeroize();
        forms.storage_confirm.zeroize();
        self.inner
            .storage_serial
            .set(self.inner.storage_serial.get() + 1);
    }

    /// Empties the passphrase form and rebuilds it.
    fn clear_lock_form(&self) {
        let mut forms = self.inner.forms.borrow_mut();
        forms.lock_new.zeroize();
        forms.lock_confirm.zeroize();
        self.inner.lock_serial.set(self.inner.lock_serial.get() + 1);
    }

    /// `None` when no account is signed in.
    pub(crate) fn password_key(&self) -> Option<PasswordKey> {
        self.with_state(|s| {
            Some(PasswordKey {
                sign_in: active_account(s)?.sign_in,
                step: s.password.clone(),
            })
        })
    }

    /// `None` when no account is signed in.
    pub(crate) fn identity_key(&self) -> Option<IdentityKey> {
        self.with_state(|s| {
            let account = active_account(s)?;
            Some(IdentityKey {
                name: account.display_name.clone().unwrap_or_default(),
                label: profile_label(account),
                seed: account.id.as_str().to_owned(),
                has_avatar: s.account_avatars.contains_key(&account.id),
                avatar: own_thumbnail(s),
                name_pending: s.pending.contains(&PendingOp::SetDisplayName),
                avatar_pending: s.pending.contains(&PendingOp::SetAvatar),
                name_error: s.error_of(PendingOp::SetDisplayName).cloned(),
                avatar_error: s.error_of(PendingOp::SetAvatar).cloned(),
            })
        })
    }

    /// Checks the display name typed in Account and sends it. An empty or too long name stays
    /// here, with the reason beside Save.
    pub(crate) fn submit_display_name(&self) {
        let name = self
            .inner
            .forms
            .borrow()
            .profile_name
            .clone()
            .unwrap_or_default();
        let local = &self.inner.sig.profile_name_local;
        match gacast_core::display_name_problem(&name) {
            Some(gacast_core::NameProblem::Empty) => {
                local.set(Some(Message::new("identity.need_name")));
            }
            Some(gacast_core::NameProblem::TooLong) => local.set(Some(
                Message::new("identity.too_long")
                    .with("max", gacast_core::MAX_DISPLAY_NAME.to_string()),
            )),
            None => {
                local.set(None);
                self.dispatch(Command::SetDisplayName(name));
            }
        }
    }

    pub(crate) fn export_key(&self) -> ExportKey {
        self.with_state(|s| ExportKey {
            state: s.export.clone(),
            error: s.error_of(PendingOp::ExportData).cloned(),
        })
    }

    /// Checks the Password form of Account and sends the change. An account that signed in
    /// with a password gives the old one. One that came through an identity provider has
    /// none, and confirms in the browser.
    pub(crate) fn submit_password(&self) {
        let inner = &self.inner;
        let needs_current =
            self.with_state(|s| active_account(s).map(|a| a.sign_in)) == Some(SignIn::Password);
        let (current, new, confirm) = {
            let forms = inner.forms.borrow();
            (
                Zeroizing::new(forms.pw_current.clone()),
                Zeroizing::new(forms.pw_new.clone()),
                Zeroizing::new(forms.pw_confirm.clone()),
            )
        };
        let local = &inner.sig.password_local;
        if needs_current && current.is_empty() {
            local.set(Some(Message::new("password.need_current")));
        } else if new.is_empty() {
            local.set(Some(Message::new("password.need_new")));
        } else if new != confirm {
            local.set(Some(Message::new("password.differ")));
        } else if needs_current && new == current {
            local.set(Some(Message::new("password.same")));
        } else {
            local.set(None);
            self.dispatch(Command::ChangePassword {
                current: needs_current.then_some(current),
                new,
            });
        }
    }

    /// Forgets what was typed into the Password form.
    pub(crate) fn clear_password_form(&self) {
        let mut forms = self.inner.forms.borrow_mut();
        forms.pw_current.zeroize();
        forms.pw_new.zeroize();
        forms.pw_confirm.zeroize();
    }

    pub(crate) fn card_key(&self) -> CardKey {
        CardKey {
            shown: self.session_unverified(),
            verify: self.verify_status(),
        }
    }

    pub(crate) fn sessions_key(&self) -> SessionsKey {
        SessionsKey {
            sessions: self.with_state(|s| s.trust.sessions.clone()),
            verify: self.verify_status(),
        }
    }

    pub(crate) fn link_key(&self) -> LinkKey {
        LinkKey {
            offered: self.with_state(|s| s.qr_login_offered),
            state: self.with_state(|s| s.link_device.clone()),
            message: self.said(self.inner.sig.link_local.get().as_ref()),
            scan: self.with_state(|s| scan_key(s, QrPurpose::LinkDevice)),
        }
    }

    /// Sends the check code typed on the QR screen or in the device link.
    /// Anything but one or two digits stays here with a hint.
    pub(crate) fn submit_check_code(&self, link: bool) {
        let hint = if link {
            self.inner.sig.link_local
        } else {
            self.inner.sig.login_local
        };
        let typed = self.inner.forms.borrow().check_code.trim().to_owned();
        let code = typed
            .parse::<u8>()
            .ok()
            .filter(|c| *c <= 99 && typed.chars().all(|c| c.is_ascii_digit()));
        match code {
            Some(code) => {
                hint.set(None);
                self.inner.forms.borrow_mut().check_code.clear();
                self.dispatch(Command::SubmitCheckCode { flow: 0, code });
            }
            None => hint.set(Some(Message::new("login.check_code_bad"))),
        }
    }

    pub(crate) fn recovery_key(&self) -> RecoveryKey {
        let unverified = self.session_unverified();
        let verifying = self.with_state(|s| s.pending.contains(&PendingOp::RequestVerification));
        let asking = self.inner.recover_open.get() && self.inner.recover_dehydrate.get();
        self.with_state(|s| {
            let action = |op: PendingOp, busy: &'static str| Action {
                busy: s.pending.contains(&op).then_some(busy),
                error: s.error_of(op).cloned(),
            };
            let setup = action(PendingOp::SetupRecovery, "trust.busy_setup");
            let reset = action(PendingOp::ResetRecoveryKey, "trust.busy_reset");
            let dehydrate = action(PendingOp::SetDehydration, "trust.dehydration_busy");
            RecoveryKey {
                dehydration: s.trust.dehydration,
                rotating: s.trust.dehydration_rotating,
                dehydrate,
                asking,
                recovery: s.trust.recovery,
                cross_signing: s.trust.cross_signing,
                unverified,
                locked: verifying || setup.busy.is_some() || reset.busy.is_some(),
                setup,
                reset,
            }
        })
    }

    pub(crate) fn room_banner_key(&self) -> RoomBannerKey {
        let verify = self.verify_status();
        self.with_state(|s| RoomBannerKey {
            verify,
            unverified: s.trust.session_unverified(),
            warnings: s
                .trust
                .identity_warnings
                .iter()
                .map(|user| {
                    (
                        user.clone(),
                        display_name_of(s, user),
                        s.trust.identity_was_verified.contains(user),
                    )
                })
                .collect(),
            acknowledge_error: s.error_of(PendingOp::PinIdentity).cloned(),
            withdraw_error: s.error_of(PendingOp::WithdrawVerification).cloned(),
            panel_user: match &s.side_panel {
                Some(SidePanel::User(user)) => Some(user.clone()),
                _ => None,
            },
        })
    }

    pub(crate) fn extensions_key(&self) -> ExtensionsKey {
        let serial = self.inner.ext_add_serial.get();
        self.with_state(|s| {
            let mut rooms: Vec<(RoomId, String)> = Vec::new();
            for room in s
                .extensions
                .iter()
                .flat_map(|e| e.capabilities.iter().flat_map(|g| g.rooms.iter()))
            {
                if !rooms.iter().any(|(id, _)| id == room) {
                    rooms.push((room.clone(), room_name_of(s, room)));
                }
            }
            ExtensionsKey {
                extensions: s.extensions.clone(),
                rooms,
                panels: s.panels.iter().map(|p| p.extension.clone()).collect(),
                add: Action {
                    busy: s
                        .pending
                        .contains(&PendingOp::AddExtension)
                        .then_some("ext.adding"),
                    error: s.error_of(PendingOp::AddExtension).cloned(),
                },
                serial,
            }
        })
    }

    fn picker_key(&self) -> Option<PickerKey> {
        let (id, capability) = self.inner.ext_picker.borrow().clone()?;
        self.with_state(|s| {
            let ext = s.extensions.iter().find(|e| e.id == id)?;
            let grant = ext
                .capabilities
                .iter()
                .find(|g| g.capability == capability)?;
            let joined = s
                .rooms
                .iter()
                .filter(|r| r.membership == Membership::Joined);
            Some(PickerKey {
                extension: id,
                name: ext.name.clone(),
                capability,
                offered: joined.clone().count(),
                chosen: joined.filter(|r| grant.rooms.contains(&r.id)).count() as u64,
            })
        })
    }

    /// The rooms of the open room picker under its filter.
    pub(crate) fn picker_rows_key(&self) -> Option<PickerRowsKey> {
        let (id, capability) = self.inner.ext_picker.borrow().clone()?;
        let filter = self.room_picker_filter().trim().to_lowercase();
        self.with_state(|s| {
            let ext = s.extensions.iter().find(|e| e.id == id)?;
            let grant = ext
                .capabilities
                .iter()
                .find(|g| g.capability == capability)?;
            let joined = s
                .rooms
                .iter()
                .filter(|r| r.membership == Membership::Joined);
            // Direct messages first, then the rooms, each in the list's order: the dialog
            // shows them under a heading each.
            let mut rooms: Vec<_> = joined
                .clone()
                .filter(|r| filter.is_empty() || r.name.to_lowercase().contains(&filter))
                .map(|r| {
                    (
                        r.id.clone(),
                        r.name.clone(),
                        grant.rooms.contains(&r.id),
                        r.is_dm,
                    )
                })
                .collect();
            rooms.sort_by_key(|r| !r.3);
            Some(PickerRowsKey {
                extension: id,
                capability,
                rooms,
                offered: joined.count(),
            })
        })
    }

    fn confirm_key(&self) -> Option<ConfirmKey> {
        let (id, capability, room) = self.inner.ext_confirm.borrow().clone()?;
        self.with_state(|s| {
            let ext = s.extensions.iter().find(|e| e.id == id)?;
            Some(ConfirmKey {
                extension: id,
                name: ext.name.clone(),
                capability,
                room: room.map(|r| {
                    let name = room_name_of(s, &r);
                    (r, name)
                }),
            })
        })
    }

    pub(crate) fn overlay_key(&self) -> OverlayKey {
        if self.locked() {
            return OverlayKey::locked();
        }
        let mut key = OverlayKey {
            add_open: self.inner.add_open.get(),
            dm_open: self.inner.dm_open.get(),
            switcher: self.inner.switcher_open.get(),
            room: self.room_key(),
            passphrase: self.inner.passphrase.borrow().as_ref().map(|p| p.serial),
            sign_out: self.inner.sign_out.borrow().clone(),
            recover_open: self.inner.recover_open.get(),
            recovery_key: self.with_state(|s| s.trust.recovery_key.is_some()),
            ext_picker: self.picker_key(),
            ext_confirm: self.confirm_key(),
            screen_picker: self
                .with_state(|s| s.screen_sources.clone().filter(|_| s.active_call.is_some())),
            layout_ask: self.inner.layout_ask.borrow().clone(),
            delete_message: self.delete_ask_key(),
            edit_history: self.edit_history_key(),
            enlarged: self.enlarged_key(),
            forward: self.forward_key(),
            paste: self.paste_key(),
            location: self.location_key(),
            moderation: self.moderation_key(),
            report: self.report_key(),
            space_children: self.space_children_key(),
            ignore: self.ignore_key(),
            poll: self.poll_key(),
            power: self.power_key(),
            knock: self.knock_key(),
            leave: self.with_state(|s| s.leave.clone()),
            invite: self.invite_key(),
            room_settings: self.room_settings_key(),
            keys: self.key_dialog_key(),
            deactivate: self.deactivate_key(),
            logs: self.log_view_key(),
            locked: false,
            window: None,
        };
        // A dialog stands a share of the window's height under its top, in the middle of its
        // width, and the forms of some are as tall as the window allows: any open dialog
        // follows the window's size.
        let closed = OverlayKey {
            locked: false,
            ..OverlayKey::locked()
        };
        if key != closed {
            let (width, height) = self.inner.window.get();
            key.window = Some((
                width.max(0.0).floor() as u32,
                height.max(0.0).floor() as u32,
            ));
        }
        key
    }

    /// What the docked panel shows. An incoming request is a notice and opens nothing: the panel
    /// opens when the user accepts it, or asks to verify.
    pub(crate) fn dock_key(&self) -> DockKey {
        if self.locked() || !self.signed_in() {
            return DockKey::Closed;
        }
        self.with_state(|s| {
            // The open room's name, while a panel has taken the room's place and its header.
            let alone_name = || {
                (self.dock_place() == DockPlace::Alone)
                    .then(|| match &s.selection {
                        Selection::Room(open) => s
                            .rooms
                            .iter()
                            .find(|r| r.id == *open)
                            .map(|r| r.name.clone())
                            .filter(|n| !n.trim().is_empty()),
                        _ => None,
                    })
                    .flatten()
            };
            self.dock_key_of(s, alone_name)
        })
    }

    fn dock_key_of(&self, s: &AppState, alone_name: impl Fn() -> Option<String>) -> DockKey {
        match &s.side_panel {
            None => DockKey::Closed,
            Some(SidePanel::User(user)) => {
                let verify = self.verify_status();
                let own = s
                    .active_account
                    .as_ref()
                    .is_some_and(|a| a.as_str() == user.as_str());
                DockKey::User(Box::new(UserDock {
                    user: user.clone(),
                    name: person_name(s, user),
                    peer_verification: s.peer_verification,
                    own,
                    mark: identity_mark(s, user),
                    identity: s.identity(user).cloned(),
                    violation: s.user_violation(user),
                    verify: verify.of(&verify_target_user(user)),
                    busy: verify.busy,
                    withdraw_error: s.error_of(PendingOp::WithdrawVerification).cloned(),
                    pin_error: s.error_of(PendingOp::PinIdentity).cloned(),
                    ignored: s.ignored_users.contains(user),
                    place: self.dock_place(),
                    room: self.dock_span(),
                    may_change_role: s
                        .moderation
                        .as_ref()
                        .filter(|m| self.open_room().as_ref() == Some(&m.room))
                        .is_none_or(|m| m.own > m.users_default && (own || m.own > m.level(user))),
                    presence: gacast_core::presence_of(s, user).copied(),
                    minute: if gacast_core::presence_of(s, user).is_some() {
                        self.presence_minute()
                    } else {
                        0
                    },
                    avatar: if own {
                        own_thumbnail(s)
                    } else {
                        self.avatar_pixels(avatars::person_avatar(s, user).as_deref())
                    },
                }))
            }
            Some(SidePanel::Members) => DockKey::Members(Box::new(MembersDock {
                members: s
                    .open_members()
                    .map(|list| list.iter().map(|m| member_row(s, m)).collect()),
                banned: s
                    .moderation
                    .as_ref()
                    .map(|m| m.banned.iter().map(|b| member_row(s, b)).collect())
                    .unwrap_or_default(),
                requests: self.requests_key(),
                place: self.dock_place(),
                room: self.dock_span(),
                can_invite: s.room_rights.as_ref().is_some_and(|(_, r)| r.can_invite),
                room_name: alone_name(),
            })),
            Some(SidePanel::Thread { root }) => match &s.timeline {
                Some((room, _)) => DockKey::Thread(Box::new(ThreadDock {
                    room_id: room.clone(),
                    root: root.clone(),
                    serial: self.inner.forms.borrow().thread_serial,
                    place: self.dock_place(),
                    room: self.dock_span(),
                    replaced: gacast_core::successor_of(s, room).is_some(),
                    emoji: self.inner.emoji_open.get() && self.inner.emoji_thread.get(),
                    spoiler: self.inner.thread_spoiler.get(),
                    room_name: alone_name(),
                    recording: s
                        .recording
                        .clone()
                        .filter(|r| r.room == *room && r.thread.as_ref() == Some(root))
                        .map(|mut r| {
                            r.elapsed_ms = r.elapsed_ms / 1000 * 1000;
                            r
                        }),
                })),
                None => DockKey::Closed,
            },
            Some(SidePanel::Threads) => DockKey::Threads(Box::new(ThreadsDock {
                rows: match (&s.threads, &s.timeline) {
                    (Some((room, rows)), Some((open, _))) if room == open => Some(rows.clone()),
                    _ => None,
                },
                paging: s.threads_paging,
                place: self.dock_place(),
                room: self.dock_span(),
                room_name: alone_name(),
            })),
            Some(SidePanel::Search) => {
                let search = match (&s.room_search, &s.timeline) {
                    (Some(search), Some((open, _))) if search.room == *open => Some(search),
                    _ => None,
                };
                // The jump shows here when it goes to one of the hits.
                let jump = s.jump.as_ref().filter(|j| {
                    search.is_some_and(|x| {
                        x.room == j.room && x.hits.iter().any(|h| *h.jump_target() == j.event)
                    })
                });
                DockKey::Search(Box::new(SearchDock {
                    search: search.cloned(),
                    pending: s.pending.contains(&PendingOp::SearchRoom),
                    error: s.error_of(PendingOp::SearchRoom).cloned(),
                    jumping: jump.is_some_and(|j| j.error.is_none()),
                    jump_error: jump.and_then(|j| j.error.clone()),
                    jump_event: jump.map(|j| j.event.clone()),
                    place: self.dock_place(),
                    room: self.dock_span(),
                    // Always: the search is of this room only, which the title says beside a
                    // header that may have cut the room's name short.
                    room_name: s
                        .timeline
                        .as_ref()
                        .and_then(|(open, _)| s.rooms.iter().find(|r| r.id == *open))
                        .map(|r| r.name.clone())
                        .filter(|n| !n.trim().is_empty()),
                }))
            }
            Some(SidePanel::Verification) => DockKey::Verification(Box::new(VerifyDock {
                flow: s.trust.verification.clone(),
                show_qr: self.inner.qr_shown.get()
                    && matches!(
                        &s.trust.verification,
                        Some(v) if matches!(v.phase, VerificationPhase::QrShown { .. })
                    ),
                scan: scan_key(s, QrPurpose::Verification),
                place: self.dock_place(),
                room: self.dock_room(),
                span: self.dock_span(),
            })),
        }
    }

    // ---- mirrors ----

    /// Brings the sidebar's servers in line with core: the spaces that have an entry there.
    /// Entries that come in at the end are added as rows of their own, so the rows above
    /// keep their widgets.
    fn sync_servers(&self) {
        let want = self.with_state(gacast_core::rail_spaces);
        let have = self.inner.servers.values();
        if want == have {
            return;
        }
        let servers = &self.inner.servers;
        if want.is_empty() {
            servers.reset(&[]);
            return;
        }
        let mut now = have;
        for index in (0..now.len()).rev() {
            if !want.iter().any(|space| space.id == now[index].id) {
                servers.apply(&gacast_core::ListDiff::Remove { index });
                now.remove(index);
            }
        }
        // The entries that stay changed places: the user moved one.
        let stay = want
            .iter()
            .filter(|space| now.iter().any(|n| n.id == space.id))
            .map(|space| &space.id);
        if !stay.eq(now.iter().map(|space| &space.id)) {
            servers.reset(&want);
            return;
        }
        for (index, space) in want.iter().enumerate() {
            if now.get(index).map(|n| &n.id) != Some(&space.id) {
                servers.apply(&gacast_core::ListDiff::Insert {
                    index,
                    value: space.clone(),
                });
                now.insert(index, space.clone());
            } else if now[index] != *space {
                servers.apply(&gacast_core::ListDiff::Set {
                    index,
                    value: space.clone(),
                });
            }
        }
    }

    fn reload_all(&self) {
        let (spaces, explore) =
            self.with_state(|s| (gacast_core::rail_spaces(s), s.explore.rooms.clone()));
        self.inner.servers.reset(&spaces);
        self.inner.explore.reset(&explore);
        self.reload_scalars();
        self.reconcile_lists();
    }

    fn reload_scalars(&self) {
        self.refresh_countdown();
        let sig = self.inner.sig;
        let state = self.inner.core.borrow();
        let s = &state.state;
        let (pending, error) = match &s.auth {
            AuthState::SignedOut { pending, error } => (*pending, self.said(error.as_ref())),
            // Checking the server shows on the server screen. The waiting and
            // device screens have no pending line.
            AuthState::Discovering { .. } => (true, String::new()),
            AuthState::WaitingForBrowser { .. }
            | AuthState::DeviceGrant { .. }
            | AuthState::QrLogin { .. } => (false, String::new()),
            AuthState::Choose { error, .. } => (
                s.pending.contains(&PendingOp::Login) || s.pending.contains(&PendingOp::Register),
                self.said(error.as_ref()),
            ),
            AuthState::Register { error, .. } => (
                s.pending.contains(&PendingOp::Register),
                self.said(error.as_ref()),
            ),
            AuthState::Ready | AuthState::Restoring => (false, String::new()),
        };
        set_if(sig.login_pending, pending);
        set_if(sig.login_error, error);

        set_if(sig.join_pending, s.pending.contains(&PendingOp::Join));
        set_if(sig.dm_pending, s.pending.contains(&PendingOp::CreateDm));
        set_if(sig.room_pending, s.pending.contains(&PendingOp::CreateRoom));
        if let Selection::Room(id) = &s.selection {
            let mut listed = self.inner.room_listed.borrow_mut();
            if s.rooms.iter().any(|r| &r.id == id) {
                *listed = Some(id.clone());
            } else if listed.as_ref() != Some(id) {
                *listed = None;
            }
        }
        let was_listed = self.inner.room_listed.borrow().clone();
        let block = match &s.selection {
            Selection::Room(id)
                if was_listed.as_ref() == Some(id) && !s.rooms.iter().any(|r| &r.id == id) =>
            {
                self.t("timeline.gone")
            }
            Selection::Room(id) if !matches!(&s.timeline, Some((open, _)) if open == id) => {
                self.t("timeline.loading_room")
            }
            Selection::Room(id) if gacast_core::successor_of(s, id).is_some() => {
                self.t("tombstone.composer")
            }
            _ => String::new(),
        };
        set_if(sig.composer_block, block);
        let error = |ops: &[PendingOp]| self.said(ops.iter().find_map(|op| s.error_of(*op)));
        set_if(sig.last_error, error(&[PendingOp::Join]));
        set_if(sig.dm_error, error(&[PendingOp::CreateDm]));
        // A taken address is the Address field's problem, when the form has that field. Every
        // other failure of the server has no field and shows at the foot of the dialog.
        let create_error = s.error_of(PendingOp::CreateRoom);
        let taken = create_error
            .filter(|m| m.id() == "err.room_in_use")
            .filter(|_| self.inner.room_form.borrow().shape.access == Access::Public);
        set_if(
            sig.room_error,
            if taken.is_some() {
                String::new()
            } else {
                self.said(create_error)
            },
        );
        let attempted = self.inner.room_form.borrow().attempted;
        let problem = match (&s.room_problem, taken) {
            (Some(p), _) if attempted => (Some(p.field), self.m(&p.message)),
            (_, Some(message)) => (Some(RoomField::Alias), self.m(message)),
            _ => (None, String::new()),
        };
        set_if(sig.room_problem, problem);
        set_if(
            sig.signout_pending,
            s.pending.contains(&PendingOp::SignOutSession),
        );
        set_if(sig.signout_error, error(&[PendingOp::SignOutSession]));
        let recover_op = if self.inner.recover_dehydrate.get() {
            PendingOp::SetDehydration
        } else {
            PendingOp::RecoverKey
        };
        set_if(sig.recover_pending, s.pending.contains(&recover_op));
        set_if(sig.recover_error, error(&[recover_op]));
        set_if(
            sig.password_pending,
            s.pending.contains(&PendingOp::ChangePassword),
        );
        set_if(sig.password_error, error(&[PendingOp::ChangePassword]));
        set_if(sig.dm_unread, s.dm_unread);
        set_if(sig.space_unread, space_unread(s));
        set_if(sig.notices_unread, s.unread_notices());
        set_if(sig.sync, self.sync_text(&s.sync));
        // A person reached from the member list keeps Members open; a thread keeps Threads.
        if !matches!(s.side_panel, Some(gacast_core::SidePanel::User(_))) {
            self.inner.user_from_members.set(false);
        }
        set_if(
            sig.members_open,
            s.side_panel == Some(gacast_core::SidePanel::Members)
                || (matches!(s.side_panel, Some(gacast_core::SidePanel::User(_)))
                    && self.inner.user_from_members.get()),
        );
        set_if(
            sig.threads_open,
            matches!(
                s.side_panel,
                Some(gacast_core::SidePanel::Threads | gacast_core::SidePanel::Thread { .. })
            ),
        );
        set_if(
            sig.search_open,
            s.side_panel == Some(gacast_core::SidePanel::Search),
        );
        set_if(
            sig.browse_open,
            matches!(s.selection, Selection::Browse(_)) && !self.inner.home_open.get(),
        );
        set_if(sig.explore_loaded, s.explore.loaded);
        set_if(
            sig.explore_pending,
            s.pending.contains(&PendingOp::SearchExplore),
        );
        set_if(sig.explore_error, error(&[PendingOp::SearchExplore]));
    }

    /// Brings rooms and timeline in line with state and selection.
    fn reconcile_lists(&self) {
        let inner = &self.inner;
        // The home page is a destination of its own: while it shows, no space carries the
        // rail's selection bar.
        let home = inner.home_open.get();
        let Seen {
            visible,
            timeline,
            selected_space,
            selected_room,
        } = self.with_state(|s| Seen {
            visible: visible_rooms(s),
            timeline: s.timeline.clone(),
            selected_space: match list_context(s) {
                ListCtx::Space(id) if !home => Some(id),
                _ => None,
            },
            selected_room: match &s.selection {
                Selection::Room(id) => Some(id.clone()),
                _ => None,
            },
        });
        let visible = self.filtered_rooms(visible);
        let visible = self.folded_rooms(visible);
        // Core can swap lists without a Change (SwitchAccount), so compare.
        // Core can swap lists without a Change (SwitchAccount), and a pin is a command.
        self.sync_servers();
        let explore = self.with_state(|s| s.explore.rooms.clone());
        if inner.explore.values() != explore {
            inner.explore.reset(&explore);
        }
        if inner.rooms.values() != visible {
            inner.rooms.reset(&visible);
        }
        let folds = (
            self.group_folded(RoomGroup::Voice),
            self.group_folded(RoomGroup::Chats),
        );
        if inner.room_folds.replace(folds) != folds {
            self.refresh_room_rows();
        }
        set_if(inner.sig.rooms_shown, visible.len());
        // Timeline: a different open room starts a fresh list.
        let wanted = timeline.as_ref().map(|(room, _)| room.clone());
        if *inner.timeline_room.borrow() != wanted {
            let items = timeline.map(|(_, items)| items).unwrap_or_default();
            inner.timeline.reset(&items);
            // A fresh list follows its end; scrolls report any change from here on.
            inner.timeline_at_end.set(true);
            *inner.timeline_room.borrow_mut() = wanted;
            self.room_opened();
            // A draft belongs to the room it was typed in, and so do a reply and an edit.
            self.reset_composing();
            if !inner.forms.borrow().composer.is_empty() {
                inner.forms.borrow_mut().composer.clear();
                inner.composer_serial.set(inner.composer_serial.get() + 1);
            }
        }
        set_if(inner.sig.timeline_len, inner.timeline.len());
        self.place_unread();
        // Selected rows repaint with their new state.
        self.refresh_selected(&inner.selected_space, selected_space, |key| {
            inner.servers.refresh(key);
        });
        self.refresh_selected(&inner.selected_room, selected_room, |key| {
            inner.rooms.refresh(key);
        });
    }

    fn refresh_selected(
        &self,
        slot: &RefCell<Option<RoomId>>,
        now: Option<RoomId>,
        refresh: impl Fn(&RoomId),
    ) {
        let before = slot.replace(now.clone());
        if before != now {
            for key in before.iter().chain(now.iter()) {
                refresh(key);
            }
        }
    }

    fn finish_add_if_done(&self) {
        let inner = &self.inner;
        if !inner.add_submitted.get() {
            return;
        }
        let (busy, failed) = self.with_state(|s| {
            (
                s.pending.contains(&PendingOp::Join),
                s.error_of(PendingOp::Join).is_some(),
            )
        });
        if !busy {
            inner.add_submitted.set(false);
            if !failed {
                inner.add_open.set(false);
            }
        }
    }

    /// Closes the New message and New room dialogs once their command is
    /// done without an error. On an error they stay open and show it.
    fn finish_create_if_done(&self) {
        let inner = &self.inner;
        let (dm_busy, room_busy, dm_failed, room_failed) = self.with_state(|s| {
            (
                s.pending.contains(&PendingOp::CreateDm),
                s.pending.contains(&PendingOp::CreateRoom),
                s.error_of(PendingOp::CreateDm).is_some(),
                s.error_of(PendingOp::CreateRoom).is_some(),
            )
        });
        if inner.dm_submitted.get() && !dm_busy {
            inner.dm_submitted.set(false);
            if !dm_failed {
                inner.dm_open.set(false);
            }
        }
        if inner.room_submitted.get() && !room_busy {
            inner.room_submitted.set(false);
            if !room_failed {
                inner.room_open.set(false);
            }
        }
    }

    /// Closes the Sign out and Enter recovery key dialogs once their command
    /// is done without an error. On an error they stay open and show it.
    fn finish_trust_dialogs_if_done(&self) {
        let inner = &self.inner;
        let recover_op = if inner.recover_dehydrate.get() {
            PendingOp::SetDehydration
        } else {
            PendingOp::RecoverKey
        };
        let (sign_busy, sign_failed, recover_busy, recover_failed) = self.with_state(|s| {
            (
                s.pending.contains(&PendingOp::SignOutSession),
                s.error_of(PendingOp::SignOutSession).is_some(),
                s.pending.contains(&recover_op),
                s.error_of(recover_op).is_some(),
            )
        });
        if inner.sign_out_submitted.get() && !sign_busy {
            inner.sign_out_submitted.set(false);
            if !sign_failed {
                self.close_sign_out();
            }
        }
        if inner.recover_submitted.get() && !recover_busy {
            inner.recover_submitted.set(false);
            if !recover_failed {
                self.close_recover();
            }
        }
    }

    fn close_trust_dialogs(&self) {
        self.close_sign_out();
        self.close_recover();
        self.inner.qr_shown.set(false);
    }

    /// Rebuilds the rows of the messages `user` sent, or of everyone's, in the room and in
    /// the open thread: the marks beside the names follow the identity.
    fn refresh_senders(&self, user: Option<&UserId>) {
        let timeline = &self.inner.timeline;
        let sent_by = |item: &TimelineItem| user.is_none_or(|u| item.sender == *u);
        for key in timeline.keys() {
            if timeline.get(&key).is_some_and(|item| sent_by(&item)) {
                timeline.refresh(&key);
            }
        }
        if self.thread_shows(sent_by) {
            self.refresh_thread_rows();
        }
    }

    /// Opens the person's direct message, or starts one when there is none.
    pub(crate) fn message_user(&self, user: &UserId) {
        let room = self.with_state(|s| {
            s.rooms
                .iter()
                .find(|r| {
                    r.is_dm
                        && r.membership == Membership::Joined
                        && r.dm_peer.as_ref() == Some(user)
                })
                .map(|r| r.id.clone())
        });
        match room {
            Some(room) => self.dispatch(Command::SelectRoom(room)),
            None => self.dispatch(Command::CreateDm { user: user.clone() }),
        }
    }

    /// The QR code stays on screen only while the flow can still use it. When the flow moves
    /// on, the next one starts at the choice of methods again.
    fn follow_verification(&self) {
        let shown = self.with_state(|s| {
            matches!(
                &s.trust.verification,
                Some(v) if matches!(v.phase, VerificationPhase::QrShown { .. })
            )
        });
        if !shown {
            self.inner.qr_shown.set(false);
        }
    }

    /// Switches the verification panel between the choice of methods and our QR code.
    pub(crate) fn show_verification_qr(&self, shown: bool) {
        self.inner.qr_shown.set(shown);
    }

    /// Hands the app the source of pictures. Views read it when they draw.
    pub fn set_pictures(&self, pictures: impl Pictures + 'static) {
        *self.inner.pictures.borrow_mut() = Some(Rc::new(pictures));
    }

    pub(crate) fn picture_revision(&self, spot: &PictureSpot) -> u64 {
        self.inner
            .pictures
            .borrow()
            .as_ref()
            .map_or(0, |p| p.revision(spot))
    }

    pub(crate) fn picture(&self, spot: &PictureSpot) -> Option<Picture> {
        self.inner
            .pictures
            .borrow()
            .as_ref()
            .and_then(|p| p.picture(spot))
    }

    /// Whether any live picture is on screen, so the host should draw frames at the camera's
    /// pace. A call with nobody on camera, and a closed scanner, need no frames. A video in
    /// the timeline needs them while it is the active clip: only a video has a picture there.
    #[must_use]
    pub fn shows_video(&self) -> bool {
        let clip = self.with_state(|s| s.playback.clip.as_ref().map(|c| c.media.clone()));
        if clip.is_some_and(|media| self.picture_revision(&PictureSpot::Clip(media)) > 0) {
            return true;
        }
        self.with_state(|s| {
            if s.qr_scan.is_some() || s.camera_preview {
                return true;
            }
            let room_open = matches!(
                (&s.selection, &s.active_call),
                (Selection::Room(open), Some(c)) if *open == c.room
            );
            room_open
                && s.active_call.as_ref().is_some_and(|c| {
                    c.camera_on || c.participants.iter().any(|p| p.camera || p.screen)
                })
        })
    }

    /// The camera preview and the microphone test end when Settings closes or the user leaves
    /// its Audio and calls tab: nothing shows the picture or the meter any more.
    fn end_preview_off_profile(&self) {
        let on_audio = self.settings_tab() == SettingsTab::Audio;
        let (preview, test) = self.with_state(|s| {
            let away = s.selection != Selection::Profile || !on_audio;
            (s.camera_preview && away, s.mic_test && away)
        });
        if preview {
            self.dispatch(Command::PreviewCamera(false));
        }
        if test {
            self.dispatch(Command::TestMicrophone(false));
        }
    }

    // ---- selection helpers for views ----

    pub(crate) fn selected_space(&self) -> Option<RoomId> {
        self.inner.selected_space.borrow().clone()
    }

    pub(crate) fn selected_room(&self) -> Option<RoomId> {
        self.inner.selected_room.borrow().clone()
    }
}

/// The camera view for `purpose`, if that is what the scanner is open for.
fn scan_key(s: &AppState, purpose: QrPurpose) -> Option<ScanKey> {
    (s.qr_scan == Some(purpose)).then(|| ScanKey {
        video: s.video.clone(),
        error: s.error_of(PendingOp::QrScan).cloned(),
        refusal: s
            .error_of(PendingOp::ScanVerificationQr)
            .cloned()
            .filter(|_| purpose == QrPurpose::Verification),
    })
}

/// What `reconcile_lists` reads from state in one borrow.
struct Seen {
    visible: Vec<RoomSummary>,
    timeline: Option<(RoomId, Vec<TimelineItem>)>,
    selected_space: Option<RoomId>,
    selected_room: Option<RoomId>,
}

pub(crate) enum ListCtx {
    Hidden,
    Dms,
    Homeserver,
    Space(RoomId),
}

pub(crate) fn list_context(s: &AppState) -> ListCtx {
    match &s.selection {
        Selection::Dms => ListCtx::Dms,
        Selection::Homeserver => ListCtx::Homeserver,
        // The main space has no list of its own: its rooms are on the homeserver's.
        Selection::Space(id) if gacast_core::is_main_space(s, id) => ListCtx::Homeserver,
        Selection::Space(id) | Selection::Browse(id) => ListCtx::Space(id.clone()),
        Selection::Room(room) => match &s.space_context {
            Some(id) if gacast_core::is_main_space(s, id) => ListCtx::Homeserver,
            Some(id) => ListCtx::Space(id.clone()),
            // An open room keeps the list it was opened from. A direct message opened while
            // the homeserver's list was up belongs to the direct messages all the same.
            None if s.homeserver_context && !s.rooms.iter().any(|r| r.id == *room && r.is_dm) => {
                ListCtx::Homeserver
            }
            None => ListCtx::Dms,
        },
        Selection::Explore | Selection::Profile => ListCtx::Hidden,
    }
}

/// Whether `room` belongs on the homeserver's list: not a direct message, and in none of the
/// joined spaces but the main one, which the homeserver's entry stands for. A room whose only
/// parents are spaces the user has not joined counts too, since no rail entry would list it.
pub(crate) fn in_no_space(s: &AppState, room: &RoomSummary) -> bool {
    let main = gacast_core::main_space(s).map(|space| &space.id);
    !room.is_dm
        && !room
            .parent_spaces
            .iter()
            .any(|p| Some(p) != main && s.spaces.iter().any(|space| space.id == *p))
}

/// Whether a room of the list other than `open` asks for attention: an invite, or something
/// new in a room that is not muted. The button that shows a folded list then carries a dot.
pub(crate) fn list_news(s: &AppState, open: &RoomId) -> u32 {
    let news = visible_rooms(s)
        .iter()
        .filter(|r| {
            r.id != *open
                && (r.is_invited()
                    || ((r.unread > 0 || r.marked_unread)
                        && gacast_core::room_mode(s, &r.id)
                            != Some(gacast_core::NotificationMode::Mute)))
        })
        .count();
    u32::try_from(news).unwrap_or(u32::MAX)
}

pub(crate) fn visible_rooms(s: &AppState) -> Vec<RoomSummary> {
    // Invites come first, in their own order, so one that waits for an answer is not under a
    // long list of chats.
    let (mut invites, rest): (Vec<RoomSummary>, Vec<RoomSummary>) = listed_rooms(s)
        .into_iter()
        .partition(|r| matches!(r.membership, gacast_core::Membership::Invited { .. }));
    // Then the voice rooms and the rooms for chat, in the order the user chose (voice rooms
    // first by default), each group in the list's order.
    let (calls, chats): (Vec<RoomSummary>, Vec<RoomSummary>) =
        rest.into_iter().partition(|r| r.is_call);
    if s.room_groups.voice_first {
        invites.extend(calls);
        invites.extend(chats);
    } else {
        invites.extend(chats);
        invites.extend(calls);
    }
    invites
}

/// The rooms of the open list: favourites first, low priority last, otherwise in the order
/// core keeps them. A room replaced by one the user joined is left out.
fn listed_rooms(s: &AppState) -> Vec<RoomSummary> {
    gacast_core::arrange(s, listed_in_core_order(s))
}

fn listed_in_core_order(s: &AppState) -> Vec<RoomSummary> {
    match list_context(s) {
        ListCtx::Hidden => Vec::new(),
        ListCtx::Dms => s.rooms.iter().filter(|r| r.is_dm).cloned().collect(),
        ListCtx::Homeserver => s
            .rooms
            .iter()
            .filter(|r| in_no_space(s, r))
            .cloned()
            .collect(),
        ListCtx::Space(id) => s
            .rooms
            .iter()
            .filter(|r| !r.is_dm && r.parent_spaces.contains(&id))
            .cloned()
            .collect(),
    }
}

/// Our user id and this session's device id, once the session list knows it.
fn own_ids(s: &AppState) -> (Option<String>, Option<String>) {
    let me = active_account(s).map(|a| a.id.as_str().to_owned());
    let me_device = s
        .trust
        .sessions
        .iter()
        .find(|x| x.this_session)
        .map(|x| x.device_id.clone());
    (me, me_device)
}

pub(crate) fn active_account(s: &AppState) -> Option<&Account> {
    let id = s.active_account.as_ref()?;
    s.accounts.iter().find(|a| a.id == *id)
}

/// The name to show for `user` on a notice or banner: the same name their panel shows.
pub(crate) fn display_name_of(s: &AppState, user: &UserId) -> String {
    person_name(s, user)
}

/// The name the user panel shows for `user`: the display name from the open timeline or the
/// member list, else the name of the direct message with them, else the id.
pub(crate) fn person_name(s: &AppState, user: &UserId) -> String {
    let from_timeline = s.timeline.as_ref().and_then(|(_, items)| {
        items
            .iter()
            .find(|i| &i.sender == user)
            .and_then(|i| i.sender_name.clone())
    });
    let from_members = || {
        s.open_members()?
            .iter()
            .find(|m| &m.user == user)
            .and_then(|m| m.name.clone())
    };
    let from_dm = || {
        s.rooms
            .iter()
            .find(|r| r.is_dm && r.dm_peer.as_ref() == Some(user))
            .map(|r| r.name.clone())
    };
    from_timeline
        .or_else(from_members)
        .or_else(from_dm)
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| user.as_str().to_owned())
}

/// The name of `room`: its summary's name, else the id.
pub(crate) fn room_name_of(s: &AppState, room: &RoomId) -> String {
    s.rooms
        .iter()
        .find(|r| r.id == *room)
        .map(|r| r.name.clone())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| room.to_string())
}

/// Why the Join call button of a room is disabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallBlock {
    /// The homeserver has no call server and the account set none.
    NoServer,
    /// The room's power levels, or a refused join, say the user may not start calls.
    NoPower,
}

/// The Join call button of `room`: how many are in its call and why it is disabled, if it is.
/// `None` while the user is in this room's call.
/// What a room row shows of the room's call: how many devices are in it, whether the user is,
/// and why the user cannot join it.
pub(crate) type CallRow = (usize, bool, Option<CallBlock>);

/// Why the user cannot join the call of `room`, when they are not in it. `None` when they can.
fn call_block(s: &AppState, room: &RoomId) -> Option<CallBlock> {
    if s.call_advertised == Some(false) && s.call_server.is_none() {
        Some(CallBlock::NoServer)
    } else if s.call_denied.contains(room)
        || s.rooms.iter().any(|r| r.id == *room && !r.can_join_call)
    {
        Some(CallBlock::NoPower)
    } else {
        None
    }
}

pub(crate) fn join_key(s: &AppState, room: &RoomId) -> Option<JoinKey> {
    let here = matches!(&s.active_call, Some(c) if c.room == *room);
    let members = s
        .calls
        .iter()
        .find(|c| c.room == *room)
        .map_or(0, |c| c.members.len());
    let blocked = if here { None } else { call_block(s, room) };
    let in_call = gacast_core::call_people(s, room);
    let people = in_call.len();
    let faces = in_call
        .into_iter()
        .take(crate::theme::JOIN_FACES)
        .map(|member| {
            let name = member
                .display_name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map_or_else(|| display_name_of(s, &member.user), str::to_owned);
            (name, member.user.as_str().to_owned())
        })
        .collect();
    Some(JoinKey {
        members,
        blocked,
        here,
        faces,
        people,
    })
}

/// The other person of a direct message, from the room summary (the SDK's
/// `direct_targets`), with the name to show.
fn dm_peer(s: &AppState, room: &RoomId) -> Option<(UserId, String)> {
    let summary = s.rooms.iter().find(|r| &r.id == room && r.is_dm)?;
    let user = summary.dm_peer.clone()?;
    let name = Some(summary.name.clone())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| display_name_of(s, &user));
    Some((user, name))
}

/// The decoded picture of the active account, if the server confirmed one and it arrived.
pub(crate) fn own_thumbnail(s: &AppState) -> Option<gacast_core::Thumbnail> {
    let account = s.active_account.as_ref()?;
    s.account_avatars
        .get(account)?
        .thumbnail
        .clone()
        .filter(|t| {
            t.width > 0
                && t.height > 0
                && t.rgba.len() as u64 == u64::from(t.width) * u64::from(t.height) * 4
        })
}

/// What the profile icon says: display name, else user id.
pub(crate) fn profile_label(account: &Account) -> String {
    account
        .display_name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| account.id.as_str().trim_start_matches('@').to_owned())
}

/// The Profile's word for a sync protocol, or for none reported yet.
pub(crate) fn sync_mode_id(mode: Option<SyncMode>) -> &'static str {
    match mode {
        Some(SyncMode::Sliding) => "account.sync_sliding",
        Some(SyncMode::V2) => "account.sync_classic",
        None => "account.sync_unknown",
    }
}

/// What the sync mode `mode` means for the user, in one line under it.
pub(crate) fn sync_note_id(mode: Option<SyncMode>) -> &'static str {
    match mode {
        Some(SyncMode::Sliding) => "account.sync_sliding_note",
        Some(SyncMode::V2) => "account.sync_classic_note",
        None => "account.sync_unknown_note",
    }
}

/// Whether the microphone meter has a chain to read: the test runs, or a call is up.
fn meter_live(s: &AppState) -> bool {
    s.mic_test
        || s.active_call
            .as_ref()
            .is_some_and(|c| matches!(c.state, CallPhase::Connected | CallPhase::Reconnecting))
}

fn set_if<T: PartialEq + Clone + Send + Sync + 'static>(signal: Signal<T>, value: T) {
    if signal.get() != value {
        signal.set(value);
    }
}

/// A view that carries a component ref.
pub(crate) struct AnyViewRef(AnyView, ComponentRef);

impl AnyViewRef {
    pub(crate) fn new(reference: ComponentRef, view: impl View) -> Self {
        Self(Box::new(view), reference)
    }
}

impl View for AnyViewRef {
    fn build(
        self: Box<Self>,
        ctx: &mut schnellui::widgets::BuildCtx,
        parent: Option<schnellui::scene::WidgetId>,
    ) -> schnellui::scene::WidgetId {
        let this = *self;
        let id = this.0.build(ctx, parent);
        ctx.scene.set_component_ref(id, this.1);
        id
    }
}

/// A dropdown with a reference on its trigger. A dropdown builds a column around the trigger
/// and the list, and it is the trigger that holds the keyboard.
pub(crate) struct DropdownRef(
    pub(crate) schnellui::widgets::Dropdown,
    pub(crate) ComponentRef,
);

impl View for DropdownRef {
    fn build(
        self: Box<Self>,
        ctx: &mut schnellui::widgets::BuildCtx,
        parent: Option<schnellui::scene::WidgetId>,
    ) -> schnellui::scene::WidgetId {
        let this = *self;
        let id = Box::new(this.0).build(ctx, parent);
        let trigger = ctx.scene.node(id).and_then(|n| n.children.first().copied());
        if let Some(trigger) = trigger {
            ctx.scene.set_component_ref(trigger, this.1);
        }
        id
    }
}

/// Enter with no modifier that would mean a newline or a shortcut.
fn is_plain_enter(key: &RawKeyEvent) -> bool {
    is_plain(key, NamedKey::Enter)
}

/// `key` is `named` with no modifier held.
fn is_plain(key: &RawKeyEvent, named: NamedKey) -> bool {
    let m = &key.modifiers;
    key.logical_key == Key::Named(named) && !m.shift && !m.control && !m.alt && !m.super_key
}

impl Ui {
    /// What the filter field of the member list holds.
    #[must_use]
    pub fn member_filter(&self) -> String {
        self.inner.member_filter.borrow().clone()
    }

    /// Narrows the member list to the people whose name or id contains `text`, whatever the
    /// case. Only the members already loaded are looked at: core is not asked.
    pub fn set_member_filter(&self, text: &str) {
        text.clone_into(&mut self.inner.member_filter.borrow_mut());
    }

    /// Empties the member filter, field and all. Returns whether it held anything.
    pub fn clear_member_filter(&self) -> bool {
        if self.inner.member_filter.borrow().is_empty() {
            return false;
        }
        self.inner.member_filter.borrow_mut().clear();
        let serial = &self.inner.member_filter_serial;
        serial.set(serial.get() + 1);
        true
    }
}

#[cfg(test)]
mod region_tests {
    use super::*;

    #[test]
    fn a_region_built_after_it_went_stale_is_not_rebuilt_again() {
        let region = Region::<u8>::new();
        region.begin(1);
        region.mark_stale();
        // The build that follows is in the new language already.
        region.begin(1);
        assert!(region.update(&1).is_none());
        // A mark after the build still replaces it once.
        region.mark_stale();
        assert!(region.update(&1).is_some());
        assert!(region.update(&1).is_none());
    }
}

#[cfg(test)]
mod scheme_tests {
    use super::*;

    /// Whether the root is stale after a first color scheme report of `dark`, with the wizard at
    /// `step`. The mount's own report is taken back first, so this one is the first again.
    fn root_stale_after_first_report(step: gacast_core::SetupStep, dark: bool) -> bool {
        let ui = Ui::new(gacast_core::Core::new(), crate::RecordingSink::new());
        ui.set_language(crate::Language::En, None);
        ui.dispatch(Command::StartSetup { step, again: false });
        let _app = ui.mount(1100, 700, 1.0);
        let _ = ui.updates();
        assert!(
            !ui.inner.regions.root.stale.get(),
            "stale before the report"
        );
        ui.inner.platform_dark.set(None);
        ui.platform_scheme(dark);
        ui.inner.regions.root.stale.get()
    }

    /// The first report says Dark while the wizard's Appearance step shows: the step is built
    /// again, so its Follow the system card and previews follow the platform. A Light report, or
    /// another step, rebuilds nothing.
    #[test]
    fn a_dark_first_report_rebuilds_only_the_wizards_appearance_step() {
        use gacast_core::SetupStep;
        assert!(root_stale_after_first_report(SetupStep::Appearance, true));
        assert!(!root_stale_after_first_report(SetupStep::Appearance, false));
        assert!(!root_stale_after_first_report(SetupStep::Language, true));
    }
}

/// The unread messages of the rooms in each space, left out for a space with none. A room in
/// two spaces counts in both.
fn space_unread(s: &gacast_core::AppState) -> Vec<(gacast_core::RoomId, u32)> {
    s.spaces
        .iter()
        .filter_map(|space| {
            let unread = s
                .rooms
                .iter()
                .filter(|r| !r.is_dm && r.parent_spaces.contains(&space.id))
                .fold(u32::MIN, |sum, r| sum.saturating_add(r.unread));
            (unread > u32::MIN).then(|| (space.id.clone(), unread))
        })
        .collect()
}
