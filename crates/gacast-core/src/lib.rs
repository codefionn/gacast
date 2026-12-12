//! Pure domain model, reducer and list diffs for gacast.
//!
//! No IO, no async, no workspace dependencies. The UI thread owns a [`Core`].
//! It calls [`Core::dispatch`] for user commands and [`Core::apply`] for
//! events coming from adapters.

mod account;
#[cfg(test)]
mod account_tests;
mod call;
mod call_alert;
#[cfg(test)]
mod call_alert_tests;
#[cfg(test)]
mod call_tests;
#[cfg(test)]
mod chat_tests;
#[cfg(test)]
mod deactivate_tests;
mod diff;
mod echo_setup;
#[cfg(test)]
mod echo_setup_tests;
mod extension;
#[cfg(test)]
mod extension_tests;
#[cfg(test)]
mod forward_pin_tests;
mod hierarchy;
#[cfg(test)]
mod hierarchy_tests;
mod id;
mod identity;
#[cfg(test)]
mod identity_tests;
mod ignore;
#[cfg(test)]
mod ignore_tests;
mod keys;
#[cfg(test)]
mod keys_tests;
mod knock;
#[cfg(test)]
mod knock_tests;
#[cfg(test)]
mod leave_invite_tests;
mod location;
#[cfg(test)]
mod location_tests;
mod lock;
#[cfg(test)]
mod lock_tests;
mod login;
#[cfg(test)]
mod login_tests;
mod membership;
mod mention;
mod message;
#[cfg(test)]
mod message_tests;
mod model;
mod moderation;
#[cfg(test)]
mod moderation_tests;
mod notice;
#[cfg(test)]
mod notice_tests;
mod notify;
#[cfg(test)]
mod notify_tests;
mod playback;
#[cfg(test)]
mod playback_tests;
mod poll;
#[cfg(test)]
mod poll_tests;
mod power;
#[cfg(test)]
mod power_tests;
mod presence;
#[cfg(test)]
mod presence_tests;
mod preview;
#[cfg(test)]
mod preview_tests;
mod profile;
#[cfg(test)]
mod profile_tests;
mod push_rules;
#[cfg(test)]
mod push_rules_tests;
#[cfg(test)]
mod qr_tests;
mod rail;
#[cfg(test)]
mod rail_tests;
mod recording;
#[cfg(test)]
mod recording_tests;
mod room;
mod room_list;
#[cfg(test)]
mod room_list_tests;
mod room_settings;
#[cfg(test)]
mod room_settings_tests;
#[cfg(test)]
mod room_tests;
#[cfg(test)]
mod search_tests;
mod setup;
#[cfg(test)]
mod setup_tests;
#[cfg(test)]
mod side_panel_tests;
#[cfg(test)]
mod signup_tests;
mod state;
mod storage;
mod trust;
#[cfg(test)]
mod trust_tests;
mod typing;
#[cfg(test)]
mod typing_tests;
mod update;
#[cfg(test)]
mod update_tests;
#[cfg(test)]
mod video_tests;

pub use account::{
    DataExport, DeactivateStep, EmailStep, Medium, PasswordStep, ThreePid, ThreePids,
};
pub use call::{
    ActiveCall, AudioSettings, CallAudio, CallFailure, CallMember, CallParticipant, CallPhase,
    CallServerSecurity, DenoiseDevice, GpuDevice, GpuKind, MicMeter, MicTestPhase, QrPurpose,
    RoomCall, ScreenSource, ScreenSourceId, VideoSettings, VoiceGate, VoiceGateMode, Volume,
};
pub use call::{CALL_ROW_PEOPLE, call_people, call_server_security, is_loopback_host};
pub use call_alert::{CallAlert, CallSound, call_alert_for, call_sound};
pub use diff::ListDiff;
pub use echo_setup::{
    EchoChange, EchoProfile, EchoRound, EchoSetup, EchoSetupRun, EchoSetupStep, EchoTuning,
    Speaker, SpeakerEcho,
};
pub use extension::{Capability, CapabilityGrant, ExtStatus, ExtensionInfo, Panel, PanelItem};
pub use hierarchy::{ChildLink, Crumb, HierarchyState, SpaceChild};
pub use id::{AccountId, EventId, IdError, RoomId, UserId};
pub use identity::{DeviceTrust, Identity, Member, RoomViolations};
pub use ignore::{IgnoreDialog, sorted_ignored};
pub use keys::{KeyDirection, KeyStep, KeyTransfer, Strength, passphrase_strength};
pub use knock::{KnockDialog, KnockRequest, KnockRequests, KnockState, reason as knock_reason};
pub use location::{Coordinates, Location, LocationDialog, LocationError, LocationState};
pub use lock::{DEFAULT_IDLE_MINUTES, IDLE_CHOICES, LockSettings, LockState, idle_message};
pub use login::{
    IdentityProvider, LinkDeviceState, LoginMethod, Need, Policy, QrPhase, ServerFacts, Signup,
    SignupInput, SignupStage, SignupStep, has_oauth, offered_methods, signup_of,
};
pub use membership::{
    InviteDialog, LeaveDialog, RoomRights, SearchDebounce, USER_SEARCH_DEBOUNCE_MS,
    USER_SEARCH_LIMIT, UserProfile, UserSearch, is_user_id,
};
pub use mention::{
    EVERYONE, MAX_SUGGESTIONS, Mention, MentionSuggestion, MentionTarget, locate_mentions,
    mention_suggestions, mentions_fit,
};
pub use message::{Arg, Message};
pub use model::HistoryPaging;
pub use model::{
    Account, Attachment, AudioAttachment, EXCERPT_CHARS, EditHistory, EditHistoryState,
    EditVersion, ForwardDialog, ForwardState, ItemOp, ItemOpKind, Jump, MediaId, MediaRef,
    MediaState, Membership, MessageTrust, PinnedMessage, Pins, Protection, PublicRoom, Quoted,
    Reaction, ReadReceipt, ReplyTo, RichBlock, RichBody, RichSpan, RichStyle, RoomHeader,
    RoomPreview, RoomSearch, RoomSummary, SEARCH_EXCERPT_CHARS, SaveState, SearchHit, SendState,
    SignIn, Space, TextKind, ThreadRow, ThreadSummary, ThreadsPaging, Thumbnail, TimelineBody,
    TimelineId, TimelineItem, VideoAttachment, WAVEFORM_MAX, excerpt, search_excerpt,
    space_initials,
};
pub use model::{AddToSpace, RemoveFromSpace, SpaceChildrenDialog, space_candidates};
pub use moderation::{
    DialogState, Moderation, ModerationAction, ModerationDialog, ReportDialog, ReportTarget,
};
pub use notice::{Notice, NoticeId, NoticeKind};
pub use notify::{Notification, NotifyCandidate, NotifySettings, notification_for};
pub use playback::{
    ActiveClip, AudioClip, CLIP_RATE, ClipPhase, OUTPUT_FAILED, Playback, PlayerOrder, VideoFile,
};
pub use poll::{
    MAX_POLL_ANSWERS, MIN_POLL_ANSWERS, NewPoll, Poll, PollAnswer, PollDialog, PollDialogState,
    PollField, PollKind, PollProblem,
};
pub use power::{
    ADMIN_LEVEL, CREATOR_LEVEL, DEFAULT_LEVEL, LoadedPowers, MAX_LEVEL, MODERATOR_LEVEL,
    PowerChange, PowerDialog, PowerDialogState, PowerDraft, PowerField, PowerLevels, PowerProblem,
    PowerWarning, REQUIREMENTS, Role,
};
pub use presence::{
    AWAY_AFTER_MS, AutoAway, Presence, PresenceKind, WATCH_MAX, effective_presence,
    last_active_message, presence_messages, presence_of, watched,
};
pub use preview::{LinkPreview, PreviewState, first_link, preview_url, room_is_encrypted};
pub use profile::{MAX_DISPLAY_NAME, NameProblem, display_name_problem};
pub use push_rules::{
    NotificationMode, PushRules, SpaceMode, clean_keyword, is_muted, room_mode, space_mode,
    space_rooms,
};
pub use rail::{
    RailSettings, SubSpace, hidden_servers, home_spaces, is_empty_server, is_foreign_space,
    is_main_space, is_pinned_space, is_sub_space, main_space, on_rail, rail_spaces, space_link,
};
pub use recording::{MAX_RECORDING_MS, RecordPhase, VoiceRecording, elapsed_label};
pub use room::{
    Access, MAX_ALIAS, NewRoom, RoomField, RoomKind, RoomProblem, alias_is_well_formed,
    default_access, default_encrypted,
};
pub use room_list::{
    Replacement, RoomGroups, RoomTag, arrange, is_joined, predecessor_of, replaced_and_joined,
    successor_of, tag_of,
};
pub use room_settings::{
    HistoryVisibility, JoinRule, RoomSettings, RoomSettingsPanel, SettingChange, SettingsField,
    SettingsPower,
};
pub use setup::{Setup, SetupStep};
pub use state::{
    AppState, AuthState, Change, Command, Core, Event, ExploreState, InviteAnswer, LogEntry,
    LogExport, LogLevel, LogLines, OpenThread, PendingOp, Selection, SidePanel, SyncMode,
    SyncState,
};
pub use storage::{StorageSettings, StorageState};
pub use trust::{
    CrossSigning, Dehydration, Recovery, Session, TrustPart, TrustState, Verification,
    VerificationPhase,
};
pub use typing::{
    TYPING_IDLE_MS, TYPING_RENEW_MS, TYPING_TIMEOUT_MS, Typer, TypingSend, TypingThrottle,
    open_room_typing, typing_message,
};
pub use update::{UpdateReport, UpdateState, UpdateStatus};
