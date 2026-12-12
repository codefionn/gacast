//! Named screens, each rendered headless to a PNG and an a11y dump.
//!
//! Follows schnellui's counter example: a scenario is either constructed
//! (built straight in its state) or driven (reached by clicking and typing
//! through the a11y action path). `check` is the scenario's oracle.

use clap::ValueEnum;
use gacast_core::{
    Capability, Command, Core, Event, IdentityProvider, LinkDeviceState, ListDiff, LoginMethod,
    Message, PendingOp, Policy, QrPhase, Signup, SignupStage, SignupStep, Verification,
    VerificationPhase,
};
use schnellui::App;
use schnellui::a11y::{self, Role, to_access_id};
use schnellui::accesskit_action::{Action, ActionRequest};
use schnellui::accesskit_reexport::TreeId;
use schnellui::scene::Rect;
use schnellui::testing::{assert_enabled, find_by_role_name};
use strum::{EnumIter, IntoEnumIterator as _};

use crate::changelog;
use crate::fixtures;
use crate::i18n::{self, Language};
use crate::licenses;
use crate::names;
use crate::names::calls;
use crate::names::extensions as ext;
use crate::names::video;
use crate::sink::RecordingSink;
use crate::theme::{LayoutId, size};
use crate::ui::{PassphraseMode, PassphraseRequest, SettingsTab, Ui};

/// Every screen of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum, EnumIter)]
#[clap(rename_all = "kebab-case")]
pub enum Scenario {
    /// Sign-in step 1, untouched: the homeserver and Continue.
    Login,
    /// Continue clicked: the server is being checked.
    LoginServer,
    /// The server has an authorization server: OAuth, Create account and device.
    LoginMethodsOauth,
    /// The server offers SSO providers and a password.
    LoginMethodsSso,
    /// The browser sign-in is running: link, Open again and Cancel.
    LoginBrowserWait,
    /// The device grant: the code to type on another device.
    LoginDeviceGrant,
    /// Sign in clicked: pending state, buttons disabled.
    LoginPending,
    /// The homeserver refused: error text under the form.
    LoginError,
    /// Create account on an invite-only server with terms: the form filled in, the code typed
    /// and the terms accepted.
    Signup,
    /// A registration waits for the user to open the link the server mailed.
    SignupEmail,
    /// A registration waits for a check on the server's page in the browser.
    SignupBrowser,
    /// The storage passphrase dialog the first sign-in opens, with Skip, over the pending
    /// sign-in.
    PassphraseCreate,
    /// The storage passphrase dialog a start opens to unlock the accounts.
    PassphraseUnlock,
    /// The unlock dialog of a start where no account uses the storage passphrase any more,
    /// with Start over for a user who forgot it.
    PassphraseStartOver,
    /// Signed in with nothing joined yet.
    HomeEmpty,
    /// Signed in with servers (avatars and initials) and unread DMs.
    HomeSpaces,
    /// A server selected: its rooms.
    SpaceRooms,
    /// "Add existing rooms" of a server: the joined rooms outside it, none ticked.
    SpaceAddRooms,
    /// The same picker when every joined room is in the server already.
    SpaceAddRoomsEmpty,
    /// The picker with a filter typed: only the rooms whose name holds it.
    SpaceAddRoomsFiltered,
    /// The picker with two rooms ticked.
    SpaceAddRoomsSelected,
    /// "Remove from space" picked from a room's menu: the confirm.
    SpaceRemoveRoom,
    /// The homeserver selected among the servers: the rooms in no space.
    HomeserverRooms,
    /// The same with one space pinned to the sidebar and three not: the homeserver's list has
    /// its spaces over its rooms, and the main pane offers them all.
    HomeserverSpaces,
    /// A room open: the timeline.
    RoomTimeline,
    /// A room open with a draft typed into the composer.
    RoomComposer,
    /// The composer answers a message: the bar above the field names whose.
    ComposerReply,
    /// The composer holds a sent message of the user's, and Save changes it.
    ComposerEdit,
    /// The emoji picker above the composer, with words in its search.
    ComposerEmoji,
    /// `@` typed in the composer: the mention list offers `@room` and the other members,
    /// with the arrow keys on the second row.
    ComposerMention,
    /// `#` and a few letters typed: the mention list offers the joined rooms by alias.
    ComposerRoomMention,
    /// A message with pills shows them as chips; the one that names the user is lit.
    RoomMentions,
    /// A formatted message whose pills are chips among its bold and italic words: the user's
    /// lit, another member and a room plain. Under it an answer to an emote, whose quote
    /// names who acts.
    RoomFormattedMention,
    /// One other member types: "Bob is typing…" above the composer. The user types too and
    /// is left out.
    TypingOne,
    /// Two other members type.
    TypingTwo,
    /// Three other members type: "Several people are typing…".
    TypingSeveral,
    /// Own messages: one Sending and one Failed with Retry.
    RoomSending,
    /// One message of each trust kind.
    RoomTrust,
    /// Reactions under messages, the user's own marked, and an edited message.
    RoomReactions,
    /// The edit history dialog of an own message changed twice: three versions, newest first.
    RoomEditHistory,
    /// The edit history dialog while its versions load from the server.
    RoomEditHistoryLoading,
    /// The edit history dialog when the server did not give the versions: Try again beside
    /// Close.
    RoomEditHistoryFailed,
    /// The Forward dialog of Bob's message: the message, the filter and every joined room.
    RoomForward,
    /// The Forward dialog with its filter narrowed to one room.
    RoomForwardFiltered,
    /// The Forward dialog after the copy could not be sent.
    RoomForwardFailed,
    /// The pinned bar with three pins: the newest, the count and the button for all.
    RoomPinned,
    /// The pinned bar opened to list every pin, newest first.
    RoomPinnedAll,
    /// The Forward dialog while the copy goes to a room: the status line, the rows inert.
    RoomForwardSending,
    /// The Forward dialog with a filter that matches no room.
    RoomForwardNoRooms,
    /// The pinned bar while older messages load to reach a pin.
    RoomPinnedLoading,
    /// The pinned bar after a pin or an unpin failed.
    RoomPinnedFailed,
    /// The pinned bar after the jump to a pin failed: Try again beside Dismiss.
    RoomPinnedJumpFailed,
    /// The pinned bar with one pin: the toggle at the end of the line, as with more pins, and
    /// Unpin only in the opened list.
    RoomPinnedOne,
    /// The opened pinned bar a moment after the newest pin was taken off: the two left and
    /// the line that says so, with Undo.
    RoomPinnedUnpinned,
    /// A sticker, size-capped and named by its body, and two shared locations with their
    /// coordinates and an Open in OpenStreetMap link.
    RoomStickerLocation,
    /// The Send location dialog with a description and coordinates typed in.
    RoomLocationDialog,
    /// The Send location dialog after Send with a latitude out of range.
    RoomLocationError,
    /// The Send location dialog after the location could not be sent.
    RoomLocationFailed,
    /// An answer with the quoted message over it, and one whose message is not loaded.
    RoomReply,
    /// A saved file, a loaded picture with a caption and an own file on its way.
    RoomAttachments,
    /// A screenshot pasted into the composer of help: the Send picture dialog asks first,
    /// with the picture small and the room it goes to.
    RoomPastePicture,
    /// The same dialog after Mark as spoiler in the composer: its box starts ticked.
    RoomPastePictureSpoiler,
    /// The composer of help with Mark as spoiler on and a draft: the toggle is lit and a bar
    /// above the field says the next message goes hidden.
    ComposerSpoiler,
    /// The composer after Up in it while empty: the newest own message is being changed.
    ComposerEditLast,
    /// The loaded picture of the attachments made bigger, in the viewer over the room.
    RoomPictureEnlarged,
    /// An audio clip and a voice message that nothing plays yet.
    RoomAudioIdle,
    /// The audio clip playing, twelve seconds in.
    RoomAudioPlaying,
    /// The audio clip paused where it was.
    RoomAudioPaused,
    /// The voice message playing, its waveform the seek bar.
    RoomAudioVoice,
    /// The audio clip did not decode: the file card with the reason.
    RoomAudioFailed,
    /// A video with its poster and a caption, and a screen recording without either, both
    /// with Play over the picture.
    RoomVideoIdle,
    /// The video playing, eight seconds in, its frame in the picture.
    RoomVideoPlaying,
    /// The playing video made bigger: its frame and its controls in the viewer.
    RoomVideoEnlarged,
    /// The video did not play because FFmpeg is missing: the file card with the reason.
    RoomVideoFailed,
    /// The empty composer with its microphone button beside Send.
    RoomVoiceIdle,
    /// A voice message recording: Cancel, the time, the lit level meter and Send.
    RoomVoiceRecording,
    /// The microphone did not open: the reason in the recording bar, with Cancel.
    RoomVoiceNoMicrophone,
    /// The actions of an own message with the reaction picker open, and a reaction that
    /// failed.
    RoomMessageActions,
    /// A formatted message: a heading, bold, italic, underlined, struck and code words, a
    /// link, a nested list, a quote and a code block.
    RoomFormatted,
    /// A message with a spoiler that still hides its words.
    RoomSpoiler,
    /// The same message after a click on the spoiler: its words show.
    RoomSpoilerRevealed,
    /// An emote (Dave's name line, then "waves" in italics) and a notice from a bot in the
    /// muted style.
    RoomEmoteNotice,
    /// Bob's and Carol's read receipts as small avatars under the last message they read.
    RoomReadReceipts,
    /// A room opened with unread messages: the "New messages" line under the fully-read
    /// marker, not where the unread count would put it.
    RoomUnreadMarker,
    /// The room list with a room marked as unread (bold, a dot) and the row menu of another
    /// room open on "Mark as unread".
    RoomListMarkedUnread,
    /// Settings, Account with "Send read receipts" turned off.
    SettingsReceiptsOff,
    /// Settings, Notifications scrolled to the OS notifications card: both switches on.
    SettingsOsNotifications,
    /// Settings, Notifications with OS notifications and message content turned off.
    SettingsOsNotificationsOff,
    /// Rust Lang's list with async-wg a favourite at the top and general low priority at the
    /// bottom, and the row menu of async-wg open on the tag entries.
    RoomListTagged,
    /// Rust Lang's list with general muted (its mark beside the time) and the row menu of
    /// general open on the notification entries, Mute selected.
    RoomListMuted,
    /// Rust Lang's list with three rooms for calls: Alice in Standup's call (the red hang-up
    /// disc at its end), Bob and Carol in muted Pairing's (the green call glyph), Lounge empty
    /// with two unread messages and its row menu open on Join call.
    RoomListVoice,
    /// Settings, Notifications: DMs on all messages, group rooms on mentions, @room off and
    /// two keywords.
    SettingsNotifications,
    /// Settings, Notifications before the server's rules arrived.
    SettingsNotificationsLoading,
    /// A room that was replaced: the banner with Join the new room, and the composer off.
    RoomTombstone,
    /// The new room of an upgrade with the link back to the old room's history.
    RoomPredecessor,
    /// An unencrypted room with link previews on: a message with a link and its preview card
    /// with picture, title and description.
    RoomLinkPreview,
    /// The same with a page that has no picture: title and description only.
    RoomLinkPreviewNoImage,
    /// The DM list with invites to accept or decline.
    DmInvites,
    /// The New message dialog with a user id typed.
    NewDm,
    /// Go to, opened with Ctrl+K: the rooms with something new first, from every list.
    GoTo,
    /// Go to with "b" typed and Down pressed: the names that start with it first, the second
    /// picked.
    GoToTyped,
    /// The New room dialog inside a space with a name typed: Space members is the access.
    NewRoom,
    /// The New room dialog with Public chosen, an address typed and the server after it.
    NewRoomPublic,
    /// The New room dialog with the advanced options open: a founder added, encryption on as
    /// a private room has it by default, and federation off.
    NewRoomAdvanced,
    /// The New room dialog opened from Add with Space chosen and a name typed.
    NewSpace,
    /// The home page over two signed-in accounts and no notices: Nothing new, the accounts.
    HomeAccounts,
    /// The home page with one notice of every kind and the accounts.
    HomeNotifications,
    /// The home page with the identity-changed notice of a person who is in the open room's
    /// member list: the title says their display name, the user id sits below.
    NoticeIdentityDisplayName,
    /// The home page with the notice that Alice removed the user from a room, with her reason.
    NoticeRemovedFromRoom,
    /// The home page with the notice that a newer gacast is out, which the app installs: Install.
    NoticeUpdateAvailable,
    /// The same notice where a package manager owns the copy: Open release page.
    NoticeUpdateByHand,
    /// The home page with the notice that the app installed a newer gacast: restart, Dismiss.
    NoticeUpdateInstalled,
    /// The rail with two unread notices on the home entry, and the DM list open.
    RailBadge,
    /// The rail with a server that holds only a sub-space: the sub-space has the entry, and
    /// the server waits in the open menu of the button above Explore.
    RailHiddenServers,
    /// The Add dialog: Create a space opens the New room dialog, and Join takes an address.
    AddSpace,
    /// The public room directory.
    Explore,
    /// A server's room list with a filter typed: only the rooms whose name holds it.
    RoomListFilter,
    /// A filter no room matches: the list says so.
    RoomListFilterEmpty,
    /// Explore after a search: the term in the field, the rooms that match and the button
    /// that drops the search.
    ExploreSearch,
    /// A search the directory has no room for: the line names the term.
    ExploreSearchEmpty,
    /// Browse rooms of a space: a suggested room first, a joined room with Open, a sub-space
    /// with Browse, a room that is joining, and Show more for the next page.
    SpaceHierarchy,
    /// Browse rooms while the first page is on its way.
    SpaceHierarchyLoading,
    /// Browse rooms of a space with no children.
    SpaceHierarchyEmpty,
    /// Browse rooms when the first page failed: the error over an empty list.
    SpaceHierarchyError,
    /// Settings, Account: who is signed in, the storage protection and Sign out.
    SettingsAccount,
    /// Settings, Security: this session, one verified and one unverified other session.
    SettingsSecurity,
    /// Settings, Security of a session the account does not trust yet: the top card.
    SettingsSecurityUnverified,
    /// Settings, Account of an account on a server without sliding sync.
    SettingsAccountClassicSync,
    /// Settings in a window under 720 px wide: the tab list shows icons only.
    SettingsNarrow,
    /// The recovery key dialog with a sample key.
    RecoveryKey,
    /// Settings, Security with recovery set up: "Receive messages while signed out" is off.
    DehydrationOff,
    /// The same switch on: the server keeps a dehydrated device and this session refreshes it.
    DehydrationOn,
    /// The switch on after a restart: the device is refreshed once the recovery key is
    /// entered again, and a button opens the key dialog for it.
    DehydrationStale,
    /// The same switch on a server without dehydrated devices: off and disabled.
    DehydrationUnavailable,
    /// Another session asks to verify while the DM list is open.
    VerificationIncoming,
    /// The seven emoji to compare.
    VerificationEmoji,
    /// The flow finished: Verified.
    VerificationDone,
    /// An open room with the emoji to compare in the docked panel beside it: the timeline and
    /// the lists stay.
    VerifyPanelEmoji,
    /// The same in a window under 720 px: the panel replaces the room and the rail stays.
    VerifyPanelNarrow,
    /// The panel right after Verify was pressed in a person's panel: the request is on its way
    /// and no flow exists yet.
    VerifyPanelSending,
    /// Compare emoji pressed in a flow with Bob: the choice of methods gives way to the wait for
    /// the emoji.
    VerifyPanelStarting,
    /// A DM whose partner's identity changed: the red banner.
    RoomIdentityWarning,
    /// An open room with one person's panel in the dock: their identity and devices, Verify and
    /// Message.
    UserPanel,
    /// A person whose identity changed after it was verified: the panel with Withdraw
    /// verification and Verify again, and the banner in the room.
    UserPanelViolation,
    /// The panel of a person the account ignores: the note that says so and Unignore.
    UserPanelIgnored,
    /// Ignore pressed in Bob's panel: the dialog that says what ignoring does.
    IgnoreConfirm,
    /// Settings, Account of an account that ignores no one: the empty Ignored users card.
    SettingsIgnoredEmpty,
    /// Settings, Account with two ignored people, each with Unignore.
    SettingsIgnored,
    /// An open room with its member list in the dock: names, ids and identity marks.
    MemberList,
    /// The member list in a window too small for the list, the room and the panel: the room
    /// list has given its place away.
    MemberListCompact,
    /// The member list of a plain member: roles (Admin, Moderator, a custom level) and the
    /// Banned section, with no moderation menu.
    MemberListRoles,
    /// The member list of a room version 12 room whose creator is the user: Alice shows as
    /// Creator, not Admin.
    MemberListCreator,
    /// The member list of an admin: a moderation menu beside each member below them, and the
    /// banned member with one too.
    MemberListModeration,
    /// The moderation menu of Dave opened: Kick and Ban.
    MemberMenu,
    /// The Kick dialog of Dave with a reason typed.
    MemberKick,
    /// The Ban dialog of Dave after the server refused.
    MemberBanFailed,
    /// The Unban dialog of the banned Mallory, on its way.
    MemberUnbanSending,
    /// The Report dialog of Bob's message with a reason typed.
    ReportMessage,
    /// The room header's menu opened: Room settings, Report room.
    RoomMenu,
    /// The Report dialog of the room after the server refused (a server without the room
    /// report endpoint).
    ReportRoomFailed,
    /// The help room with a thread's root and its summary, and the thread open in the dock:
    /// the root, a formatted reply, a reply that mentions the user, and its composer with a
    /// draft.
    ThreadPanel,
    /// The help room with its thread list in the dock, newest activity first.
    ThreadList,
    /// The thread list after "Load more threads": the next page is loading.
    ThreadListLoadingMore,
    /// The thread list with every page in: it says so, with no button for more.
    ThreadListEnd,
    /// The thread list whose next page failed: the error and "Try again".
    ThreadListMoreFailed,
    /// The thread list whose first page failed with no thread known: the error and "Try
    /// again", not "No threads".
    ThreadListFirstPageFailed,
    /// The thread panel with `@` typed in its composer: the member suggestions above the
    /// field, the arrow keys on the second row.
    ThreadMention,
    /// The thread panel in a window too small for the room beside it: it takes the room's
    /// place, and its title names the room.
    ThreadPanelCompact,
    /// The thread list the same way: its title names the room.
    ThreadListCompact,
    /// The thread panel beside the room with Mark as spoiler on: the "+" menu holds the
    /// toggle in the narrow panel, and the spoiler bar above the field says it is on.
    ThreadSpoiler,
    /// A picture and a video their senders marked as spoilers: both covered, with the hint of
    /// a text spoiler and no Make bigger.
    RoomMediaSpoiler,
    /// The same with the picture clicked: it shows, with a button that covers it again, and
    /// the video stays covered.
    RoomMediaSpoilerShown,
    /// The unencrypted general room with its search in the dock: the hits for "sync" with the
    /// matching words marked, and More messages for the server's next page.
    RoomSearchResults,
    /// The search of the general room found nothing for its term.
    RoomSearchEmpty,
    /// The search of the general room while the server is still searching.
    RoomSearchLoading,
    /// The encrypted help room's search: the note that only messages this device loaded are
    /// searched, and the hits it found.
    RoomSearchEncrypted,
    /// The search of the general room failed: the error line over an empty list.
    RoomSearchError,
    /// A click on Dave's older hit, which the timeline has not loaded: the panel says it loads
    /// the message.
    RoomSearchJumping,
    /// The jump to Dave's older hit failed: the panel says the message was not found.
    RoomSearchJumpFailed,
    /// The search of the general room in a window too small for the room beside it: the
    /// panel takes the room's place, and its title names the room.
    RoomSearchCompact,
    /// The timeline with the identity marks beside the sender names: verified, changed, none.
    TimelineSenderMarks,
    /// QR sign-in: the code a signed-in device scans.
    LoginQr,
    /// QR sign-in: the other device scanned it, type the check code.
    LoginQrCheckCode,
    /// Settings, Link a new device: the code a new device scans.
    LinkDeviceQr,
    /// Settings, Link a new device: the new device scanned it, type the check code.
    LinkDeviceCheckCode,
    /// Settings, Extensions: one running, one the watchdog stopped, one invalid.
    SettingsExtensions,
    /// Settings, Extensions: the room picker of a capability is open.
    ExtensionGrants,
    /// An extension's panel in the main pane.
    ExtensionPanel,
    /// A room with a running call: Join call with the member count.
    CallAvailable,
    /// In a call: three participants, one speaking, self muted, and the call bar.
    CallActive,
    /// Settings, Audio and calls: the microphone and speakers as radio lists.
    SettingsAudio,
    /// Settings, Audio and calls, scrolled to the Call server card.
    AudioCallServer,
    /// Settings, the microphone switches: echo cancellation off, the denoiser on the GPU.
    NoiseSettings,
    /// Settings, where the noise suppression runs: the picker with a chosen GPU that was too
    /// slow, so the CPU runs and the reason shows.
    AudioDenoiseDevice,
    /// Settings, Audio and calls with the microphone test on: the meter under the microphone
    /// shows a voice that reaches the others.
    AudioMicTest,
    /// The manual voice gate while the microphone test runs: a keyboard under the mark, the
    /// gate shut, the others hear nothing.
    AudioGateMeter,
    /// Settings, Audio and calls, Echo setup: the profile of the devices in use, with both
    /// speakers and two check rounds.
    EchoSetup,
    /// The echo setup while it runs its second check.
    EchoSetupRunning,
    /// The echo setup scrolled down to the profiles of the account's other setups: the
    /// headset alone and the built-in pair.
    EchoSetupOthers,
    /// The echo setup with Details open: what each speaker's echo looks like, the room's
    /// noise, how echo cancellation is set up and the check rounds.
    EchoSetupDetails,
    /// In a call with cameras and a screen share: the video grid and our own preview.
    CallVideo,
    /// The same call in a wide window: the call has the middle, the chat sits beside it, and
    /// the microphone control shows Alice speaking.
    CallWide,
    /// The same call in theater mode: it has the window right of the rail, the room list is
    /// gone, the call's controls sit under its tiles and the chat under the call.
    CallTheater,
    /// Theater mode with the chat hidden: the call takes the whole height.
    CallTheaterNoChat,
    /// Carol's camera clicked: her tile is the large one, Bob's screen a thumbnail.
    CallFocus,
    /// Bob's screen in the whole window right of the rail, with the way back above it.
    CallFull,
    /// Share screen on a platform that lists screens: gacast's own picker.
    ScreenPicker,
    /// The volume button at the end of Bob's line clicked: his volume menu under it.
    CallVolumeMenu,
    /// The call without pictures in a narrow window: a tile whose device does not encrypt
    /// says so in words under its name.
    CallNarrow,
    /// The video call in a narrow window: the people stand under the shared screen, and the
    /// card keeps to about half of the window, so the chat has its messages.
    CallVideoNarrow,
    /// The call beside the chat in a wide window with Search open: the panel narrows the
    /// call's column, the tiles keep to it, and the panel stays inside the window.
    CallSearch,
    /// The same at 1600 by 900, where the panel leaves the chat no room beside the call: the
    /// call stands over the chat.
    CallSearchNarrow,
    /// The help room scrolled to its first loaded message while the page before it loads.
    RoomHistoryLoading,
    /// The same after the page failed: why, and the button that asks again.
    RoomHistoryFailed,
    /// Settings, Audio and calls: the camera picker with its preview on.
    VideoSettings,
    /// Verification: our QR code, large.
    VerifyQrShow,
    /// Verification: the camera view that looks for their code.
    VerifyQrScan,
    /// The app is locked: the lock screen with the fingerprint check and the passphrase fallback.
    LockScreen,
    /// The lock screen after a check failed: the reason shows.
    LockError,
    /// The lock screen with the lock passphrase field open.
    LockPassphrase,
    /// The lock screen during a call: In a call with Mute and Hang up.
    LockInCall,
    /// Settings, Security: the Lock card.
    SettingsSecurityLock,
    /// Settings, Security: the Storage card with a storage passphrase set.
    SettingsSecurityStorage,
    /// Settings, Security: the Storage card after Skip, with no storage passphrase.
    SettingsSecurityStorageNone,
    /// Account for an account that signed in through an identity provider, while its password
    /// change waits for the confirmation in the browser: the page, Open again and Stop waiting.
    SettingsAccountPasswordBrowser,
    /// Account after a download: the warning, the file and Download your data.
    SettingsAccountDownload,
    /// Account, the Name and picture card at rest: the name in its field, Save name, and the
    /// initials with Upload picture, as for an account without a picture.
    SettingsAccountIdentity,
    /// The same card for an account with a picture: the picture and Remove picture.
    SettingsAccountIdentityAvatar,
    /// A new name and a new picture on their way: both say they are saving.
    SettingsAccountIdentitySaving,
    /// The server refused the name and the picture: the reason of each beside it.
    SettingsAccountIdentityError,
    /// The Deactivate account dialog of a password account: the warning, Erase my messages
    /// switched on and the password field.
    SettingsAccountDeactivate,
    /// The same dialog of an OAuth account, after Open account page: the page's address.
    SettingsAccountDeactivateOauth,
    /// Account, Email and phone with nothing linked.
    SettingsAccountThreepidsEmpty,
    /// Account, Email and phone with an email and a phone number, each with Remove.
    SettingsAccountThreepids,
    /// Account, Email and phone while the server is asked for the email link.
    SettingsAccountEmailSending,
    /// Account, Email and phone after the link went out: I clicked the link and the password.
    SettingsAccountEmailSent,
    /// Account, Email and phone after the server refused to send the link.
    SettingsAccountEmailFailed,
    /// Settings, General: the Language card with its three choices.
    SettingsGeneral,
    /// Show logs on the Logs tab: the viewer with a span of lines of every level.
    SettingsLogs,
    /// The viewer narrowed to warnings and errors that mention the call.
    SettingsLogsFiltered,
    /// The viewer while the app reads the lines.
    SettingsLogsLoading,
    /// The viewer with a filter that leaves no line, and Clear filter.
    SettingsLogsNoMatch,
    /// Settings, General, scrolled to the Updates card: the version, a newer release that the
    /// app installs with Install, Check now, automatic checks on and automatic installs off.
    SettingsUpdates,
    /// The Updates card of a build that does not look for releases: the version and one line.
    SettingsUpdatesUnsupported,
    /// Settings, General, after the run's own colors and then Large were picked in the
    /// Appearance card: the whole window at the large size, the card with the swatch of every
    /// layout, and the colors and Large both checked, as the size keeps the colors.
    SettingsAppearance,
    /// Settings, General, the Edit layout page in a wide window: a copy of Light with a muted
    /// text color that is hard to read, the contrast warning under it, and the preview beside
    /// the controls.
    LayoutEditor,
    /// The same page in a window under 1280 px wide: the preview sits below the controls.
    LayoutEditorNarrow,
    /// Settings, General, after a layout file from a newer gacast was picked: the card says why
    /// it was refused and the list is unchanged.
    LayoutImportError,
    /// Settings, Changelog: notable changes per release, with `[Unreleased]` attributed to the
    /// version this build was released under.
    SettingsChangelog,
    /// Settings, Licenses: everything gacast is built from with its license, as the tab
    /// opens: the parts first, then the start of the library list.
    SettingsLicenses,
    /// Settings, Licenses, scrolled to the end of the list: the small licenses and the one
    /// library each covers.
    SettingsLicensesEnd,
    /// The setup wizard's first step: the Language radios, Next and no Back.
    SetupLanguage,
    /// The wizard's Appearance step: a card with a live preview for every layout, Follow the
    /// system chosen.
    SetupAppearance,
    /// The wizard's Sign in step with the methods page of a server that takes a password,
    /// embedded in the wizard's frame, with Sign in later.
    SetupSignIn,
    /// The wizard's last step, signed in: the summary and Open gacast.
    SetupDone,
    /// The Appearance step in a window under 720 px wide: the cards stack and the page scrolls.
    SetupNarrow,
    /// The create-poll dialog with a question and three answers, the third row added.
    PollCreate,
    /// The create-poll dialog after Create with no question and an empty answer.
    PollCreateInvalid,
    /// An open disclosed poll: counts and percentages, the user's vote marked, End poll.
    PollOpenDisclosed,
    /// End poll pressed on the open poll: the question whether to end it for everyone, with
    /// End poll and Keep open.
    PollEndAsk,
    /// An open undisclosed poll: only the number of votes and the user's vote.
    PollOpenUndisclosed,
    /// An ended poll: the final results and the winning answer marked.
    PollEnded,
    /// The power levels editor opened from Bob's person panel by an admin: his role and
    /// every requirement editable.
    PowerLevelsAdmin,
    /// The same editor for a user at level 0: every control disabled.
    PowerLevelsReadOnly,
    /// The editor of a moderator at 50 for Bob, a peer at 50: his role shows as text, and
    /// the ban (75) and settings (100) levels above the user are disabled.
    PowerLevelsModerator,
    /// The admin picked Moderator for themselves next to another admin: the warning about
    /// lowering their own level.
    PowerLevelsLowerSelf,
    /// The only admin picked Moderator for themselves: the warning about the last admin.
    PowerLevelsLastAdmin,
    /// The editor of an admin opened for Bob, a creator of the room: his role shows as
    /// Creator, with no choices and no level to type.
    PowerLevelsCreator,
    /// The member list of a knock room with two requests to join, one with a reason, each
    /// with Approve and Deny, and the field for a denial's reason.
    KnockRequests,
    /// Explore with a knock room whose Ask to join preview is open and a reason typed.
    KnockPreview,
    /// The Ask to join preview after the knock went: the request waits for an answer.
    KnockPending,
    /// Explore after a member approved the knock: the knock room's row offers the invite.
    KnockInvited,
    /// The Leave question about a public room the user is not the last admin of.
    RoomLeave,
    /// The Leave question when the user is the room's last admin.
    RoomLeaveLastAdmin,
    /// The Leave question about a room that is not public: coming back needs an invite.
    RoomLeavePrivate,
    /// The menu of a space's entry in the sidebar: its place, its rooms, its link, the pin
    /// and Leave space.
    SpaceMenu,
    /// The Leave question about a private space the user is the last admin of.
    SpaceLeave,
    /// The settings of a space, opened from its menu: no history, encryption or notifications.
    SpaceSettings,
    /// The same settings with another name typed: Save name shows beside the field.
    SpaceSettingsEdited,
    /// The same settings once the new name went through: the foot says all changes are saved.
    SpaceSettingsSaved,
    /// The settings of a space on the Access page: who can join, Public chosen.
    SpaceSettingsAccess,
    /// The Invite dialog with nothing typed.
    RoomInvite,
    /// The Invite dialog with the people the user directory found.
    RoomInviteResults,
    /// The Invite dialog showing the picked person's profile before Send invite.
    RoomInvitePreview,
    /// The Invite dialog after the invite could not be sent.
    RoomInviteFailed,
    /// The room settings dialog as a room admin: every control enabled, the room restricted
    /// to Rust Lang, two addresses and the room in the directory.
    RoomSettingsAdmin,
    /// The room settings dialog as a member without rights: every control disabled.
    RoomSettingsMember,
    /// The warning over the room settings before encryption is turned on.
    RoomSettingsEncryption,
    /// The room settings dialog of a moderator who may not change the history or encryption,
    /// after the server refused the topic as not allowed.
    RoomSettingsSaveError,
    /// The room settings dialog as a room admin on the Access page: who can join, the space
    /// whose members can, and who can read the history.
    RoomSettingsAccess,
    /// The room settings dialog as a room admin on the Addresses page: two addresses, the
    /// field for a new one and the room directory.
    RoomSettingsAddresses,
    /// The room settings dialog as a room admin on the Messages page: encryption and the
    /// user's own notifications.
    RoomSettingsMessages,
    /// The member list with presence: Bob online, Carol away five minutes, Dave offline two
    /// days; Erin was never reported and has no dot.
    PresenceMembers,
    /// The person panel of Bob, away, last active an hour ago.
    PresenceUserPanel,
    /// The direct messages with their people's dots.
    PresenceDms,
    /// A server without presence: dots showed, then the probe found the server does not track
    /// presence, and the member list shows no dots.
    PresenceNone,
    /// Settings, Account with the Status card, Away chosen.
    PresenceStatus,
    /// Settings, Security: the Export room keys dialog with a file chosen, a strong
    /// passphrase and its hint, and the confirmation typed.
    SettingsKeysExport,
    /// The export dialog after Export with two passphrases that differ: the refusal.
    SettingsKeysExportMismatch,
    /// The export dialog while the keys are written in the background.
    SettingsKeysExportRunning,
    /// Settings, Security: the Import room keys dialog with a file chosen and the passphrase.
    SettingsKeysImport,
    /// The import dialog after the import: how many keys were new.
    SettingsKeysImportDone,
    /// The import dialog after a wrong passphrase: why it failed.
    SettingsKeysImportWrongPassphrase,
    /// The import dialog after a file that is no key export: why it failed.
    SettingsKeysImportBadFile,
}

impl Scenario {
    /// The window size of the scenario in logical pixels.
    #[must_use]
    pub fn size(self) -> (u32, u32) {
        match self {
            Scenario::SettingsNarrow | Scenario::SetupNarrow => (NARROW_WIDTH, HEIGHT),
            Scenario::VerifyPanelNarrow => (PANEL_NARROW_WIDTH, HEIGHT),
            Scenario::MemberListCompact => (COMPACT_WIDTH, HEIGHT),
            Scenario::ThreadPanelCompact
            | Scenario::ThreadListCompact
            | Scenario::RoomSearchCompact => (ALONE_WIDTH, HEIGHT),
            Scenario::CallWide
            | Scenario::CallTheater
            | Scenario::CallTheaterNoChat
            | Scenario::CallFull
            | Scenario::LayoutEditor => (WIDE_WIDTH, WIDE_HEIGHT),
            Scenario::LayoutEditorNarrow => (NARROW_WIDTH, HEIGHT),
            Scenario::CallNarrow | Scenario::CallVideoNarrow => (CALL_NARROW_WIDTH, HEIGHT),
            Scenario::CallSearch => CALL_SEARCH_SIZE,
            Scenario::CallSearchNarrow => (WIDE_WIDTH, WIDE_HEIGHT),
            _ => (WIDTH, HEIGHT),
        }
    }

    /// The stable name, the same one `--scenario` takes.
    pub fn name(self) -> &'static str {
        match self {
            Scenario::Login => "login",
            Scenario::LoginServer => "login-server",
            Scenario::LoginMethodsOauth => "login-methods-oauth",
            Scenario::LoginMethodsSso => "login-methods-sso",
            Scenario::LoginBrowserWait => "login-browser-wait",
            Scenario::LoginDeviceGrant => "login-device-grant",
            Scenario::LoginPending => "login-pending",
            Scenario::LoginError => "login-error",
            Scenario::Signup => "signup",
            Scenario::SignupEmail => "signup-email",
            Scenario::SignupBrowser => "signup-browser",
            Scenario::PassphraseCreate => "passphrase-create",
            Scenario::PassphraseUnlock => "passphrase-unlock",
            Scenario::PassphraseStartOver => "passphrase-start-over",
            Scenario::HomeEmpty => "home-empty",
            Scenario::HomeSpaces => "home-spaces",
            Scenario::SpaceRooms => "space-rooms",
            Scenario::SpaceAddRooms => "space-add-rooms",
            Scenario::SpaceAddRoomsEmpty => "space-add-rooms-empty",
            Scenario::SpaceAddRoomsFiltered => "space-add-rooms-filtered",
            Scenario::SpaceAddRoomsSelected => "space-add-rooms-selected",
            Scenario::SpaceRemoveRoom => "space-remove-room",
            Scenario::HomeserverRooms => "homeserver-rooms",
            Scenario::HomeserverSpaces => "homeserver-spaces",
            Scenario::RoomTimeline => "room-timeline",
            Scenario::RoomComposer => "room-composer",
            Scenario::ComposerReply => "composer-reply",
            Scenario::ComposerEdit => "composer-edit",
            Scenario::ComposerEmoji => "composer-emoji",
            Scenario::ComposerMention => "composer-mention",
            Scenario::ComposerRoomMention => "composer-room-mention",
            Scenario::RoomMentions => "room-mentions",
            Scenario::RoomFormattedMention => "room-formatted-mention",
            Scenario::TypingOne => "typing-one",
            Scenario::TypingTwo => "typing-two",
            Scenario::TypingSeveral => "typing-several",
            Scenario::RoomSending => "room-sending",
            Scenario::RoomTrust => "room-trust",
            Scenario::RoomReactions => "room-reactions",
            Scenario::RoomEditHistory => "room-edit-history",
            Scenario::RoomEditHistoryLoading => "room-edit-history-loading",
            Scenario::RoomEditHistoryFailed => "room-edit-history-failed",
            Scenario::RoomForward => "room-forward",
            Scenario::RoomForwardFiltered => "room-forward-filtered",
            Scenario::RoomForwardFailed => "room-forward-failed",
            Scenario::RoomPinned => "room-pinned",
            Scenario::RoomPinnedAll => "room-pinned-all",
            Scenario::RoomForwardSending => "room-forward-sending",
            Scenario::RoomForwardNoRooms => "room-forward-no-rooms",
            Scenario::RoomStickerLocation => "room-sticker-location",
            Scenario::RoomLocationDialog => "room-location-dialog",
            Scenario::RoomLocationError => "room-location-error",
            Scenario::RoomLocationFailed => "room-location-failed",
            Scenario::RoomPinnedLoading => "room-pinned-loading",
            Scenario::RoomPinnedFailed => "room-pinned-failed",
            Scenario::RoomPinnedJumpFailed => "room-pinned-jump-failed",
            Scenario::RoomPinnedOne => "room-pinned-one",
            Scenario::RoomPinnedUnpinned => "room-pinned-unpinned",
            Scenario::RoomReply => "room-reply",
            Scenario::RoomAttachments => "room-attachments",
            Scenario::RoomPastePicture => "room-paste-picture",
            Scenario::RoomPastePictureSpoiler => "room-paste-picture-spoiler",
            Scenario::ComposerSpoiler => "composer-spoiler",
            Scenario::ComposerEditLast => "composer-edit-last",
            Scenario::RoomPictureEnlarged => "room-picture-enlarged",
            Scenario::RoomAudioIdle => "room-audio-idle",
            Scenario::RoomAudioPlaying => "room-audio-playing",
            Scenario::RoomAudioPaused => "room-audio-paused",
            Scenario::RoomAudioVoice => "room-audio-voice",
            Scenario::RoomAudioFailed => "room-audio-failed",
            Scenario::RoomVideoIdle => "room-video-idle",
            Scenario::RoomVideoPlaying => "room-video-playing",
            Scenario::RoomVideoEnlarged => "room-video-enlarged",
            Scenario::RoomVideoFailed => "room-video-failed",
            Scenario::RoomVoiceIdle => "room-voice-idle",
            Scenario::RoomVoiceRecording => "room-voice-recording",
            Scenario::RoomVoiceNoMicrophone => "room-voice-no-microphone",
            Scenario::RoomMessageActions => "room-message-actions",
            Scenario::RoomFormatted => "room-formatted",
            Scenario::RoomSpoiler => "room-spoiler",
            Scenario::RoomSpoilerRevealed => "room-spoiler-revealed",
            Scenario::RoomEmoteNotice => "room-emote-notice",
            Scenario::RoomReadReceipts => "room-read-receipts",
            Scenario::RoomUnreadMarker => "room-unread-marker",
            Scenario::RoomListMarkedUnread => "room-list-marked-unread",
            Scenario::SettingsReceiptsOff => "settings-receipts-off",
            Scenario::SettingsOsNotifications => "settings-os-notifications",
            Scenario::SettingsOsNotificationsOff => "settings-os-notifications-off",
            Scenario::RoomListTagged => "room-list-tagged",
            Scenario::RoomListMuted => "room-list-muted",
            Scenario::RoomListVoice => "room-list-voice",
            Scenario::SettingsNotifications => "settings-notifications",
            Scenario::SettingsNotificationsLoading => "settings-notifications-loading",
            Scenario::RoomTombstone => "room-tombstone",
            Scenario::RoomPredecessor => "room-predecessor",
            Scenario::RoomLinkPreview => "room-link-preview",
            Scenario::RoomLinkPreviewNoImage => "room-link-preview-no-image",
            Scenario::DmInvites => "dm-invites",
            Scenario::NewDm => "new-dm",
            Scenario::GoTo => "go-to",
            Scenario::GoToTyped => "go-to-typed",
            Scenario::NewRoom => "new-room",
            Scenario::NewRoomPublic => "new-room-public",
            Scenario::NewRoomAdvanced => "new-room-advanced",
            Scenario::NewSpace => "new-space",
            Scenario::HomeAccounts => "home-accounts",
            Scenario::HomeNotifications => "home-notifications",
            Scenario::NoticeIdentityDisplayName => "notice-identity-display-name",
            Scenario::NoticeRemovedFromRoom => "notice-removed-from-room",
            Scenario::NoticeUpdateAvailable => "notice-update-available",
            Scenario::NoticeUpdateByHand => "notice-update-by-hand",
            Scenario::NoticeUpdateInstalled => "notice-update-installed",
            Scenario::RailBadge => "rail-badge",
            Scenario::RailHiddenServers => "rail-hidden-servers",
            Scenario::AddSpace => "add-space",
            Scenario::Explore => "explore",
            Scenario::RoomListFilter => "room-list-filter",
            Scenario::RoomListFilterEmpty => "room-list-filter-empty",
            Scenario::ExploreSearch => "explore-search",
            Scenario::ExploreSearchEmpty => "explore-search-empty",
            Scenario::SpaceHierarchy => "space-hierarchy",
            Scenario::SpaceHierarchyLoading => "space-hierarchy-loading",
            Scenario::SpaceHierarchyEmpty => "space-hierarchy-empty",
            Scenario::SpaceHierarchyError => "space-hierarchy-error",
            Scenario::SettingsAccount => "settings-account",
            Scenario::SettingsSecurity => "settings-security",
            Scenario::SettingsSecurityUnverified => "settings-security-unverified",
            Scenario::SettingsAccountClassicSync => "settings-account-classic-sync",
            Scenario::SettingsNarrow => "settings-narrow",
            Scenario::RecoveryKey => "recovery-key",
            Scenario::DehydrationOff => "dehydration-off",
            Scenario::DehydrationOn => "dehydration-on",
            Scenario::DehydrationStale => "dehydration-stale",
            Scenario::DehydrationUnavailable => "dehydration-unavailable",
            Scenario::VerificationIncoming => "verification-incoming",
            Scenario::VerificationEmoji => "verification-emoji",
            Scenario::VerificationDone => "verification-done",
            Scenario::VerifyPanelEmoji => "verify-panel-emoji",
            Scenario::VerifyPanelNarrow => "verify-panel-narrow",
            Scenario::VerifyPanelSending => "verify-panel-sending",
            Scenario::VerifyPanelStarting => "verify-panel-starting",
            Scenario::RoomIdentityWarning => "room-identity-warning",
            Scenario::UserPanel => "user-panel",
            Scenario::UserPanelViolation => "user-panel-violation",
            Scenario::UserPanelIgnored => "user-panel-ignored",
            Scenario::IgnoreConfirm => "ignore-confirm",
            Scenario::SettingsIgnoredEmpty => "settings-ignored-empty",
            Scenario::SettingsIgnored => "settings-ignored",
            Scenario::MemberList => "member-list",
            Scenario::MemberListCompact => "member-list-compact",
            Scenario::MemberListRoles => "member-list-roles",
            Scenario::MemberListCreator => "member-list-creator",
            Scenario::MemberListModeration => "member-list-moderation",
            Scenario::MemberMenu => "member-menu",
            Scenario::MemberKick => "member-kick",
            Scenario::MemberBanFailed => "member-ban-failed",
            Scenario::MemberUnbanSending => "member-unban-sending",
            Scenario::ReportMessage => "report-message",
            Scenario::RoomMenu => "room-menu",
            Scenario::ReportRoomFailed => "report-room-failed",
            Scenario::ThreadPanel => "thread-panel",
            Scenario::ThreadList => "thread-list",
            Scenario::ThreadListLoadingMore => "thread-list-loading-more",
            Scenario::ThreadListEnd => "thread-list-end",
            Scenario::ThreadListMoreFailed => "thread-list-more-failed",
            Scenario::ThreadListFirstPageFailed => "thread-list-first-page-failed",
            Scenario::ThreadMention => "thread-mention",
            Scenario::ThreadPanelCompact => "thread-panel-compact",
            Scenario::ThreadListCompact => "thread-list-compact",
            Scenario::ThreadSpoiler => "thread-spoiler",
            Scenario::RoomMediaSpoiler => "room-media-spoiler",
            Scenario::RoomMediaSpoilerShown => "room-media-spoiler-shown",
            Scenario::RoomSearchResults => "room-search-results",
            Scenario::RoomSearchEmpty => "room-search-empty",
            Scenario::RoomSearchLoading => "room-search-loading",
            Scenario::RoomSearchEncrypted => "room-search-encrypted",
            Scenario::RoomSearchError => "room-search-error",
            Scenario::RoomSearchJumping => "room-search-jumping",
            Scenario::RoomSearchJumpFailed => "room-search-jump-failed",
            Scenario::RoomSearchCompact => "room-search-compact",
            Scenario::TimelineSenderMarks => "timeline-sender-marks",
            Scenario::LoginQr => "login-qr",
            Scenario::LoginQrCheckCode => "login-qr-check-code",
            Scenario::LinkDeviceQr => "link-device-qr",
            Scenario::LinkDeviceCheckCode => "link-device-check-code",
            Scenario::SettingsExtensions => "settings-extensions",
            Scenario::ExtensionGrants => "extension-grants",
            Scenario::ExtensionPanel => "extension-panel",
            Scenario::CallAvailable => "call-available",
            Scenario::CallActive => "call-active",
            Scenario::SettingsAudio => "settings-audio",
            Scenario::AudioCallServer => "audio-call-server",
            Scenario::NoiseSettings => "noise-settings",
            Scenario::AudioDenoiseDevice => "audio-denoise-device",
            Scenario::AudioMicTest => "audio-mic-test",
            Scenario::AudioGateMeter => "audio-gate-meter",
            Scenario::EchoSetup => "echo-setup",
            Scenario::EchoSetupRunning => "echo-setup-running",
            Scenario::EchoSetupOthers => "echo-setup-others",
            Scenario::EchoSetupDetails => "echo-setup-details",
            Scenario::CallVideo => "call-video",
            Scenario::CallWide => "call-wide",
            Scenario::CallTheater => "call-theater",
            Scenario::CallTheaterNoChat => "call-theater-no-chat",
            Scenario::CallFocus => "call-focus",
            Scenario::CallFull => "call-full",
            Scenario::ScreenPicker => "screen-picker",
            Scenario::CallVolumeMenu => "call-volume-menu",
            Scenario::CallNarrow => "call-narrow",
            Scenario::CallVideoNarrow => "call-video-narrow",
            Scenario::CallSearch => "call-search",
            Scenario::CallSearchNarrow => "call-search-narrow",
            Scenario::RoomHistoryLoading => "room-history-loading",
            Scenario::RoomHistoryFailed => "room-history-failed",
            Scenario::VideoSettings => "video-settings",
            Scenario::VerifyQrShow => "verify-qr-show",
            Scenario::VerifyQrScan => "verify-qr-scan",
            Scenario::LockScreen => "lock-screen",
            Scenario::LockError => "lock-error",
            Scenario::LockPassphrase => "lock-passphrase",
            Scenario::LockInCall => "lock-in-call",
            Scenario::SettingsSecurityLock => "settings-security-lock",
            Scenario::SettingsSecurityStorage => "settings-security-storage",
            Scenario::SettingsSecurityStorageNone => "settings-security-storage-none",
            Scenario::SettingsAccountPasswordBrowser => "settings-account-password-browser",
            Scenario::SettingsAccountDownload => "settings-account-download",
            Scenario::SettingsAccountIdentity => "settings-account-identity",
            Scenario::SettingsAccountIdentityAvatar => "settings-account-identity-avatar",
            Scenario::SettingsAccountIdentitySaving => "settings-account-identity-saving",
            Scenario::SettingsAccountIdentityError => "settings-account-identity-error",
            Scenario::SettingsAccountDeactivate => "settings-account-deactivate",
            Scenario::SettingsAccountDeactivateOauth => "settings-account-deactivate-oauth",
            Scenario::SettingsAccountThreepidsEmpty => "settings-account-threepids-empty",
            Scenario::SettingsAccountThreepids => "settings-account-threepids",
            Scenario::SettingsAccountEmailSending => "settings-account-email-sending",
            Scenario::SettingsAccountEmailSent => "settings-account-email-sent",
            Scenario::SettingsAccountEmailFailed => "settings-account-email-failed",
            Scenario::SettingsGeneral => "settings-general",
            Scenario::SettingsLogs => "settings-logs",
            Scenario::SettingsLogsFiltered => "settings-logs-filtered",
            Scenario::SettingsLogsLoading => "settings-logs-loading",
            Scenario::SettingsLogsNoMatch => "settings-logs-no-match",
            Scenario::SettingsUpdates => "settings-updates",
            Scenario::SettingsUpdatesUnsupported => "settings-updates-unsupported",
            Scenario::SettingsAppearance => "settings-appearance",
            Scenario::LayoutEditor => "layout-editor",
            Scenario::LayoutEditorNarrow => "layout-editor-narrow",
            Scenario::LayoutImportError => "layout-import-error",
            Scenario::SettingsChangelog => "settings-changelog",
            Scenario::SettingsLicenses => "settings-licenses",
            Scenario::SettingsLicensesEnd => "settings-licenses-end",
            Scenario::SetupLanguage => "setup-language",
            Scenario::SetupAppearance => "setup-appearance",
            Scenario::SetupSignIn => "setup-sign-in",
            Scenario::SetupDone => "setup-done",
            Scenario::SetupNarrow => "setup-narrow",
            Scenario::PollCreate => "poll-create",
            Scenario::PollCreateInvalid => "poll-create-invalid",
            Scenario::PollOpenDisclosed => "poll-open-disclosed",
            Scenario::PollEndAsk => "poll-end-ask",
            Scenario::PollOpenUndisclosed => "poll-open-undisclosed",
            Scenario::PollEnded => "poll-ended",
            Scenario::PowerLevelsAdmin => "power-levels-admin",
            Scenario::PowerLevelsReadOnly => "power-levels-read-only",
            Scenario::PowerLevelsModerator => "power-levels-moderator",
            Scenario::PowerLevelsLowerSelf => "power-levels-lower-self",
            Scenario::PowerLevelsLastAdmin => "power-levels-last-admin",
            Scenario::PowerLevelsCreator => "power-levels-creator",
            Scenario::KnockRequests => "knock-requests",
            Scenario::KnockPreview => "knock-preview",
            Scenario::KnockPending => "knock-pending",
            Scenario::KnockInvited => "knock-invited",
            Scenario::RoomLeave => "room-leave",
            Scenario::RoomLeaveLastAdmin => "room-leave-last-admin",
            Scenario::RoomLeavePrivate => "room-leave-private",
            Scenario::SpaceMenu => "space-menu",
            Scenario::SpaceLeave => "space-leave",
            Scenario::SpaceSettings => "space-settings",
            Scenario::SpaceSettingsEdited => "space-settings-edited",
            Scenario::SpaceSettingsSaved => "space-settings-saved",
            Scenario::SpaceSettingsAccess => "space-settings-access",
            Scenario::RoomInvite => "room-invite",
            Scenario::RoomInviteResults => "room-invite-results",
            Scenario::RoomInvitePreview => "room-invite-preview",
            Scenario::RoomInviteFailed => "room-invite-failed",
            Scenario::RoomSettingsAdmin => "room-settings-admin",
            Scenario::RoomSettingsMember => "room-settings-member",
            Scenario::RoomSettingsEncryption => "room-settings-encryption",
            Scenario::RoomSettingsSaveError => "room-settings-save-error",
            Scenario::RoomSettingsAccess => "room-settings-access",
            Scenario::RoomSettingsAddresses => "room-settings-addresses",
            Scenario::RoomSettingsMessages => "room-settings-messages",
            Scenario::PresenceMembers => "presence-members",
            Scenario::PresenceUserPanel => "presence-user-panel",
            Scenario::PresenceDms => "presence-dms",
            Scenario::PresenceNone => "presence-none",
            Scenario::PresenceStatus => "presence-status",
            Scenario::SettingsKeysExport => "settings-keys-export",
            Scenario::SettingsKeysExportMismatch => "settings-keys-export-mismatch",
            Scenario::SettingsKeysExportRunning => "settings-keys-export-running",
            Scenario::SettingsKeysImport => "settings-keys-import",
            Scenario::SettingsKeysImportDone => "settings-keys-import-done",
            Scenario::SettingsKeysImportWrongPassphrase => "settings-keys-import-wrong-passphrase",
            Scenario::SettingsKeysImportBadFile => "settings-keys-import-bad-file",
        }
    }
}

/// The confirmation page of `settings-account-password-browser`.
const PASSWORD_PAGE: &str =
    "https://synapse.test/_matrix/client/v3/auth/m.login.sso/fallback/web?session=wJalrXUtnFEMI";
/// The file of `settings-account-download`.
const DOWNLOAD_PATH: &str = "/home/alice/Downloads/gacast-alice-synapse.test-20261111-162300.json";

/// The note under the Call server field when the homeserver advertises none but one is set.
const AUDIO_NOTE: &str =
    "Your homeserver does not provide a call server, so calls use this address.";

/// The line under the microphone switches in the noise-settings scenario.
const NOISE_BACKEND: &str = "Noise suppression runs on the Intel Arc B580 (dedicated GPU).";

/// The lines of the audio-denoise-device scenario.
const DENOISE_BACKEND: &str = "Noise suppression runs on the CPU.";
const DENOISE_REASON: &str =
    "Intel UHD 770 is too slow for live noise suppression. Choose Automatic or another device.";

/// Window size of the scenarios.
pub const WIDTH: u32 = 1100;
pub const HEIGHT: u32 = 700;
/// Window width of `settings-narrow`, under the 720 px where the tab list shows icons only.
pub const NARROW_WIDTH: u32 = 640;
/// Window width of `verify-panel-narrow`, under the width where the room list gives way to an
/// open panel.
pub const PANEL_NARROW_WIDTH: u32 = 480;
/// A window between `size::NARROW` and `size::dock_beside()`: the width `scripts/dev.sh` opens
/// on a tiled half of a screen.
pub const COMPACT_WIDTH: u32 = 848;
/// A window too small for the room beside an open side panel (`theme::room_beside()`) and
/// wider than `size::NARROW`: the panel takes the room's place.
pub const ALONE_WIDTH: u32 = 760;
/// Window size of `call-wide`, over the width where the chat moves beside the call.
pub const WIDE_WIDTH: u32 = 1600;
pub const WIDE_HEIGHT: u32 = 900;

/// A scenario ready to render.
pub struct Built {
    pub ui: Ui,
    /// Boxed because an `App` is tens of kilobytes, and a debug build gives every temporary
    /// that holds one its own slot of the frame. With the `App` inline, the builders with many
    /// arms ran out of a test thread's 2 MiB stack.
    pub app: Box<App>,
    pub sink: RecordingSink,
}

/// Window width of `call-narrow` and `call-video-narrow`: the room list still shows, and the
/// call card is a little over 340 px wide.
pub const CALL_NARROW_WIDTH: u32 = 760;

/// Window size of `call-search`: a large screen, where the chat stays beside the call with
/// the search panel open.
pub const CALL_SEARCH_SIZE: (u32, u32) = (2400, 1300);

/// How long the call of the call scenarios has run: 12 minutes and 34 seconds.
const CALL_RAN_MS: u64 = 754_000;
/// The same as the call's clock shows it.
const CALL_RAN: &str = "12:34";

/// A guest in `call-video` whose name is wider than a tile.
const LONG_NAME: &str = "Bartholomew Montgomery-Featherstonehaugh the Third of Westmoreland";

/// Runs frames until the retained lists have mounted their rows.
/// Runs a few frames so what an input changed reaches the scene.
pub fn settle(ui: &Ui, app: &mut App) {
    for _ in 0..4 {
        ui.sync(app);
        app.frame();
        history_starts(ui);
    }
}

/// The scenarios' rooms hold their whole history: a page of older messages the timeline asks
/// for is answered with the room's start, as the server answers at a room's first event.
pub fn history_starts(ui: &Ui) {
    let room = ui.with_state(|s| match (&s.timeline, &s.history) {
        (Some((room, _)), gacast_core::HistoryPaging::Loading) => Some(room.clone()),
        _ => None,
    });
    if let Some(room) = room {
        ui.apply_event(Event::HistoryPaging {
            room,
            paging: gacast_core::HistoryPaging::Start,
        });
    }
}

fn find(app: &App, role: Role, name: &str) -> Result<schnellui::scene::WidgetId, String> {
    app.find_widget(role, Some(name))
        .ok_or_else(|| format!("no {role:?} named {name:?}"))
}

/// Clicks a widget through the same action path a screen reader uses.
pub fn click(ui: &Ui, app: &mut App, role: Role, name: &str) -> Result<(), String> {
    let id = find(app, role, name)?;
    // A pointer press focuses the control it lands on before the click acts, and the ring
    // stays off as it does under a mouse. The screens then show what a mouse user sees: no
    // ring on whichever control the focus falls to when the click replaces the one that had it.
    app.pointer_focus(Some(id));
    let request = ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: to_access_id(id),
        data: None,
    };
    app.dispatch_action(&request);
    settle(ui, app);
    Ok(())
}

/// Replaces the value of a text field, like typing.
pub fn type_into(ui: &Ui, app: &mut App, name: &str, value: &str) -> Result<(), String> {
    let id = find(app, Role::TextInput, name)
        .or_else(|_| find(app, Role::PasswordInput, name))
        .or_else(|_| find(app, Role::MultilineTextInput, name))?;
    app.set_text_value(id, value);
    settle(ui, app);
    Ok(())
}

fn fresh(core: Core) -> (Ui, Box<App>, RecordingSink) {
    fresh_with(core, fixtures::StillPictures::default())
}

/// Like `fresh`, with pictures for the live images.
fn fresh_with(mut core: Core, pictures: fixtures::StillPictures) -> (Ui, Box<App>, RecordingSink) {
    // The fixture accounts have no email or phone number, as the server already said, so
    // opening Settings asks the server nothing.
    if let (None, Some(account)) = (
        &core.state().threepids.list,
        core.state().active_account.clone(),
    ) {
        core.apply(Event::ThreePidsLoaded {
            account,
            list: Vec::new(),
        });
    }
    let sink = RecordingSink::new();
    let ui = Ui::new(core, sink.clone());
    // The scenarios click by the English names. `build_in` switches the finished screen.
    ui.set_language(Language::En, None);
    ui.set_pictures(pictures);
    // The room list tells the time of a room's last message against this clock.
    ui.set_clock(|| fixtures::NOW_MS);
    // A call the fixture is in has run a while, so its clock shows more than zeros.
    ui.set_call_since(fixtures::NOW_MS - CALL_RAN_MS);
    // Scenarios never touch the desktop clipboard.
    ui.set_clipboard(crate::MemoryClipboard::new());
    // A layout asked for by `build_with` is in place before the scenario drives anything, so
    // the screen is built the same way as without one, hover and tooltips included.
    if let Some(layout) = START_LAYOUT.get() {
        ui.set_layout(layout);
    }
    let mut app = Box::new(ui.mount(WIDTH, HEIGHT, 1.0));
    settle(&ui, &mut app);
    (ui, app, sink)
}

thread_local! {
    /// The layout `build_with` asks for, read by `fresh_with` before the window is mounted.
    static START_LAYOUT: std::cell::Cell<Option<LayoutId>> = const { std::cell::Cell::new(None) };
}

const SERVER: &str = "https://synapse.test";
const ISSUER: &str = "https://account.synapse.test/";
/// The fixed clock of the device code scenario, so the countdown never changes.
const NOW_MS: u64 = 1_700_000_000_000;

/// Types the server, clicks Continue and answers with `methods`.
fn discovered(methods: Vec<LoginMethod>) -> Result<Built, String> {
    let (ui, mut app, sink) = fresh(Core::new());
    ui.set_clock(|| NOW_MS);
    type_into(&ui, &mut app, names::login::HOMESERVER, SERVER)?;
    click(&ui, &mut app, Role::Button, names::login::CONTINUE)?;
    ui.apply_event(Event::ServerDiscovered {
        server: SERVER.to_owned(),
        methods,
    });
    settle(&ui, &mut app);
    Ok(Built { ui, app, sink })
}

fn oauth_methods() -> Vec<LoginMethod> {
    vec![
        LoginMethod::OAuth {
            issuer: ISSUER.to_owned(),
            can_register: true,
        },
        LoginMethod::DeviceGrant,
    ]
}

fn qr_methods() -> Vec<LoginMethod> {
    let mut methods = oauth_methods();
    methods.push(LoginMethod::Qr);
    methods
}

/// A sample MSC4108 payload: the prefix, version, intent, a key, and the
/// rendezvous address.
fn qr_payload() -> Vec<u8> {
    let url =
        b"https://synapse.test/_matrix/client/unstable/org.matrix.msc4108/rendezvous/01HXY7Q2";
    let mut payload = b"MATRIX".to_vec();
    payload.extend_from_slice(&[2, 4]);
    payload.extend((0u8..32).map(|i| i.wrapping_mul(37).wrapping_add(11)));
    payload.extend_from_slice(&u16::try_from(url.len()).unwrap_or(0).to_be_bytes());
    payload.extend_from_slice(url);
    payload
}

/// The QR sign-in screen showing its code.
fn qr_sign_in() -> Result<Built, String> {
    let mut built = discovered(qr_methods())?;
    click(&built.ui, &mut built.app, Role::Button, names::login::QR)?;
    built.ui.apply_event(Event::LoginQrPhase {
        flow: 1,
        phase: QrPhase::ShowingCode { qr: qr_payload() },
    });
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// Settings, Security, with Link a new device clicked.
fn link_device() -> Result<Built, String> {
    // Sessions and recovery as a signed-in account has them a moment after the page opens:
    // their loading lines beside the code read as a page that never finished.
    let (ui, mut app, sink) = fresh(fixtures::signed_in_with_sessions());
    // The section shows only where the server offers QR login. The adapter
    // reports the sync protocol right after sign-in, so the Profile reads it.
    ui.apply_event(Event::SyncModeChanged(gacast_core::SyncMode::Sliding));
    ui.apply_event(Event::QrLoginOffered(true));
    settle(&ui, &mut app);
    click(&ui, &mut app, Role::Button, names::sidebar::PROFILE)?;
    click(&ui, &mut app, Role::Tab, SettingsTab::Security.label())?;
    click(&ui, &mut app, Role::Button, names::link::TITLE)?;
    ui.apply_event(Event::LinkDevicePhase {
        flow: 1,
        state: LinkDeviceState::ShowingCode { qr: qr_payload() },
    });
    settle(&ui, &mut app);
    let mut built = Built { ui, app, sink };
    // The user clicked Link a new device under the sessions: the code stands in its place.
    scroll_until(
        &mut built,
        &[
            (Role::Image, names::login::QR_CODE),
            (Role::Button, names::link::CANCEL),
        ],
    )?;
    let title = built.ui.t("link.title");
    scroll_card_to_top(&mut built, &title)?;
    Ok(built)
}

fn sso_methods() -> Vec<LoginMethod> {
    let provider = |id: &str, name: &str| IdentityProvider {
        id: id.to_owned(),
        name: name.to_owned(),
    };
    vec![
        LoginMethod::Sso {
            providers: vec![provider("dex", "Dex"), provider("github", "GitHub")],
        },
        LoginMethod::Password,
    ]
}

fn open_signup() -> Signup {
    Signup {
        flows: vec![vec![SignupStage::Dummy]],
        policies: vec![],
    }
}

fn invite_signup() -> Signup {
    Signup {
        flows: vec![vec![
            SignupStage::Token,
            SignupStage::Terms,
            SignupStage::Dummy,
        ]],
        policies: vec![Policy {
            name: "Terms of Service".to_owned(),
            url: format!("{SERVER}/_matrix/consent?v=1.0"),
        }],
    }
}

fn email_signup() -> Signup {
    Signup {
        flows: vec![vec![SignupStage::Email]],
        policies: vec![],
    }
}

fn captcha_signup() -> Signup {
    Signup {
        flows: vec![vec![SignupStage::Browser("m.login.recaptcha".to_owned())]],
        policies: vec![],
    }
}

/// The registration form of a server with `signup`, filled in. `invite` types the code and
/// accepts the terms and stops there. Otherwise the form is sent, with an email address where
/// the server wants one.
fn signup_form(signup: Signup, invite: bool) -> Result<Built, String> {
    let email = signup.need(&SignupStage::Email) != gacast_core::Need::Never;
    let mut built = discovered(vec![LoginMethod::Password, LoginMethod::Register(signup)])?;
    let (ui, app) = (&built.ui, &mut built.app);
    click(ui, app, Role::Button, names::login::CREATE_ACCOUNT)?;
    type_into(ui, app, names::login::USERNAME, "alice")?;
    type_into(ui, app, names::login::PASSWORD, "correct horse")?;
    type_into(ui, app, names::login::CONFIRM_PASSWORD, "correct horse")?;
    if email {
        type_into(ui, app, names::login::EMAIL, "alice@example.org")?;
    }
    if invite {
        type_into(ui, app, names::login::INVITE_CODE, "kx8-2f9q")?;
        click(ui, app, Role::CheckBox, names::login::ACCEPT_TERMS)?;
        return Ok(built);
    }
    click(ui, app, Role::Button, names::login::SIGNUP_TITLE)?;
    Ok(built)
}

fn sign_in_pending() -> Result<Built, String> {
    let mut built = discovered(vec![
        LoginMethod::Password,
        LoginMethod::Register(open_signup()),
    ])?;
    let (ui, app) = (&built.ui, &mut built.app);
    type_into(ui, app, names::login::USERNAME, "alice")?;
    type_into(ui, app, names::login::PASSWORD, "correct horse")?;
    click(ui, app, Role::Button, names::login::SIGN_IN)?;
    Ok(built)
}

/// The draft the composer scenario types.
const DRAFT: &str = "Looks good to me, shipping it after lunch.";
/// The message of `fixtures::reaction_messages` the reply scenario answers: Bob's.
const REPLY_TO: &str = "fixture-bob-30";
/// The own message of `fixtures::reaction_messages` the edit scenario changes.
const EDITED: &str = "fixture-alice-32";

/// Opens the help room of Rust Lang and loads `items` into its timeline.
fn open_help(items: Vec<gacast_core::TimelineItem>) -> Result<Built, String> {
    let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
    click(&ui, &mut app, Role::Button, "Rust Lang")?;
    click(&ui, &mut app, Role::Button, "help")?;
    // The header the core sends for the room, as the other pictures of it have it.
    ui.apply_event(Event::RoomHeaderChanged {
        room: fixtures::room_id("help"),
        header: gacast_core::RoomHeader {
            name: "help".to_owned(),
            topic: None,
            encrypted: true,
            members: 5,
        },
    });
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(items),
    });
    settle(&ui, &mut app);
    Ok(Built { ui, app, sink })
}

/// The chat with Bob as its row has it: his last message came, so the pane beside a call
/// shows it and does not wait for messages that never load.
fn bob_chat(ui: &Ui, app: &mut App) {
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("dm-bob"),
        diff: ListDiff::Reset(vec![
            fixtures::message("bob", "Bob", "Call in five?", 8),
            fixtures::message("bob", "Bob", "Can you push the fix today?", 14),
        ]),
    });
    settle(ui, app);
}

/// The messages of [`fixtures::formatted_messages`] at `picks`.
fn formatted_only(picks: &[usize]) -> Vec<gacast_core::TimelineItem> {
    fixtures::formatted_messages()
        .into_iter()
        .enumerate()
        .filter(|(at, _)| picks.contains(at))
        .map(|(_, item)| item)
        .collect()
}

/// `items` after the talk of the evening and morning before, so the picture shows a room with
/// history and not a few rows under an empty pane.
fn after_history(items: Vec<gacast_core::TimelineItem>) -> Vec<gacast_core::TimelineItem> {
    let mut all = fixtures::conversation();
    all.extend(items);
    all
}

/// Where the fixture file is saved to.
const SAVED_PATH: &str = "/home/alice/Downloads/release-notes.pdf";

/// The room with attachments: the picture arrived and the file is saved.
fn build_attachments() -> Result<Built, String> {
    let items = fixtures::attachment_messages();
    let file = items.first().ok_or("no file fixture")?.id.clone();
    let mut built = open_help(items)?;
    // The picture row asked for its pixels while it was built.
    built.ui.apply_event(Event::MediaLoaded {
        media: fixtures::picture_media(),
        result: Ok(fixtures::picture_pixels()),
    });
    settle(&built.ui, &mut built.app);
    let save = names::message::save("release-notes.pdf");
    click(&built.ui, &mut built.app, Role::Button, &save)?;
    built.ui.apply_event(Event::AttachmentSaved {
        room: fixtures::room_id("help"),
        item: file,
        result: Ok(SAVED_PATH.to_owned()),
    });
    settle(&built.ui, &mut built.app);
    // The pointer moves on after the click: the shot shows the saved file at rest, the same
    // in every language, not whatever kept the focus when the row was built again.
    built.app.pointer_focus(None);
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// The attachments with the picture made bigger.
fn build_picture_enlarged() -> Result<Built, String> {
    let mut built = open_help(fixtures::attachment_messages())?;
    built.ui.apply_event(Event::MediaLoaded {
        media: fixtures::picture_media(),
        result: Ok(fixtures::picture_pixels()),
    });
    settle(&built.ui, &mut built.app);
    let enlarge = names::message::enlarge("sync-flow.png");
    click(&built.ui, &mut built.app, Role::Button, &enlarge)?;
    built.app.pointer_focus(None);
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// The room with an audio clip and a voice message; `play` is the one that plays, `seconds`
/// in, and `pause` holds it there.
fn build_audio(play: Option<usize>, seconds: u64, pause: bool) -> Result<Built, String> {
    let items = fixtures::audio_messages();
    let mut built = open_help(items.clone())?;
    let Some(index) = play else {
        return Ok(built);
    };
    let item = items.get(index).ok_or("no audio fixture")?;
    let gacast_core::TimelineBody::Audio(audio) = &item.body else {
        return Err("the fixture is no audio clip".to_owned());
    };
    let media = audio.file.media.clone().ok_or("no media")?;
    built.ui.play_audio(&item.id);
    built.ui.apply_event(Event::AudioStarted {
        media: media.clone(),
        duration_ms: audio.duration_ms.unwrap_or_default(),
    });
    built.ui.apply_event(Event::AudioProgress {
        media,
        position_ms: seconds * 1000,
    });
    if pause {
        built.ui.pause_audio();
    }
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// The audio clip asked to play, and its file did not decode.
fn build_audio_failed() -> Result<Built, String> {
    let items = fixtures::audio_messages();
    let first = items.first().ok_or("no audio fixture")?.id.clone();
    let mut built = open_help(items)?;
    built.ui.play_audio(&first);
    built.ui.apply_event(Event::AudioLoaded {
        media: fixtures::clip_media(),
        result: Err(Message::new("err.audio_decode")),
    });
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// The room with two videos, the first one's poster loaded. With `play` the first plays,
/// eight seconds in, and the player has a frame of it.
fn build_video(play: bool) -> Result<Built, String> {
    let items = fixtures::video_messages();
    let mut built = open_help(items.clone())?;
    built.ui.apply_event(Event::MediaLoaded {
        media: fixtures::video_poster_media(),
        result: Ok(fixtures::picture_pixels()),
    });
    settle(&built.ui, &mut built.app);
    if !play {
        return Ok(built);
    }
    let first = items.first().ok_or("no video fixture")?.id.clone();
    let media = fixtures::video_media();
    built
        .ui
        .set_pictures(fixtures::StillPictures::default().with(
            crate::PictureSpot::Clip(media.clone()),
            fixtures::swatch(640, 360, [40, 90, 130]),
        ));
    built.ui.play_audio(&first);
    built.ui.apply_event(Event::AudioStarted {
        media: media.clone(),
        duration_ms: 32_000,
    });
    built.ui.apply_event(Event::AudioProgress {
        media,
        position_ms: 8000,
    });
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// The playing video made bigger.
fn build_video_enlarged() -> Result<Built, String> {
    let mut built = build_video(true)?;
    let enlarge = names::message::enlarge("harbour-walk.mp4");
    click(&built.ui, &mut built.app, Role::Button, &enlarge)?;
    built.app.pointer_focus(None);
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// A spoiler picture and a spoiler video with their pixels there; `shown` clicks the
/// picture's cover.
fn build_media_spoiler(shown: bool) -> Result<Built, String> {
    let mut built = open_help(fixtures::spoiler_media_messages())?;
    for media in [fixtures::picture_media(), fixtures::video_poster_media()] {
        built.ui.apply_event(Event::MediaLoaded {
            media,
            result: Ok(fixtures::picture_pixels()),
        });
    }
    settle(&built.ui, &mut built.app);
    if shown {
        let cover = names::message::show_spoiler("sync-flow.png");
        click(&built.ui, &mut built.app, Role::Button, &cover)?;
        built.app.pointer_focus(None);
        settle(&built.ui, &mut built.app);
    }
    Ok(built)
}

/// The first video asked to play, and the player found no FFmpeg.
fn build_video_failed() -> Result<Built, String> {
    let items = fixtures::video_messages();
    let first = items.first().ok_or("no video fixture")?.id.clone();
    let mut built = open_help(items)?;
    built.ui.play_audio(&first);
    built.ui.apply_event(Event::AudioEnded {
        media: fixtures::video_media(),
        error: Some(Message::new("err.video_ffmpeg_missing")),
    });
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// A voice message recording in the composer, seven seconds in with the meter well lit, or
/// one whose microphone failed with `error`.
fn build_recording(error: Option<Message>) -> Result<Built, String> {
    let mut built = open_help(fixtures::audio_messages())?;
    built.ui.start_recording();
    match error {
        Some(error) => {
            built.ui.apply_event(Event::RecordingFailed { error });
        }
        None => {
            built.ui.apply_event(Event::RecordingStarted);
            built
                .ui
                .apply_event(Event::RecordingProgress { elapsed_ms: 7300 });
            built.ui.set_record_level(60);
        }
    }
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// The room with the actions of the own message open, and a reaction to the other message
/// that the server refused. One message has its actions at a time.
fn build_message_actions() -> Result<Built, String> {
    let items = fixtures::action_messages();
    let other = items.last().ok_or("no message fixture")?.id.clone();
    let mut built = open_help(items)?;
    let fire = crate::reactions::FREQUENT
        .last()
        .ok_or("no frequent reaction")?
        .key;
    built.ui.react(&other, fire);
    built.ui.apply_event(Event::ItemOpFinished {
        room: fixtures::room_id("help"),
        item: other.clone(),
        kind: gacast_core::ItemOpKind::React,
        error: Some(Message::new("err.rate_limited")),
    });
    settle(&built.ui, &mut built.app);
    // The first message is the own one.
    click(
        &built.ui,
        &mut built.app,
        Role::Button,
        names::message::ACTIONS,
    )?;
    Ok(built)
}

/// The room with a message changed twice, its "(edited)" clicked, and the versions loaded
/// when `answer` says so.
fn build_edit_history(
    answer: Option<Result<Vec<gacast_core::EditVersion>, gacast_core::Message>>,
) -> Result<Built, String> {
    let mut built = open_help(fixtures::edited_messages())?;
    click(
        &built.ui,
        &mut built.app,
        Role::Button,
        names::message::EDITED,
    )?;
    if let Some(result) = answer {
        built.ui.apply_event(Event::EditHistoryLoaded {
            room: fixtures::room_id("help"),
            item: fixtures::edited_message(),
            result,
        });
    }
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// The room with Bob's message and its Forward dialog open, the filter holding `filter`, and
/// a failed send when `failed` says so.
fn build_forward(
    filter: Option<&str>,
    failed: Option<gacast_core::Message>,
) -> Result<Built, String> {
    let items = fixtures::action_messages();
    let theirs = items.last().ok_or("no message fixture")?.id.clone();
    let mut built = open_help(items)?;
    built.ui.open_forward(&theirs);
    settle(&built.ui, &mut built.app);
    if let Some(filter) = filter {
        type_into(
            &built.ui,
            &mut built.app,
            &built.ui.t("forward.filter"),
            filter,
        )?;
    }
    if let Some(error) = failed {
        let to = fixtures::room_id("general");
        built.ui.pick_forward_room(&to);
        built.ui.forward_to(&to);
        built.ui.apply_event(Event::Forwarded {
            room: fixtures::room_id("help"),
            item: theirs,
            to,
            result: Err(error),
        });
    }
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// The help room with its Send location dialog open from the composer, `fields` typed in
/// by name, and Send pressed when `send` says so.
fn build_location(fields: &[(&str, &str)], send: bool) -> Result<Built, String> {
    let mut built = open_help(fixtures::action_messages())?;
    click(
        &built.ui,
        &mut built.app,
        Role::Button,
        names::location::SHARE,
    )?;
    for (name, value) in fields {
        type_into(&built.ui, &mut built.app, name, value)?;
    }
    if send {
        click(
            &built.ui,
            &mut built.app,
            Role::Button,
            names::location::SEND,
        )?;
    }
    settle(&built.ui, &mut built.app);
    Ok(built)
}

fn check_sticker_location(tree: &a11y::A11yTreeDump) -> Result<(), String> {
    need(tree, "image", "Sticker A waving cat")?;
    need_text(tree, "Brandenburg Gate")?;
    need_text(tree, "Coordinates 52.5163, 13.3777")?;
    need_text(tree, "Coordinates -33.8568, 151.2153")?;
    need(tree, "button", names::location::OPEN)?;
    if has_text(tree, "Loading sticker…") {
        return Err("the sticker still loads".to_owned());
    }
    Ok(())
}

fn check_forward(tree: &a11y::A11yTreeDump) -> Result<(), String> {
    need_text(tree, names::forward::TITLE)?;
    need(tree, "text_input", names::forward::FILTER)?;
    // The message that goes, and rooms of every space.
    need_text(tree, "Thanks. I will tag it tonight.")?;
    need_text(tree, "this-months-book")?;
    need(tree, "button", "Dave")?;
    // The one unencrypted room says so; an encrypted one does not.
    let value = |name: &str| {
        find_by_role_name(tree, "button", Some(name))
            .ok_or_else(|| format!("no room {name} to forward to"))
            .map(|n| n.value.clone().unwrap_or_default())
    };
    if !value("general")?.contains(names::forward::NOT_ENCRYPTED) {
        return Err("the unencrypted general room is not marked".into());
    }
    if value("Dave")?.contains(names::forward::NOT_ENCRYPTED) {
        return Err("the encrypted DM with Dave is marked as not encrypted".into());
    }
    Ok(())
}

/// The help room with its settings dialog open: as an admin, as a member without rights for
/// `RoomSettingsMember`, or as a moderator whose topic the server refused; on the page the
/// scenario names, or with the encryption warning.
fn build_room_settings(scenario: Scenario) -> Result<Built, String> {
    use gacast_core::{HistoryVisibility, JoinRule, RoomSettings, SettingsField, SettingsPower};
    let mut built = open_help(after_history(fixtures::action_messages()))?;
    let power = match scenario {
        Scenario::RoomSettingsMember => SettingsPower::default(),
        // A moderator under the server's default levels: the history and encryption need an
        // admin. The topic is allowed as far as the dialog knows, and the server refuses it
        // anyway, as when an admin raised its level a moment ago.
        Scenario::RoomSettingsSaveError => SettingsPower {
            name: true,
            topic: true,
            avatar: true,
            join_rule: true,
            history: false,
            aliases: true,
            encryption: false,
            directory: true,
        },
        _ => SettingsPower {
            name: true,
            topic: true,
            avatar: true,
            join_rule: true,
            history: true,
            aliases: true,
            encryption: true,
            directory: true,
        },
    };
    let room = fixtures::room_id("help");
    built.ui.apply_event(Event::RoomSettingsChanged {
        room: room.clone(),
        settings: RoomSettings {
            name: "help".into(),
            topic: "Questions about Rust".into(),
            avatar: Some("mxc://synapse.test/help".into()),
            join_rule: JoinRule::Restricted(Some(fixtures::room_id("rust"))),
            history: HistoryVisibility::Shared,
            canonical_alias: Some("#help:synapse.test".into()),
            alt_aliases: vec!["#rust-help:synapse.test".into()],
            encrypted: false,
            published: Some(true),
            server: "synapse.test".into(),
            power,
        },
    });
    settle(&built.ui, &mut built.app);
    click(
        &built.ui,
        &mut built.app,
        Role::Button,
        names::members::ROOM_MENU,
    )?;
    click(
        &built.ui,
        &mut built.app,
        Role::MenuItem,
        names::room_settings::OPEN,
    )?;
    let page = match scenario {
        Scenario::RoomSettingsAccess => Some(names::room_settings::ACCESS),
        Scenario::RoomSettingsAddresses => Some(names::room_settings::ADDRESSES),
        Scenario::RoomSettingsMessages | Scenario::RoomSettingsEncryption => {
            Some(names::room_settings::MESSAGES)
        }
        _ => None,
    };
    if let Some(page) = page {
        click(&built.ui, &mut built.app, Role::Tab, page)?;
        settle(&built.ui, &mut built.app);
    }
    match scenario {
        Scenario::RoomSettingsEncryption => {
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                names::room_settings::ENCRYPT,
            )?;
        }
        Scenario::RoomSettingsSaveError => {
            // The topic was typed and left, so it went out on its own.
            built.ui.edit_room_settings(|d| {
                d.topic = Some("Rust questions".into());
            });
            built.ui.save_room_field(false, false);
            built.ui.apply_event(Event::RoomSettingSaved {
                room,
                field: SettingsField::Topic,
                error: Some(gacast_core::Message::new("err.external").with("error", "M_FORBIDDEN")),
            });
        }
        _ => {}
    }
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// The room settings' foot offers Done alone: no Save or Discard, since every setting saves on
/// its own. What it says at its left is how the changes stand.
fn only_done(tree: &a11y::A11yTreeDump) -> Result<(), String> {
    for word in ["Save", "Discard"] {
        if has_button(tree, word) {
            return Err(format!("the room settings offer {word}"));
        }
    }
    Ok(())
}

/// The control `name` of `role` is there and disabled.
fn need_disabled_as(tree: &a11y::A11yTreeDump, role: &str, name: &str) -> Result<(), String> {
    match assert_enabled(tree, role, Some(name)) {
        Err(message) if message.contains("is disabled") => Ok(()),
        Err(message) => Err(message),
        Ok(()) => Err(format!("{role} {name:?} should be disabled")),
    }
}

fn check_room_settings(scenario: Scenario, tree: &a11y::A11yTreeDump) -> Result<(), String> {
    use names::room_settings as rs;
    if scenario == Scenario::RoomSettingsEncryption {
        // The warning is modal: the settings under it are out of reach until it closes.
        need(tree, "dialog", rs::ENCRYPT_TITLE)?;
        need_text(tree, "cannot be turned off")?;
        return need(tree, "button", rs::ENCRYPT_CONFIRM);
    }
    need(tree, "dialog", rs::TITLE)?;
    // While a change failed, the one button says that closing discards it.
    if scenario == Scenario::RoomSettingsSaveError {
        need(tree, "button", rs::DISCARD_CLOSE)?;
        if has_button(tree, rs::DONE) {
            return Err("Done shows beside the failure".into());
        }
    } else {
        need(tree, "button", rs::DONE)?;
        only_done(tree)?;
    }
    // Four pages, the one the scenario picked selected.
    let shown = match scenario {
        Scenario::RoomSettingsAccess => rs::ACCESS,
        Scenario::RoomSettingsAddresses => rs::ADDRESSES,
        Scenario::RoomSettingsMessages => rs::MESSAGES,
        _ => rs::GENERAL,
    };
    for tab in [rs::GENERAL, rs::ACCESS, rs::ADDRESSES, rs::MESSAGES] {
        need_tab(tree, tab, tab == shown)?;
    }
    let remove = rs::remove("#rust-help:synapse.test");
    let main = rs::make_main("#rust-help:synapse.test");
    match scenario {
        Scenario::RoomSettingsMember => {
            need_text(tree, rs::NO_RIGHTS)?;
            // The name and the topic are words to read, not fields that never wake; the
            // picture has no buttons to press.
            for (role, name) in [
                ("text_input", rs::NAME),
                ("text_input", rs::TOPIC),
                ("button", rs::UPLOAD_AVATAR),
                ("button", rs::REMOVE_AVATAR),
            ] {
                if has(tree, role, name) {
                    return Err(format!("{name} is a control the member cannot use"));
                }
            }
            need_text(tree, "Questions about Rust")
        }
        Scenario::RoomSettingsSaveError => {
            // The partial rights show before anything is typed, over the tabs.
            need_text(tree, rs::SOME_RIGHTS)?;
            if has_text(tree, rs::NO_RIGHTS) {
                return Err("a moderator is told they may change nothing".into());
            }
            // The refusal names its cause under the topic, which stays a field as typed, with
            // no lock; the typed words can be taken back. The foot says, once for the dialog,
            // that the change failed, and its button that closing discards it; no Saving
            // stands beside another field at the same time.
            need_text(tree, "Your role in this room does not allow this change.")?;
            assert_enabled(tree, "text_input", Some(rs::TOPIC))?;
            need(tree, "button", rs::UNDO)?;
            need_text(tree, rs::NOT_SAVED)?;
            if has_text(tree, rs::SAVING) {
                return Err("Saving shows beside the failure".into());
            }
            assert_enabled(tree, "button", Some(rs::UPLOAD_AVATAR))
        }
        Scenario::RoomSettingsAccess => {
            need_radio(tree, rs::SPACE_MEMBERS, true)?;
            need_radio(tree, rs::SHARED, true)?;
            need(tree, "combo_box", rs::SPACE)?;
            for name in [rs::INVITE, rs::SPACE_MEMBERS, rs::WORLD] {
                assert_enabled(tree, "radio", Some(name))?;
            }
            Ok(())
        }
        Scenario::RoomSettingsAddresses => {
            need_text(tree, "#help:synapse.test")?;
            assert_enabled(tree, "button", Some(&main))?;
            assert_enabled(tree, "button", Some(&remove))?;
            assert_enabled(tree, "button", Some(rs::ADD_ALIAS))?;
            assert_enabled(tree, "switch", Some(rs::PUBLISH))
        }
        Scenario::RoomSettingsMessages => {
            assert_enabled(tree, "button", Some(rs::ENCRYPT))?;
            need(tree, "radio", names::rooms::NOTIFY_DEFAULT)?;
            if has_text(tree, rs::ENCRYPT_TITLE) {
                return Err("the encryption warning shows before a click".into());
            }
            Ok(())
        }
        _ => {
            // An admin opens on the first page with every control there awake, and the foot
            // says that changes save on their own.
            for (role, name) in [
                ("text_input", rs::NAME),
                ("text_input", rs::TOPIC),
                ("button", rs::UPLOAD_AVATAR),
                ("button", rs::REMOVE_AVATAR),
            ] {
                assert_enabled(tree, role, Some(name))?;
            }
            need_text(tree, rs::SAVES_ITSELF)?;
            if has_text(tree, rs::NO_RIGHTS) || has_text(tree, rs::SOME_RIGHTS) {
                return Err("an admin is told they lack rights".into());
            }
            Ok(())
        }
    }
}

/// The room with three pinned messages, the bar opened to all of them when `all` says so.
fn build_pinned(all: bool) -> Result<Built, String> {
    let mut built = open_help(after_history(fixtures::action_messages()))?;
    built.ui.apply_event(Event::PinsChanged {
        room: fixtures::room_id("help"),
        pins: fixtures::pins(),
    });
    settle(&built.ui, &mut built.app);
    if all {
        click(
            &built.ui,
            &mut built.app,
            Role::Button,
            names::pins::SHOW_ALL,
        )?;
    }
    Ok(built)
}

fn check_pinned(tree: &a11y::A11yTreeDump, all: bool) -> Result<(), String> {
    need_text(tree, &names::pins::count(3))?;
    let newest = names::pins::jump("Bob: Thanks. I will tag it tonight.");
    let oldest = names::pins::jump("Carol: Release checklist is in the wiki.");
    need(tree, "button", &newest)?;
    if all {
        need(tree, "button", names::pins::SHOW_LESS)?;
        need(tree, "button", &oldest)?;
        // Each row of the opened list takes its pin off, and the one that is not loaded
        // says what a click does.
        need(
            tree,
            "button",
            &names::pins::unpin("Carol: Release checklist is in the wiki."),
        )?;
        need(tree, "button", &names::pins::jump(names::pins::NOT_LOADED))?;
        need_text(tree, names::pins::LOAD)?;
    } else {
        need(tree, "button", names::pins::SHOW_ALL)?;
        if has_button(tree, &oldest) {
            return Err("only the newest pin shows until the bar opens".into());
        }
    }
    Ok(())
}

fn check_edit_history(tree: &a11y::A11yTreeDump) -> Result<(), String> {
    need_text(tree, names::edit_history::TITLE)?;
    need_text(tree, names::edit_history::ORIGINAL)?;
    // Newest first: the last edit, then the first edit, then the original. An edit shows
    // what it removed beside what it added, so the needles are words each one added.
    let order = [
        "fix for the sync loop.",
        "up, with the fix.",
        "Changelog is up.",
    ];
    let texts: Vec<String> = flat(tree)
        .into_iter()
        .map(|n| {
            format!(
                "{} {}",
                n.name.as_deref().unwrap_or(""),
                n.value.as_deref().unwrap_or("")
            )
        })
        .collect();
    let mut at = 0;
    for needle in order {
        let found = texts[at..]
            .iter()
            .position(|t| t.contains(needle))
            .ok_or_else(|| format!("version {needle:?} missing or out of order"))?;
        at += found + 1;
    }
    Ok(())
}

fn check_edit_history_loading(tree: &a11y::A11yTreeDump) -> Result<(), String> {
    need_text(tree, names::edit_history::TITLE)?;
    need_text(tree, names::edit_history::LOADING)?;
    if has_text(tree, names::edit_history::ORIGINAL) {
        return Err("versions show while they load".into());
    }
    Ok(())
}

fn check_edit_history_failed(tree: &a11y::A11yTreeDump) -> Result<(), String> {
    need_text(tree, names::edit_history::TITLE)?;
    need_text(tree, names::edit_history::FAILED)?;
    need(tree, "button", names::edit_history::RETRY)
}

fn check_reactions(tree: &a11y::A11yTreeDump) -> Result<(), String> {
    for (emoji, count) in [("Thumbs up", 3), ("Party", 1), ("gg", 2), ("Heart", 1)] {
        need(tree, "button", &names::message::reaction(emoji, count))?;
    }
    need(tree, "button", names::message::EDITED)?;
    // Each message with reactions has a button for one more.
    let more = flat(tree)
        .into_iter()
        .filter(|n| n.role == "button" && n.name.as_deref() == Some(names::message::REACT))
        .count();
    if more != 2 {
        return Err(format!("expected two React buttons, found {more}"));
    }
    // The quick reactions of one message show, with no button that closes them: Escape does.
    need(tree, "group", names::message::PICKER)?;
    need(tree, "button", &names::message::pick("Thumbs up"))?;
    Ok(())
}

fn check_reply(tree: &a11y::A11yTreeDump) -> Result<(), String> {
    // The asked message and the quote over the answer.
    let quoted = flat(tree)
        .into_iter()
        .filter(|n| {
            [n.name.as_deref(), n.value.as_deref()]
                .into_iter()
                .flatten()
                .any(|s| s.contains("review the sliding sync branch"))
        })
        .count();
    if quoted < 2 {
        return Err(format!(
            "the quoted message shows {quoted} times, expected the message and its quote"
        ));
    }
    need_text(tree, "I will look at it after lunch.")?;
    need_text(tree, names::message::QUOTE_MISSING)
}

fn check_attachments(tree: &a11y::A11yTreeDump) -> Result<(), String> {
    need_text(tree, "release-notes.pdf")?;
    need_text(tree, "1.4 MB")?;
    need_text(tree, SAVED_PATH)?;
    need(tree, "button", names::message::SHOW_IN_FOLDER)?;
    need(tree, "image", "Picture sync-flow.png")?;
    need_text(tree, "The new sync flow, as we drew it on Monday.")?;
    need(tree, "button", &names::message::save("sync-flow.png"))?;
    need_text(tree, "server-log.txt")?;
    need_text(tree, "Uploading")?;
    if has_text(tree, names::message::PICTURE_LOADING) {
        return Err("the picture still loads".to_owned());
    }
    Ok(())
}

fn check_media_spoiler(tree: &a11y::A11yTreeDump, shown: bool) -> Result<(), String> {
    // The video stays covered either way: no Play, no Make bigger.
    need(
        tree,
        "button",
        &names::message::show_spoiler("harbour-walk.mp4"),
    )?;
    if has(tree, "button", names::film::PLAY_VIDEO)
        || has(tree, "button", &names::message::enlarge("harbour-walk.mp4"))
    {
        return Err("the covered video can be played or made bigger".to_owned());
    }
    need(tree, "button", &names::message::save("harbour-walk.mp4"))?;
    need(tree, "button", &names::message::save("sync-flow.png"))?;
    let picture = has(tree, "image", "Picture sync-flow.png");
    if shown {
        if !picture {
            return Err("the revealed picture does not show".to_owned());
        }
        need(
            tree,
            "button",
            &names::message::cover_spoiler("sync-flow.png"),
        )?;
        need(tree, "button", &names::message::enlarge("sync-flow.png"))?;
    } else {
        if picture || has(tree, "button", &names::message::enlarge("sync-flow.png")) {
            return Err("the covered picture shows".to_owned());
        }
        need(
            tree,
            "button",
            &names::message::show_spoiler("sync-flow.png"),
        )?;
    }
    Ok(())
}

fn check_message_actions(tree: &a11y::A11yTreeDump) -> Result<(), String> {
    need(tree, "group", names::message::ACTIONS)?;
    for name in [
        names::message::REACT,
        names::message::REPLY,
        names::message::EDIT,
        names::message::DELETE,
        names::message::COPY,
    ] {
        need(tree, "button", name)?;
    }
    // One message has its actions at a time.
    let bars = flat(tree)
        .into_iter()
        .filter(|n| {
            n.role == "group"
                && (n.name.as_deref() == Some(names::message::ACTIONS)
                    || n.name.as_deref() == Some(names::message::PICKER))
        })
        .count();
    if bars != 1 {
        return Err(format!("expected one bar of actions, found {bars}"));
    }
    // What failed and why are one line.
    need_text(
        tree,
        "Reaction not sent. Too many attempts. Try again in a moment.",
    )?;
    need(tree, "button", names::message::DISMISS)
}

/// Replaces the composer text, like typing.
fn type_into_composer(ui: &Ui, app: &mut App, value: &str) -> Result<(), String> {
    let id = find(app, Role::MultilineTextInput, names::composer::INPUT)?;
    app.set_text_value(id, value);
    settle(ui, app);
    Ok(())
}

/// Builds `scenario` in its target state, in English.
pub fn build(scenario: Scenario) -> Result<Built, String> {
    if let Some(built) = build_leave_invite(scenario) {
        return built;
    }
    match build_first(scenario)? {
        Some(built) => Ok(built),
        None => build_rest(scenario),
    }
}

/// Builds `scenario` and then switches the window to `language`, the way the Language list
/// does. The scenario drives its way to the screen by the English names, so the switch comes
/// last.
pub fn build_in(scenario: Scenario, language: Language) -> Result<Built, String> {
    build_with(scenario, language, None)
}

/// Like [`build_in`], and then switches the window to `layout`, the way the Appearance list
/// does. `None` leaves the layout the scenario ends in.
pub fn build_with(
    scenario: Scenario,
    language: Language,
    layout: Option<LayoutId>,
) -> Result<Built, String> {
    // The Appearance scenarios start from Light on purpose (the editor copies the layout in
    // use), so they get `layout` only at the end.
    let about_layouts = matches!(
        scenario,
        Scenario::SettingsAppearance
            | Scenario::LayoutEditor
            | Scenario::LayoutEditorNarrow
            | Scenario::LayoutImportError
    );
    START_LAYOUT.set(layout.filter(|_| !about_layouts));
    let built = build(scenario);
    START_LAYOUT.set(None);
    let mut built = built?;
    // A scenario that picks a layout itself (the Appearance ones) still ends in `layout`.
    if let Some(layout) = layout
        && built.ui.layout_choice() != crate::LayoutChoice::Builtin(layout)
    {
        built.ui.set_layout(layout);
        settle(&built.ui, &mut built.app);
        // The layout changes sizes, so the end of the page moves.
        if scenario == Scenario::LayoutEditorNarrow {
            scroll_to_bottom(&mut built);
        }
        if scenario == Scenario::SettingsAppearance {
            frame_appearance(&mut built)?;
        }
    }
    if language != Language::En {
        built.ui.set_language(language, None);
        settle(&built.ui, &mut built.app);
        // German is taller than English, so a scenario that scrolled to its end in English
        // has to scroll on.
        match scenario {
            Scenario::SettingsSecurityStorage => reveal_storage_card(&mut built, true)?,
            Scenario::SettingsAppearance => frame_appearance(&mut built)?,
            Scenario::SettingsSecurityStorageNone => reveal_storage_card(&mut built, false)?,
            Scenario::SettingsLicensesEnd
            | Scenario::LayoutEditorNarrow
            | Scenario::DehydrationOff
            | Scenario::DehydrationOn
            | Scenario::DehydrationStale
            | Scenario::DehydrationUnavailable
            | Scenario::SettingsUpdates
            | Scenario::SettingsUpdatesUnsupported => {
                scroll_to_bottom(&mut built);
            }
            Scenario::NewRoomAdvanced => scroll_form_to_end(&mut built),
            _ => {}
        }
    }
    Ok(built)
}

/// The scenarios up to the people ones. `build` is split in two because a debug build gives
/// every temporary of every arm its own slot of the frame, so one function with all the arms
/// grows with each scenario added.
#[inline(never)]
fn build_first(scenario: Scenario) -> Result<Option<Built>, String> {
    let built = match scenario {
        Scenario::Login => {
            let (ui, app, sink) = fresh(Core::new());
            Ok(Built { ui, app, sink })
        }
        Scenario::LoginServer => {
            let (ui, mut app, sink) = fresh(Core::new());
            type_into(&ui, &mut app, names::login::HOMESERVER, SERVER)?;
            click(&ui, &mut app, Role::Button, names::login::CONTINUE)?;
            Ok(Built { ui, app, sink })
        }
        Scenario::LoginMethodsOauth => discovered(oauth_methods()),
        Scenario::LoginMethodsSso => discovered(sso_methods()),
        Scenario::LoginBrowserWait => {
            let mut built = discovered(oauth_methods())?;
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                names::login::CONTINUE_BROWSER,
            )?;
            built.ui.apply_event(Event::LoginBrowserUrl {
                flow: 1,
                server: SERVER.to_owned(),
                url: format!("{ISSUER}authorize?client_id=gacast&state=7f3a"),
            });
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::LoginDeviceGrant => {
            let mut built = discovered(oauth_methods())?;
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                names::login::DEVICE_GRANT,
            )?;
            built.ui.apply_event(Event::LoginDeviceCode {
                flow: 1,
                server: SERVER.to_owned(),
                user_code: "WDJB-MJHT".to_owned(),
                verification_uri: format!("{ISSUER}link"),
                expires_at: NOW_MS + 9 * 60_000 + 20_000,
            });
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::LoginPending => sign_in_pending(),
        Scenario::LoginQr => qr_sign_in(),
        Scenario::LoginQrCheckCode => {
            let mut built = qr_sign_in()?;
            built.ui.apply_event(Event::LoginQrPhase {
                flow: 1,
                phase: QrPhase::EnterCheckCode,
            });
            settle(&built.ui, &mut built.app);
            type_into(&built.ui, &mut built.app, names::login::CHECK_CODE, "47")?;
            Ok(built)
        }
        Scenario::LinkDeviceQr => link_device(),
        Scenario::LinkDeviceCheckCode => {
            let mut built = link_device()?;
            built.ui.apply_event(Event::LinkDevicePhase {
                flow: 1,
                state: LinkDeviceState::EnterCheckCode,
            });
            settle(&built.ui, &mut built.app);
            type_into(&built.ui, &mut built.app, names::login::CHECK_CODE, "47")?;
            scroll_until(&mut built, &[(Role::Button, names::link::CANCEL)])?;
            let title = built.ui.t("link.title");
            scroll_card_to_top(&mut built, &title)?;
            Ok(built)
        }
        Scenario::LoginError => {
            let mut built = sign_in_pending()?;
            built
                .ui
                .apply_event(Event::AuthFailed(Message::new("err.bad_credentials")));
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::Signup => signup_form(invite_signup(), true),
        Scenario::SignupEmail => {
            let mut built = signup_form(email_signup(), false)?;
            built.ui.apply_event(Event::SignupStep {
                flow: 1,
                step: SignupStep::CheckEmail {
                    address: "alice@example.org".to_owned(),
                },
            });
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::SignupBrowser => {
            let mut built = signup_form(captcha_signup(), false)?;
            built.ui.apply_event(Event::LoginBrowserUrl {
                flow: 1,
                server: SERVER.to_owned(),
                url: format!(
                    "{SERVER}/_matrix/client/v3/auth/m.login.recaptcha/fallback/web?session=Qx7c"
                ),
            });
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::PassphraseCreate => passphrase_dialog(PassphraseMode::Create),
        Scenario::PassphraseUnlock => passphrase_dialog(PassphraseMode::Unlock),
        Scenario::PassphraseStartOver => passphrase_dialog(PassphraseMode::UnlockStartOver),
        Scenario::HomeEmpty => {
            let (ui, app, sink) = fresh(fixtures::signed_in_empty());
            Ok(Built { ui, app, sink })
        }
        Scenario::HomeSpaces => {
            let (ui, app, sink) = fresh(fixtures::signed_in_with_spaces());
            Ok(Built { ui, app, sink })
        }
        Scenario::SpaceRooms => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            click(&ui, &mut app, Role::Button, "Rust Lang")?;
            Ok(Built { ui, app, sink })
        }
        Scenario::SpaceAddRooms
        | Scenario::SpaceAddRoomsEmpty
        | Scenario::SpaceAddRoomsFiltered
        | Scenario::SpaceAddRoomsSelected
        | Scenario::SpaceRemoveRoom => space_children_scenario(scenario),
        Scenario::HomeserverRooms => homeserver_rooms_scenario(),
        Scenario::HomeserverSpaces => {
            let mut core = fixtures::signed_in_with_homeserver_rooms();
            core.apply(fixtures::pinned(&fixtures::spaces()[..1]));
            let (ui, mut app, sink) = fresh(core);
            click(
                &ui,
                &mut app,
                Role::Button,
                &fixtures::homeserver_rooms_button(),
            )?;
            Ok(Built { ui, app, sink })
        }
        // With the header the core sends, as every picture of the room has it.
        Scenario::RoomTimeline => open_help(fixtures::conversation()),
        Scenario::RoomHistoryLoading | Scenario::RoomHistoryFailed => {
            let mut built = open_help(vec![
                fixtures::message("bob", "Bob", "Did the sync fix land?", 8),
                fixtures::message("carol", "Carol", "Yes, this morning.", 14),
            ])?;
            let paging = if scenario == Scenario::RoomHistoryLoading {
                gacast_core::HistoryPaging::Loading
            } else {
                gacast_core::HistoryPaging::Failed(gacast_core::Message::new("err.rate_limited"))
            };
            built.ui.apply_event(Event::HistoryPaging {
                room: fixtures::room_id("help"),
                paging,
            });
            // Not `settle`, which answers a loading page with the room's start.
            for _ in 0..4 {
                built.ui.sync(&mut built.app);
                built.app.frame();
            }
            Ok(built)
        }
        Scenario::RoomComposer => {
            let mut built = open_help(fixtures::conversation())?;
            type_into_composer(&built.ui, &mut built.app, DRAFT)?;
            Ok(built)
        }
        Scenario::ComposerReply => {
            let mut built = open_help(after_history(fixtures::reaction_messages()))?;
            built
                .ui
                .begin_reply(&gacast_core::TimelineId::new(REPLY_TO));
            settle(&built.ui, &mut built.app);
            type_into_composer(&built.ui, &mut built.app, DRAFT)?;
            Ok(built)
        }
        Scenario::ComposerEdit => {
            let mut built = open_help(after_history(fixtures::reaction_messages()))?;
            // A draft the edit puts away and Escape brings back.
            type_into_composer(&built.ui, &mut built.app, DRAFT)?;
            built.ui.begin_edit(&gacast_core::TimelineId::new(EDITED));
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::ComposerEmoji => {
            // Plain messages: the only emoji on screen are the picker's and the two the
            // draft got from it, which the picker then shows as used last.
            let mut built = open_help(fixtures::conversation())?;
            for glyph in ["\u{1F44D}", "\u{1F389}"] {
                built.ui.pick_emoji(glyph);
            }
            settle(&built.ui, &mut built.app);
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                names::composer::EMOJI,
            )?;
            Ok(built)
        }
        Scenario::ComposerMention | Scenario::ComposerRoomMention => {
            let built = open_help(fixtures::conversation())?;
            let mut built = built;
            built.ui.apply_event(Event::MembersChanged {
                room: fixtures::room_id("help"),
                members: fixtures::mention_members(),
            });
            let draft = if scenario == Scenario::ComposerMention {
                "Thanks @"
            } else {
                "Notes are in #gen"
            };
            type_into_composer(&built.ui, &mut built.app, draft)?;
            if scenario == Scenario::ComposerMention {
                // The key as the composer's key handler gets it.
                built
                    .ui
                    .mention_key_pressed(crate::ui::MentionField::Room, &arrow_down());
                settle(&built.ui, &mut built.app);
            }
            Ok(built)
        }
        Scenario::RoomMentions => open_help(fixtures::mention_messages()),
        Scenario::RoomFormattedMention => open_help(fixtures::formatted_mention_messages()),
        Scenario::RoomSending => open_help(fixtures::sending_messages()),
        Scenario::RoomTrust => open_help(fixtures::trust_messages()),
        Scenario::RoomReactions => {
            // The last message with reactions has its quick reactions open, where its
            // actions would be.
            let items = fixtures::reaction_messages();
            let picked = items
                .iter()
                .rev()
                .find(|i| !i.reactions.is_empty())
                .ok_or("no message with reactions")?
                .id
                .clone();
            let mut built = open_help(after_history(items))?;
            built.ui.toggle_reaction_picker(&picked);
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::RoomEditHistory => build_edit_history(Some(Ok(fixtures::edit_versions()))),
        Scenario::RoomEditHistoryLoading => build_edit_history(None),
        // A failure the server may not repeat, so the dialog offers Try again.
        Scenario::RoomEditHistoryFailed => {
            build_edit_history(Some(Err(gacast_core::Message::new("err.rate_limited"))))
        }
        Scenario::RoomForward => build_forward(None, None),
        Scenario::RoomForwardFiltered => build_forward(Some("book"), None),
        Scenario::RoomForwardFailed => {
            build_forward(None, Some(gacast_core::Message::new("err.rate_limited")))
        }
        Scenario::RoomPinned => build_pinned(false),
        Scenario::RoomPinnedAll => build_pinned(true),
        Scenario::RoomForwardSending => {
            let mut built = build_forward(None, None)?;
            built.ui.pick_forward_room(&fixtures::room_id("general"));
            built.ui.forward_to(&fixtures::room_id("general"));
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::RoomForwardNoRooms => build_forward(Some("zzz"), None),
        Scenario::RoomStickerLocation => {
            let mut built = open_help(fixtures::sticker_location_messages())?;
            built.ui.apply_event(Event::MediaLoaded {
                media: fixtures::sticker_media(),
                result: Ok(fixtures::picture_pixels()),
            });
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::RoomLocationDialog => build_location(
            &[
                (names::location::LATITUDE, "52.5163"),
                (names::location::LONGITUDE, "13.3777"),
                (names::location::DESCRIPTION, "Brandenburg Gate"),
            ],
            false,
        ),
        Scenario::RoomLocationError => build_location(
            &[
                (names::location::LATITUDE, "95"),
                (names::location::LONGITUDE, "13.3777"),
            ],
            true,
        ),
        Scenario::RoomLocationFailed => {
            let mut built =
                build_location(&[(names::location::GEO_URI, "geo:52.5163,13.3777")], true)?;
            built.ui.apply_event(Event::LocationSent {
                room: fixtures::room_id("help"),
                result: Err(gacast_core::Message::new("err.rate_limited")),
            });
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::RoomPinnedLoading => {
            let mut built = build_pinned(true)?;
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                &names::pins::jump("Carol: Release checklist is in the wiki."),
            )?;
            Ok(built)
        }
        Scenario::RoomPinnedFailed => {
            let mut built = build_pinned(false)?;
            built.ui.apply_event(Event::PinFailed {
                room: fixtures::room_id("help"),
                error: gacast_core::Message::new("err.rate_limited"),
            });
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::RoomPinnedJumpFailed => {
            let mut built = build_pinned(true)?;
            let old = fixtures::pins().pop().expect("the fixture has pins").event;
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                &names::pins::jump("Carol: Release checklist is in the wiki."),
            )?;
            built.ui.apply_event(Event::JumpLoaded {
                room: fixtures::room_id("help"),
                event: old,
                result: Err(gacast_core::Message::new("err.message_not_found")),
            });
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::RoomPinnedOne => {
            let mut built = open_help(after_history(fixtures::action_messages()))?;
            built.ui.apply_event(Event::PinsChanged {
                room: fixtures::room_id("help"),
                pins: fixtures::pins().into_iter().take(1).collect(),
            });
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::RoomPinnedUnpinned => {
            let mut built = build_pinned(true)?;
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                &names::pins::unpin("Bob: Thanks. I will tag it tonight."),
            )?;
            // The server's answer: the pin is off.
            built.ui.apply_event(Event::PinsChanged {
                room: fixtures::room_id("help"),
                pins: fixtures::pins().into_iter().skip(1).collect(),
            });
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::RoomReply => open_help(after_history(fixtures::reply_messages())),
        Scenario::RoomAttachments => build_attachments(),
        Scenario::RoomPastePicture => {
            let mut built = open_help(fixtures::conversation())?;
            // A screenshot tool leaves a picture and no text on the clipboard.
            let clipboard = crate::clipboard::MemoryClipboard::new();
            let shot = fixtures::thumbnail([0x2E, 0x6B, 0xD8], [0xE8, 0x8E, 0x3E]);
            clipboard.set_picture(crate::clipboard::ClipboardPicture {
                width: shot.width,
                height: shot.height,
                rgba: shot.rgba,
            });
            built.ui.set_clipboard(clipboard);
            if !built.ui.paste_picture(false) {
                return Err("the pasted picture asked nothing".to_owned());
            }
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::RoomPastePictureSpoiler => {
            let mut built = open_help(fixtures::conversation())?;
            built.ui.toggle_spoiler();
            settle(&built.ui, &mut built.app);
            let clipboard = crate::clipboard::MemoryClipboard::new();
            let shot = fixtures::thumbnail([0x2E, 0x6B, 0xD8], [0xE8, 0x8E, 0x3E]);
            clipboard.set_picture(crate::clipboard::ClipboardPicture {
                width: shot.width,
                height: shot.height,
                rgba: shot.rgba,
            });
            built.ui.set_clipboard(clipboard);
            if !built.ui.paste_picture(false) {
                return Err("the pasted picture asked nothing".to_owned());
            }
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::ComposerSpoiler => {
            let mut built = open_help(fixtures::conversation())?;
            built.ui.toggle_spoiler();
            settle(&built.ui, &mut built.app);
            type_into_composer(&built.ui, &mut built.app, DRAFT)?;
            Ok(built)
        }
        Scenario::ComposerEditLast => {
            let mut built = open_help(fixtures::reaction_messages())?;
            if !built.ui.edit_last_own() {
                return Err("Up found no own message to change".to_owned());
            }
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::RoomPictureEnlarged => build_picture_enlarged(),
        Scenario::RoomAudioIdle => build_audio(None, 0, false),
        Scenario::RoomAudioPlaying => build_audio(Some(0), 12, false),
        Scenario::RoomAudioPaused => build_audio(Some(0), 12, true),
        Scenario::RoomAudioVoice => build_audio(Some(1), 5, false),
        Scenario::RoomAudioFailed => build_audio_failed(),
        Scenario::RoomVideoIdle => build_video(false),
        Scenario::RoomVideoPlaying => build_video(true),
        Scenario::RoomVideoEnlarged => build_video_enlarged(),
        Scenario::RoomVideoFailed => build_video_failed(),
        Scenario::RoomVoiceIdle => open_help(fixtures::audio_messages()),
        Scenario::RoomVoiceRecording => build_recording(None),
        Scenario::RoomVoiceNoMicrophone => build_recording(Some(Message::with_error(
            "err.no_microphone",
            "no input device",
        ))),
        Scenario::RoomMessageActions => build_message_actions(),
        Scenario::RoomFormatted => open_help(after_history(fixtures::formatted_messages())),
        // Each of these shows its own messages, so the three pictures differ: with the whole
        // set each they were the same frame.
        Scenario::RoomSpoiler => open_help(after_history(formatted_only(&[2]))),
        Scenario::RoomEmoteNotice => open_help(after_history(formatted_only(&[1, 3]))),
        Scenario::RoomSpoilerRevealed => {
            let mut built = open_help(after_history(formatted_only(&[2])))?;
            click(
                &built.ui,
                &mut built.app,
                Role::Link,
                names::message::SPOILER,
            )?;
            settle(&built.ui, &mut built.app);
            // The pointer moves on after the click, so the shot is the same in every
            // language and not whatever kept the focus when the row was built again.
            built.app.pointer_focus(None);
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::RoomReadReceipts
        | Scenario::RoomUnreadMarker
        | Scenario::RoomListMarkedUnread
        | Scenario::SettingsReceiptsOff => build_read_state(scenario),
        Scenario::SettingsOsNotifications | Scenario::SettingsOsNotificationsOff => {
            build_notifications(scenario)
        }
        Scenario::RoomListTagged | Scenario::RoomTombstone | Scenario::RoomPredecessor => {
            build_tags_tombstone(scenario)
        }
        Scenario::RoomListMuted
        | Scenario::SettingsNotifications
        | Scenario::SettingsNotificationsLoading => build_push_rules(scenario),
        Scenario::RoomLinkPreview => build_link_preview(true),
        Scenario::RoomLinkPreviewNoImage => build_link_preview(false),
        Scenario::DmInvites => {
            let (ui, app, sink) = fresh(fixtures::signed_in_with_invites());
            Ok(Built { ui, app, sink })
        }
        Scenario::NewDm => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            click(&ui, &mut app, Role::Button, names::new_dm::TITLE)?;
            // Part of a name: the people the account knows that it finds list under it.
            type_into(&ui, &mut app, names::new_dm::USER, "b")?;
            Ok(Built { ui, app, sink })
        }
        Scenario::GoTo | Scenario::GoToTyped => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            if !app.dispatch_shortcut(schnellui::Shortcut::command('k')) {
                return Err("Ctrl+K opened nothing".to_owned());
            }
            settle(&ui, &mut app);
            if scenario == Scenario::GoToTyped {
                type_into(&ui, &mut app, names::switcher::FILTER, "b")?;
                app.dispatch_key(schnellui::UiKey::Down { shift: false });
                settle(&ui, &mut app);
            }
            Ok(Built { ui, app, sink })
        }
        Scenario::NewRoom => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            click(&ui, &mut app, Role::Button, "Rust Lang")?;
            click(&ui, &mut app, Role::Button, names::new_room::TITLE)?;
            type_into(&ui, &mut app, names::new_room::NAME, "release-notes")?;
            Ok(Built { ui, app, sink })
        }
        Scenario::NewRoomPublic => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            click(&ui, &mut app, Role::Button, "Rust Lang")?;
            click(&ui, &mut app, Role::Button, names::new_room::TITLE)?;
            type_into(&ui, &mut app, names::new_room::NAME, "release-notes")?;
            click(&ui, &mut app, Role::Radio, names::new_room::PUBLIC)?;
            type_into(&ui, &mut app, names::new_room::ADDRESS, "release-notes")?;
            // The form opens at its top, as the user sees it: scrolled to its end it showed
            // the name field cut under the title. The address stands whole above the fold.
            Ok(Built { ui, app, sink })
        }
        Scenario::NewRoomAdvanced => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            click(&ui, &mut app, Role::Button, "Rust Lang")?;
            click(&ui, &mut app, Role::Button, names::new_room::TITLE)?;
            type_into(&ui, &mut app, names::new_room::NAME, "release-notes")?;
            click(&ui, &mut app, Role::Button, names::new_room::ADVANCED)?;
            type_into(&ui, &mut app, names::new_room::FOUNDER, "@bob:synapse.test")?;
            click(&ui, &mut app, Role::Button, names::new_room::ADD_FOUNDER)?;
            // Encryption stays as the form starts it, so the picture shows the default.
            click(&ui, &mut app, Role::Switch, names::new_room::FEDERATION)?;
            let mut built = Built { ui, app, sink };
            scroll_form_to_end(&mut built);
            Ok(built)
        }
        Scenario::HomeAccounts => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_two_accounts());
            click(&ui, &mut app, Role::Button, &fixtures::homeserver_button())?;
            Ok(Built { ui, app, sink })
        }
        Scenario::HomeNotifications => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_notices());
            let unread = ui.with_state(|s| s.unread_notices());
            click(
                &ui,
                &mut app,
                Role::Button,
                &fixtures::homeserver_button_with(unread),
            )?;
            Ok(Built { ui, app, sink })
        }
        Scenario::RailBadge => {
            let (ui, app, sink) = fresh(fixtures::signed_in_with_two_notices());
            Ok(Built { ui, app, sink })
        }
        Scenario::RailHiddenServers => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            ui.apply_event(Event::RailSettingsLoaded(gacast_core::RailSettings {
                sub_spaces: true,
                empty_servers: false,
            }));
            let dev = fixtures::space("hq-dev", "HQ Developers", None);
            ui.apply_event(Event::SubSpacesChanged(vec![gacast_core::SubSpace {
                space: dev.clone(),
                parent: fixtures::room_id("hq"),
            }]));
            let mut pins = fixtures::spaces();
            pins.push(dev);
            ui.apply_event(fixtures::pinned(&pins));
            settle(&ui, &mut app);
            click(&ui, &mut app, Role::Button, "1 hidden server")?;
            Ok(Built { ui, app, sink })
        }
        Scenario::AddSpace => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            click(&ui, &mut app, Role::Button, names::sidebar::ADD)?;
            Ok(Built { ui, app, sink })
        }
        Scenario::NewSpace => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            click(&ui, &mut app, Role::Button, names::sidebar::ADD)?;
            click(&ui, &mut app, Role::Button, names::add::CREATE_SPACE)?;
            type_into(&ui, &mut app, names::new_room::SPACE_NAME, "Weekend hikers")?;
            Ok(Built { ui, app, sink })
        }
        Scenario::Explore => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            click(&ui, &mut app, Role::Button, names::sidebar::EXPLORE)?;
            ui.apply_event(Event::PublicRooms(fixtures::public_rooms()));
            settle(&ui, &mut app);
            Ok(Built { ui, app, sink })
        }
        Scenario::RoomListFilter => room_filter_scenario(FILTER_TERM),
        Scenario::RoomListFilterEmpty => room_filter_scenario(FILTER_NO_MATCH),
        Scenario::ExploreSearch => {
            let found = fixtures::public_rooms()
                .into_iter()
                .filter(|room| room.is_space)
                .collect();
            explore_search_scenario(SEARCH_TERM, found)
        }
        Scenario::ExploreSearchEmpty => explore_search_scenario(SEARCH_NO_MATCH, Vec::new()),
        Scenario::SpaceHierarchy => {
            let built = hierarchy_scenario(Some((hierarchy_children(), Some("p2"))), None)?;
            let Built { ui, mut app, sink } = built;
            click(
                &ui,
                &mut app,
                Role::Button,
                &names::hierarchy::join("Rust Beginners"),
            )?;
            Ok(Built { ui, app, sink })
        }
        Scenario::SpaceHierarchyLoading => hierarchy_scenario(None, None),
        Scenario::SpaceHierarchyEmpty => hierarchy_scenario(Some((Vec::new(), None)), None),
        Scenario::SpaceHierarchyError => hierarchy_scenario(
            Some((Vec::new(), None)),
            Some(gacast_core::Message::new("err.connect").with("error", "connection refused")),
        ),
        Scenario::SettingsAccount => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            ui.apply_event(Event::SyncModeChanged(gacast_core::SyncMode::Sliding));
            click(&ui, &mut app, Role::Button, names::sidebar::PROFILE)?;
            Ok(Built { ui, app, sink })
        }
        Scenario::SettingsSecurity => {
            // No pointer rests on the list: the picture shows the selected tab as the only
            // one that is marked. tests/settings.rs hovers a tab and looks for a tooltip.
            open_settings(fixtures::signed_in_with_sessions(), SettingsTab::Security)
        }
        Scenario::SettingsSecurityUnverified => {
            open_settings(fixtures::signed_in_unverified(), SettingsTab::Security)
        }
        Scenario::SettingsNarrow => {
            let (w, h) = Scenario::SettingsNarrow.size();
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_sessions());
            app.resize(w as f32, h as f32);
            settle(&ui, &mut app);
            click(&ui, &mut app, Role::Button, names::sidebar::PROFILE)?;
            // Icons only, so the tab is reached by its accessible name.
            click(&ui, &mut app, Role::Tab, SettingsTab::Security.label())?;
            Ok(Built { ui, app, sink })
        }
        Scenario::SettingsAccountClassicSync => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            // A server without sliding sync: the adapter reports it after sign-in.
            ui.apply_event(Event::SyncModeChanged(gacast_core::SyncMode::V2));
            click(&ui, &mut app, Role::Button, names::sidebar::PROFILE)?;
            Ok(Built { ui, app, sink })
        }
        Scenario::RecoveryKey => {
            let mut built = open_settings(
                fixtures::signed_in_without_recovery(),
                SettingsTab::Security,
            )?;
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                names::trust::SET_UP_RECOVERY,
            )?;
            built
                .ui
                .apply_event(Event::RecoveryKey(fixtures::RECOVERY_KEY.to_owned().into()));
            // The SDK reports recovery as on once the key exists, so the page behind the dialog
            // says so too.
            built
                .ui
                .apply_event(Event::TrustChanged(gacast_core::TrustPart::Recovery(
                    gacast_core::Recovery::Enabled,
                )));
            built.ui.apply_event(Event::OpFinished {
                op: PendingOp::SetupRecovery,
                error: None,
            });
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::DehydrationOff
        | Scenario::DehydrationOn
        | Scenario::DehydrationStale
        | Scenario::DehydrationUnavailable => {
            let state = match scenario {
                Scenario::DehydrationOn | Scenario::DehydrationStale => {
                    gacast_core::Dehydration::On
                }
                Scenario::DehydrationOff => gacast_core::Dehydration::Off,
                _ => gacast_core::Dehydration::Unsupported,
            };
            let mut core = fixtures::signed_in_with_sessions();
            core.apply(Event::TrustChanged(gacast_core::TrustPart::Recovery(
                gacast_core::Recovery::Enabled,
            )));
            core.apply(Event::TrustChanged(gacast_core::TrustPart::Dehydration(
                state,
            )));
            core.apply(Event::TrustChanged(
                gacast_core::TrustPart::DehydrationRotating(scenario == Scenario::DehydrationOn),
            ));
            let mut built = open_settings(core, SettingsTab::Security)?;
            // The end of the page: Recovery with the switch and Room keys under it, whole.
            // Framed by a session tile, the pane's foot cut through Room keys, and its
            // buttons under the fade read as disabled.
            scroll_to_bottom(&mut built);
            Ok(built)
        }
        Scenario::VerificationIncoming => {
            with_flow(fixtures::self_flow(true, VerificationPhase::Requested))
        }
        Scenario::VerificationEmoji => with_flow(fixtures::self_flow(
            true,
            VerificationPhase::Sas {
                emoji: fixtures::emoji(),
            },
        )),
        Scenario::VerificationDone => {
            with_flow(fixtures::self_flow(false, VerificationPhase::Done))
        }
        Scenario::VerifyPanelEmoji | Scenario::VerifyPanelNarrow => verify_panel_scenario(scenario),
        Scenario::VerifyPanelSending | Scenario::VerifyPanelStarting => {
            verify_panel_wait_scenario(scenario)
        }
        Scenario::NoticeIdentityDisplayName => notice_identity_display_name_scenario(),
        Scenario::NoticeRemovedFromRoom => notice_removed_scenario(),
        Scenario::UserPanel
        | Scenario::UserPanelViolation
        | Scenario::MemberList
        | Scenario::MemberListCompact
        | Scenario::TimelineSenderMarks => people_scenario(scenario),
        Scenario::UserPanelIgnored
        | Scenario::IgnoreConfirm
        | Scenario::SettingsIgnoredEmpty
        | Scenario::SettingsIgnored => ignore_scenario(scenario),
        Scenario::MemberListRoles
        | Scenario::MemberListCreator
        | Scenario::MemberListModeration
        | Scenario::MemberMenu
        | Scenario::MemberKick
        | Scenario::MemberBanFailed
        | Scenario::MemberUnbanSending
        | Scenario::ReportMessage
        | Scenario::RoomMenu
        | Scenario::ReportRoomFailed => moderation_scenario(scenario),
        Scenario::ThreadPanel
        | Scenario::ThreadList
        | Scenario::ThreadListLoadingMore
        | Scenario::ThreadListEnd
        | Scenario::ThreadListMoreFailed
        | Scenario::ThreadListFirstPageFailed
        | Scenario::ThreadMention => thread_scenario(scenario),
        Scenario::ThreadPanelCompact => compact(scenario, thread_scenario(Scenario::ThreadPanel)),
        Scenario::ThreadListCompact => compact(scenario, thread_scenario(Scenario::ThreadList)),
        Scenario::ThreadSpoiler => {
            let mut built = thread_scenario(Scenario::ThreadPanel)?;
            built.ui.toggle_thread_spoiler();
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::RoomMediaSpoiler => build_media_spoiler(false),
        Scenario::RoomMediaSpoilerShown => build_media_spoiler(true),
        Scenario::RoomSearchCompact => {
            compact(scenario, search_scenario(Scenario::RoomSearchResults))
        }
        Scenario::RoomSearchResults
        | Scenario::RoomSearchEmpty
        | Scenario::RoomSearchLoading
        | Scenario::RoomSearchEncrypted
        | Scenario::RoomSearchError
        | Scenario::RoomSearchJumping
        | Scenario::RoomSearchJumpFailed => search_scenario(scenario),
        Scenario::RoomSettingsAdmin
        | Scenario::RoomSettingsMember
        | Scenario::RoomSettingsEncryption
        | Scenario::RoomSettingsSaveError
        | Scenario::RoomSettingsAccess
        | Scenario::RoomSettingsAddresses
        | Scenario::RoomSettingsMessages => build_room_settings(scenario),
        Scenario::SettingsKeysExport
        | Scenario::SettingsKeysExportMismatch
        | Scenario::SettingsKeysExportRunning
        | Scenario::SettingsKeysImport
        | Scenario::SettingsKeysImportDone
        | Scenario::SettingsKeysImportWrongPassphrase
        | Scenario::SettingsKeysImportBadFile => keys_scenario(scenario),
        _ => return Ok(None),
    };
    built.map(Some)
}

/// The scenarios `build_first` leaves out.
#[inline(never)]
fn build_rest(scenario: Scenario) -> Result<Built, String> {
    match scenario {
        Scenario::TypingOne | Scenario::TypingTwo | Scenario::TypingSeveral => {
            typing_scenario(scenario)
        }
        Scenario::SettingsExtensions => open_settings(
            fixtures::signed_in_with_extensions(),
            SettingsTab::Extensions,
        ),
        Scenario::ExtensionGrants => {
            let mut built = open_settings(
                fixtures::signed_in_with_extensions(),
                SettingsTab::Extensions,
            )?;
            scroll_to_extensions(&mut built)?;
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                &names::extensions::rooms("Ping", Capability::MessagesRead),
            )?;
            Ok(built)
        }
        Scenario::ExtensionPanel => {
            let mut built =
                open_settings(fixtures::signed_in_with_counter(), SettingsTab::Extensions)?;
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                &names::extensions::open_panel("Counter"),
            )?;
            Ok(built)
        }
        Scenario::RoomListVoice => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_voice_rooms());
            click(&ui, &mut app, Role::Button, "Rust Lang")?;
            // The last row's menu, so it opens under the list and every row stays in view.
            let id = find(&app, Role::Button, "Lounge")?;
            app.dispatch_action(&ActionRequest {
                action: Action::ShowContextMenu,
                target_tree: TreeId::ROOT,
                target_node: to_access_id(id),
                data: None,
            });
            settle(&ui, &mut app);
            Ok(Built { ui, app, sink })
        }
        Scenario::CallAvailable => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_call());
            click(&ui, &mut app, Role::Button, "Bob")?;
            bob_chat(&ui, &mut app);
            Ok(Built { ui, app, sink })
        }
        Scenario::CallActive => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_in_call());
            click(&ui, &mut app, Role::Button, "Bob")?;
            bob_chat(&ui, &mut app);
            Ok(Built { ui, app, sink })
        }
        Scenario::SettingsAudio => {
            open_settings(fixtures::signed_in_with_audio(), SettingsTab::Audio)
        }
        Scenario::AudioCallServer => {
            let mut built = open_settings(fixtures::signed_in_with_audio(), SettingsTab::Audio)?;
            scroll_until(
                &mut built,
                &[
                    (Role::Button, calls::SAVE_SERVER),
                    (Role::Label, AUDIO_NOTE),
                ],
            )?;
            Ok(built)
        }
        Scenario::NoiseSettings => {
            let mut built = open_settings(
                fixtures::signed_in_with_noise_settings(),
                SettingsTab::Audio,
            )?;
            scroll_until(
                &mut built,
                &[
                    (Role::Switch, calls::NOISE_SUPPRESSION),
                    (Role::Switch, calls::GAIN_CONTROL),
                    (Role::Label, NOISE_BACKEND),
                ],
            )?;
            Ok(built)
        }
        Scenario::AudioMicTest => {
            let mut built = open_settings(fixtures::signed_in_with_audio(), SettingsTab::Audio)?;
            click(&built.ui, &mut built.app, Role::Button, calls::TEST_MIC)?;
            built.ui.set_mic_meter(gacast_core::MicMeter {
                input: 72,
                voice: 64,
                output: 58,
                open: true,
                opens_at: None,
                replay: Some(gacast_core::MicTestPhase::Recording),
            });
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::EchoSetup
        | Scenario::EchoSetupRunning
        | Scenario::EchoSetupOthers
        | Scenario::EchoSetupDetails => {
            let mut built =
                open_settings(fixtures::signed_in_with_echo_profile(), SettingsTab::Audio)?;
            scroll_until(&mut built, &[(Role::Button, names::echo::OPEN)])?;
            click(&built.ui, &mut built.app, Role::Button, names::echo::OPEN)?;
            if scenario == Scenario::EchoSetupOthers {
                let last = names::echo::remove_other("Built-in Microphone", "Built-in Speakers");
                scroll_until(&mut built, &[(Role::Button, last.as_str())])?;
            }
            if scenario == Scenario::EchoSetupDetails {
                click(
                    &built.ui,
                    &mut built.app,
                    Role::Button,
                    names::echo::DETAILS,
                )?;
            }
            if scenario == Scenario::EchoSetupRunning {
                click(&built.ui, &mut built.app, Role::Button, names::echo::START)?;
                built
                    .ui
                    .apply_event(Event::EchoSetupProgress(gacast_core::EchoSetupStep::Check(
                        2,
                    )));
                settle(&built.ui, &mut built.app);
            }
            Ok(built)
        }
        Scenario::AudioGateMeter => {
            let mut built = open_settings(fixtures::signed_in_with_audio(), SettingsTab::Audio)?;
            built
                .ui
                .dispatch(Command::SetVoiceGate(gacast_core::VoiceGate {
                    mode: gacast_core::VoiceGateMode::Manual,
                    ..gacast_core::VoiceGate::default()
                }));
            settle(&built.ui, &mut built.app);
            click(&built.ui, &mut built.app, Role::Button, calls::TEST_MIC)?;
            built.ui.set_mic_meter(gacast_core::MicMeter {
                input: 46,
                voice: 30,
                output: 0,
                open: false,
                opens_at: Some(42),
                replay: Some(gacast_core::MicTestPhase::Listening),
            });
            settle(&built.ui, &mut built.app);
            scroll_until(
                &mut built,
                &[
                    // The meter is a named group: as a label it was never found, and the
                    // page scrolled past it to its foot.
                    (Role::Group, calls::METER_GATE),
                    (Role::Slider, calls::GATE_THRESHOLD),
                ],
            )?;
            Ok(built)
        }
        Scenario::AudioDenoiseDevice => {
            let mut built = open_settings(
                fixtures::signed_in_with_denoise_device(),
                SettingsTab::Audio,
            )?;
            scroll_until(
                &mut built,
                &[
                    (Role::Label, calls::DENOISE_DEVICE),
                    (Role::Radio, &calls::denoise_choice("Automatic")),
                    (Role::Label, DENOISE_REASON),
                ],
            )?;
            Ok(built)
        }
        Scenario::CallVideo => {
            let (ui, mut app, sink) = fresh_with(
                fixtures::signed_in_in_video_call(),
                fixtures::StillPictures::call(),
            );
            click(&ui, &mut app, Role::Button, "Bob")?;
            bob_chat(&ui, &mut app);
            // Alice turns her camera off: her own tile stays, as an avatar. A guest with a name
            // far wider than a tile joins, to see the caption stay inside its tile.
            click(&ui, &mut app, Role::Button, video::CAMERA_OFF)?;
            let guest = fixtures::presenter("dave", LONG_NAME, (false, false), (false, false));
            // The room's row counts the guest too, so it agrees with the four people listed.
            ui.apply_event(Event::RoomCallsChanged {
                room: fixtures::room_id("dm-bob"),
                members: vec![
                    fixtures::call_member("alice", "Alice"),
                    fixtures::call_member("bob", "Bob"),
                    fixtures::call_member("carol", "Carol"),
                    fixtures::call_member("dave", LONG_NAME),
                ],
            });
            ui.apply_event(Event::CallParticipants {
                room: fixtures::room_id("dm-bob"),
                participants: vec![
                    fixtures::presenter("alice", "Alice", (false, false), (false, false)),
                    fixtures::presenter("bob", "Bob", (true, false), (true, true)),
                    fixtures::presenter("carol", "Carol", (false, true), (true, false)),
                    guest,
                ],
            });
            settle(&ui, &mut app);
            Ok(Built { ui, app, sink })
        }
        Scenario::CallWide => {
            let (w, h) = Scenario::CallWide.size();
            let (ui, mut app, sink) = fresh_with(
                fixtures::signed_in_in_video_call(),
                fixtures::StillPictures::call(),
            );
            ui.set_window_size(w as f32, h as f32);
            app.resize(w as f32, h as f32);
            settle(&ui, &mut app);
            click(&ui, &mut app, Role::Button, "Bob")?;
            // The chat beside the call has the same history as in the other call shots.
            bob_chat(&ui, &mut app);
            // Alice is talking: the microphone control is three quarters full.
            ui.set_mic_level(75, true);
            settle(&ui, &mut app);
            Ok(Built { ui, app, sink })
        }
        Scenario::CallTheater | Scenario::CallTheaterNoChat | Scenario::CallFull => {
            let (w, h) = scenario.size();
            let (ui, mut app, sink) = fresh_with(
                fixtures::signed_in_in_video_call(),
                fixtures::StillPictures::call(),
            );
            ui.set_window_size(w as f32, h as f32);
            app.resize(w as f32, h as f32);
            settle(&ui, &mut app);
            click(&ui, &mut app, Role::Button, "Bob")?;
            bob_chat(&ui, &mut app);
            if scenario == Scenario::CallFull {
                click(
                    &ui,
                    &mut app,
                    Role::Button,
                    &video::focus(&video::screen_tile("Bob")),
                )?;
                click(
                    &ui,
                    &mut app,
                    Role::Button,
                    &calls::full(&video::screen_tile("Bob")),
                )?;
            } else {
                click(&ui, &mut app, Role::Button, calls::THEATER)?;
                if scenario == Scenario::CallTheaterNoChat {
                    click(&ui, &mut app, Role::Button, calls::HIDE_CHAT)?;
                }
            }
            ui.set_mic_level(75, true);
            settle(&ui, &mut app);
            Ok(Built { ui, app, sink })
        }
        Scenario::CallFocus => {
            let (ui, mut app, sink) = fresh_with(
                fixtures::signed_in_in_video_call(),
                fixtures::StillPictures::call(),
            );
            click(&ui, &mut app, Role::Button, "Bob")?;
            bob_chat(&ui, &mut app);
            click(
                &ui,
                &mut app,
                Role::Button,
                &video::focus(&video::camera_tile("Carol")),
            )?;
            settle(&ui, &mut app);
            Ok(Built { ui, app, sink })
        }
        Scenario::CallVolumeMenu => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_in_call());
            click(&ui, &mut app, Role::Button, "Bob")?;
            bob_chat(&ui, &mut app);
            click(
                &ui,
                &mut app,
                Role::Button,
                &names::call_volume::menu("Bob"),
            )?;
            Ok(Built { ui, app, sink })
        }
        Scenario::CallNarrow | Scenario::CallVideoNarrow => {
            let (w, h) = scenario.size();
            let (ui, mut app, sink) = if scenario == Scenario::CallNarrow {
                fresh(fixtures::signed_in_in_call())
            } else {
                fresh_with(
                    fixtures::signed_in_in_video_call(),
                    fixtures::StillPictures::call(),
                )
            };
            ui.set_window_size(w as f32, h as f32);
            app.resize(w as f32, h as f32);
            settle(&ui, &mut app);
            click(&ui, &mut app, Role::Button, "Bob")?;
            bob_chat(&ui, &mut app);
            Ok(Built { ui, app, sink })
        }
        Scenario::CallSearch | Scenario::CallSearchNarrow => {
            let (w, h) = scenario.size();
            let (ui, mut app, sink) = fresh(fixtures::signed_in_in_call());
            ui.set_window_size(w as f32, h as f32);
            app.resize(w as f32, h as f32);
            settle(&ui, &mut app);
            click(&ui, &mut app, Role::Button, "Bob")?;
            bob_chat(&ui, &mut app);
            click(&ui, &mut app, Role::Button, names::search::BUTTON)?;
            settle(&ui, &mut app);
            Ok(Built { ui, app, sink })
        }
        Scenario::ScreenPicker => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_in_call());
            click(&ui, &mut app, Role::Button, "Bob")?;
            click(&ui, &mut app, Role::Button, video::SHARE)?;
            ui.apply_event(Event::ScreenSources(Some(fixtures::screen_sources())));
            settle(&ui, &mut app);
            // One card is chosen, so the still shows the ring and a Share that can be clicked.
            click(
                &ui,
                &mut app,
                Role::Button,
                &video::share_source("Screen 1"),
            )?;
            Ok(Built { ui, app, sink })
        }
        Scenario::VideoSettings => {
            let (ui, app, sink) = fresh_with(
                fixtures::signed_in_with_video(),
                fixtures::StillPictures::preview(),
            );
            let mut built = Built { ui, app, sink };
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                names::sidebar::PROFILE,
            )?;
            click(
                &built.ui,
                &mut built.app,
                Role::Tab,
                SettingsTab::Audio.label(),
            )?;
            scroll_until(&mut built, &[(Role::Button, video::SHOW_PREVIEW)])?;
            click(&built.ui, &mut built.app, Role::Button, video::SHOW_PREVIEW)?;
            scroll_until(
                &mut built,
                &[
                    (Role::Image, video::PREVIEW),
                    (Role::Button, video::HIDE_PREVIEW),
                ],
            )?;
            Ok(built)
        }
        Scenario::VerifyQrShow => {
            let mut built = qr_flow(fixtures::StillPictures::default())?;
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                names::trust::SHOW_QR,
            )?;
            Ok(built)
        }
        Scenario::VerifyQrScan => {
            let mut built = qr_flow(fixtures::StillPictures::scanning(
                &fixtures::verification_payload(),
            ))?;
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                names::trust::SCAN_THEIRS,
            )?;
            Ok(built)
        }
        Scenario::LockScreen => locked(fixtures::signed_in_with_lock()),
        Scenario::LockError => {
            let mut built = locked(fixtures::signed_in_with_lock())?;
            click(&built.ui, &mut built.app, Role::Button, names::lock::UNLOCK)?;
            built.ui.apply_event(Event::UnlockFailed(
                Message::new("lock.mismatch")
                    .with("method", Message::new("lock.method.fingerprint")),
            ));
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::LockPassphrase => {
            let mut built = locked(fixtures::signed_in_with_lock())?;
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                names::lock::USE_PASSPHRASE,
            )?;
            type_into(
                &built.ui,
                &mut built.app,
                names::lock::PASSPHRASE,
                "correct horse",
            )?;
            Ok(built)
        }
        Scenario::LockInCall => locked(fixtures::signed_in_in_call_with_lock()),
        Scenario::SettingsSecurityLock => {
            let mut built = open_settings(fixtures::signed_in_with_lock(), SettingsTab::Lock)?;
            // Scroll until all of the card shows, from the title down to the passphrase
            // buttons.
            let last_idle = names::lock::idle_label(60);
            let controls = lock_card_controls(&last_idle);
            scroll_until(&mut built, &controls)?;
            // A card taller than the pane (Large in a 700 px window) cannot show at once.
            // Each control still has to come into view by scrolling, then the picture goes
            // back to the card's title.
            for (role, name) in &controls {
                scroll_until(&mut built, &[(*role, *name)])?;
                if !fully_visible(&built.app, *role, Some(name))? {
                    return Err(format!("{name} cannot be scrolled into view"));
                }
            }
            scroll_until(&mut built, &controls)?;
            // The card starts under the bar, whole, as the first card of a page does.
            let title = built.ui.t("lock.card");
            scroll_card_to_top(&mut built, &title)?;
            Ok(built)
        }
        Scenario::SettingsSecurityStorage => storage_card_scenario(true),
        Scenario::SettingsSecurityStorageNone => storage_card_scenario(false),
        Scenario::SettingsAccountPasswordBrowser => password_browser_scenario(),
        Scenario::SettingsAccountDownload => download_scenario(),
        Scenario::SettingsAccountIdentity
        | Scenario::SettingsAccountIdentityAvatar
        | Scenario::SettingsAccountIdentitySaving
        | Scenario::SettingsAccountIdentityError => identity_scenario(scenario),
        Scenario::SettingsAccountDeactivate
        | Scenario::SettingsAccountDeactivateOauth
        | Scenario::SettingsAccountThreepidsEmpty
        | Scenario::SettingsAccountThreepids
        | Scenario::SettingsAccountEmailSending
        | Scenario::SettingsAccountEmailSent
        | Scenario::SettingsAccountEmailFailed => account_extra_scenario(scenario),
        Scenario::SettingsGeneral => {
            open_settings(fixtures::signed_in_with_spaces(), SettingsTab::General)
        }
        Scenario::SettingsLogs
        | Scenario::SettingsLogsFiltered
        | Scenario::SettingsLogsLoading
        | Scenario::SettingsLogsNoMatch => logs_scenario(scenario),
        Scenario::SettingsUpdates
        | Scenario::SettingsUpdatesUnsupported
        | Scenario::NoticeUpdateAvailable
        | Scenario::NoticeUpdateByHand
        | Scenario::NoticeUpdateInstalled => update_scenario(scenario),
        Scenario::SettingsAppearance => {
            let mut built = open_settings(fixtures::signed_in_with_spaces(), SettingsTab::General)?;
            // The colors of the run are picked by hand, so each set shows its own colors
            // chosen and not "Follow the system": a fixed pick of Night put the light set in
            // the night colors and left Light shown nowhere.
            let colors = match built.ui.layout().id.split().0 {
                LayoutId::System => LayoutId::Light,
                id => id,
            };
            let own = crate::views::layout_name(&built.ui, colors);
            click(&built.ui, &mut built.app, Role::Radio, &own)?;
            let large = crate::views::size_name(&built.ui, crate::theme::SizeId::Large);
            click(&built.ui, &mut built.app, Role::Radio, &large)?;
            // The whole card in the picture, from its title to Customize and Import layout:
            // the click left those buttons under the pane's fade at its foot.
            frame_appearance(&mut built)?;
            Ok(built)
        }
        Scenario::LayoutEditor | Scenario::LayoutEditorNarrow => layout_editor_scenario(scenario),
        Scenario::LayoutImportError => {
            // A build that looks for releases, as most do: the refusal offers the check.
            let mut core = fixtures::signed_in_with_spaces();
            core.apply(Event::Update(gacast_core::UpdateReport::Loaded {
                supported: true,
                check: true,
                auto: false,
            }));
            let mut built = open_settings(core, SettingsTab::General)?;
            built.ui.apply_event(Event::LayoutFilePicked(Ok(
                r#"{"gacast_layout": 2, "name": "From the future"}"#.to_owned(),
            )));
            settle(&built.ui, &mut built.app);
            // The refusal takes the keyboard to its line, which scrolls it into view: the
            // picture shows the line and its way on as the user sees them.
            let check = built.ui.t("layout.error.check_updates");
            if !fully_visible(&built.app, Role::Button, Some(&check)).unwrap_or(false) {
                return Err("the refusal's line stays out of view".to_owned());
            }
            Ok(built)
        }
        Scenario::SettingsChangelog => {
            open_settings(fixtures::signed_in_with_spaces(), SettingsTab::Changelog)
        }
        Scenario::SettingsLicenses => {
            open_settings(fixtures::signed_in_with_spaces(), SettingsTab::Licenses)
        }
        Scenario::SettingsLicensesEnd => {
            let mut built =
                open_settings(fixtures::signed_in_with_spaces(), SettingsTab::Licenses)?;
            // The last group opened, then to the end of the list, where its libraries are.
            let last = licenses::groups().last().ok_or("no license group")?;
            click(&built.ui, &mut built.app, Role::Button, &last.license)?;
            scroll_to_bottom(&mut built);
            Ok(built)
        }
        Scenario::RoomIdentityWarning => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            click(&ui, &mut app, Role::Button, "Bob")?;
            ui.apply_event(Event::TimelineChanged {
                room: fixtures::room_id("dm-bob"),
                diff: ListDiff::Reset(fixtures::conversation()),
            });
            ui.apply_event(Event::IdentityWarnings {
                room: fixtures::room_id("dm-bob"),
                users: vec![fixtures::user_id("bob")],
                was_verified: vec![fixtures::user_id("bob")],
            });
            settle(&ui, &mut app);
            Ok(Built { ui, app, sink })
        }
        Scenario::SetupLanguage
        | Scenario::SetupAppearance
        | Scenario::SetupSignIn
        | Scenario::SetupDone
        | Scenario::SetupNarrow => setup_scenario(scenario),
        Scenario::PollCreate | Scenario::PollCreateInvalid => build_poll_create(scenario),
        Scenario::PollOpenDisclosed => build_poll(gacast_core::PollKind::Disclosed, false),
        Scenario::PollEndAsk => {
            let mut built = build_poll(gacast_core::PollKind::Disclosed, false)?;
            click(&built.ui, &mut built.app, Role::Button, names::poll::END)?;
            settle(&built.ui, &mut built.app);
            // As after the spoiler's click: the pointer moves on.
            built.app.pointer_focus(None);
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::PollOpenUndisclosed => build_poll(gacast_core::PollKind::Undisclosed, false),
        Scenario::PollEnded => build_poll(gacast_core::PollKind::Disclosed, true),
        Scenario::PowerLevelsAdmin
        | Scenario::PowerLevelsReadOnly
        | Scenario::PowerLevelsModerator
        | Scenario::PowerLevelsLowerSelf
        | Scenario::PowerLevelsLastAdmin
        | Scenario::PowerLevelsCreator => build_power_levels(scenario),
        Scenario::KnockRequests => knock_requests_scenario(),
        Scenario::KnockPreview => knock_preview_scenario(false),
        Scenario::KnockPending => knock_preview_scenario(true),
        Scenario::KnockInvited => knock_invited_scenario(),
        Scenario::PresenceMembers
        | Scenario::PresenceUserPanel
        | Scenario::PresenceDms
        | Scenario::PresenceNone
        | Scenario::PresenceStatus => presence_scenario(scenario),
        other => Err(format!("no build for scenario {}", other.name())),
    }
}

/// The setup wizard at a step. A first run: no account unless the step needs one.
#[inline(never)]
fn setup_scenario(scenario: Scenario) -> Result<Built, String> {
    let (step, mut built) = match scenario {
        Scenario::SetupLanguage => {
            let (ui, app, sink) = fresh(Core::new());
            // A first run follows the system's language until the user picks one. The
            // system here speaks English, so the screen stays the same for every machine.
            ui.set_language(Language::System, Some("en"));
            (gacast_core::SetupStep::Language, Built { ui, app, sink })
        }
        Scenario::SetupAppearance | Scenario::SetupNarrow => {
            let (ui, app, sink) = fresh(Core::new());
            (gacast_core::SetupStep::Appearance, Built { ui, app, sink })
        }
        // A server with providers and a password that takes new accounts: the step offers the
        // same ways in as the sign-in card does, Create account too.
        Scenario::SetupSignIn => (
            gacast_core::SetupStep::SignIn,
            discovered({
                let mut methods = sso_methods();
                methods.push(LoginMethod::Register(open_signup()));
                methods
            })?,
        ),
        _ => {
            let (ui, app, sink) = fresh(fixtures::signed_in_empty());
            // The language of a first run, as step 1 shows it: the summary names the choice
            // as it was picked ("System (English)").
            ui.set_language(Language::System, Some("en"));
            (gacast_core::SetupStep::Done, Built { ui, app, sink })
        }
    };
    if scenario == Scenario::SetupNarrow {
        let (w, h) = scenario.size();
        built.app.resize(w as f32, h as f32);
    }
    built
        .ui
        .dispatch(Command::StartSetup { step, again: false });
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// A function of its own for the same reason as the people scenarios: the frame of `build`
/// has no room for another `Built`.
#[inline(never)]
fn password_browser_scenario() -> Result<Built, String> {
    let mut built = open_settings(
        fixtures::signed_in_by(gacast_core::SignIn::Sso),
        SettingsTab::Account,
    )?;
    for field in [
        names::profile::NEW_PASSWORD,
        names::profile::CONFIRM_PASSWORD,
    ] {
        let id = find(&built.app, Role::PasswordInput, field)?;
        built.app.set_text_value(id, "a new password");
        settle(&built.ui, &mut built.app);
    }
    click(
        &built.ui,
        &mut built.app,
        Role::Button,
        names::profile::CHANGE_PASSWORD,
    )?;
    built.ui.apply_event(Event::PasswordBrowserUrl {
        url: PASSWORD_PAGE.to_owned(),
    });
    settle(&built.ui, &mut built.app);
    let title = built.ui.t("password.title");
    scroll_card_to_top(&mut built, &title)?;
    Ok(built)
}

#[inline(never)]
fn download_scenario() -> Result<Built, String> {
    let mut built = open_settings(fixtures::signed_in_empty(), SettingsTab::Account)?;
    click(
        &built.ui,
        &mut built.app,
        Role::Button,
        names::profile::DOWNLOAD,
    )?;
    built
        .ui
        .apply_event(Event::ExportProgress { done: 4, total: 4 });
    built.ui.apply_event(Event::DataExported {
        path: DOWNLOAD_PATH.to_owned(),
    });
    built.ui.apply_event(Event::OpFinished {
        op: PendingOp::ExportData,
        error: None,
    });
    settle(&built.ui, &mut built.app);
    scroll_until(
        &mut built,
        &[
            (Role::Label, DOWNLOAD_PATH),
            (Role::Button, names::profile::DOWNLOAD_AGAIN),
        ],
    )?;
    Ok(built)
}

/// The new name the identity scenarios type.
const NEW_NAME: &str = "Alice in Wonderland";

/// The Name and picture card of Account in `scenario`'s state.
#[inline(never)]
fn identity_scenario(scenario: Scenario) -> Result<Built, String> {
    let mut core = fixtures::signed_in_empty();
    let account = fixtures::account().id;
    if scenario == Scenario::SettingsAccountIdentityAvatar {
        core.apply(Event::AccountAvatar {
            account,
            avatar: Some(gacast_core::MediaRef {
                mxc: "mxc://synapse.test/alice".to_owned(),
                thumbnail: Some(fixtures::thumbnail([240, 120, 40], [90, 40, 160])),
            }),
        });
    }
    let mut built = open_settings(core, SettingsTab::Account)?;
    if matches!(
        scenario,
        Scenario::SettingsAccountIdentitySaving | Scenario::SettingsAccountIdentityError
    ) {
        type_into(
            &built.ui,
            &mut built.app,
            names::profile::NAME_FIELD,
            NEW_NAME,
        )?;
        click(
            &built.ui,
            &mut built.app,
            Role::Button,
            names::profile::SAVE_NAME,
        )?;
        built.ui.dispatch(Command::SetAvatar {
            path: "/home/alice/Pictures/me.png".into(),
        });
        settle(&built.ui, &mut built.app);
    }
    if scenario == Scenario::SettingsAccountIdentityError {
        built.ui.apply_event(Event::OpFinished {
            op: PendingOp::SetDisplayName,
            error: Some(Message::with_error(
                "err.external",
                "M_FORBIDDEN: Profile changes are off",
            )),
        });
        built.ui.apply_event(Event::OpFinished {
            op: PendingOp::SetAvatar,
            error: Some(Message::new("err.avatar_not_image").with("name", "me.png")),
        });
        settle(&built.ui, &mut built.app);
    }
    scroll_until(
        &mut built,
        &[
            (Role::TextInput, names::profile::NAME_FIELD),
            (Role::Button, names::profile::SAVE_NAME),
        ],
    )?;
    let title = built.ui.t("identity.title");
    scroll_card_to_top(&mut built, &title)?;
    Ok(built)
}

/// The page an OAuth account is sent to for its deactivation.
const DEACTIVATE_PAGE: &str =
    "https://auth.example.org/account?action=org.matrix.account_deactivate";
const SCENARIO_EMAIL: &str = "alice@example.org";

/// The Deactivate account dialog and the Email and phone card.
#[inline(never)]
fn account_extra_scenario(scenario: Scenario) -> Result<Built, String> {
    use gacast_core::{Medium, SignIn, ThreePid};
    let sign_in = if scenario == Scenario::SettingsAccountDeactivateOauth {
        SignIn::OAuth
    } else {
        SignIn::Password
    };
    let mut built = open_settings(fixtures::signed_in_by(sign_in), SettingsTab::Account)?;
    let list = match scenario {
        Scenario::SettingsAccountThreepids => vec![
            ThreePid {
                medium: Medium::Email,
                address: SCENARIO_EMAIL.to_owned(),
            },
            ThreePid {
                medium: Medium::Phone,
                address: "4915112345678".to_owned(),
            },
        ],
        _ => Vec::new(),
    };
    if sign_in != SignIn::OAuth {
        if let Some(account) = built.ui.with_state(|s| s.active_account.clone()) {
            built
                .ui
                .apply_event(Event::ThreePidsLoaded { account, list });
        }
        built.ui.apply_event(Event::OpFinished {
            op: PendingOp::LoadThreePids,
            error: None,
        });
    }
    settle(&built.ui, &mut built.app);
    match scenario {
        Scenario::SettingsAccountDeactivate | Scenario::SettingsAccountDeactivateOauth => {
            scroll_until(&mut built, &[(Role::Button, names::account::DEACTIVATE)])?;
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                names::account::DEACTIVATE,
            )?;
            if sign_in == SignIn::OAuth {
                click(
                    &built.ui,
                    &mut built.app,
                    Role::Button,
                    names::account::OPEN_PAGE,
                )?;
                built.ui.apply_event(Event::AccountPageUrl {
                    op: PendingOp::DeactivateAccount,
                    url: DEACTIVATE_PAGE.to_owned(),
                });
                built.ui.apply_event(Event::OpFinished {
                    op: PendingOp::DeactivateAccount,
                    error: None,
                });
            }
            // A password account: the dialog as it opens. Erase stays off, the larger loss is
            // the user's own choice, and Deactivate waits for the password.
            settle(&built.ui, &mut built.app);
        }
        Scenario::SettingsAccountEmailSending
        | Scenario::SettingsAccountEmailSent
        | Scenario::SettingsAccountEmailFailed => {
            scroll_until(&mut built, &[(Role::Button, names::account::SEND_LINK)])?;
            let id = find(&built.app, Role::TextInput, names::account::EMAIL_FIELD)?;
            built.app.set_text_value(id, SCENARIO_EMAIL);
            settle(&built.ui, &mut built.app);
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                names::account::SEND_LINK,
            )?;
            match scenario {
                Scenario::SettingsAccountEmailSent => {
                    built.ui.apply_event(Event::EmailTokenSent {
                        email: SCENARIO_EMAIL.to_owned(),
                    });
                    built.ui.apply_event(Event::OpFinished {
                        op: PendingOp::AddEmail,
                        error: None,
                    });
                }
                Scenario::SettingsAccountEmailFailed => {
                    built.ui.apply_event(Event::OpFinished {
                        op: PendingOp::AddEmail,
                        error: Some(gacast_core::Message::new("err.email_not_requested")),
                    });
                }
                _ => {}
            }
            settle(&built.ui, &mut built.app);
            let shown = if scenario == Scenario::SettingsAccountEmailSent {
                names::account::CLICKED
            } else {
                names::account::SEND_LINK
            };
            scroll_until(&mut built, &[(Role::Button, shown)])?;
            let title = built.ui.t("threepid.title");
            scroll_card_to_top(&mut built, &title)?;
        }
        _ => {
            scroll_until(&mut built, &[(Role::Button, names::account::SEND_LINK)])?;
            let title = built.ui.t("threepid.title");
            scroll_card_to_top(&mut built, &title)?;
        }
    }
    Ok(built)
}

/// The people scenarios. Each is a function of its own, so its temporaries take a frame of
/// their own instead of adding to the frame of `build_first`.
fn people_scenario(scenario: Scenario) -> Result<Built, String> {
    match scenario {
        Scenario::UserPanel => user_panel_scenario(),
        Scenario::UserPanelViolation => user_panel_violation_scenario(),
        Scenario::MemberList => member_list_scenario(),
        Scenario::MemberListCompact => member_list_compact_scenario(),
        _ => people_room(true),
    }
}

/// The help room with a thread: its panel open on the thread, or its thread list.
#[inline(never)]
fn thread_scenario(scenario: Scenario) -> Result<Built, String> {
    let mut built = open_help(fixtures::thread_messages())?;
    let room = fixtures::room_id("help");
    built.ui.apply_event(Event::RoomHeaderChanged {
        room: room.clone(),
        header: gacast_core::RoomHeader {
            name: "help".to_owned(),
            topic: None,
            encrypted: true,
            members: 5,
        },
    });
    settle(&built.ui, &mut built.app);
    if thread_list_scenario(scenario) {
        click(&built.ui, &mut built.app, Role::Button, THREADS)?;
        built.ui.apply_event(Event::ThreadsChanged {
            room: room.clone(),
            threads: if scenario == Scenario::ThreadListFirstPageFailed {
                Vec::new()
            } else {
                fixtures::thread_rows()
            },
        });
        settle(&built.ui, &mut built.app);
        let paging = match scenario {
            Scenario::ThreadListEnd => Some(gacast_core::ThreadsPaging::End),
            Scenario::ThreadListMoreFailed | Scenario::ThreadListFirstPageFailed => {
                Some(gacast_core::ThreadsPaging::Failed)
            }
            _ => None,
        };
        if scenario == Scenario::ThreadListLoadingMore {
            click(&built.ui, &mut built.app, Role::Button, "Load more threads")?;
        }
        if let Some(paging) = paging {
            built.ui.apply_event(Event::ThreadsPaging { room, paging });
        }
    } else {
        click(&built.ui, &mut built.app, Role::Button, THREAD_SUMMARY)?;
        built.ui.apply_event(Event::ThreadTimelineChanged {
            room: room.clone(),
            root: fixtures::thread_root()
                .event_id
                .ok_or("the root has an event id")?,
            diff: ListDiff::Reset(fixtures::thread_replies()),
        });
        settle(&built.ui, &mut built.app);
        if scenario == Scenario::ThreadMention {
            built.ui.apply_event(Event::MembersChanged {
                room,
                members: fixtures::mention_members(),
            });
            type_into(&built.ui, &mut built.app, THREAD_INPUT, THREAD_MENTION)?;
            // The key as the thread composer's key handler gets it.
            built
                .ui
                .thread_mention_key(&schnellui::UiKey::Down { shift: false });
        } else {
            type_into(&built.ui, &mut built.app, THREAD_INPUT, THREAD_DRAFT)?;
        }
        // The keyboard is in the field the reply was typed into, as the room's composer has
        // it in a room.
        let input = find(&built.app, Role::MultilineTextInput, THREAD_INPUT)?;
        built.app.focus_without_ring(Some(input));
    }
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// A room of the Rust Lang space with the conversation, and its search in the dock, which
/// searched for "sync": answered with hits, with none, not yet, or in the encrypted help room.
#[inline(never)]
fn search_scenario(scenario: Scenario) -> Result<Built, String> {
    let encrypted = scenario == Scenario::RoomSearchEncrypted;
    let name = if encrypted { "help" } else { "general" };
    let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
    click(&ui, &mut app, Role::Button, "Rust Lang")?;
    click(&ui, &mut app, Role::Button, name)?;
    let room = fixtures::room_id(name);
    ui.apply_event(Event::TimelineChanged {
        room: room.clone(),
        diff: ListDiff::Reset(fixtures::conversation()),
    });
    ui.apply_event(Event::RoomHeaderChanged {
        room: room.clone(),
        header: gacast_core::RoomHeader {
            name: name.to_owned(),
            topic: None,
            encrypted,
            members: 5,
        },
    });
    settle(&ui, &mut app);
    click(&ui, &mut app, Role::Button, names::search::BUTTON)?;
    type_into(&ui, &mut app, names::search::INPUT, ROOM_SEARCH_TERM)?;
    click(&ui, &mut app, Role::Button, names::search::GO)?;
    let hits = match scenario {
        Scenario::RoomSearchLoading => None,
        Scenario::RoomSearchEmpty | Scenario::RoomSearchError => Some(Vec::new()),
        // The adapter searches an encrypted room's loaded messages itself: all of them that
        // hold the word, and nothing the device never loaded.
        Scenario::RoomSearchEncrypted => Some(fixtures::local_search_hits()),
        _ => Some(fixtures::search_hits()),
    };
    if let Some(hits) = hits {
        ui.apply_event(Event::RoomSearchResults {
            room,
            term: ROOM_SEARCH_TERM.to_owned(),
            from: None,
            local: encrypted,
            next_batch: (scenario == Scenario::RoomSearchResults).then(|| "page-2".to_owned()),
            hits,
        });
        let error = (scenario == Scenario::RoomSearchError)
            .then(|| gacast_core::Message::new("err.forbidden"));
        ui.apply_event(Event::OpFinished {
            op: PendingOp::SearchRoom,
            error,
        });
    }
    settle(&ui, &mut app);
    if matches!(
        scenario,
        Scenario::RoomSearchJumping | Scenario::RoomSearchJumpFailed
    ) {
        // Dave's older hit is not in the loaded timeline, so the click asks the adapter for it.
        let tree = a11y::dump_tree(app.scene());
        let hit = flat(&tree)
            .into_iter()
            .filter(|n| n.role == "button")
            .filter_map(|n| n.name.clone())
            .find(|n| n.starts_with("Dave, "))
            .ok_or("no hit of Dave")?;
        click(&ui, &mut app, Role::Button, &hit)?;
        if scenario == Scenario::RoomSearchJumpFailed {
            ui.apply_event(Event::JumpLoaded {
                room: fixtures::room_id(name),
                event: fixtures::search_hit_older().jump_target().clone(),
                result: Err(gacast_core::Message::new("err.message_not_found")),
            });
            settle(&ui, &mut app);
        }
    }
    Ok(Built { ui, app, sink })
}

const ROOM_SEARCH_TERM: &str = "sync";

/// The search panel: its field and Search, the line that says where the search is, the hits
/// with their sender and the excerpt, the next page, and the note of an encrypted room.
fn check_search(
    scenario: Scenario,
    built: &Built,
    tree: &a11y::A11yTreeDump,
) -> Result<(), String> {
    let name = if scenario == Scenario::RoomSearchEncrypted {
        "help"
    } else {
        "general"
    };
    rect_of(&built.app, Role::Group, Some("Search"))?;
    need(tree, "button", names::search::CLOSE)?;
    need(tree, "button", names::search::GO)?;
    need(tree, "text_input", names::search::INPUT)?;
    let sent = Command::SearchRoom {
        room: fixtures::room_id(name),
        term: ROOM_SEARCH_TERM.to_owned(),
        from: None,
    };
    if !built.sink.commands().contains(&sent) {
        return Err("Search sent no SearchRoom for the term".to_owned());
    }
    let note = "This room is encrypted. Search only finds messages loaded on this device.";
    match scenario {
        Scenario::RoomSearchEncrypted => {
            // Every loaded message with the word, Alice's of this morning too, and not
            // Dave's older one, which this device never loaded.
            let hits = fixtures::local_search_hits();
            need_text(tree, &format!("{} messages found", hits.len()))?;
            need_hit(tree, "Carol")?;
            need_hit(tree, "Alice")?;
            need_text(tree, "Sliding sync works")?;
            if need_hit(tree, "Dave").is_ok() {
                return Err("a local search found a message the device never loaded".to_owned());
            }
            if has_button(tree, names::search::MORE) {
                return Err("a local search offers another page".to_owned());
            }
            need_text(tree, note)
        }
        Scenario::RoomSearchResults => {
            need_text(tree, "2 messages found")?;
            need_hit(tree, "Carol")?;
            need_hit(tree, "Dave")?;
            need_text(tree, "Sync stalls on Conduit")?;
            if !has_button(tree, names::search::MORE) {
                return Err("no More messages for the server's next page".to_owned());
            }
            if has_text(tree, note) {
                return Err("an unencrypted room shows the encrypted note".to_owned());
            }
            Ok(())
        }
        Scenario::RoomSearchEmpty => need_text(tree, "No messages contain \"sync\"."),
        Scenario::RoomSearchError => {
            need_text(tree, "Your server does not allow searching this room")?;
            if need_hit(tree, "Dave").is_ok() {
                return Err("hits show after a failed search".to_owned());
            }
            if has_text(tree, "No messages contain \"sync\".") {
                return Err("a failed search claims it found nothing".to_owned());
            }
            if has_button(tree, "Retry") {
                return Err("a refused search offers Retry, which gets the same refusal".to_owned());
            }
            Ok(())
        }
        Scenario::RoomSearchJumping | Scenario::RoomSearchJumpFailed => {
            let jumped = built
                .sink
                .commands()
                .iter()
                .any(|c| matches!(c, Command::JumpToEvent { .. }));
            if !jumped {
                return Err("a click on an unloaded hit sent no JumpToEvent".to_owned());
            }
            let loading = "Loading message…";
            let missing = "That message could not be found in the room's history.";
            if scenario == Scenario::RoomSearchJumping {
                need_text(tree, loading)?;
                if has_text(tree, missing) {
                    return Err("the not-found error shows while the jump runs".to_owned());
                }
            } else {
                need_text(tree, missing)?;
                if has_text(tree, loading) {
                    return Err("the jump still loads after it failed".to_owned());
                }
                // The whole history was read: a second try finds nothing either.
                if has_button(tree, "Retry") {
                    return Err("a message missing from the history offers Retry".to_owned());
                }
            }
            Ok(())
        }
        _ => {
            need_text(tree, "Searching for \"sync\"…")?;
            if need_hit(tree, "Dave").is_ok() {
                return Err("hits show while the search runs".to_owned());
            }
            Ok(())
        }
    }
}

/// A search hit of `sender`: a button named by the sender and the time.
fn need_hit(tree: &a11y::A11yTreeDump, sender: &str) -> Result<(), String> {
    let start = format!("{sender}, ");
    flat(tree)
        .into_iter()
        .any(|n| n.role == "button" && n.name.as_deref().is_some_and(|x| x.starts_with(&start)))
        .then_some(())
        .ok_or_else(|| format!("no search hit of {sender}"))
}

/// The header button that opens the thread list.
const THREADS: &str = "Threads";
/// The summary under the thread's root, as a button that opens the thread.
const THREAD_SUMMARY: &str = "Open thread, 2 replies";
/// The thread composer.
const THREAD_INPUT: &str = "Reply in thread";
const THREAD_DRAFT: &str = "I run it against Conduit every day.";
const THREAD_MENTION: &str = "Thanks @";

/// The thread panel: the thread's messages with rich text and pills, its composer with the
/// draft, and the command that opened it. The thread list: newest activity first.
/// The scenarios of the thread list.
fn thread_list_scenario(scenario: Scenario) -> bool {
    matches!(
        scenario,
        Scenario::ThreadList
            | Scenario::ThreadListLoadingMore
            | Scenario::ThreadListEnd
            | Scenario::ThreadListMoreFailed
            | Scenario::ThreadListFirstPageFailed
    )
}

fn check_thread(
    scenario: Scenario,
    built: &Built,
    tree: &a11y::A11yTreeDump,
) -> Result<(), String> {
    let room = fixtures::room_id("help");
    if thread_list_scenario(scenario) {
        rect_of(&built.app, Role::Group, Some("Threads"))?;
        need(tree, "button", "Close thread list")?;
        if scenario == Scenario::ThreadListFirstPageFailed {
            need_text(tree, "The threads could not be loaded.")?;
            need(tree, "button", "Retry")?;
            if has_text(tree, "No threads in this room yet.") {
                return Err("a failed first page says there are no threads".to_owned());
            }
            return Ok(());
        }
        // Newest activity first, whatever order the server gave.
        let order: Vec<String> = flat(tree)
            .into_iter()
            .filter(|n| n.role == "button")
            .filter_map(|n| n.name.clone())
            .filter(|n| {
                [
                    "Bob: Does anyone",
                    "Erin: CI is flaky",
                    "Dave: Release notes",
                ]
                .iter()
                .any(|start| n.starts_with(start))
            })
            .collect();
        if order.len() != 3
            || !order[0].starts_with("Bob")
            || !order[1].starts_with("Erin")
            || !order[2].starts_with("Dave")
        {
            return Err(format!("the threads are not newest first: {order:?}"));
        }
        need_text(tree, "2 replies \u{b7} Carol: Same for me")?;
        if !built
            .sink
            .commands()
            .contains(&Command::OpenThreads { room: room.clone() })
        {
            return Err("the Threads button sent no OpenThreads".to_owned());
        }
        let more = has(tree, "button", "Load more threads");
        match scenario {
            Scenario::ThreadList if !more => {
                return Err("no Load more threads button".to_owned());
            }
            Scenario::ThreadListLoadingMore => {
                need_text(tree, "Loading more threads…")?;
                if !built
                    .sink
                    .commands()
                    .contains(&Command::LoadMoreThreads { room })
                {
                    return Err("Load more threads sent no LoadMoreThreads".to_owned());
                }
            }
            Scenario::ThreadListEnd => need_text(tree, "No more threads in this room.")?,
            Scenario::ThreadListMoreFailed => {
                need_text(tree, "Could not load more threads.")?;
                need(tree, "button", "Retry")?;
            }
            _ => {}
        }
        if scenario != Scenario::ThreadList && more {
            return Err("Load more threads shows while it can not load more".to_owned());
        }
        return Ok(());
    }
    rect_of(&built.app, Role::Group, Some("Thread"))?;
    need(tree, "button", "Close thread")?;
    if scenario == Scenario::ThreadMention {
        // The suggestions show above the thread's own field, and the room's composer has
        // none.
        let list = rect_of(&built.app, Role::List, Some(names::composer::MENTIONS))?;
        let field = rect_of(&built.app, Role::MultilineTextInput, Some(THREAD_INPUT))?;
        if list.y + list.height > field.y {
            return Err(format!(
                "the list {list:?} is not above the field {field:?}"
            ));
        }
        need(tree, "button", &names::composer::mention_row("@room", ""))?;
        need(
            tree,
            "button",
            &names::composer::mention_row("Bob", "@bob:synapse.test"),
        )?;
        if built.ui.thread_draft() != THREAD_MENTION {
            return Err(format!("the draft is {:?}", built.ui.thread_draft()));
        }
        return match built.ui.mention_key() {
            Some((rows, 1)) if rows.len() == 3 => Ok(()),
            other => Err(format!("the list is {other:?}, the keys not on row two")),
        };
    }
    need(tree, "button", "Send to thread")?;
    need(tree, "multiline_text_input", THREAD_INPUT)?;
    // The root in the room keeps its summary; the thread shows the root and its replies.
    need(tree, "button", THREAD_SUMMARY)?;
    need_text(tree, "Carol: Same for me, it works since Tuesday.")?;
    // Pills stand in the words in a thread as in the room.
    need_text(tree, "Carol")?;
    for reply in fixtures::thread_replies() {
        if !reply.mentions.is_empty() {
            continue;
        }
        let words = match &reply.body {
            gacast_core::TimelineBody::Text(t) => t.clone(),
            gacast_core::TimelineBody::Rich(r) => r.plain.clone(),
            _ => continue,
        };
        // The rendered words, without the Markdown marks a plain body keeps.
        let first = words
            .lines()
            .next()
            .unwrap_or_default()
            .trim_start_matches(['#', '*', '>', ' ']);
        let start: String = first.chars().take(12).collect();
        need_text(tree, &start)?;
    }
    // The reply that mentions the user stands out as it does in the room.
    need_text(tree, "Mentions you")?;
    if built.ui.thread_draft() != THREAD_DRAFT {
        return Err(format!("the draft is {:?}", built.ui.thread_draft()));
    }
    let root = fixtures::thread_root()
        .event_id
        .ok_or("the root has an event id")?;
    if !built
        .sink
        .commands()
        .contains(&Command::OpenThread { room, root })
    {
        return Err("the summary sent no OpenThread".to_owned());
    }
    Ok(())
}

/// What the filter scenario types: "help" has it, "general" and "async-wg" do not. Lower case,
/// as people type a filter: in capitals the shot read as a field that changed the input.
const FILTER_TERM: &str = "hel";
/// A filter that no fixture room matches.
const FILTER_NO_MATCH: &str = "pottery";
/// What the search scenario looks for.
const SEARCH_TERM: &str = "rust";
/// A search the fixture directory has no room for.
const SEARCH_NO_MATCH: &str = "pottery";

/// The rooms of Rust Lang with `term` typed into the filter.
fn room_filter_scenario(term: &str) -> Result<Built, String> {
    let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
    click(&ui, &mut app, Role::Button, "Rust Lang")?;
    // The user clicks into the field and types, so it has the keyboard while the list
    // filters.
    let field = find(&app, Role::TextInput, names::rooms::FILTER)?;
    app.focus_without_ring(Some(field));
    settle(&ui, &mut app);
    type_into(&ui, &mut app, names::rooms::FILTER, term)?;
    Ok(Built { ui, app, sink })
}

/// The children the Browse rooms scenarios list for Rust Lang, in the server's order.
fn hierarchy_children() -> Vec<gacast_core::SpaceChild> {
    let child =
        |local: &str, name: &str, topic: Option<&str>, members: u64| gacast_core::SpaceChild {
            id: fixtures::room_id(local),
            name: Some(name.to_owned()),
            alias: None,
            topic: topic.map(str::to_owned),
            members,
            is_space: false,
            suggested: false,
            joined: false,
            via: vec!["synapse.test".to_owned()],
        };
    vec![
        gacast_core::SpaceChild {
            joined: true,
            ..child("general", "general", Some("Everything Rust."), 412)
        },
        gacast_core::SpaceChild {
            is_space: true,
            ..child(
                "embedded",
                "Rust Embedded",
                Some("Microcontrollers and no_std."),
                88,
            )
        },
        child(
            "beginners",
            "Rust Beginners",
            Some("No question is too small."),
            230,
        ),
        gacast_core::SpaceChild {
            suggested: true,
            ..child(
                "announce",
                "Announcements",
                Some("Releases and events."),
                1_904,
            )
        },
    ]
}

/// Browse rooms of Rust Lang, opened from its list title. `page` is the first page and its
/// next token, `None` while it is on its way. `error` ends the page with that failure.
fn hierarchy_scenario(
    page: Option<(Vec<gacast_core::SpaceChild>, Option<&str>)>,
    error: Option<gacast_core::Message>,
) -> Result<Built, String> {
    let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
    click(&ui, &mut app, Role::Button, "Rust Lang")?;
    click(&ui, &mut app, Role::Button, names::hierarchy::BROWSE)?;
    if let Some((rooms, next)) = page {
        ui.apply_event(Event::HierarchyPage {
            space: fixtures::room_id("rust"),
            from: None,
            rooms,
            next: next.map(str::to_owned),
            links: std::collections::BTreeMap::new(),
            error,
        });
    }
    settle(&ui, &mut app);
    Ok(Built { ui, app, sink })
}

/// Explore after a search for `term` that the directory answered with `found`.
fn explore_search_scenario(
    term: &str,
    found: Vec<gacast_core::PublicRoom>,
) -> Result<Built, String> {
    let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
    click(&ui, &mut app, Role::Button, names::sidebar::EXPLORE)?;
    ui.apply_event(Event::PublicRooms(fixtures::public_rooms()));
    settle(&ui, &mut app);
    type_into(&ui, &mut app, names::explore::SEARCH, term)?;
    click(&ui, &mut app, Role::Button, names::explore::GO)?;
    ui.apply_event(Event::ExploreResults {
        term: term.to_owned(),
        server: None,
        rooms: found,
    });
    ui.apply_event(Event::OpFinished {
        op: gacast_core::PendingOp::SearchExplore,
        error: None,
    });
    settle(&ui, &mut app);
    Ok(Built { ui, app, sink })
}

/// The field named `name` holds `value`.
fn need_field(tree: &a11y::A11yTreeDump, name: &str, value: &str) -> Result<(), String> {
    let field = find_by_role_name(tree, "text_input", Some(name))
        .ok_or_else(|| format!("missing field {name:?}"))?;
    if field.value.as_deref().unwrap_or_default() == value {
        Ok(())
    } else {
        Err(format!("{name:?} holds {:?}", field.value))
    }
}

#[inline(never)]
fn homeserver_rooms_scenario() -> Result<Built, String> {
    let (ui, mut app, sink) = fresh(fixtures::signed_in_with_homeserver_rooms());
    click(
        &ui,
        &mut app,
        Role::Button,
        &fixtures::homeserver_rooms_button(),
    )?;
    Ok(Built { ui, app, sink })
}

#[inline(never)]
fn verify_panel_scenario(scenario: Scenario) -> Result<Built, String> {
    let (w, h) = scenario.size();
    // With the account's sessions known, so the other session has its name, as in the
    // verification dialog.
    let (ui, mut app, sink) = fresh(fixtures::signed_in_with_sessions());
    app.resize(w as f32, h as f32);
    settle(&ui, &mut app);
    click(&ui, &mut app, Role::Button, "Rust Lang")?;
    click(&ui, &mut app, Role::Button, "help")?;
    ui.apply_event(Event::RoomHeaderChanged {
        room: fixtures::room_id("help"),
        header: gacast_core::RoomHeader {
            name: "help".to_owned(),
            topic: None,
            encrypted: true,
            members: 5,
        },
    });
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(fixtures::conversation()),
    });
    show_flow(&ui, &sink, emoji_flow());
    settle(&ui, &mut app);
    Ok(Built { ui, app, sink })
}

#[inline(never)]
fn verify_panel_sending_scenario() -> Result<Built, String> {
    let mut built = people_room(false)?;
    // Verify from Bob's panel, as a person does. No answer comes back. The panel opens as from
    // the member list: opened from Bob's name in the timeline, his message keeps its tint
    // while the panel has the keyboard, and the shot showed that tint over the room's top.
    built
        .ui
        .dispatch(Command::OpenUserPanel(fixtures::user_id("bob")));
    settle(&built.ui, &mut built.app);
    click(
        &built.ui,
        &mut built.app,
        Role::Button,
        &names::people::verify("Bob"),
    )?;
    built.sink.clear();
    Ok(built)
}

/// The panel steps that wait. One arm in `build`: every arm there takes a slot of its frame.
#[inline(never)]
fn verify_panel_wait_scenario(scenario: Scenario) -> Result<Built, String> {
    match scenario {
        Scenario::VerifyPanelStarting => verify_panel_starting_scenario(),
        _ => verify_panel_sending_scenario(),
    }
}

#[inline(never)]
fn verify_panel_starting_scenario() -> Result<Built, String> {
    let mut built = people_room(false)?;
    // Bob's panel as from the member list, as in the sending step.
    built
        .ui
        .dispatch(Command::OpenUserPanel(fixtures::user_id("bob")));
    settle(&built.ui, &mut built.app);
    click(
        &built.ui,
        &mut built.app,
        Role::Button,
        &names::people::verify("Bob"),
    )?;
    built
        .ui
        .apply_event(Event::VerificationChanged(Some(fixtures::user_flow(
            false,
            VerificationPhase::Ready,
        ))));
    settle(&built.ui, &mut built.app);
    built.sink.clear();
    click(
        &built.ui,
        &mut built.app,
        Role::Button,
        names::trust::COMPARE_EMOJI,
    )?;
    if built.sink.commands() != vec![Command::StartSas] {
        return Err("Compare emoji did not send StartSas".to_owned());
    }
    built.sink.clear();
    Ok(built)
}

#[inline(never)]
fn notice_identity_display_name_scenario() -> Result<Built, String> {
    let mut built = people_room(true)?;
    built.ui.apply_event(Event::IdentityWarnings {
        room: fixtures::room_id("help"),
        users: vec![fixtures::user_id("bob")],
        was_verified: vec![fixtures::user_id("bob")],
    });
    settle(&built.ui, &mut built.app);
    let unread = built.ui.with_state(|s| s.unread_notices());
    click(
        &built.ui,
        &mut built.app,
        Role::Button,
        &fixtures::homeserver_button_with(unread),
    )?;
    Ok(built)
}

#[inline(never)]
fn notice_removed_scenario() -> Result<Built, String> {
    let mut built = people_room(true)?;
    built.ui.apply_event(Event::RemovedFromRoom {
        room: fixtures::room_id("help"),
        name: "help".to_owned(),
        by: "Carol".to_owned(),
        reason: Some("spamming the hall".to_owned()),
        banned: false,
    });
    settle(&built.ui, &mut built.app);
    let unread = built.ui.with_state(|s| s.unread_notices());
    click(
        &built.ui,
        &mut built.app,
        Role::Button,
        &fixtures::homeserver_button_with(unread),
    )?;
    Ok(built)
}

/// The version a scenario's update check finds.
const UPDATE_VERSION: &str = "0.2.0";

/// The release page of [`UPDATE_VERSION`].
const UPDATE_PAGE: &str = "https://github.com/codefionn/gacast/releases/tag/v0.2.0";

/// The Updates card and the update notices. Each starts from what the app reports.
#[inline(never)]
fn update_scenario(scenario: Scenario) -> Result<Built, String> {
    use gacast_core::UpdateReport;
    let mut core = fixtures::signed_in_with_spaces();
    let supported = scenario != Scenario::SettingsUpdatesUnsupported;
    // Automatic installs are off where the release waits for a click.
    core.apply(Event::Update(UpdateReport::Loaded {
        supported,
        check: true,
        auto: scenario == Scenario::NoticeUpdateInstalled,
    }));
    if supported {
        core.apply(Event::Update(UpdateReport::Available {
            version: UPDATE_VERSION.to_owned(),
            installs: scenario != Scenario::NoticeUpdateByHand,
            page: UPDATE_PAGE.to_owned(),
        }));
    }
    if scenario == Scenario::NoticeUpdateInstalled {
        core.apply(Event::Update(UpdateReport::Installing {
            version: UPDATE_VERSION.to_owned(),
        }));
        core.apply(Event::Update(UpdateReport::Installed {
            version: UPDATE_VERSION.to_owned(),
        }));
    }
    if matches!(
        scenario,
        Scenario::SettingsUpdates | Scenario::SettingsUpdatesUnsupported
    ) {
        let mut built = open_settings(core, SettingsTab::General)?;
        scroll_to_bottom(&mut built);
        return Ok(built);
    }
    let (ui, mut app, sink) = fresh(core);
    let unread = ui.with_state(|s| s.unread_notices());
    click(
        &ui,
        &mut app,
        Role::Button,
        &fixtures::homeserver_button_with(unread),
    )?;
    Ok(Built { ui, app, sink })
}

/// The Updates card as [`update_scenario`] built it, by the names of the window's language.
fn check_update_card(scenario: Scenario, tree: &a11y::A11yTreeDump, ui: &Ui) -> Result<(), String> {
    need_text(tree, &ui.t("settings.updates.title"))?;
    let version = env!("CARGO_PKG_VERSION");
    need_text(
        tree,
        &ui.f("settings.updates.version", &[("version", &version)]),
    )?;
    let check = ui.t("settings.updates.check_name");
    if scenario == Scenario::SettingsUpdatesUnsupported {
        need_text(tree, &ui.t("settings.updates.unsupported"))?;
        for id in [
            "settings.updates.check_name",
            "settings.updates.auto_check",
            "settings.updates.auto_install",
        ] {
            let name = ui.t(id);
            if find_by_role_name(tree, "button", Some(name.as_str())).is_some()
                || find_by_role_name(tree, "switch", Some(name.as_str())).is_some()
            {
                return Err(format!("a build without updates shows {id}"));
            }
        }
        return Ok(());
    }
    need_text(
        tree,
        &ui.f(
            "settings.updates.available",
            &[("version", &UPDATE_VERSION)],
        ),
    )?;
    assert_enabled(tree, "button", Some(check.as_str()))?;
    need(tree, "button", &ui.t("settings.updates.install_name"))?;
    if has_button(tree, &ui.t("settings.updates.page_name")) {
        return Err("a release the app installs offers its page instead".to_owned());
    }
    for (id, on) in [
        ("settings.updates.auto_check", true),
        ("settings.updates.auto_install", false),
    ] {
        let name = ui.t(id);
        let switch = find_by_role_name(tree, "switch", Some(name.as_str()))
            .ok_or_else(|| format!("no {name:?} switch"))?;
        if switch.state.iter().any(|s| s == "checked") != on {
            return Err(format!(
                "{name:?} does not show {}",
                if on { "on" } else { "off" }
            ));
        }
    }
    Ok(())
}

/// The update notice of `scenario` on the home page, by the names of the window's language.
fn check_update_notice(
    scenario: Scenario,
    tree: &a11y::A11yTreeDump,
    ui: &Ui,
) -> Result<(), String> {
    let version: &dyn std::fmt::Display = &UPDATE_VERSION;
    match scenario {
        Scenario::NoticeUpdateAvailable => {
            need(
                tree,
                "group",
                &ui.f("notice.update.title", &[("version", version)]),
            )?;
            need_text(tree, &ui.t("notice.update.body"))?;
            need(
                tree,
                "button",
                &ui.f("home.install_update_named", &[("version", version)]),
            )
        }
        Scenario::NoticeUpdateByHand => {
            need(
                tree,
                "group",
                &ui.f("notice.update.title", &[("version", version)]),
            )?;
            need_text(tree, &ui.t("notice.update.body_by_hand"))?;
            need(
                tree,
                "button",
                &ui.f("home.release_page_named", &[("version", version)]),
            )
        }
        _ => {
            need(
                tree,
                "group",
                &ui.f("notice.update.installed", &[("version", version)]),
            )?;
            need_text(tree, &ui.t("notice.update.restart"))?;
            let id = ui
                .with_state(|s| {
                    s.active_notices()
                        .find(|n| matches!(n.kind, gacast_core::NoticeKind::UpdateInstalled { .. }))
                        .map(|n| n.id)
                })
                .ok_or("no Installed notice")?;
            need(
                tree,
                "button",
                &ui.f(
                    "home.dismiss_installed_named",
                    &[("version", version), ("id", &id)],
                ),
            )?;
            need(tree, "button", &ui.t("home.restart_now"))?;
            // Installing ended the Available notice.
            if has_text(tree, &ui.f("notice.update.title", &[("version", version)])) {
                return Err("the Available notice stays after the install".to_owned());
            }
            Ok(())
        }
    }
}

#[inline(never)]
fn user_panel_scenario() -> Result<Built, String> {
    let mut built = people_room(false)?;
    let sender = names::people::show("Bob");
    click(&built.ui, &mut built.app, Role::Button, &sender)?;
    Ok(built)
}

/// The ignore scenarios: Bob's panel when he is ignored, the Ignore dialog, and the
/// Ignored users card of Settings, empty and with two people.
#[inline(never)]
fn ignore_scenario(scenario: Scenario) -> Result<Built, String> {
    let ignored =
        || Event::IgnoredUsersChanged(vec![fixtures::user_id("mallory"), fixtures::user_id("bob")]);
    match scenario {
        Scenario::UserPanelIgnored => {
            let mut built = people_room(false)?;
            built.ui.apply_event(ignored());
            let sender = names::people::show("Bob");
            click(&built.ui, &mut built.app, Role::Button, &sender)?;
            Ok(built)
        }
        Scenario::IgnoreConfirm => {
            let mut built = user_panel_scenario()?;
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                &names::people::more("Bob"),
            )?;
            click(
                &built.ui,
                &mut built.app,
                Role::MenuItem,
                &names::ignore::ignore("Bob"),
            )?;
            Ok(built)
        }
        Scenario::SettingsIgnored => {
            let mut core = fixtures::signed_in_with_spaces();
            core.apply(ignored());
            let mut built = open_settings(core, SettingsTab::Account)?;
            // Scrolled to the card the scenario is about.
            let mallory = names::ignore::unignore(fixtures::user_id("mallory").as_str());
            scroll_until(&mut built, &[(Role::Button, mallory.as_str())])?;
            let title = built.ui.t("ignore.list");
            scroll_card_to_top(&mut built, &title)?;
            Ok(built)
        }
        Scenario::SettingsIgnoredEmpty => {
            let mut built = open_settings(fixtures::signed_in_with_spaces(), SettingsTab::Account)?;
            scroll_until(
                &mut built,
                &[
                    (Role::Label, names::ignore::NO_IGNORED),
                    (Role::Label, names::ignore::HOW_TO_IGNORE),
                ],
            )?;
            // The card a card down the pane, under Privacy, so the picture shows where it
            // stands on the page; at the pane's top it read as cut out of its context.
            let title = built.ui.t("settings.privacy");
            scroll_card_to_top(&mut built, &title)?;
            Ok(built)
        }
        _ => open_settings(fixtures::signed_in_with_spaces(), SettingsTab::Account),
    }
}

fn check_ignore(
    scenario: Scenario,
    built: &Built,
    tree: &a11y::A11yTreeDump,
) -> Result<(), String> {
    let bob = fixtures::user_id("bob");
    let mallory = fixtures::user_id("mallory");
    match scenario {
        Scenario::UserPanelIgnored => {
            user_panel_basics(tree, &built.app)?;
            need_text(tree, names::ignore::IGNORED_NOTE)?;
            need(tree, "button", &names::ignore::unignore("Bob"))?;
            if has_button(tree, &names::ignore::ignore("Bob")) {
                return Err("an ignored person is offered Ignore".to_owned());
            }
            // The menu at the end of the Message line stays, with Unignore in it, so the
            // panel's buttons keep their place in both states.
            need(tree, "button", &names::people::more("Bob"))?;
            Ok(())
        }
        Scenario::IgnoreConfirm => {
            need(tree, "dialog", &names::ignore::ask_ignore("Bob"))?;
            need_text(tree, "You will no longer see messages or invites from Bob")?;
            need(tree, "button", "Cancel")?;
            // Nothing went to the server yet.
            if built.ui.with_state(|s| !s.ignored_users.is_empty()) {
                return Err("the dialog ignored Bob before the confirm".to_owned());
            }
            Ok(())
        }
        Scenario::SettingsIgnoredEmpty => {
            need_tabs(tree, SettingsTab::Account)?;
            need_text(tree, names::ignore::IGNORED_LIST)?;
            need_text(tree, names::ignore::NO_IGNORED)?;
            // The empty list is said once: the card's line about the people in it is gone.
            if has_text(tree, &built.ui.t("ignore.list_about")) {
                return Err("an empty list still says what its people cannot do".to_owned());
            }
            need_text(tree, names::ignore::HOW_TO_IGNORE)
        }
        Scenario::SettingsIgnored => {
            need_tabs(tree, SettingsTab::Account)?;
            need_text(tree, names::ignore::IGNORED_LIST)?;
            need_text(tree, bob.as_str())?;
            need_text(tree, mallory.as_str())?;
            need(tree, "button", &names::ignore::unignore(bob.as_str()))?;
            need(tree, "button", &names::ignore::unignore(mallory.as_str()))?;
            if has_text(tree, names::ignore::NO_IGNORED) {
                return Err("the list says no one next to two people".to_owned());
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

#[inline(never)]
fn user_panel_violation_scenario() -> Result<Built, String> {
    let mut built = people_room(true)?;
    built.ui.apply_event(Event::IdentityWarnings {
        room: fixtures::room_id("help"),
        users: vec![fixtures::user_id("bob")],
        was_verified: vec![fixtures::user_id("bob")],
    });
    settle(&built.ui, &mut built.app);
    let sender = names::people::show("Bob");
    click(&built.ui, &mut built.app, Role::Button, &sender)?;
    Ok(built)
}

#[inline(never)]
fn member_list_scenario() -> Result<Built, String> {
    let mut built = people_room(true)?;
    let members = names::people::members(5);
    click(&built.ui, &mut built.app, Role::Button, &members)?;
    Ok(built)
}

/// `built` in the window of `scenario`, which leaves no room for the room beside the panel.
#[inline(never)]
fn compact(scenario: Scenario, built: Result<Built, String>) -> Result<Built, String> {
    let mut built = built?;
    let (w, h) = scenario.size();
    built.app.resize(w as f32, h as f32);
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// A side panel that took the room's place: the room's composer is gone, and the panel's
/// title names the room, as the room's header did.
fn check_alone_title(
    scenario: Scenario,
    built: &Built,
    tree: &a11y::A11yTreeDump,
) -> Result<(), String> {
    let (group, title) = match scenario {
        Scenario::ThreadPanelCompact => ("Thread", "Thread in help"),
        Scenario::ThreadListCompact => ("Threads", "Threads in help"),
        _ => ("Search", "Search in general"),
    };
    let panel = rect_of(&built.app, Role::Group, Some(group))?;
    let (width, _) = scenario.size();
    if panel.x + panel.width > width as f32 + 0.5 {
        return Err(format!("the panel {panel:?} leaves the window"));
    }
    if find_by_role_name(tree, "multiline_text_input", Some(names::composer::INPUT)).is_some() {
        return Err("the room still shows beside the panel".to_owned());
    }
    need_text(tree, title)
}

#[inline(never)]
fn member_list_compact_scenario() -> Result<Built, String> {
    let mut built = member_list_scenario()?;
    let (w, h) = Scenario::MemberListCompact.size();
    built.app.resize(w as f32, h as f32);
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// The member list of the help room with the power levels in: the user at `own`.
#[inline(never)]
fn moderation_room(own: i64) -> Result<Built, String> {
    let mut built = member_list_scenario()?;
    built
        .ui
        .apply_event(Event::ModerationChanged(fixtures::moderation("help", own)));
    // An admin may invite, as the room reports: the list has Invite over its filter.
    if own >= gacast_core::ADMIN_LEVEL {
        built.ui.apply_event(Event::RoomRightsChanged {
            room: fixtures::room_id("help"),
            rights: gacast_core::RoomRights {
                can_invite: true,
                last_admin: false,
                public: false,
            },
        });
    }
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// Opens the moderation menu of `name` and picks `action`, if any.
fn pick_moderation(built: &mut Built, name: &str, action: Option<&str>) -> Result<(), String> {
    click(
        &built.ui,
        &mut built.app,
        Role::Button,
        &names::members::moderate(name),
    )?;
    if let Some(action) = action {
        click(&built.ui, &mut built.app, Role::MenuItem, action)?;
    }
    Ok(())
}

/// The picker and the remove confirm of the server Rust Lang, with Lobby and off-topic in no
/// server.
#[inline(never)]
fn space_children_scenario(scenario: Scenario) -> Result<Built, String> {
    let core = if scenario == Scenario::SpaceAddRoomsEmpty {
        let mut core = fixtures::signed_in_empty();
        let rust = fixtures::room_id("rust");
        core.apply(Event::SpacesChanged(ListDiff::Reset(fixtures::spaces())));
        core.apply(fixtures::pinned(&fixtures::spaces()));
        core.apply(Event::RoomsChanged(ListDiff::Reset(
            fixtures::rooms()
                .into_iter()
                .filter(|r| r.is_dm || r.parent_spaces.contains(&rust))
                .collect(),
        )));
        core
    } else {
        fixtures::signed_in_with_homeserver_rooms()
    };
    let (ui, mut app, sink) = fresh(core);
    click(&ui, &mut app, Role::Button, "Rust Lang")?;
    let sc = names::space_children::ADD_EXISTING;
    match scenario {
        Scenario::SpaceRemoveRoom => {
            let id = find(&app, Role::Button, "async-wg")?;
            app.dispatch_action(&ActionRequest {
                action: Action::ShowContextMenu,
                target_tree: TreeId::ROOT,
                target_node: to_access_id(id),
                data: None,
            });
            settle(&ui, &mut app);
            click(&ui, &mut app, Role::MenuItem, names::space_children::REMOVE)?;
        }
        _ => click(&ui, &mut app, Role::Button, sc)?,
    }
    match scenario {
        Scenario::SpaceAddRoomsFiltered => {
            type_into(&ui, &mut app, names::space_children::FILTER, "off")?;
        }
        Scenario::SpaceAddRoomsSelected => {
            click(&ui, &mut app, Role::CheckBox, "Lobby")?;
            click(&ui, &mut app, Role::CheckBox, "off-topic")?;
        }
        _ => {}
    }
    settle(&ui, &mut app);
    Ok(Built { ui, app, sink })
}

/// Checks the picker and the remove confirm of the space children scenarios.
fn check_space_children(scenario: Scenario, tree: &a11y::A11yTreeDump) -> Result<(), String> {
    let boxes: Vec<(String, bool)> = flat(tree)
        .iter()
        .filter(|n| n.role == "checkbox")
        .map(|n| {
            (
                n.name.clone().unwrap_or_default(),
                n.state.iter().any(|s| s == "checked"),
            )
        })
        .collect();
    let named = |list: &[(&str, bool)]| {
        list.iter()
            .map(|(n, c)| ((*n).to_owned(), *c))
            .collect::<Vec<_>>()
    };
    if scenario == Scenario::SpaceRemoveRoom {
        need_text(tree, "Remove async-wg?")?;
        need(tree, "button", names::space_children::REMOVE)?;
        return need_text(tree, "async-wg will be removed from Rust Lang");
    }
    need_text(tree, names::space_children::ADD_EXISTING)?;
    if scenario == Scenario::SpaceAddRoomsEmpty {
        // With nothing to add the dialog says so and offers Close, not an empty picker.
        need_text(tree, names::space_children::NO_ROOMS)?;
        need(tree, "button", "Close")?;
        if has_text(tree, names::space_children::FILTER) {
            return Err("the empty picker still offers its search field".to_owned());
        }
        return Ok(());
    }
    need(tree, "text_input", names::space_children::FILTER)?;
    need(tree, "button", names::space_children::ADD)?;
    // With nothing ticked the footer says what Add waits for.
    if has_text(tree, names::space_children::PICK_FIRST)
        == (scenario == Scenario::SpaceAddRoomsSelected)
    {
        return Err("the footer's hint does not follow the ticks".to_owned());
    }
    let want = match scenario {
        Scenario::SpaceAddRoomsEmpty => {
            need_text(tree, names::space_children::NO_ROOMS)?;
            vec![]
        }
        Scenario::SpaceAddRoomsFiltered => named(&[("off-topic", false)]),
        Scenario::SpaceAddRoomsSelected => named(&[
            ("this-months-book", false),
            ("Lobby", true),
            ("off-topic", true),
        ]),
        _ => named(&[
            ("this-months-book", false),
            ("Lobby", false),
            ("off-topic", false),
        ]),
    };
    if boxes != want {
        return Err(format!("the picker lists {boxes:?}, not {want:?}"));
    }
    Ok(())
}

/// The moderation and report scenarios.
#[inline(never)]
fn moderation_scenario(scenario: Scenario) -> Result<Built, String> {
    let help = fixtures::room_id("help");
    let mut built = match scenario {
        Scenario::MemberListRoles => return moderation_room(0),
        Scenario::MemberListCreator => return moderation_room(gacast_core::CREATOR_LEVEL),
        Scenario::ReportMessage | Scenario::RoomMenu | Scenario::ReportRoomFailed => {
            open_help(fixtures::action_messages())?
        }
        _ => moderation_room(100)?,
    };
    match scenario {
        Scenario::MemberMenu => pick_moderation(&mut built, "Dave", None)?,
        Scenario::MemberKick => {
            pick_moderation(&mut built, "Dave", Some(names::members::KICK))?;
            type_into(
                &built.ui,
                &mut built.app,
                names::moderation::REASON,
                "Posting the same link again and again",
            )?;
        }
        Scenario::MemberBanFailed => {
            pick_moderation(&mut built, "Dave", Some(names::members::BAN))?;
            built.ui.confirm_moderation();
            built.ui.apply_event(Event::Moderated {
                room: help,
                user: fixtures::user_id("dave"),
                action: gacast_core::ModerationAction::Ban,
                result: Err(gacast_core::Message::with_error(
                    "err.external",
                    "[403 / M_FORBIDDEN] You don't have permission to ban",
                )),
            });
        }
        Scenario::MemberUnbanSending => {
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                &names::members::unban("Mallory"),
            )?;
            built.ui.confirm_moderation();
        }
        Scenario::ReportMessage => {
            let items = fixtures::action_messages();
            let theirs = items.last().ok_or("no message fixture")?.id.clone();
            built.ui.open_report_message(&theirs);
            settle(&built.ui, &mut built.app);
            type_into(
                &built.ui,
                &mut built.app,
                names::moderation::REASON,
                "Spam with a phishing link",
            )?;
        }
        Scenario::RoomMenu => {
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                names::members::ROOM_MENU,
            )?;
        }
        Scenario::ReportRoomFailed => {
            click(
                &built.ui,
                &mut built.app,
                Role::Button,
                names::members::ROOM_MENU,
            )?;
            click(
                &built.ui,
                &mut built.app,
                Role::MenuItem,
                names::members::REPORT_ROOM,
            )?;
            built.ui.send_report();
            built.ui.apply_event(Event::Reported {
                room: help,
                target: gacast_core::ReportTarget::Room,
                result: Err(gacast_core::Message::with_error(
                    "err.external",
                    "[404 / M_UNRECOGNIZED] Unrecognized request",
                )),
            });
        }
        _ => {}
    }
    settle(&built.ui, &mut built.app);
    Ok(built)
}

fn check_moderation(scenario: Scenario, tree: &a11y::A11yTreeDump) -> Result<(), String> {
    let id = |local: &str| fixtures::user_id(local).as_str().to_owned();
    match scenario {
        Scenario::MemberListCreator => {
            // The creator is Creator, never Admin, and a creator has every menu an admin has.
            need_text(
                tree,
                &format!("{}, {}", id("alice"), names::members::CREATOR),
            )?;
            if has_text(tree, &format!("{}, {}", id("alice"), names::members::ADMIN)) {
                return Err("the creator shows as Admin".to_owned());
            }
            need(tree, "button", &names::members::moderate("Dave"))
        }
        Scenario::MemberListRoles | Scenario::MemberListModeration => {
            need_text(tree, names::members::BANNED)?;
            need(tree, "button", "Mallory")?;
            for (local, role) in [
                (
                    "alice",
                    if scenario == Scenario::MemberListRoles {
                        None
                    } else {
                        Some(names::members::ADMIN.to_owned())
                    },
                ),
                ("bob", Some(names::members::MODERATOR.to_owned())),
                ("carol", Some(names::members::custom(20))),
            ] {
                if let Some(role) = role {
                    need_text(tree, &format!("{}, {role}", id(local)))?;
                }
            }
            let menus = ["Bob", "Carol", "Dave", "Erin", "Mallory"]
                .iter()
                .filter(|n| has_button(tree, &names::members::moderate(n)))
                .count();
            match scenario {
                Scenario::MemberListRoles if menus != 0 => {
                    Err(format!("a plain member sees {menus} moderation menus"))
                }
                // Mallory, banned, has Unban beside her row and no menu.
                Scenario::MemberListModeration if menus != 4 => {
                    Err(format!("an admin sees {menus} moderation menus, not 4"))
                }
                Scenario::MemberListModeration
                    if !has_button(tree, &names::members::unban("Mallory")) =>
                {
                    Err("no Unban beside the banned Mallory".to_owned())
                }
                _ if has_button(tree, &names::members::moderate("Alice")) => {
                    Err("a menu against the user herself".to_owned())
                }
                _ => Ok(()),
            }
        }
        Scenario::MemberMenu => {
            need(tree, "menu_item", names::members::KICK)?;
            need(tree, "menu_item", names::members::BAN)?;
            if find_by_role_name(tree, "menu_item", Some(names::members::UNBAN)).is_some() {
                return Err("Unban offered for a member who is not banned".to_owned());
            }
            Ok(())
        }
        Scenario::MemberKick => {
            need_text(tree, &names::moderation::kick("Dave"))?;
            need(tree, "text_input", names::moderation::REASON)?;
            need_text(tree, "Posting the same link again and again")
        }
        Scenario::MemberBanFailed => {
            // The title says what failed, the body why, and the server's words apart.
            need_text(tree, &names::moderation::failed_ban("Dave"))?;
            need_text(tree, "The server does not allow you to do this.")?;
            need_text(tree, "Server response: You don't have permission to ban.")?;
            if has_text(tree, "Ban Dave?") {
                return Err("a refused ban still asks Ban Dave?".to_owned());
            }
            Ok(())
        }
        Scenario::MemberUnbanSending => {
            need_text(tree, &names::moderation::unban("Mallory"))?;
            need_text(tree, "Sending to the server…")
        }
        Scenario::ReportMessage => {
            need_text(tree, names::moderation::REPORT_MESSAGE)?;
            need(tree, "button", names::moderation::SEND_REPORT)?;
            need_text(tree, "Spam with a phishing link")
        }
        Scenario::RoomMenu => {
            need(tree, "menu_item", names::room_settings::OPEN)?;
            need(tree, "menu_item", names::members::REPORT_ROOM)
        }
        Scenario::ReportRoomFailed => {
            // The title says what failed; the body says why, and the server's words apart.
            need_text(tree, names::moderation::REPORT_FAILED)?;
            need_text(tree, "Your server does not support reporting rooms.")?;
            need_text(tree, "Server response: Unrecognized request.")
        }
        _ => Ok(()),
    }
}

/// The help room open with its messages, five members and identities loaded: Carol verified.
/// With `changed`, Bob was verified and his identity changed; without, he is not verified and
/// has a trusted device.
#[inline(never)]
fn people_room(changed: bool) -> Result<Built, String> {
    let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
    click(&ui, &mut app, Role::Button, "Rust Lang")?;
    click(&ui, &mut app, Role::Button, "help")?;
    let room = fixtures::room_id("help");
    ui.apply_event(Event::RoomHeaderChanged {
        room: room.clone(),
        header: gacast_core::RoomHeader {
            name: "help".to_owned(),
            topic: None,
            encrypted: true,
            members: 5,
        },
    });
    ui.apply_event(Event::TimelineChanged {
        room: room.clone(),
        diff: ListDiff::Reset(fixtures::conversation()),
    });
    ui.apply_event(Event::MembersChanged {
        room,
        members: fixtures::members(),
    });
    ui.apply_event(Event::IdentityChanged {
        user: fixtures::user_id("bob"),
        identity: Some(fixtures::identity(false, changed, fixtures::bob_devices())),
    });
    ui.apply_event(Event::IdentityChanged {
        user: fixtures::user_id("carol"),
        identity: Some(fixtures::identity(
            true,
            true,
            vec![fixtures::device("CAROLPHONE", Some("Carol's phone"), true)],
        )),
    });
    settle(&ui, &mut app);
    Ok(Built { ui, app, sink })
}

/// Scrolls the Profile pane until the Extensions title and Add extension show, or until the
/// bottom.
fn scroll_to_extensions(built: &mut Built) -> Result<(), String> {
    scroll_until(
        built,
        &[(Role::Label, ext::TITLE), (Role::Button, ext::ADD)],
    )
}

/// The Lock card's controls from its title down to its last button, which must all show in
/// the settings-security-lock picture. `last_idle` is the label of the last idle choice.
fn lock_card_controls(last_idle: &str) -> [(Role, &str); 8] {
    [
        (Role::Label, names::lock::CARD),
        (Role::Switch, names::lock::SWITCH),
        (Role::Radio, last_idle),
        (Role::Button, names::lock::LOCK_NOW),
        (Role::PasswordInput, names::lock::NEW_PASSPHRASE),
        (Role::PasswordInput, names::lock::CONFIRM_PASSPHRASE),
        (Role::Button, names::lock::CHANGE_PASSPHRASE),
        (Role::Button, names::lock::REMOVE_PASSPHRASE),
    ]
}

/// The card's controls show. When the whole card is taller than the pane (Large in a 700 px
/// window) it cannot show at once: then its title and first control show, and every control
/// fits the pane by itself, so scrolling brings each into view.
fn lock_card_shows(built: &Built, controls: &[(Role, &str)]) -> Result<(), String> {
    let page = built.ui.t("settings.page");
    let pane = full_rect(&built.app, Role::ScrollView, Some(&page))?;
    let first = full_rect(&built.app, controls[0].0, Some(controls[0].1))?;
    let (last_role, last_name) = controls[controls.len() - 1];
    let last = full_rect(&built.app, last_role, Some(last_name))?;
    let fits = last.y + last.height - first.y <= pane.height;
    for (n, (role, name)) in controls.iter().enumerate() {
        let alone = full_rect(&built.app, *role, Some(name))?.height <= pane.height;
        let needed = fits || n < 2;
        if !alone || (needed && !fully_visible(&built.app, *role, Some(name))?) {
            return Err(format!("{name} is outside the visible scroll rect"));
        }
    }
    Ok(())
}

/// Scrolls the Profile pane until all of `shown` lie fully inside it. When they cannot all show
/// at once (a card taller than the window, as in Large), the first one is the card's title: the
/// pane ends where that shows, and the check asks for the controls one by one.
fn scroll_until(built: &mut Built, shown: &[(Role, &str)]) -> Result<(), String> {
    let point = schnellui::scene::Point {
        x: size::sidebar() + size::content() / 2.0,
        y: f32::from(u16::try_from(HEIGHT / 2).unwrap_or(0)),
    };
    for _ in 0..EXTENSIONS_SCROLL_STEPS {
        if shown
            .iter()
            .all(|(role, name)| fully_visible(&built.app, *role, Some(name)).unwrap_or(false))
        {
            return Ok(());
        }
        let before = pane_offset(&built.ui, &built.app);
        built.app.dispatch_wheel_at(point, EXTENSIONS_SCROLL_STEP);
        settle(&built.ui, &mut built.app);
        // The offset stopped moving: this is the bottom.
        if pane_offset(&built.ui, &built.app) == before {
            break;
        }
    }
    // At the bottom with something still cut off: the first control (the title) leads, so the
    // picture starts at the card and shows as much of it as the window holds.
    // The way back is in small steps. A card that just fits the pane shows whole only in a
    // narrow range of offsets, and a full notch can jump over it.
    if let Some((role, name)) = shown.first() {
        for _ in 0..EXTENSIONS_SCROLL_STEPS * EXTENSIONS_FINE {
            if fully_visible(&built.app, *role, Some(name)).unwrap_or(true) {
                break;
            }
            let before = pane_offset(&built.ui, &built.app);
            built.app.dispatch_wheel_at(
                point,
                -EXTENSIONS_SCROLL_STEP / f32::from(u8::try_from(EXTENSIONS_FINE).unwrap_or(1)),
            );
            settle(&built.ui, &mut built.app);
            if pane_offset(&built.ui, &built.app) == before {
                break;
            }
        }
    }
    Ok(())
}

/// Scrolls the settings page on from where `scroll_until` leaves it until the card titled
/// `title` starts where the first card of a page at its top does: whole, with its edge in
/// sight and nothing of the card above it. The cut of the pane then falls between two cards,
/// not through a title or a button. A page that ends first stops there.
fn scroll_card_to_top(built: &mut Built, title: &str) -> Result<(), String> {
    scroll_until(built, &[(Role::Label, title)])?;
    frame_label(
        built,
        title,
        crate::theme::space::m() + crate::theme::space::l(),
    )
}

/// Scrolls the settings page so the label `label` starts `inset` under the pane's top edge,
/// or as near to that as the page's ends allow. The wheel moves the page by its pixels, so a
/// few turns settle it exactly.
fn frame_label(built: &mut Built, label: &str, inset: f32) -> Result<(), String> {
    let point = schnellui::scene::Point {
        x: size::sidebar() + size::content() / 2.0,
        y: f32::from(u16::try_from(HEIGHT / 2).unwrap_or(0)),
    };
    let page = built.ui.t("settings.page");
    for _ in 0..FRAME_TURNS {
        let pane = full_rect(&built.app, Role::ScrollView, Some(&page))?;
        let top = full_rect(&built.app, Role::Label, Some(label))?;
        let off = top.y - pane.y - inset;
        if off.abs() < FRAME_SLACK {
            break;
        }
        let before = pane_offset(&built.ui, &built.app);
        built.app.dispatch_wheel_at(point, off);
        settle(&built.ui, &mut built.app);
        if pane_offset(&built.ui, &built.app) == before {
            break;
        }
    }
    Ok(())
}

/// Scrolls General so the Appearance card shows from its title to its last buttons.
fn frame_appearance(built: &mut Built) -> Result<(), String> {
    let title = built.ui.t("settings.appearance.title");
    scroll_card_to_top(built, &title)
}

/// The most turns `frame_label` takes.
const FRAME_TURNS: usize = 6;

/// How far off `frame_label` may leave a label: under a pixel.
const FRAME_SLACK: f32 = 0.5;

/// Scrolls the fields of the New room dialog to their end, so the founders and the switches of
/// the advanced options show. The wheel turns over the middle of the window, where the dialog is.
fn scroll_form_to_end(built: &mut Built) {
    let point = schnellui::scene::Point {
        x: f32::from(u16::try_from(WIDTH / 2).unwrap_or(0)),
        y: f32::from(u16::try_from(HEIGHT / 2).unwrap_or(0)),
    };
    let form = built.ui.t("create.room.form");
    let offset = |built: &Built| {
        built
            .app
            .find_widget(Role::ScrollView, Some(&form))
            .map(|id| built.app.scene().scroll_offset(id).y)
            .unwrap_or_default()
    };
    for _ in 0..FORM_SCROLL_STEPS {
        let before = offset(built);
        built.app.dispatch_wheel_at(point, EXTENSIONS_SCROLL_STEP);
        settle(&built.ui, &mut built.app);
        if offset(built) == before {
            break;
        }
    }
}

/// The most notches `scroll_form_to_end` turns.
const FORM_SCROLL_STEPS: usize = 40;

/// Scrolls the Profile pane all the way down, to the end of the Licenses card. The wheel
/// turns until the offset stops growing: the pane is bottomed out.
fn scroll_to_bottom(built: &mut Built) {
    let point = schnellui::scene::Point {
        x: size::sidebar() + size::content() / 2.0,
        y: f32::from(u16::try_from(HEIGHT / 2).unwrap_or(0)),
    };
    for _ in 0..BOTTOM_SCROLL_STEPS {
        let before = pane_offset(&built.ui, &built.app);
        built.app.dispatch_wheel_at(point, EXTENSIONS_SCROLL_STEP);
        settle(&built.ui, &mut built.app);
        if pane_offset(&built.ui, &built.app) == before {
            break;
        }
    }
}

/// The most notches `scroll_to_bottom` turns: the license list is the longest page.
const BOTTOM_SCROLL_STEPS: usize = 1_000;

/// How far one wheel notch moves the Profile.
const EXTENSIONS_SCROLL_STEP: f32 = 120.0;

/// The most notches `scroll_to_extensions` turns.
const EXTENSIONS_SCROLL_STEPS: usize = 40;

/// How many small steps make one notch on the way back up in `scroll_until`.
const EXTENSIONS_FINE: usize = 8;

/// The scroll offset of the Profile pane.
fn pane_offset(ui: &Ui, app: &App) -> (f32, f32) {
    app.find_widget(Role::ScrollView, Some(&ui.t("settings.page")))
        .map(|id| {
            let o = app.scene().scroll_offset(id);
            (o.x, o.y)
        })
        .unwrap_or_default()
}

/// The whole rect of the first widget with this role and name in the window, also where a
/// scroll area cuts it off.
fn full_rect(app: &App, role: Role, name: Option<&str>) -> Result<Rect, String> {
    let id = app
        .find_widget(role, name)
        .ok_or_else(|| format!("no {role:?} named {name:?}"))?;
    let layout = rect_of(app, role, name)?;
    let offset = app.scene().composited_offset(id);
    Ok(Rect {
        x: layout.x + offset.x,
        y: layout.y + offset.y,
        width: layout.width,
        height: layout.height,
    })
}

/// Whether the first widget with this role and name lies completely inside every
/// scroll viewport above it, so none of it is cut off.
fn fully_visible(app: &App, role: Role, name: Option<&str>) -> Result<bool, String> {
    let id = app
        .find_widget(role, name)
        .ok_or_else(|| format!("no {role:?} named {name:?}"))?;
    let scene = app.scene();
    let full = full_rect(app, role, name)?;
    let seen = scene.composited_rect(id);
    let eps = 0.5;
    Ok(!full.is_empty()
        && (seen.x - full.x).abs() < eps
        && (seen.y - full.y).abs() < eps
        && (seen.width - full.width).abs() < eps
        && (seen.height - full.height).abs() < eps)
}

/// The shell over `core`, then the lock comes down, like Ctrl+L or the idle timer.
fn locked(core: Core) -> Result<Built, String> {
    let (ui, mut app, sink) = fresh(core);
    ui.apply_event(Event::Locked);
    settle(&ui, &mut app);
    Ok(Built { ui, app, sink })
}

/// The lock screen shows and nothing of the account does: no room, space, user or sidebar
/// name is in the tree.
fn only_the_lock_screen(built: &Built, tree: &a11y::A11yTreeDump) -> Result<(), String> {
    need_text(tree, names::lock::TITLE)?;
    for name in [
        names::sidebar::DIRECT_MESSAGES,
        names::sidebar::EXPLORE,
        names::sidebar::ADD,
        names::sidebar::PROFILE,
    ] {
        if has_button(tree, name) {
            return Err(format!(
                "the sidebar button {name:?} shows on the lock screen"
            ));
        }
    }
    let secrets = built.ui.with_state(|s| {
        let mut out: Vec<String> = s.rooms.iter().map(|r| r.name.clone()).collect();
        out.extend(s.spaces.iter().map(|x| x.name.clone()));
        out.extend(s.accounts.iter().map(|a| a.id.as_str().to_owned()));
        out.extend(s.accounts.iter().filter_map(|a| a.display_name.clone()));
        out
    });
    for secret in secrets {
        if has_text(tree, &secret) {
            return Err(format!("{secret:?} shows on the lock screen"));
        }
    }
    Ok(())
}

fn check_identity(
    scenario: Scenario,
    tree: &a11y::A11yTreeDump,
    built: &Built,
) -> Result<(), String> {
    need_tabs(tree, SettingsTab::Account)?;
    need_text(tree, names::profile::IDENTITY)?;
    need(tree, "button", names::profile::UPLOAD_PICTURE)?;
    let remove = has_button(tree, names::profile::REMOVE_PICTURE);
    let sent = built.sink.commands();
    match scenario {
        Scenario::SettingsAccountIdentity => {
            if remove {
                return Err("no picture to remove".to_owned());
            }
            // The field holds the saved name: Save name waits for another one.
            need_disabled_as(tree, "button", names::profile::SAVE_NAME)?;
            if !sent.is_empty() {
                return Err(format!("nothing is sent at rest: {sent:?}"));
            }
        }
        Scenario::SettingsAccountIdentityAvatar => {
            if !remove {
                return Err("a picture can be removed".to_owned());
            }
        }
        Scenario::SettingsAccountIdentitySaving => {
            need_text(tree, names::profile::SAVING_NAME)?;
            need_text(tree, names::profile::SAVING_PICTURE)?;
            if !sent.contains(&Command::SetDisplayName(NEW_NAME.to_owned())) {
                return Err(format!("the typed name goes out: {sent:?}"));
            }
        }
        _ => {
            need_text(tree, "Profile changes are off")?;
            need_text(tree, "The picture \"me.png\" could not be read")?;
            if has_text(tree, names::profile::SAVING_NAME) {
                return Err("a refused name is not saving".to_owned());
            }
        }
    }
    Ok(())
}

/// Opens Settings over `core` and clicks `tab`.
fn open_settings(core: Core, tab: SettingsTab) -> Result<Built, String> {
    let (ui, mut app, sink) = fresh(core);
    click(&ui, &mut app, Role::Button, names::sidebar::PROFILE)?;
    if tab != SettingsTab::Account {
        click(&ui, &mut app, Role::Tab, tab.label())?;
    }
    Ok(Built { ui, app, sink })
}

/// Settings, General with the layout editor open on a copy of Light whose muted text is pale.
fn layout_editor_scenario(scenario: Scenario) -> Result<Built, String> {
    let (width, height) = scenario.size();
    let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
    app.resize(width as f32, height as f32);
    settle(&ui, &mut app);
    click(&ui, &mut app, Role::Button, names::sidebar::PROFILE)?;
    click(&ui, &mut app, Role::Tab, SettingsTab::General.label())?;
    click(&ui, &mut app, Role::Button, &ui.t("layout.customize"))?;
    ui.editor_set_color(
        "accent",
        crate::layouts::parse_hex("#0b7a75").unwrap_or_default(),
    );
    // A muted text color that is readable, but under the 4.5 to 1 that body text should have.
    // It is a warm brown, so nobody takes it for the grey that Light ships with: that one
    // has 6.4 to 1 on the muted surface. Its row is the selected one, with its warning under
    // it: the Accent row lies at the foot of the pane, under its fade, and its selection
    // read as greyed out there.
    ui.editor_set_color(
        "text_muted",
        crate::layouts::parse_hex("#8a5516").unwrap_or_default(),
    );
    ui.editor_select_color("text_muted");
    settle(&ui, &mut app);
    let mut built = Built { ui, app, sink };
    if scenario == Scenario::LayoutEditorNarrow {
        // The preview lies below the controls in a narrow window: scroll to it, so the picture
        // shows it and not only the controls above it.
        scroll_to_bottom(&mut built);
    }
    Ok(built)
}

/// The storage passphrase dialog in `mode`, over the pending sign-in.
fn passphrase_dialog(mode: PassphraseMode) -> Result<Built, String> {
    let mut built = sign_in_pending()?;
    built.ui.prompt_passphrase(
        PassphraseRequest {
            account: None,
            mode,
        },
        |_| {},
    );
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// The controls of the Storage card, in the order they show, named in the window's language.
fn storage_card_controls(ui: &Ui, has_passphrase: bool) -> Vec<(Role, String)> {
    let mut controls = vec![(Role::Label, ui.t("storage.card"))];
    if has_passphrase {
        controls.push((Role::PasswordInput, ui.t("storage.current")));
    }
    controls.push((Role::PasswordInput, ui.t("storage.new")));
    controls.push((Role::PasswordInput, ui.t("storage.confirm")));
    if has_passphrase {
        controls.push((Role::Button, ui.t("storage.change")));
        controls.push((Role::Button, ui.t("storage.remove")));
    } else {
        controls.push((Role::Button, ui.t("storage.set")));
    }
    controls
}

/// Settings, Lock, scrolled to the end where the Storage card is.
fn storage_card_scenario(has_passphrase: bool) -> Result<Built, String> {
    let mut built = open_settings(
        fixtures::signed_in_with_storage(has_passphrase),
        SettingsTab::Lock,
    )?;
    reveal_storage_card(&mut built, has_passphrase)?;
    Ok(built)
}

/// Scrolls until all of the Storage card shows, in the window's language: the card is the
/// last on the page.
fn reveal_storage_card(built: &mut Built, has_passphrase: bool) -> Result<(), String> {
    let controls = storage_card_controls(&built.ui, has_passphrase);
    let shown: Vec<(Role, &str)> = controls.iter().map(|(r, n)| (*r, n.as_str())).collect();
    scroll_until(built, &shown)?;
    scroll_to_bottom(built);
    Ok(())
}

/// The key file of the room key scenarios.
const KEY_FILE: &str = "/home/alice/Documents/gacast-room-keys.txt";
/// The passphrase the room key scenarios type: a strong one.
const KEY_PASSPHRASE: &str = "correct horse battery staple";

/// Settings, Security with the room key dialog of `scenario` open, its file picked and its
/// passphrase typed, then sent where the scenario needs it.
fn keys_scenario(scenario: Scenario) -> Result<Built, String> {
    let mut built = open_settings(fixtures::signed_in_with_sessions(), SettingsTab::Security)?;
    let export = matches!(
        scenario,
        Scenario::SettingsKeysExport
            | Scenario::SettingsKeysExportMismatch
            | Scenario::SettingsKeysExportRunning
    );
    click(
        &built.ui,
        &mut built.app,
        Role::Button,
        if export {
            names::keys::EXPORT
        } else {
            names::keys::IMPORT
        },
    )?;
    // The fake answer of the save or open dialog.
    built.ui.apply_event(Event::KeyFilePicked {
        direction: if export {
            gacast_core::KeyDirection::Export
        } else {
            gacast_core::KeyDirection::Import
        },
        picked: Ok(KEY_FILE.into()),
    });
    settle(&built.ui, &mut built.app);
    type_into(
        &built.ui,
        &mut built.app,
        names::keys::PASSPHRASE,
        KEY_PASSPHRASE,
    )?;
    if export {
        let confirm = if scenario == Scenario::SettingsKeysExportMismatch {
            "correct horse battery stapler"
        } else {
            KEY_PASSPHRASE
        };
        type_into(&built.ui, &mut built.app, names::keys::CONFIRM, confirm)?;
    }
    if !matches!(
        scenario,
        Scenario::SettingsKeysExport | Scenario::SettingsKeysImport
    ) {
        click(
            &built.ui,
            &mut built.app,
            Role::Button,
            if export {
                names::keys::SUBMIT_EXPORT
            } else {
                names::keys::SUBMIT_IMPORT
            },
        )?;
    }
    let op = PendingOp::ImportRoomKeys;
    match scenario {
        Scenario::SettingsKeysImportDone => {
            built.ui.apply_event(Event::RoomKeysImported {
                imported: 12,
                total: 14,
            });
            built.ui.apply_event(Event::OpFinished { op, error: None });
        }
        Scenario::SettingsKeysImportWrongPassphrase => {
            built.ui.apply_event(Event::OpFinished {
                op,
                error: Some(Message::new("keys.wrong_passphrase")),
            });
        }
        Scenario::SettingsKeysImportBadFile => {
            built.ui.apply_event(Event::OpFinished {
                op,
                error: Some(Message::new("keys.bad_file")),
            });
        }
        _ => {}
    }
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// The checks of the room key scenarios.
fn check_keys(scenario: Scenario, tree: &a11y::A11yTreeDump) -> Result<(), String> {
    let export = matches!(
        scenario,
        Scenario::SettingsKeysExport
            | Scenario::SettingsKeysExportMismatch
            | Scenario::SettingsKeysExportRunning
    );
    need_text(
        tree,
        if export {
            names::keys::EXPORT_TITLE
        } else {
            names::keys::IMPORT_TITLE
        },
    )?;
    need_text(tree, KEY_FILE)?;
    if scenario == Scenario::SettingsKeysImportDone {
        // Done alone once the keys are in: the form has done its job.
        need(tree, "button", names::keys::DONE)?;
        if find_by_role_name(tree, "button", Some(names::keys::SUBMIT_IMPORT)).is_some() {
            return Err("a finished import still offers Import".to_owned());
        }
        return need_text(tree, &names::keys::imported(12, 14));
    }
    need(
        tree,
        "button",
        if export {
            names::keys::CHOOSE_SAVE
        } else {
            names::keys::CHOOSE
        },
    )?;
    // While the keys go, the way out is Close: the export goes on without the dialog.
    if scenario == Scenario::SettingsKeysExportRunning {
        need(tree, "button", names::keys::CLOSE_RUNNING)?;
    } else {
        need(tree, "button", names::keys::CLOSE)?;
    }
    if scenario == Scenario::SettingsKeysExport {
        need_text(tree, "Strong passphrase.")?;
    } else if !export && has_text(tree, names::keys::CONFIRM) {
        return Err("an import asks for the passphrase once".to_owned());
    }
    match scenario {
        Scenario::SettingsKeysExportMismatch => need_text(tree, "The passphrases do not match."),
        Scenario::SettingsKeysExportRunning => need_text(tree, names::keys::EXPORTING),
        Scenario::SettingsKeysImportDone => need_text(tree, &names::keys::imported(12, 14)),
        Scenario::SettingsKeysImportWrongPassphrase => {
            need_text(tree, "The room keys could not be imported")?;
            need_text(tree, names::keys::WRONG_PASSPHRASE)
        }
        // The file's fault stands under the file, alone.
        Scenario::SettingsKeysImportBadFile => need_text(tree, names::keys::BAD_FILE),
        _ => {
            if has_text(tree, names::keys::EXPORTING) || has_text(tree, names::keys::IMPORTING) {
                return Err("nothing runs before Export or Import".to_owned());
            }
            Ok(())
        }
    }
}

/// The DM list with `flow` open, which arrives after the screen is up.
fn with_flow(flow: Verification) -> Result<Built, String> {
    let (ui, mut app, sink) = fresh(fixtures::signed_in_with_sessions());
    show_flow(&ui, &sink, flow);
    settle(&ui, &mut app);
    Ok(Built { ui, app, sink })
}

/// The emoji step of a flow with another session.
fn emoji_flow() -> Verification {
    fixtures::self_flow(
        true,
        VerificationPhase::Sas {
            emoji: fixtures::emoji(),
        },
    )
}

/// Brings `flow` to the screen the way it gets there: a request that waits in a notice stays
/// there, and anything later opens the panel, by Accept for a request that came in and by a
/// Verify button for one the user made. The clicks leave no command in the sink.
fn show_flow(ui: &Ui, sink: &RecordingSink, flow: Verification) {
    let waiting = flow.incoming && flow.phase == VerificationPhase::Requested;
    if flow.incoming && !waiting {
        ui.apply_event(Event::VerificationChanged(Some(Verification {
            phase: VerificationPhase::Requested,
            ..flow.clone()
        })));
        ui.dispatch(Command::AcceptVerification);
    } else if !waiting {
        ui.dispatch(Command::RequestSelfVerification);
    }
    ui.apply_event(Event::VerificationChanged(Some(flow)));
    sink.clear();
}

/// The DM list with our own code ready to show, which arrives after the screen is up.
fn qr_flow(pictures: fixtures::StillPictures) -> Result<Built, String> {
    let (ui, mut app, sink) = fresh_with(fixtures::signed_in_verifying(), pictures);
    show_flow(
        &ui,
        &sink,
        fixtures::self_flow(
            false,
            VerificationPhase::QrShown {
                payload: fixtures::verification_payload(),
            },
        ),
    );
    settle(&ui, &mut app);
    Ok(Built { ui, app, sink })
}

/// The checks of the people scenarios, apart from `check` to keep its frame small.
#[inline(never)]
fn check_people(
    scenario: Scenario,
    built: &Built,
    tree: &a11y::A11yTreeDump,
) -> Result<(), String> {
    match scenario {
        Scenario::UserPanel => {
            user_panel_basics(tree, &built.app)?;
            need_text(tree, "Verify them to trust their devices.")?;
            need(tree, "button", &names::people::verify("Bob"))?;
            need(tree, "button", &names::people::message("Bob"))?;
            // Ignore waits in the menu at the end of the Message line.
            need(tree, "button", &names::people::more("Bob"))?;
            need_text(tree, "Bob's laptop, Signed by its owner")?;
            need_text(tree, "BOBPHONE, Not signed by its owner")?;
            if has_button(tree, names::home::WITHDRAW) || has_button(tree, names::home::OK) {
                return Err("a plain unverified person has no violation actions".to_owned());
            }
            Ok(())
        }
        Scenario::UserPanelViolation => {
            user_panel_basics(tree, &built.app)?;
            need_text(
                tree,
                "You verified this person before their identity changed.",
            )?;
            need_text(tree, names::people::CHANGED_MARK)?;
            need(
                tree,
                "button",
                &names::home::withdraw(fixtures::user_id("bob").as_str()),
            )?;
            need(
                tree,
                "button",
                &names::home::verify_again(fixtures::user_id("bob").as_str()),
            )?;
            // The room carries the same warning as a banner, where the room shows beside the
            // panel.
            let (width, _) = Scenario::UserPanelViolation.size();
            if width as f32 >= crate::theme::room_beside() {
                need_text(tree, "Bob's identity changed")?;
            }
            if has_button(tree, &names::people::verify("Bob")) {
                return Err("Verify shows beside Verify again".to_owned());
            }
            Ok(())
        }
        Scenario::MemberListCompact => {
            let panel = rect_of(&built.app, Role::Group, Some(names::people::MEMBER_PANEL))?;
            let (width, _) = Scenario::MemberListCompact.size();
            // The room list steps aside, and the room keeps its width beside the panel.
            panel_shares(tree, width)?;
            if panel.x + panel.width > width as f32 + 0.5 {
                return Err(format!("the member list {panel:?} leaves the window"));
            }
            Ok(())
        }
        Scenario::MemberList => {
            let panel = rect_of(&built.app, Role::Group, Some(names::people::MEMBER_PANEL))?;
            need(tree, "button", names::people::CLOSE_MEMBERS)?;
            for name in ["Alice", "Bob", "Carol", "Dave", "Erin"] {
                need(tree, "button", name)?;
            }
            for local in ["alice", "bob", "carol", "dave", "erin"] {
                need_text(tree, fixtures::user_id(local).as_str())?;
            }
            // Carol is verified, Bob's identity changed, nobody else has a mark.
            need_text(
                tree,
                &format!(
                    "{}, {}",
                    fixtures::user_id("carol").as_str(),
                    names::people::VERIFIED_MARK
                ),
            )?;
            need_text(
                tree,
                &format!(
                    "{}, {}",
                    fixtures::user_id("bob").as_str(),
                    names::people::CHANGED_MARK
                ),
            )?;
            let (width, _) = Scenario::MemberList.size();
            if (width as f32) < size::dock_beside() {
                // Under a layout with larger sizes the room list steps aside for the panel.
                panel_shares(tree, width)?;
                if panel.x + panel.width > width as f32 + 0.5 {
                    return Err(format!("the member list {panel:?} leaves the window"));
                }
                return Ok(());
            }
            if panel.x + panel.width > width as f32 + 0.5
                || (panel.width - size::dock()).abs() > 0.5
            {
                return Err(format!(
                    "the member list {panel:?} does not fit at the right edge"
                ));
            }
            need(tree, "button", &names::people::members(5))?;
            Ok(())
        }
        Scenario::TimelineSenderMarks => {
            // Bob's identity changed: red words on his rows. Carol is verified. Alice has none.
            for (name, mark) in [
                ("Bob", names::people::CHANGED_MARK),
                ("Carol", names::people::VERIFIED_MARK),
            ] {
                need(tree, "button", &names::people::show(name))?;
                need_text(tree, mark)?;
            }
            need(tree, "button", &names::people::show("Alice"))?;
            let count = |mark: &str| marks(tree, mark);
            // Bob has three rows with a name: one in the evening, two in the morning. Each has
            // the red mark: in words once per person and day, as the icon on the later row of
            // the morning, so he has three. Carol has three rows with a
            // name and a verified mark on each: two in the evening with other people between
            // them, and in the morning her two messages follow each other and share one name.
            // Alice has no mark.
            if count(names::people::CHANGED_MARK) != 3 || count(names::people::VERIFIED_MARK) != 3 {
                return Err(format!(
                    "expected three red marks and three verified marks, found {} and {}",
                    count(names::people::CHANGED_MARK),
                    count(names::people::VERIFIED_MARK)
                ));
            }
            // No panel and no banner: the marks are all there is.
            if find_by_role_name(tree, "group", Some(names::people::USER_PANEL)).is_some() {
                return Err("a panel is open".to_owned());
            }
            Ok(())
        }
        _ => Err(format!("{} is not a people scenario", scenario.name())),
    }
}

/// How the room list and the room share a window `width` wide with an open side panel (see
/// `Ui::list_yields`): both stay from `size::dock_beside()`, the room alone stays from
/// `theme::room_beside()`, and under that the panel has the width beside the rail.
fn panel_shares(tree: &a11y::A11yTreeDump, width: u32) -> Result<(), String> {
    let width = width as f32;
    let list = has_button(tree, "general");
    let room =
        find_by_role_name(tree, "multiline_text_input", Some(names::composer::INPUT)).is_some();
    let (want_list, want_room) = (
        width >= size::dock_beside(),
        width >= crate::theme::room_beside(),
    );
    if list != want_list || room != want_room {
        return Err(format!(
            "at {width} px the room list shows: {list} (expected {want_list}), the room: \
             {room} (expected {want_room})"
        ));
    }
    Ok(())
}

/// The user panel is a labelled group at the right edge of the open room, with the person's
/// name and id, the Devices section and a Close button. Returns its rect.
fn user_panel_basics(tree: &a11y::A11yTreeDump, app: &App) -> Result<Rect, String> {
    no_dialog(tree)?;
    let panel = rect_of(app, Role::Group, Some(names::people::USER_PANEL))?;
    need(tree, "button", names::people::CLOSE_USER)?;
    need_text(tree, fixtures::user_id("bob").as_str())?;
    need_text(tree, names::people::DEVICES)?;
    let (width, _) = Scenario::UserPanel.size();
    if (width as f32) < size::dock_beside() {
        // Under a layout with larger sizes the room list steps aside for the panel.
        panel_shares(tree, width)?;
        if panel.x + panel.width > width as f32 + 0.5 {
            return Err(format!("the panel {panel:?} leaves the window"));
        }
        return Ok(panel);
    }
    need_text(tree, "Did the new Synapse image come up")?;
    if panel.x + panel.width > width as f32 + 0.5 || (panel.width - size::dock()).abs() > 0.5 {
        return Err(format!(
            "the panel {panel:?} does not fit at the right edge"
        ));
    }
    Ok(panel)
}

/// The read state scenarios, in a function of their own so the large `build` match keeps a
/// small stack frame.
#[inline(never)]
fn build_read_state(scenario: Scenario) -> Result<Built, String> {
    match scenario {
        Scenario::RoomReadReceipts => {
            let mut items = fixtures::conversation();
            let reader = |local: &str, name: &str| gacast_core::ReadReceipt {
                user: fixtures::user_id(local),
                name: Some(name.to_owned()),
            };
            let n = items.len();
            // Two readers on the last message, so its badges show as one overlapping stack.
            items[n - 1].read_by = vec![reader("bob", "Bob"), reader("erin", "Erin")];
            // Carol wrote that one: her own receipt on it says nothing and does not show.
            items[n - 2].read_by = vec![reader("dave", "Dave"), reader("carol", "Carol")];
            open_help(items)
        }
        Scenario::RoomUnreadMarker => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            click(&ui, &mut app, Role::Button, "Rust Lang")?;
            click(&ui, &mut app, Role::Button, "help")?;
            // The user read up to the last message of the evening before.
            let items = fixtures::conversation();
            let marker = items
                .iter()
                .rfind(|i| i.id.as_str().starts_with("fixture-evening-"))
                .and_then(|i| i.event_id.clone());
            ui.apply_event(Event::FullyRead {
                room: fixtures::room_id("help"),
                event: marker,
            });
            // The header the core sends for the room, as the other pictures of it have it:
            // without it the member count was missing and the header's icons stood apart.
            ui.apply_event(Event::RoomHeaderChanged {
                room: fixtures::room_id("help"),
                header: gacast_core::RoomHeader {
                    name: "help".to_owned(),
                    topic: None,
                    encrypted: true,
                    members: 5,
                },
            });
            ui.apply_event(Event::TimelineChanged {
                room: fixtures::room_id("help"),
                diff: ListDiff::Reset(items),
            });
            settle(&ui, &mut app);
            Ok(Built { ui, app, sink })
        }
        Scenario::RoomListMarkedUnread => {
            let mut core = fixtures::signed_in_with_spaces();
            let rooms: Vec<_> = fixtures::rooms()
                .into_iter()
                .map(|r| gacast_core::RoomSummary {
                    marked_unread: r.name == "general",
                    alias: None,
                    can_notify_room: false,
                    can_pin: false,
                    can_redact: false,
                    is_call: false,
                    ..r
                })
                .collect();
            core.apply(Event::RoomsChanged(ListDiff::Reset(rooms)));
            let (ui, mut app, sink) = fresh(core);
            click(&ui, &mut app, Role::Button, "Rust Lang")?;
            let id = find(&app, Role::Button, "async-wg")?;
            app.dispatch_action(&ActionRequest {
                action: Action::ShowContextMenu,
                target_tree: TreeId::ROOT,
                target_node: to_access_id(id),
                data: None,
            });
            settle(&ui, &mut app);
            Ok(Built { ui, app, sink })
        }
        Scenario::SettingsReceiptsOff => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            ui.apply_event(Event::SendReadReceipts(false));
            click(&ui, &mut app, Role::Button, names::sidebar::PROFILE)?;
            let mut built = Built { ui, app, sink };
            scroll_until(
                &mut built,
                &[(Role::Switch, names::profile::SEND_READ_RECEIPTS)],
            )?;
            let title = built.ui.t("settings.privacy");
            scroll_card_to_top(&mut built, &title)?;
            Ok(built)
        }
        _ => Err(format!("{} is no read state scenario", scenario.name())),
    }
}

/// Settings, General scrolled to the Notifications card, with all its switches on or all off.
#[inline(never)]
fn build_notifications(scenario: Scenario) -> Result<Built, String> {
    let mut built = open_settings(
        fixtures::signed_in_with_spaces(),
        SettingsTab::Notifications,
    )?;
    if scenario == Scenario::SettingsOsNotificationsOff {
        built.ui.apply_event(Event::NotificationSettingsLoaded(
            gacast_core::NotifySettings {
                enabled: false,
                show_content: false,
                calls: false,
            },
        ));
        // The page reads the switches when it is built: open it again.
        click(
            &built.ui,
            &mut built.app,
            Role::Tab,
            SettingsTab::Licenses.label(),
        )?;
        click(
            &built.ui,
            &mut built.app,
            Role::Tab,
            SettingsTab::Notifications.label(),
        )?;
    }
    scroll_until(
        &mut built,
        &[
            (Role::Switch, names::settings::NOTIFICATIONS),
            (Role::Switch, names::settings::NOTIFICATION_CONTENT),
            (Role::Switch, names::settings::CALL_NOTIFICATIONS),
        ],
    )?;
    Ok(built)
}

/// The switches of the Notifications card show what the scenario set.
fn check_notifications(scenario: Scenario, tree: &a11y::A11yTreeDump) -> Result<(), String> {
    let on = scenario == Scenario::SettingsOsNotifications;
    for name in [
        names::settings::NOTIFICATIONS,
        names::settings::NOTIFICATION_CONTENT,
        names::settings::CALL_NOTIFICATIONS,
    ] {
        let switch = find_by_role_name(tree, "switch", Some(name))
            .ok_or_else(|| format!("no {name} switch"))?;
        if switch.state.iter().any(|s| s == "checked") != on {
            return Err(format!(
                "{name} does not show {}",
                if on { "on" } else { "off" }
            ));
        }
    }
    Ok(())
}

/// The room tag and room upgrade scenarios.
#[inline(never)]
fn build_tags_tombstone(scenario: Scenario) -> Result<Built, String> {
    let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
    click(&ui, &mut app, Role::Button, "Rust Lang")?;
    match scenario {
        Scenario::RoomListTagged => {
            for (room, tag) in [
                ("async", gacast_core::RoomTag::Favourite),
                ("general", gacast_core::RoomTag::LowPriority),
            ] {
                ui.apply_event(Event::RoomTagChanged {
                    room: fixtures::room_id(room),
                    tag: Some(tag),
                });
            }
            settle(&ui, &mut app);
            // The menu of the last row, low priority at the list's foot, so it opens under
            // the list and leaves the favourite's group in view.
            let id = find(&app, Role::Button, "general")?;
            app.dispatch_action(&ActionRequest {
                action: Action::ShowContextMenu,
                target_tree: TreeId::ROOT,
                target_node: to_access_id(id),
                data: None,
            });
        }
        Scenario::RoomTombstone => {
            click(&ui, &mut app, Role::Button, "general")?;
            ui.apply_event(Event::TimelineChanged {
                room: fixtures::room_id("general"),
                diff: ListDiff::Reset(fixtures::conversation()),
            });
            ui.apply_event(Event::ReplacementChanged {
                room: fixtures::room_id("general"),
                replacement: gacast_core::Replacement {
                    successor: Some(fixtures::room_id("general-v2")),
                    predecessor: None,
                    via: vec!["example.org".into()],
                },
            });
        }
        Scenario::RoomPredecessor => {
            click(&ui, &mut app, Role::Button, "help")?;
            ui.apply_event(Event::TimelineChanged {
                room: fixtures::room_id("help"),
                diff: ListDiff::Reset(fixtures::conversation()),
            });
            ui.apply_event(Event::ReplacementChanged {
                room: fixtures::room_id("help"),
                replacement: gacast_core::Replacement {
                    successor: None,
                    predecessor: Some(fixtures::room_id("general")),
                    via: Vec::new(),
                },
            });
        }
        _ => return Err(format!("{} is no tag or upgrade scenario", scenario.name())),
    }
    settle(&ui, &mut app);
    Ok(Built { ui, app, sink })
}

/// The checks of the room tag and room upgrade scenarios.
#[inline(never)]
fn check_tags_tombstone(scenario: Scenario, tree: &a11y::A11yTreeDump) -> Result<(), String> {
    match scenario {
        Scenario::RoomListTagged => {
            // The rows in the order they show, read from the tree.
            fn rows<'a>(node: &'a a11y::A11yNodeDump, out: &mut Vec<&'a str>) {
                if let Some(name) = node.name.as_deref()
                    && ["general", "help", "async-wg"].contains(&name)
                    && !out.contains(&name)
                {
                    out.push(name);
                }
                for child in &node.children {
                    rows(child, out);
                }
            }
            let mut order = Vec::new();
            if let Some(root) = tree.root.as_ref() {
                rows(root, &mut order);
            }
            if order != ["async-wg", "help", "general"] {
                return Err(format!("the rows show in the order {order:?}"));
            }
            // The mark beside the time is a glyph; the row's value says the tag in words.
            for (room, words) in [("async-wg", "Favourite"), ("general", "Low priority")] {
                let value = flat(tree)
                    .iter()
                    .find(|n| n.role == "button" && n.name.as_deref() == Some(room))
                    .and_then(|n| n.value.clone())
                    .unwrap_or_default();
                if !value.starts_with(words) {
                    return Err(format!("the value of {room} is {value:?}, not {words}"));
                }
            }
            // The menu is the one of general, the low priority row: its tag is checked, as
            // its notification mode is.
            need_named(tree, names::rooms::FAVOURITE)?;
            let checked = |name: &str| {
                flat(tree).iter().any(|n| {
                    n.name.as_deref() == Some(name)
                        && n.state.iter().any(|s| s == "selected" || s == "checked")
                })
            };
            if !checked(names::rooms::LOW_PRIORITY) || checked(names::rooms::FAVOURITE) {
                return Err("the menu does not check Low priority alone".to_owned());
            }
            Ok(())
        }
        Scenario::RoomTombstone => {
            need_named(tree, names::tombstone::REPLACED)?;
            need_named(tree, names::tombstone::JOIN)?;
            need_text(tree, names::tombstone::COMPOSER)?;
            Ok(())
        }
        Scenario::RoomPredecessor => {
            need_named(tree, names::tombstone::OPEN_OLD)?;
            need_text(tree, "This room continues \"general\"")?;
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The push rule scenarios: the muted room's row and menu, the Notifications page.
fn build_push_rules(scenario: Scenario) -> Result<Built, String> {
    if scenario == Scenario::RoomListMuted {
        let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
        click(&ui, &mut app, Role::Button, "Rust Lang")?;
        // The last row, so its menu opens under the list and every row stays in view.
        ui.apply_event(Event::RoomNotificationModeChanged {
            room: fixtures::room_id("async"),
            mode: Some(gacast_core::NotificationMode::Mute),
        });
        settle(&ui, &mut app);
        let id = find(&app, Role::Button, "async-wg")?;
        app.dispatch_action(&ActionRequest {
            action: Action::ShowContextMenu,
            target_tree: TreeId::ROOT,
            target_node: to_access_id(id),
            data: None,
        });
        settle(&ui, &mut app);
        return Ok(Built { ui, app, sink });
    }
    let mut built = open_settings(
        fixtures::signed_in_with_spaces(),
        SettingsTab::Notifications,
    )?;
    if scenario == Scenario::SettingsNotifications {
        built
            .ui
            .apply_event(Event::PushRulesChanged(gacast_core::PushRules {
                dm_default: gacast_core::NotificationMode::AllMessages,
                group_default: gacast_core::NotificationMode::MentionsAndKeywords,
                keywords: vec!["release".into(), "deploy".into()],
                room_mention: false,
            }));
    }
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// The checks of the push rule scenarios.
#[inline(never)]
fn check_push_rules(scenario: Scenario, tree: &a11y::A11yTreeDump) -> Result<(), String> {
    match scenario {
        Scenario::RoomListMuted => {
            need_named(tree, names::rooms::MUTE)?;
            need_named(tree, names::rooms::NOTIFY_DEFAULT)?;
            need_named(tree, names::rooms::NOTIFY_MENTIONS)?;
            need_text(tree, names::rooms::MUTED)
        }
        Scenario::SettingsNotifications => {
            need_named(tree, names::notifications::DM)?;
            need_named(tree, names::notifications::GROUP)?;
            need_named(tree, names::notifications::ROOM_MENTION)?;
            need_named(tree, names::notifications::ADD_KEYWORD)?;
            need_named(tree, "Remove keyword release")?;
            need_named(tree, "Remove keyword deploy")
        }
        Scenario::SettingsNotificationsLoading => {
            need_text(tree, "Reading the rules from your homeserver…")
        }
        _ => Ok(()),
    }
}

/// The link of the link preview scenarios, and what its page says.
const PREVIEW_URL: &str = "https://blog.rust-lang.org/2026/10/30/Rust-1.95.0/";
const PREVIEW_TITLE: &str = "Announcing Rust 1.95.0";
const PREVIEW_ABOUT: &str = "The Rust team is happy to announce a new version of Rust.";

/// The unencrypted general room of Rust Lang with link previews on and a message with a
/// link, its preview loaded with or without a picture.
fn build_link_preview(image: bool) -> Result<Built, String> {
    let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
    ui.apply_event(Event::LinkPreviewsLoaded(true));
    click(&ui, &mut app, Role::Button, "Rust Lang")?;
    click(&ui, &mut app, Role::Button, "general")?;
    let mut items = fixtures::conversation();
    items.push(fixtures::message(
        "bob",
        "Bob",
        &format!("The release notes are up: {PREVIEW_URL}"),
        70,
    ));
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("general"),
        diff: ListDiff::Reset(items),
    });
    // The row asked for its preview; the next frame sends the request.
    settle(&ui, &mut app);
    ui.apply_event(Event::PreviewLoaded {
        url: PREVIEW_URL.to_owned(),
        result: Ok(gacast_core::LinkPreview {
            title: Some(PREVIEW_TITLE.to_owned()),
            description: Some(PREVIEW_ABOUT.to_owned()),
            image: image.then(fixtures::picture_pixels),
        }),
    });
    settle(&ui, &mut app);
    Ok(Built { ui, app, sink })
}

/// The checks of the read state scenarios.
#[inline(never)]
fn check_read_state(scenario: Scenario, tree: &a11y::A11yTreeDump) -> Result<(), String> {
    match scenario {
        Scenario::RoomReadReceipts => {
            need_named(tree, &names::message::read_by("Bob, Erin"))?;
            need_named(tree, &names::message::read_by("Dave"))?;
            Ok(())
        }
        Scenario::RoomUnreadMarker => {
            need_text(tree, names::composer::UNREAD)?;
            Ok(())
        }
        Scenario::RoomListMarkedUnread => {
            let general =
                find_by_role_name(tree, "button", Some("general")).ok_or("no row for general")?;
            if !general
                .value
                .as_deref()
                .is_some_and(|v| v.starts_with(names::rooms::MARKED_UNREAD))
            {
                return Err(format!("general reads {:?}", general.value));
            }
            need_named(tree, names::rooms::MARK_UNREAD)?;
            Ok(())
        }
        Scenario::SettingsReceiptsOff => {
            let switch =
                find_by_role_name(tree, "switch", Some(names::profile::SEND_READ_RECEIPTS))
                    .ok_or("no Send read receipts switch")?;
            if switch.state.iter().any(|s| s == "checked") {
                return Err("Send read receipts shows on".to_owned());
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Fails unless some node is named exactly `name`.
fn need_named(tree: &a11y::A11yTreeDump, name: &str) -> Result<(), String> {
    if marks(tree, name) == 0 {
        return Err(format!("nothing is named {name:?}"));
    }
    Ok(())
}

/// How many nodes are named exactly `mark`.
fn marks(tree: &a11y::A11yTreeDump, mark: &str) -> usize {
    fn walk(node: &a11y::A11yNodeDump, mark: &str) -> usize {
        usize::from(node.name.as_deref() == Some(mark))
            + node.children.iter().map(|c| walk(c, mark)).sum::<usize>()
    }
    tree.root.as_ref().map_or(0, |r| walk(r, mark))
}

/// The call with Search open: the panel ends inside the window, and every tile stays in the
/// call's column, clear of the room list, of the chat and of the panel. Beside the chat at
/// 2400 the tiles were sized for a column without the panel, ran over the list and the chat,
/// and pushed the panel past the window's edge.
fn check_call_search(scenario: Scenario, built: &Built) -> Result<(), String> {
    let window = scenario.size().0 as f32;
    let panel = rect_of(&built.app, Role::Group, Some("Search"))?;
    if panel.x + panel.width > window + 1.0 {
        return Err(format!(
            "the search panel {panel:?} runs past the window's edge"
        ));
    }
    let composer = rect_of(
        &built.app,
        Role::MultilineTextInput,
        Some(names::composer::INPUT),
    )?;
    if composer.x + composer.width > panel.x + 1.0 {
        return Err(format!(
            "the composer {composer:?} runs under the panel {panel:?}"
        ));
    }
    let beside = scenario == Scenario::CallSearch;
    let layout = built.ui.room_layout();
    let wanted = if beside {
        crate::ui::RoomLayout::Beside
    } else {
        crate::ui::RoomLayout::Stacked
    };
    if layout != wanted {
        return Err(format!("the call lays out {layout:?}, not {wanted:?}"));
    }
    let pane_start = panel.x - built.ui.main_pane_width();
    for name in ["Bob", "Carol"] {
        let tile = rect_of(&built.app, Role::Button, Some(&video::focus(name)))?;
        if tile.x < pane_start - 1.0 {
            return Err(format!(
                "{name}'s tile {tile:?} starts left of the pane at {pane_start}"
            ));
        }
        let end = if beside { composer.x } else { panel.x };
        if tile.x + tile.width > end + 1.0 {
            return Err(format!("{name}'s tile {tile:?} runs past {end}"));
        }
        if !beside && tile.y + tile.height > composer.y {
            return Err(format!(
                "{name}'s tile {tile:?} runs over the composer {composer:?}"
            ));
        }
    }
    Ok(())
}

/// The layout rect of the first visible widget with this role and name.
fn rect_of(app: &App, role: Role, name: Option<&str>) -> Result<Rect, String> {
    let id = app
        .find_widget(role, name)
        .ok_or_else(|| format!("no {role:?} named {name:?}"))?;
    app.scene()
        .layout(id)
        .map(|l| l.rect)
        .ok_or_else(|| format!("{role:?} {name:?} has no layout"))
}

/// The layout rect of the status text that holds `value`: a badge of the rail.
fn status_rect(app: &App, value: &str) -> Result<Rect, String> {
    let id = app
        .scene()
        .preorder()
        .find(|id| {
            app.scene().a11y(*id).is_some_and(|a| {
                a.role == Role::Status.as_u16() && a.value.as_deref() == Some(value)
            })
        })
        .ok_or_else(|| format!("no status with the value {value:?}"))?;
    app.scene()
        .layout(id)
        .map(|l| l.rect)
        .ok_or_else(|| format!("the status {value:?} has no layout"))
}

/// Whether the button `lower` stands right under `upper`, as wide and at the same left edge:
/// the stacked buttons of a sign-in step.
fn stacked_under(app: &App, upper: &str, lower: &str) -> Result<(), String> {
    let (a, b) = (
        rect_of(app, Role::Button, Some(upper))?,
        rect_of(app, Role::Button, Some(lower))?,
    );
    if (a.x - b.x).abs() > 1.0 || (a.width - b.width).abs() > 1.0 || b.y < a.y + a.height {
        return Err(format!(
            "{lower} is not stacked under {upper}: {a:?} and {b:?}"
        ));
    }
    Ok(())
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

fn flat(tree: &a11y::A11yTreeDump) -> Vec<&a11y::A11yNodeDump> {
    fn walk<'a>(node: &'a a11y::A11yNodeDump, out: &mut Vec<&'a a11y::A11yNodeDump>) {
        out.push(node);
        for c in &node.children {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    if let Some(root) = tree.root.as_ref() {
        walk(root, &mut out);
    }
    out
}

/// Every button and checkbox at or under `node`.
fn collect_buttons<'a>(node: &'a a11y::A11yNodeDump, out: &mut Vec<&'a a11y::A11yNodeDump>) {
    if node.role == "button" || node.role == "checkbox" {
        out.push(node);
    }
    for c in &node.children {
        collect_buttons(c, out);
    }
}

fn has_text(tree: &a11y::A11yTreeDump, needle: &str) -> bool {
    fn walk(node: &a11y::A11yNodeDump, needle: &str) -> bool {
        let hit = |s: &Option<String>| s.as_deref().is_some_and(|s| s.contains(needle));
        hit(&node.name) || hit(&node.value) || node.children.iter().any(|c| walk(c, needle))
    }
    tree.root.as_ref().is_some_and(|r| walk(r, needle))
}

/// Whether a node of `role` is named `name`.
fn has(tree: &a11y::A11yTreeDump, role: &str, name: &str) -> bool {
    find_by_role_name(tree, role, Some(name)).is_some()
}

fn need(tree: &a11y::A11yTreeDump, role: &str, name: &str) -> Result<(), String> {
    find_by_role_name(tree, role, Some(name))
        .map(|_| ())
        .ok_or_else(|| format!("missing {role} named {name:?}"))
}

/// A radio named `name`, checked or not.
fn need_radio(tree: &a11y::A11yTreeDump, name: &str, checked: bool) -> Result<(), String> {
    let nodes = flat(tree);
    let node = nodes
        .iter()
        .find(|n| n.role == "radio" && n.name.as_deref() == Some(name))
        .ok_or_else(|| format!("missing radio named {name:?}"))?;
    if node.state.iter().any(|s| s == "checked") != checked {
        return Err(format!("radio {name:?} should be checked: {checked}"));
    }
    Ok(())
}

/// Whether the node of `role` named `name` carries `state` ("focused", "checked").
fn has_state(tree: &a11y::A11yTreeDump, role: &str, name: &str, state: &str) -> bool {
    flat(tree).iter().any(|n| {
        n.role == role && n.name.as_deref() == Some(name) && n.state.iter().any(|s| s == state)
    })
}

/// A tab named `name`, selected or not.
fn need_tab(tree: &a11y::A11yTreeDump, name: &str, selected: bool) -> Result<(), String> {
    let nodes = flat(tree);
    let node = nodes
        .iter()
        .find(|n| n.role == "tab" && n.name.as_deref() == Some(name))
        .ok_or_else(|| format!("missing tab named {name:?}"))?;
    if node.state.iter().any(|s| s == "selected") != selected {
        return Err(format!("tab {name:?} should be selected: {selected}"));
    }
    Ok(())
}

/// No node of `role` is named `name`.
fn no_node(tree: &a11y::A11yTreeDump, role: &str, name: &str) -> Result<(), String> {
    match find_by_role_name(tree, role, Some(name)) {
        Some(_) => Err(format!("unexpected {role} named {name:?}")),
        None => Ok(()),
    }
}

/// The home page is the main pane: its title, both sections and the account buttons.
fn need_home_page(tree: &a11y::A11yTreeDump) -> Result<(), String> {
    need_text(tree, names::home::NOTIFICATIONS)?;
    need_text(tree, names::home::ACCOUNTS)?;
    for name in [
        names::home::ADD_ACCOUNT,
        names::home::SETTINGS,
        names::home::SIGN_OUT,
    ] {
        need(tree, "button", name)?;
    }
    Ok(())
}

/// The docked panel shows the emoji of a flow: the question, the seven emoji each with a
/// picture, and the two answers. No dialog covers the window.
fn emoji_panel(tree: &a11y::A11yTreeDump) -> Result<(), String> {
    no_dialog(tree)?;
    let panel = find_by_role_name(tree, "group", Some(names::trust::PANEL))
        .ok_or("no verification panel")?;
    need_text(tree, names::trust::QUESTION)?;
    need(tree, "button", names::trust::MATCH)?;
    need(tree, "button", names::trust::MISMATCH)?;
    need(tree, "button", names::trust::CANCEL_FLOW)?;
    fn count(n: &a11y::A11yNodeDump, role: &str) -> usize {
        usize::from(n.role == role) + n.children.iter().map(|c| count(c, role)).sum::<usize>()
    }
    let shown = count(panel, "list_item");
    if shown != 7 {
        return Err(format!("expected seven emoji, found {shown}"));
    }
    // Every cell draws its picture, the emoji itself, over its name.
    for (symbol, name) in fixtures::emoji() {
        need_text(tree, &symbol)?;
        need_text(tree, &name)?;
    }
    Ok(())
}

/// No dialog is open: nothing covers the window.
fn no_dialog(tree: &a11y::A11yTreeDump) -> Result<(), String> {
    match flat(tree).iter().find(|n| n.role == "dialog") {
        Some(d) => Err(format!("a dialog covers the window: {:?}", d.name)),
        None => Ok(()),
    }
}

/// Whether the tree has a node of `role` named `name`.
fn has_role_named(tree: &a11y::A11yTreeDump, role: &str, name: &str) -> bool {
    flat(tree)
        .into_iter()
        .any(|n| n.role == role && n.name.as_deref() == Some(name))
}

fn has_button(tree: &a11y::A11yTreeDump, name: &str) -> bool {
    find_by_role_name(tree, "button", Some(name)).is_some()
}

/// Settings shows `selected`: the tab list holds the tabs in order with only that one selected,
/// and the page has its title.
fn need_tabs(tree: &a11y::A11yTreeDump, selected: SettingsTab) -> Result<(), String> {
    need(tree, "tab_list", names::settings::TABS)?;
    // The way out of Settings is on every page.
    need(tree, "button", names::settings::CLOSE)?;
    let nodes = flat(tree);
    // The narrow list repeats nothing: the wide one is not in the tree.
    let tabs: Vec<_> = nodes.iter().filter(|n| n.role == "tab").collect();
    let labels: Vec<&str> = tabs.iter().filter_map(|n| n.name.as_deref()).collect();
    let expected: Vec<&str> = SettingsTab::ALL.iter().map(|t| t.label()).collect();
    if labels != expected {
        return Err(format!("the tabs are {labels:?}, expected {expected:?}"));
    }
    for (tab, node) in SettingsTab::ALL.iter().zip(&tabs) {
        let on = node.state.iter().any(|s| s == "selected");
        if on != (*tab == selected) {
            return Err(format!(
                "tab {:?} is selected: {on}, but {:?} should be",
                tab.label(),
                selected.label()
            ));
        }
    }
    need_text(tree, selected.title())
}

fn need_text(tree: &a11y::A11yTreeDump, needle: &str) -> Result<(), String> {
    if has_text(tree, needle) {
        Ok(())
    } else {
        Err(format!("no node mentions {needle:?}"))
    }
}

/// An image named `name` that draws pixels.
fn need_picture(app: &App, name: &str) -> Result<(), String> {
    let id = find(app, Role::Image, name)?;
    let drawn = app.scene().paint(id).is_some_and(|paint| {
        paint
            .primitives
            .iter()
            .any(|p| matches!(p, schnellui::scene::Primitive::ImageQuad { .. }))
    });
    if drawn {
        Ok(())
    } else {
        Err(format!("the image {name:?} draws no pixels"))
    }
}

/// An image named `name`, with no value and no payload in any node.
fn need_named_image(tree: &a11y::A11yTreeDump, name: &str) -> Result<(), String> {
    let nodes = flat(tree);
    let image = nodes
        .iter()
        .find(|n| n.role == "image" && n.name.as_deref() == Some(name))
        .ok_or_else(|| format!("missing image named {name:?}"))?;
    if image.value.is_some() {
        return Err("the code must not expose a value".to_owned());
    }
    if has_text(tree, "MATRIX") {
        return Err("a node mentions the payload".to_owned());
    }
    Ok(())
}

/// The QR image is named, and nothing in the tree carries its payload.
fn need_qr_image(tree: &a11y::A11yTreeDump) -> Result<(), String> {
    let nodes = flat(tree);
    let image = nodes
        .iter()
        .find(|n| n.role == "image" && n.name.as_deref() == Some(names::login::QR_CODE))
        .ok_or_else(|| format!("missing image named {:?}", names::login::QR_CODE))?;
    if image.value.is_some() {
        return Err("the QR image must not expose a value".to_owned());
    }
    for secret in ["MATRIX", "rendezvous"] {
        if has_text(tree, secret) {
            return Err(format!("a node mentions the payload ({secret:?})"));
        }
    }
    Ok(())
}

/// What the log viewer shows in its scenarios: a few minutes of a call that went wrong.
fn log_fixture() -> gacast_core::LogLines {
    use gacast_core::{LogEntry, LogLevel};
    let line = |at: &str, level: LogLevel, target: &str, text: &str| LogEntry {
        stamp: format!("2026-12-11T20:{at}Z"),
        level,
        target: target.to_owned(),
        text: text.to_owned(),
    };
    gacast_core::LogLines {
        head: "gacast 0.1.0 os=linux arch=x86_64 from=2026-12-11T19:21:00.000Z \
               to=2026-12-11T20:21:00.000Z sealed=yes"
            .to_owned(),
        cut: false,
        lines: vec![
            line(
                "14:05.120",
                LogLevel::Info,
                "gacast",
                "gacast 0.1.0 on linux x86_64",
            ),
            line(
                "14:05.141",
                LogLevel::Warn,
                "gacast",
                "memory hardening incomplete",
            ),
            line(
                "14:06.032",
                LogLevel::Info,
                "gacast_app::denoise",
                "noise suppression runs on the GPU",
            ),
            line(
                "14:25.772",
                LogLevel::Info,
                "gacast_app::calls",
                "joining the call of !help:example.org",
            ),
            line(
                "14:26.076",
                LogLevel::Debug,
                "gacast_matrix::rtc",
                "asked for the call server",
            ),
            line(
                "14:26.561",
                LogLevel::Info,
                "gacast_app::calls",
                "connected to LiveKit as @alice:example.org:ALICE",
            ),
            line(
                "14:26.613",
                LogLevel::Error,
                "matrix_sdk::http_client",
                "Error while sending request: 403 Sending delayed events is disabled",
            ),
            line(
                "14:26.642",
                LogLevel::Warn,
                "gacast_rtc::session",
                "E2EE state for @bob:example.org:BOB: MissingKey",
            ),
            line(
                "14:27.315",
                LogLevel::Info,
                "gacast_app::calls",
                "listening on the call server https://rtc.example.org too",
            ),
            line(
                "14:44.244",
                LogLevel::Warn,
                "matrix_sdk_crypto::machine",
                "Received an unexpected encrypted to-device event",
            ),
            line(
                "14:46.232",
                LogLevel::Debug,
                "gacast_app::calls",
                "the mix has 2 voices",
            ),
            line(
                "15:02.010",
                LogLevel::Error,
                "gacast::panic",
                "panic on thread main at crates/gacast-app/src/calls.rs:812:9: the call left twice",
            ),
        ],
    }
}

/// Settings, Logs with the log viewer open, in the state `scenario` names.
fn logs_scenario(scenario: Scenario) -> Result<Built, String> {
    let mut built = open_settings(fixtures::signed_in_with_spaces(), SettingsTab::Logs)?;
    click(&built.ui, &mut built.app, Role::Button, names::logs::SHOW)?;
    if scenario != Scenario::SettingsLogsLoading {
        built.ui.apply_event(Event::LogsLoaded(Ok(log_fixture())));
        settle(&built.ui, &mut built.app);
    }
    match scenario {
        Scenario::SettingsLogsFiltered => {
            built.ui.set_log_level(gacast_core::LogLevel::Warn);
            settle(&built.ui, &mut built.app);
            type_into(&built.ui, &mut built.app, names::logs::FILTER, "e2ee")?;
        }
        Scenario::SettingsLogsNoMatch => {
            type_into(
                &built.ui,
                &mut built.app,
                names::logs::FILTER,
                "nothing like this",
            )?;
        }
        _ => {}
    }
    settle(&built.ui, &mut built.app);
    Ok(built)
}

fn check_logs(scenario: Scenario, tree: &a11y::A11yTreeDump, built: &Built) -> Result<(), String> {
    need_text(tree, names::logs::TITLE)?;
    need(tree, "text_input", names::logs::FILTER)?;
    need(tree, "button", names::logs::COPY)?;
    let commands = built.sink.commands();
    if !commands
        .iter()
        .any(|c| *c == Command::LoadLogs { minutes: 60 })
    {
        return Err(format!(
            "Show logs did not ask for the last hour: {commands:?}"
        ));
    }
    match scenario {
        Scenario::SettingsLogs => {
            need_text(tree, "12 of 12 lines.")?;
            need_text(tree, "connected to LiveKit as @alice:example.org:ALICE")?;
            need_text(tree, "ERROR gacast::panic: panic on thread main")?;
            need_text(tree, "DEBUG gacast_matrix::rtc")
        }
        Scenario::SettingsLogsFiltered => {
            need_text(tree, "1 of 12 lines.")?;
            need_text(tree, "MissingKey")?;
            if has_text(tree, "connected to LiveKit") {
                return Err("an info line shows under Warnings and errors".to_owned());
            }
            Ok(())
        }
        Scenario::SettingsLogsLoading => need_text(tree, names::logs::LOADING),
        _ => {
            need_text(tree, names::logs::NO_MATCH)?;
            need(tree, "button", names::logs::CLEAR)
        }
    }
}

/// Settings: the tabs in order with `selected` on, General first, and the page's title.
fn check_tabs(
    tree: &a11y::A11yTreeDump,
    built: &Built,
    selected: SettingsTab,
) -> Result<(), String> {
    let ui = &built.ui;
    let tabs: Vec<_> = SettingsTab::ALL.iter().map(|t| ui.tab_label(*t)).collect();
    let shown: Vec<String> = flat(tree)
        .iter()
        .filter(|n| n.role == "tab")
        .filter_map(|n| n.name.clone())
        .collect();
    if shown != tabs {
        return Err(format!("the tabs are {shown:?}, expected {tabs:?}"));
    }
    if SettingsTab::ALL[0] != SettingsTab::General {
        return Err("General is not the first tab".to_owned());
    }
    need(tree, "tab_list", &ui.t("settings.tabs"))?;
    need_text(tree, &ui.tab_label(selected))?;
    Ok(())
}

/// Settings, General: the Language card with a radio for the system, English and Deutsch,
/// the one of the language in use checked.
fn check_general(tree: &a11y::A11yTreeDump, built: &Built) -> Result<(), String> {
    check_tabs(tree, built, SettingsTab::General)?;
    let ui = &built.ui;
    let nodes = flat(tree);
    need_text(tree, &ui.t("settings.language.about"))?;
    // The log has a tab of its own now.
    if nodes
        .iter()
        .any(|n| n.role == "button" && n.name.as_deref() == Some(&*ui.t("settings.logs.copy")))
    {
        return Err("the Logs card is still on General".to_owned());
    }
    let system = i18n::resolve(Language::System, None);
    let system_name = i18n::messages(Language::En)
        .get(&format!("language.{}", system.language()))
        .cloned()
        .unwrap_or_default();
    let names = [
        ui.f("language.system", &[("language", &system_name)]),
        ui.t("language.en"),
        ui.t("language.de"),
    ];
    let in_use = if ui.language() == Language::De { 2 } else { 1 };
    for (at, name) in names.iter().enumerate() {
        let node = nodes
            .iter()
            .find(|n| n.role == "radio" && n.name.as_deref() == Some(name))
            .ok_or_else(|| format!("missing radio named {name:?}"))?;
        let checked = node.state.iter().any(|s| s == "checked");
        if checked != (at == in_use) {
            return Err(format!("radio {name:?} is checked: {checked}"));
        }
    }
    need(tree, "group", &ui.t("settings.language.title"))?;
    Ok(())
}

/// A radio per set of colors and per size, the ones in use checked. The colors and the size
/// are two choices: Large in Dark is Large checked and Dark checked.
fn need_layout_radios(tree: &a11y::A11yTreeDump, ui: &Ui) -> Result<(), String> {
    let chosen = ui.layout_choice();
    for id in LayoutId::iter().filter(|id| id.is_colors()) {
        let name = crate::views::layout_name(ui, id);
        need_radio(tree, &name, chosen == crate::LayoutChoice::Builtin(id))?;
    }
    if matches!(chosen, crate::LayoutChoice::Builtin(_)) {
        for size in crate::theme::SizeId::iter() {
            let name = crate::views::size_name(ui, size);
            need_radio(tree, &name, ui.size() == size)?;
        }
    }
    Ok(())
}

/// The Appearance card of General: one radio per layout, the one in use checked, and the
/// window running under that layout's colors.
fn check_appearance(tree: &a11y::A11yTreeDump, built: &Built) -> Result<(), String> {
    check_tabs(tree, built, SettingsTab::General)?;
    let ui = &built.ui;
    let nodes = flat(tree);
    need_text(tree, &ui.t("settings.appearance.about"))?;
    need_layout_radios(tree, ui)?;
    for id in LayoutId::iter().filter(|id| id.is_colors()) {
        let name = crate::views::layout_name(ui, id);
        let node = nodes
            .iter()
            .find(|n| n.role == "radio" && n.name.as_deref() == Some(name.as_str()))
            .ok_or_else(|| format!("missing radio named {name:?}"))?;
        let checked = node.state.iter().any(|s| s == "checked");
        if checked != (ui.layout_choice() == crate::LayoutChoice::Builtin(id)) {
            return Err(format!("radio {name:?} is checked: {checked}"));
        }
    }
    // The colours and the sizes are a group each.
    need(tree, "group", &ui.t("appearance.group.colors"))?;
    need(tree, "group", &ui.t("appearance.group.size"))?;
    let colors = ui.layout().theme(false);
    if built.app.active_theme() != colors {
        return Err("the window does not run under the colors of the layout".to_owned());
    }
    Ok(())
}

/// The Edit layout page: its controls, the warning under the pale text, the preview, and for
/// the narrow window the preview below the controls.
fn check_layout_editor(
    scenario: Scenario,
    tree: &a11y::A11yTreeDump,
    built: &Built,
) -> Result<(), String> {
    let ui = &built.ui;
    check_tabs(tree, built, SettingsTab::General)?;
    need(tree, "label", &ui.t("layout.editor.title"))?;
    for name in [
        ui.t("settings.nav.back"),
        ui.tab_label(SettingsTab::General),
        ui.t("layout.undo"),
        ui.t("layout.redo"),
        ui.f(
            "layout.reset",
            &[("source", &ui.t("appearance.layout.light"))],
        ),
        ui.t("layout.cancel"),
        ui.t("layout.save"),
    ] {
        need(tree, "button", &name)?;
    }
    find_by_role_name(tree, "textinput", Some(&ui.t("layout.name")))
        .or_else(|| find_by_role_name(tree, "text_input", Some(&ui.t("layout.name"))))
        .ok_or("no name field")?;
    need(tree, "slider", &ui.t("layout.scale"))?;
    need(tree, "label", &ui.t("layout.preview.title"))?;
    // The pale muted text draws the warning, in the language of the window.
    let pair = crate::layouts::worst_of(&ui.preview_layout(), "text_muted").ok_or("no contrast")?;
    let line = ui.f(
        "layout.contrast",
        &[
            ("ratio", &ui.decimal(pair.ratio)),
            ("ground", &ui.t(&format!("layout.ground.{}", pair.ground))),
        ],
    );
    need_text(tree, &ui.f("layout.contrast_warn", &[("line", &line)]))?;
    // The preview draws real views: a room of the fixtures and the dialog's own button.
    need(tree, "button", &ui.t("layout.preview.confirm"))?;
    // Save stands in the bar under the page, so the controls are measured by their first
    // field.
    need(tree, "button", &ui.t("layout.save"))?;
    let save = rect_of(&built.app, Role::TextInput, Some(&ui.t("layout.name")))?;
    let pane = rect_of(
        &built.app,
        Role::Button,
        Some(&ui.t("layout.preview.confirm")),
    )?;
    match scenario {
        Scenario::LayoutEditorNarrow => {
            if pane.y < save.y {
                return Err("the preview is not below the controls".to_owned());
            }
            // And it shows: the picture is of the preview, not of the controls above it. The
            // preview is taller than a narrow window, so its last part, the dialog's button,
            // is what must be in the picture.
            if !fully_visible(
                &built.app,
                Role::Button,
                Some(&ui.t("layout.preview.confirm")),
            )? {
                return Err("the preview is scrolled out of the picture".to_owned());
            }
        }
        _ => {
            if pane.x < save.x + save.width {
                return Err("the preview is not beside the controls".to_owned());
            }
        }
    }
    Ok(())
}

/// A refused layout file: one reason in words, and no new layout in the list.
fn check_layout_import_error(tree: &a11y::A11yTreeDump, built: &Built) -> Result<(), String> {
    check_tabs(tree, built, SettingsTab::General)?;
    let ui = &built.ui;
    need_text(tree, &ui.f("layout.error.version", &[("version", &2u64)]))?;
    need(tree, "button", &ui.t("layout.import_button"))?;
    // The way out of the refusal stands beside it.
    need(tree, "button", &ui.t("layout.error.check_updates"))?;
    if !ui.custom_layouts().is_empty() {
        return Err("a refused file made a layout".to_owned());
    }
    Ok(())
}

/// Settings, Changelog: the card, the current app version, its sections and items, and no
/// raw "Unreleased" heading.
fn check_changelog(tree: &a11y::A11yTreeDump, built: &Built) -> Result<(), String> {
    check_tabs(tree, built, SettingsTab::Changelog)?;
    let ui = &built.ui;
    need_text(tree, &ui.t("changelog.about"))?;
    need(tree, "label", &ui.t("changelog.card"))?;
    let shown: std::collections::HashSet<&str> = flat(tree)
        .iter()
        .filter_map(|n| n.name.as_deref())
        .collect();
    if shown
        .iter()
        .any(|name| name.eq_ignore_ascii_case("unreleased"))
    {
        return Err("Changelog still shows an Unreleased heading".to_owned());
    }
    let current = ui.f("changelog.version", &[("version", &changelog::APP_VERSION)]);
    need(tree, "label", &current)?;
    for release in changelog::releases() {
        let heading = ui.f("changelog.version", &[("version", &release.version)]);
        need(tree, "label", &heading)?;
        for section in &release.sections {
            if let Some(key) = section.kind.catalog_key() {
                need(tree, "label", &ui.t(key))?;
            }
            for item in &section.items {
                if !shown.contains(item.as_str()) {
                    return Err(format!("changelog item {item:?} is missing"));
                }
            }
        }
    }
    Ok(())
}

/// Settings, Licenses: gacast, the toolchain and the denoise model with their licenses, then
/// every library of the inventory under the license of its group.
fn check_licenses(tree: &a11y::A11yTreeDump, built: &Built) -> Result<(), String> {
    check_tabs(tree, built, SettingsTab::Licenses)?;
    let ui = &built.ui;
    need_text(tree, &ui.t("licenses.about"))?;
    need(tree, "label", &ui.t("licenses.card"))?;
    for name in [
        ui.t("licenses.app"),
        ui.t("licenses.rust"),
        ui.t("licenses.model"),
    ] {
        need(tree, "label", &name)?;
    }
    need_text(tree, &ui.t("licenses.model_source"))?;
    need(tree, "label", &ui.t("licenses.libraries"))?;
    need_text(
        tree,
        &ui.f(
            "licenses.total",
            &[("count", &(licenses::libraries().len() as u64))],
        ),
    )?;
    let shown: std::collections::HashSet<&str> = flat(tree)
        .iter()
        .filter_map(|n| n.name.as_deref())
        .collect();
    need(tree, "text_input", &ui.t("licenses.filter"))?;
    for group in licenses::groups() {
        if !shown.contains(group.license.as_str()) {
            return Err(format!("the license {:?} names no group", group.license));
        }
    }
    // A group shows its libraries only while it is open: all of them or none.
    let open = built.ui.licenses_key().open;
    for (index, group) in licenses::groups().iter().enumerate() {
        for library in &group.members {
            let name = library.member_name();
            if shown.contains(name.as_str()) != open.contains(&index) {
                return Err(format!(
                    "the library {name:?} of group {index} shows: {}",
                    !open.contains(&index)
                ));
            }
        }
    }
    Ok(())
}

/// Every control of the English screen is there in the other language, and no other: the same
/// number of nodes of each interactive role. A text that is missing or built twice, a view that
/// shows one language's extra line, or a control that only one language's layout draws all show
/// as a difference. This is what makes every scenario check something in German.
fn check_same_controls_as_english(
    scenario: Scenario,
    built: &Built,
    tree: &a11y::A11yTreeDump,
) -> Result<(), String> {
    // The English screen is built under the same layout: a layout changes how many timeline rows
    // fit, and with them how many controls the window holds.
    let layout = match built.ui.layout_choice() {
        crate::LayoutChoice::Builtin(layout) => Some(layout),
        crate::LayoutChoice::Custom(_) => None,
    };
    let mut english = build_with(scenario, Language::En, layout)?;
    english.ui.sync(&mut english.app);
    english.app.frame();
    let english_tree = a11y::dump_tree(english.app.scene());
    let count = |tree: &a11y::A11yTreeDump| {
        let mut roles: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for node in flat(tree) {
            if INTERACTIVE_ROLES.contains(&node.role.as_str()) {
                *roles.entry(node.role.clone()).or_default() += 1;
            }
        }
        roles
    };
    let (here, there) = (count(tree), count(&english_tree));
    if here != there {
        return Err(format!(
            "the controls differ from the English screen: {here:?} here, {there:?} in English"
        ));
    }
    // The names of the buttons, tabs and radios, short ones too: a name the English screen has
    // and that is an English catalog text must be a German catalog text as well. Otherwise it is
    // a message nobody translated.
    let names = |tree: &a11y::A11yTreeDump| -> std::collections::BTreeSet<String> {
        flat(tree)
            .into_iter()
            .filter(|n| ["button", "tab", "radio"].contains(&n.role.as_str()))
            .filter_map(|n| n.name.clone())
            .collect()
    };
    let (english_texts, german_texts) =
        (i18n::messages(Language::En), i18n::messages(Language::De));
    for name in names(tree).intersection(&names(&english_tree)) {
        let in_english = english_texts.values().any(|t| t == name);
        let in_german = german_texts.values().any(|t| t == name);
        if in_english && !in_german {
            return Err(format!(
                "the control {name:?} has the English text in the German screen"
            ));
        }
    }
    Ok(())
}

/// The roles that a user presses, types into or picks from.
const INTERACTIVE_ROLES: &[&str] = &[
    "button",
    "tab",
    "radio",
    "switch",
    "text_input",
    "password_input",
    "text_area",
    "dropdown",
    "checkbox",
    "link",
];

/// The assertions of a screen in a language other than English: the same screens, named by the
/// message files. The scenarios whose words the shell, sign-in and settings views own check
/// those words. Every screen shows no message id: a missing text reads as its id.
fn check_in(scenario: Scenario, built: &Built) -> Result<(), String> {
    let tree = a11y::dump_tree(built.app.scene());
    let ui = &built.ui;
    let nodes = flat(&tree);
    let ids = i18n::messages(Language::En);
    for node in &nodes {
        for text in [node.name.as_deref(), node.value.as_deref()]
            .into_iter()
            .flatten()
        {
            if ids.contains_key(text) {
                return Err(format!(
                    "the message id {text:?} shows, its text is missing"
                ));
            }
        }
    }
    // A text the English file has and the German file words differently must not show in
    // English: that is a message nobody translated, or text built outside the catalog.
    let german = i18n::messages(Language::De);
    let english_only: Vec<(&String, &String)> = ids
        .iter()
        .filter(|(id, en)| {
            en.chars().count() > 8
                && !en.contains('{')
                && german.get(*id).is_some_and(|de| de != *en)
        })
        .collect();
    if ui.language() == Language::De {
        for node in &nodes {
            for text in [node.name.as_deref(), node.value.as_deref()]
                .into_iter()
                .flatten()
            {
                if let Some((id, _)) = english_only.iter().find(|(_, en)| en.as_str() == text) {
                    return Err(format!(
                        "the English text of {id} shows in German: {text:?}"
                    ));
                }
            }
        }
    }
    check_same_controls_as_english(scenario, built, &tree)?;
    match scenario {
        Scenario::Login => {
            need(&tree, "text_input", &ui.t("login.homeserver"))?;
            // Nothing is typed yet, so there is nothing to continue with.
            need_disabled(&tree, &ui.t("login.continue"))?;
            need_text(&tree, &ui.t("login.title"))?;
            need_text(&tree, &ui.t("login.subtitle"))
        }
        Scenario::HomeNotifications => {
            need_text(&tree, &ui.t("home.notifications"))?;
            need_text(&tree, &ui.t("home.accounts"))?;
            for id in ["home.add_account", "home.settings", "home.sign_out"] {
                need(&tree, "button", &ui.t(id))?;
            }
            let bob = "@bob:synapse.test";
            for name in [
                ui.t("notice.verify.accept_name"),
                ui.t("notice.verify.decline_name"),
                ui.f("home.accept_invite_named", &[("room", &"rust-newcomers")]),
                ui.f("home.decline_invite", &[("room", &"rust-newcomers")]),
                ui.f("home.withdraw_named", &[("user", &bob)]),
                ui.f("home.verify_again_named", &[("user", &bob)]),
                ui.t("home.verify_session"),
                ui.t("home.set_up_recovery"),
            ] {
                need(&tree, "button", &name)?;
            }
            if has_text(&tree, &ui.t("home.nothing_new")) {
                return Err("Nothing new shows beside the notices".to_owned());
            }
            Ok(())
        }
        Scenario::SettingsSecurityStorage | Scenario::SettingsSecurityStorageNone => {
            let has_passphrase = scenario == Scenario::SettingsSecurityStorage;
            need(&tree, "tab_list", &ui.t("settings.tabs"))?;
            for (role, name) in storage_card_controls(ui, has_passphrase) {
                if !fully_visible(&built.app, role, Some(&name))? {
                    return Err(format!("{name} is outside the visible scroll rect"));
                }
            }
            need_text(
                &tree,
                &ui.t(if has_passphrase {
                    "storage.protected"
                } else {
                    "storage.unprotected"
                }),
            )
        }
        Scenario::SettingsGeneral => check_general(&tree, built),
        Scenario::SettingsUpdates | Scenario::SettingsUpdatesUnsupported => {
            check_tabs(&tree, built, SettingsTab::General)?;
            check_update_card(scenario, &tree, ui)
        }
        Scenario::NoticeUpdateAvailable
        | Scenario::NoticeUpdateByHand
        | Scenario::NoticeUpdateInstalled => check_update_notice(scenario, &tree, ui),
        Scenario::SettingsAppearance => check_appearance(&tree, built),
        Scenario::LayoutEditor | Scenario::LayoutEditorNarrow => {
            check_layout_editor(scenario, &tree, built)
        }
        Scenario::LayoutImportError => check_layout_import_error(&tree, built),
        Scenario::SettingsChangelog => check_changelog(&tree, built),
        Scenario::SettingsLicenses => check_licenses(&tree, built),
        Scenario::SettingsLicensesEnd => check_licenses(&tree, built),
        Scenario::SetupLanguage
        | Scenario::SetupAppearance
        | Scenario::SetupSignIn
        | Scenario::SetupDone
        | Scenario::SetupNarrow => check_setup(scenario, &tree, built),
        _ => Ok(()),
    }
}

/// A wizard step: the indicator and title, the step's content, and the buttons that fit the
/// step, all fully inside the window.
fn check_setup(scenario: Scenario, tree: &a11y::A11yTreeDump, built: &Built) -> Result<(), String> {
    use gacast_core::SetupStep;
    let ui = &built.ui;
    let step = match scenario {
        Scenario::SetupLanguage => SetupStep::Language,
        Scenario::SetupAppearance | Scenario::SetupNarrow => SetupStep::Appearance,
        Scenario::SetupSignIn => SetupStep::SignIn,
        _ => SetupStep::Done,
    };
    need_text(
        tree,
        &ui.f(
            "setup.indicator",
            &[("n", &step.number()), ("total", &SetupStep::COUNT)],
        ),
    )?;
    need_text(tree, &ui.t(&format!("setup.step.{}", step.code())))?;
    // Back moves on from every step but the first, and the buttons never leave the window.
    let back = ui.t("setup.back");
    if has_button(tree, &back) == (step == SetupStep::Language) {
        return Err(format!("Back is wrong on step {}", step.number()));
    }
    {
        let role = Role::Button;
        // The sign-in page has its own buttons: the wizard's Next is left out there.
        let mut names = match step {
            SetupStep::Done => vec![ui.t("setup.finish")],
            SetupStep::SignIn => vec![ui.t("setup.sign_in_later")],
            _ => vec![ui.t("setup.next")],
        };
        if step != SetupStep::Language {
            names.push(back.clone());
        }
        for name in &names {
            need(tree, "button", name)?;
            if !fully_visible(&built.app, role, Some(name))? {
                return Err(format!("{name:?} is cut off"));
            }
        }
    }
    match step {
        SetupStep::Language => {
            need_text(tree, &ui.t("setup.language.about"))?;
            let chosen = ui.language();
            for (language, name) in crate::views::language_choices(ui) {
                need_radio(tree, &name, language == chosen)?;
            }
        }
        SetupStep::Appearance => {
            need_text(tree, &ui.t("setup.appearance.about"))?;
            need_layout_radios(tree, ui)?;
            // A preview in every card, and nothing in one reaches the keyboard.
            let previews = flat(tree)
                .iter()
                .filter(|n| n.name.as_deref() == Some(&ui.t("layout.preview.dialog_title")))
                .count();
            if previews < LayoutId::iter().count() {
                return Err(format!("only {previews} previews"));
            }
            previews_inside_cards(ui, built)?;
        }
        SetupStep::SignIn => {
            need_text(tree, &ui.t("setup.sign_in.about"))?;
            if has_button(tree, &ui.t("setup.next")) {
                return Err("the wizard's Next shows beside the sign-in page".to_owned());
            }
            assert_enabled(tree, "button", Some(&ui.t("setup.sign_in_later")))?;
            need(tree, "text_input", &ui.t("login.username"))?;
            need(tree, "button", &ui.t("login.sign_in"))?;
        }
        SetupStep::Done => {
            need_text(tree, &ui.t("setup.done.about"))?;
            let name = fixtures::account().display_name.unwrap_or_default();
            need_text(tree, &name)?;
            let chosen = crate::views::language_choices(ui)
                .into_iter()
                .find_map(|(language, name)| (language == ui.language()).then_some(name))
                .unwrap_or_default();
            need_text(tree, &ui.t("setup.done.language"))?;
            need_text(tree, &chosen)?;
        }
    }
    Ok(())
}

/// The text of every preview ends inside its own card, so no preview spills out of its card,
/// also under the tallest layout. The cards sit two to a row in a wide window and further down
/// than the window shows, so this reads the layout and does not need them in view.
fn previews_inside_cards(ui: &Ui, built: &Built) -> Result<(), String> {
    let texts = [
        ui.t("layout.preview.dialog_title"),
        ui.t("layout.preview.note"),
        ui.t("layout.preview.confirm"),
    ];
    let scene = built.app.scene();
    let parent = |id| scene.node(id).and_then(|n| n.parent);
    // Everything a radio sits in. The nearest of these around a preview text is that text's
    // card: the first node that holds both the card's radio and its preview.
    let mut around_radio = std::collections::HashSet::new();
    let mut cards = 0;
    for id in scene.preorder() {
        if scene
            .a11y(id)
            .is_some_and(|a| a.role == Role::Radio.as_u16())
        {
            cards += 1;
            let mut up = parent(id);
            while let Some(ancestor) = up {
                around_radio.insert(ancestor);
                up = parent(ancestor);
            }
        }
    }
    let mut checked = std::collections::HashSet::new();
    for id in scene.preorder() {
        let Some(a11y) = scene.a11y(id) else { continue };
        let named = a11y.name.as_deref().or(a11y.value.as_deref());
        if !named.is_some_and(|n| texts.iter().any(|t| t == n)) {
            continue;
        }
        let Some(text) = scene.layout(id).map(|l| l.rect) else {
            continue;
        };
        let mut up = parent(id);
        while let Some(ancestor) = up {
            if around_radio.contains(&ancestor) {
                let Some(card) = scene.layout(ancestor).map(|l| l.rect) else {
                    break;
                };
                if text.y + text.height > card.y + card.height
                    || text.x + text.width > card.x + card.width
                {
                    return Err(format!(
                        "a preview text {text:?} spills out of its card {card:?}"
                    ));
                }
                checked.insert(ancestor);
                break;
            }
            up = parent(ancestor);
        }
    }
    if checked.len() < cards {
        return Err(format!(
            "{} of {cards} cards have a preview inside them",
            checked.len()
        ));
    }
    Ok(())
}

fn need_disabled(tree: &a11y::A11yTreeDump, name: &str) -> Result<(), String> {
    match assert_enabled(tree, "button", Some(name)) {
        Err(message) if message.contains("is disabled") => Ok(()),
        Err(message) => Err(message),
        Ok(()) => Err(format!("button {name:?} should be disabled")),
    }
}

/// The scenario's assertions, read from the a11y tree. They read the English names, so a screen
/// in another language gets the checks of `check_in`.
pub fn check(scenario: Scenario, built: &Built) -> Result<(), String> {
    // A screen that follows an English system is in English too.
    if built.ui.locale() != i18n::resolve(Language::En, None) {
        return check_in(scenario, built);
    }
    let tree = a11y::dump_tree(built.app.scene());
    let sidebar = [
        names::sidebar::DIRECT_MESSAGES,
        names::sidebar::EXPLORE,
        names::sidebar::ADD,
        names::sidebar::PROFILE,
    ];
    if let Some(r) = check_leave_invite(scenario, &tree) {
        return r;
    }
    match scenario {
        Scenario::Login => {
            need(&tree, "text_input", names::login::HOMESERVER)?;
            // Nothing is typed yet, so there is nothing to continue with.
            need_disabled(&tree, names::login::CONTINUE)?;
            if has_button(&tree, names::login::SIGN_IN)
                || find_by_role_name(&tree, "text_input", Some(names::login::USERNAME)).is_some()
            {
                return Err("the password form belongs to step 2".to_owned());
            }
            if !built.sink.commands().is_empty() {
                return Err("nothing should be sent yet".to_owned());
            }
            Ok(())
        }
        Scenario::LoginServer => {
            need_disabled(&tree, names::login::CONTINUE)?;
            need_text(&tree, names::login::CHECKING)?;
            // Cancel is offered while the server is checked.
            need(&tree, "button", names::login::CANCEL)?;
            match built.sink.commands().as_slice() {
                [Command::DiscoverServer { server }] if server == SERVER => Ok(()),
                other => Err(format!("expected one DiscoverServer, got {other:?}")),
            }
        }
        Scenario::LoginMethodsOauth => {
            need(&tree, "button", names::login::CONTINUE_BROWSER)?;
            for name in [
                names::login::CREATE_ACCOUNT,
                names::login::DEVICE_GRANT,
                names::login::CHANGE_SERVER,
            ] {
                need(&tree, "button", name)?;
                assert_enabled(&tree, "button", Some(name))?;
            }
            if has_button(&tree, names::login::SIGN_IN)
                || find_by_role_name(&tree, "text_input", Some(names::login::USERNAME)).is_some()
            {
                return Err("the password form must not show next to OAuth".to_owned());
            }
            Ok(())
        }
        Scenario::LoginMethodsSso => {
            for name in [
                names::login::continue_with("Dex"),
                names::login::continue_with("GitHub"),
            ] {
                need(&tree, "button", &name)?;
            }
            need(&tree, "text_input", names::login::USERNAME)?;
            need(&tree, "password_input", names::login::PASSWORD)?;
            need(&tree, "button", names::login::SIGN_IN)?;
            need(&tree, "button", names::login::CHANGE_SERVER)?;
            // The word between the providers' buttons and the password form.
            need_text(&tree, &built.ui.t("login.or"))?;
            if has_button(&tree, names::login::DEVICE_GRANT) {
                return Err("the device grant is not offered here".to_owned());
            }
            Ok(())
        }
        Scenario::LoginBrowserWait => {
            need_text(&tree, names::login::BROWSER_TITLE)?;
            need_text(&tree, "authorize?client_id=gacast")?;
            need(&tree, "button", names::login::OPEN_AGAIN)?;
            need(&tree, "button", &built.ui.t("copy.link"))?;
            need(&tree, "button", names::login::CANCEL)?;
            match built.sink.commands().as_slice() {
                [
                    Command::DiscoverServer { .. },
                    Command::LoginOAuth {
                        register: false, ..
                    },
                ] => Ok(()),
                other => Err(format!(
                    "expected DiscoverServer, LoginOAuth, got {other:?}"
                )),
            }
        }
        Scenario::LoginDeviceGrant => {
            need_text(&tree, names::login::DEVICE_TITLE)?;
            need_text(&tree, "WDJB-MJHT")?;
            // The code is one group named for what it is, with the whole code as its value.
            need(&tree, "group", names::login::SIGN_IN_CODE)?;
            need_text(&tree, "account.synapse.test/link")?;
            need_text(&tree, "The code expires in 9 minutes.")?;
            need(&tree, "button", &built.ui.t("copy.link"))?;
            need(&tree, "button", &built.ui.t("copy.code"))?;
            need(&tree, "button", names::login::CANCEL)?;
            match built.sink.commands().last() {
                Some(Command::LoginDeviceGrant { .. }) => Ok(()),
                other => Err(format!("expected LoginDeviceGrant last, got {other:?}")),
            }
        }
        Scenario::LoginQr => {
            need_text(&tree, names::login::SCAN_HINT)?;
            need_qr_image(&tree)?;
            need(&tree, "button", names::login::CANCEL)?;
            if find_by_role_name(&tree, "text_input", Some(names::login::CHECK_CODE)).is_some() {
                return Err("the check code is asked for after the scan".to_owned());
            }
            match built.sink.commands().last() {
                Some(Command::LoginQr { server, .. }) if server == SERVER => Ok(()),
                other => Err(format!("expected LoginQr last, got {other:?}")),
            }
        }
        Scenario::LoginQrCheckCode => {
            need(&tree, "text_input", names::login::CHECK_CODE)?;
            assert_enabled(&tree, "button", Some(names::login::CONTINUE))?;
            need(&tree, "button", names::login::CANCEL)?;
            stacked_under(&built.app, names::login::CONTINUE, names::login::CANCEL)?;
            need_text(&tree, "47")?;
            if find_by_role_name(&tree, "image", Some(names::login::QR_CODE)).is_some() {
                return Err("the code is gone once it was scanned".to_owned());
            }
            Ok(())
        }
        Scenario::LinkDeviceQr => {
            need(&tree, "heading", names::link::TITLE)
                .or_else(|_| need_text(&tree, names::link::TITLE))?;
            need_text(&tree, names::link::SCAN_HINT)?;
            need_qr_image(&tree)?;
            need(&tree, "button", names::link::CANCEL)?;
            if has_button(&tree, names::link::TITLE) {
                return Err("the start button is replaced by the code".to_owned());
            }
            match built.sink.commands().last() {
                Some(Command::LinkDevice { .. }) => Ok(()),
                other => Err(format!("expected LinkDevice last, got {other:?}")),
            }
        }
        Scenario::LinkDeviceCheckCode => {
            need(&tree, "text_input", names::login::CHECK_CODE)?;
            assert_enabled(&tree, "button", Some(names::login::CONTINUE))?;
            need(&tree, "button", names::link::CANCEL)?;
            stacked_under(&built.app, names::login::CONTINUE, names::link::CANCEL)?;
            need_text(&tree, "47")?;
            Ok(())
        }
        Scenario::LoginPending => {
            need_disabled(&tree, names::login::SIGN_IN)?;
            // A password sign-in cannot be stopped, so the buttons that would leave it are
            // not shown greyed out while it runs: they come back with the answer.
            for gone in [names::login::CREATE_ACCOUNT, names::login::CHANGE_SERVER] {
                if has(&tree, "button", gone) {
                    return Err(format!("{gone} shows while the sign-in runs"));
                }
            }
            need_text(&tree, names::login::CONTACTING)?;
            match built.sink.commands().as_slice() {
                [
                    Command::DiscoverServer { .. },
                    Command::Login { username, .. },
                ] if username == "alice" => {}
                other => return Err(format!("expected Discover and Login, got {other:?}")),
            }
            if !built
                .ui
                .with_state(|s| s.pending.contains(&PendingOp::Login))
            {
                return Err("core should list Login as pending".to_owned());
            }
            Ok(())
        }
        Scenario::LoginError => {
            let said = "Invalid username or password.";
            need_text(&tree, said)?;
            assert_enabled(&tree, "button", Some(names::login::SIGN_IN))?;
            // The words stand on one line and the card fits the window: an error line laid
            // out with no width wrapped into a column taller than the window and pushed the
            // buttons out of it.
            let words = rect_of(&built.app, Role::Status, Some(said))
                .or_else(|_| status_rect(&built.app, said))?;
            let (field, button) = (
                rect_of(
                    &built.app,
                    Role::PasswordInput,
                    Some(names::login::PASSWORD),
                )?,
                rect_of(&built.app, Role::Button, Some(names::login::SIGN_IN))?,
            );
            let (_, height) = scenario.size();
            if words.height > field.height || button.bottom() > height as f32 {
                return Err(format!(
                    "the error line is {words:?} and Sign in is at {button:?}"
                ));
            }
            Ok(())
        }
        Scenario::Signup => {
            need(&tree, "text_input", names::login::USERNAME)?;
            need(&tree, "password_input", names::login::PASSWORD)?;
            need(&tree, "password_input", names::login::CONFIRM_PASSWORD)?;
            need(&tree, "text_input", names::login::INVITE_CODE)?;
            need(&tree, "checkbox", names::login::ACCEPT_TERMS)?;
            need(&tree, "button", "Terms of Service")?;
            need(&tree, "button", names::login::BACK)?;
            assert_enabled(&tree, "button", Some(names::login::SIGNUP_TITLE))?;
            if find_by_role_name(&tree, "text_input", Some(names::login::EMAIL)).is_some() {
                return Err("no flow of this server asks for an email address".to_owned());
            }
            if !built.ui.with_state(|s| s.pending.is_empty()) {
                return Err("nothing is sent before Create account".to_owned());
            }
            Ok(())
        }
        Scenario::SignupEmail => {
            need_text(&tree, names::login::EMAIL_TITLE)?;
            need_text(&tree, "alice@example.org")?;
            need(&tree, "button", names::login::CANCEL)?;
            match built.sink.commands().last() {
                Some(Command::Register {
                    email: Some(email), ..
                }) if email == "alice@example.org" => Ok(()),
                other => Err(format!(
                    "expected Register with the email last, got {other:?}"
                )),
            }
        }
        Scenario::SignupBrowser => {
            need_text(&tree, names::login::SIGNUP_BROWSER_TITLE)?;
            need_text(&tree, "m.login.recaptcha/fallback/web")?;
            need(&tree, "button", names::login::OPEN_AGAIN)?;
            need(&tree, "button", names::login::CANCEL)?;
            Ok(())
        }
        Scenario::PassphraseCreate => {
            need(&tree, "dialog", names::passphrase::CREATE_TITLE)?;
            need(&tree, "password_input", names::passphrase::PASSPHRASE)?;
            need(&tree, "password_input", names::passphrase::CONFIRM)?;
            need(&tree, "button", names::passphrase::SET)?;
            need(&tree, "button", names::passphrase::SKIP)?;
            // Two answers: a Cancel beside "Use no passphrase" read as the same way out.
            if has_button(&tree, names::passphrase::CANCEL) {
                return Err("the create dialog has no Cancel beside its two answers".to_owned());
            }
            let warning = "Without a passphrase, anyone who can read this computer's files can read your messages.";
            need_text(&tree, warning)?;
            // The warning wraps inside the dialog's column: on one line it ran out of the
            // dialog and lost its end.
            let words = rect_of(&built.app, Role::Label, Some(warning))?;
            let field = rect_of(
                &built.app,
                Role::PasswordInput,
                Some(names::passphrase::CONFIRM),
            )?;
            if words.right() > field.right() + 0.5 {
                return Err(format!(
                    "the no-passphrase warning ends at {} past the fields' edge {}",
                    words.right(),
                    field.right()
                ));
            }
            if has_text(&tree, "@alice:synapse.test") {
                return Err("the storage passphrase belongs to no account".to_owned());
            }
            Ok(())
        }
        Scenario::PassphraseUnlock => {
            need(&tree, "dialog", names::passphrase::UNLOCK_TITLE)?;
            need(&tree, "password_input", names::passphrase::PASSPHRASE)?;
            need(&tree, "button", names::passphrase::UNLOCK)?;
            need(&tree, "button", names::passphrase::NOT_NOW)?;
            if has_button(&tree, names::passphrase::SKIP)
                || find_by_role_name(&tree, "password_input", Some(names::passphrase::CONFIRM))
                    .is_some()
            {
                return Err("an unlock asks once and has no Skip".to_owned());
            }
            Ok(())
        }
        Scenario::PassphraseStartOver => {
            need(&tree, "dialog", names::passphrase::UNLOCK_TITLE)?;
            need(&tree, "password_input", names::passphrase::PASSPHRASE)?;
            need(&tree, "button", names::passphrase::UNLOCK)?;
            need(&tree, "button", names::passphrase::NOT_NOW)?;
            need(&tree, "button", names::passphrase::START_OVER)?;
            if has_button(&tree, names::passphrase::SKIP) {
                return Err("Skip belongs to the create dialog".to_owned());
            }
            Ok(())
        }
        Scenario::SettingsSecurityStorage | Scenario::SettingsSecurityStorageNone => {
            let has_passphrase = scenario == Scenario::SettingsSecurityStorage;
            need_tabs(&tree, SettingsTab::Lock)?;
            for (role, name) in storage_card_controls(&built.ui, has_passphrase) {
                if !fully_visible(&built.app, role, Some(&name))? {
                    return Err(format!("{name} is outside the visible scroll rect"));
                }
            }
            if has_passphrase {
                need_text(&tree, "A storage passphrase is set.")?;
                if has_button(&tree, names::storage::SET) {
                    return Err("Set shows beside Change".to_owned());
                }
            } else {
                need_text(&tree, "No storage passphrase is set.")?;
                if has_button(&tree, names::storage::CHANGE)
                    || has_button(&tree, names::storage::REMOVE)
                    || find_by_role_name(&tree, "password_input", Some(names::storage::CURRENT))
                        .is_some()
                {
                    return Err("Change and Remove need a passphrase".to_owned());
                }
            }
            Ok(())
        }
        Scenario::HomeEmpty => {
            for name in sidebar {
                need(&tree, "button", name)?;
            }
            need(&tree, "button", &fixtures::homeserver_button())?;
            need_text(&tree, "Nothing here yet")?;
            // What to do next: one button per way to get a room.
            for id in ["welcome.explore", "welcome.add", "welcome.dm"] {
                need(&tree, "button", &built.ui.t(id))?;
            }
            Ok(())
        }
        Scenario::HomeSpaces => {
            for name in sidebar {
                need(&tree, "button", name)?;
            }
            for space in fixtures::spaces() {
                need(&tree, "button", &space.name)?;
            }
            need(&tree, "button", &fixtures::homeserver_button())?;
            need_text(&tree, "Bob")?;
            let nodes = flat(&tree);
            // Two dm rows with unread plus one: the badge reads 3.
            if !nodes
                .iter()
                .any(|n| n.role == "status" && n.value.as_deref() == Some("3"))
            {
                return Err("no status node with the DM unread value 3".to_owned());
            }
            let value_of = |name: &str| {
                nodes
                    .iter()
                    .find(|n| n.role == "button" && n.name.as_deref() == Some(name))
                    .and_then(|n| n.value.clone())
            };
            for (space, initials) in [("Book Club", Some("Bo")), ("Gardeners", Some("Ga"))] {
                if value_of(space).as_deref() != initials {
                    return Err(format!("{space:?} should show initials {initials:?}"));
                }
            }
            for space in ["Rust Lang", "Matrix HQ"] {
                if value_of(space).is_some() {
                    return Err(format!(
                        "{space:?} has an avatar and must not show initials"
                    ));
                }
            }
            let badge = status_rect(&built.app, "3")?;
            let dm = rect_of(
                &built.app,
                Role::Button,
                Some(names::sidebar::DIRECT_MESSAGES),
            )?;
            if !overlaps(badge, dm) {
                return Err(format!(
                    "the DM badge {badge:?} is not on the DM button {dm:?}"
                ));
            }
            // Two avatars, the four Material icons of the rail, the settings gear mark on the
            // profile icon, the plus of the list header and the mark of the quiet main pane.
            if nodes.iter().filter(|n| n.role == "image").count() != 9 {
                return Err(
                    "expected two avatar images, four rail icons, profile settings mark, the plus and the pane's mark"
                        .to_owned(),
                );
            }
            Ok(())
        }
        Scenario::HomeserverSpaces => {
            need_text(&tree, "Spaces")?;
            // The pinned space has its entry in the sidebar and is in the list too. The
            // others are in the list only, with the rooms no space holds under them.
            for name in ["Rust Lang", "Book Club", "Matrix HQ", "Gardeners", "Lobby"] {
                need(&tree, "button", name)?;
            }
            // The row says so in words; what shows is a pin at its end.
            need_text(&tree, "Pinned to sidebar")?;
            // The head says what is open and how much it holds.
            need_text(&tree, "Your homeserver · 4 spaces · 2 rooms")?;
            // The list beside the page has the spaces; the page says so instead of listing
            // them again.
            need_text(&tree, "Your spaces and rooms are listed on the left.")?;
            need(&tree, "button", "Browse public rooms")?;
            no_dialog(&tree)
        }
        Scenario::HomeserverRooms => {
            need(&tree, "button", &fixtures::homeserver_rooms_button())?;
            need_text(&tree, "synapse.test")?;
            need(&tree, "button", names::new_room::TITLE)?;
            for name in ["Lobby", "off-topic"] {
                need(&tree, "button", name)?;
            }
            // Rooms of a space and direct messages have their own lists.
            for name in ["general", "Bob"] {
                if has_button(&tree, name) {
                    return Err(format!("{name} is on the homeserver's list"));
                }
            }
            Ok(())
        }
        Scenario::SpaceAddRooms
        | Scenario::SpaceAddRoomsEmpty
        | Scenario::SpaceAddRoomsFiltered
        | Scenario::SpaceAddRoomsSelected
        | Scenario::SpaceRemoveRoom => check_space_children(scenario, &tree),
        Scenario::SpaceRooms => {
            for name in ["general", "help", "async-wg"] {
                need(&tree, "button", name)?;
            }
            // Under each name what was said last, with the sender in a room, and when: the
            // time today, the weekday this week, the day before that.
            need_text(
                &tree,
                "Carol: Pushed the fix. Tagging the release after lunch.",
            )?;
            need_text(&tree, "09:12")?;
            need_text(&tree, "Bob: Welcome to the room.")?;
            need_text(&tree, "Mon")?;
            need_text(&tree, "Bob: Encrypted message")?;
            need_text(&tree, "19 May")?;
            // The head of the page: what the space is about, how much is in it and what
            // the user may do with it.
            need_text(&tree, "Everything about Rust")?;
            need_text(&tree, "Space · 412 members · 3 rooms")?;
            for name in [
                names::invite::BUTTON,
                names::hierarchy::BROWSE,
                names::space_children::ADD_EXISTING,
                names::room_settings::SPACE_OPEN,
            ] {
                need(&tree, "button", name)?;
            }
            // A pinned space is taken off from its entry's menu, not from the page.
            if has_button(&tree, "Unpin from sidebar") {
                return Err("the page has an Unpin from sidebar button".into());
            }
            need(&tree, "text_input", names::rooms::FILTER)?;
            if has_button(&tree, names::rooms::CLEAR_FILTER) {
                return Err("nothing to clear in an empty filter".to_owned());
            }
            if has_text(&tree, "this-months-book") {
                return Err("rooms of another space leaked in".to_owned());
            }
            Ok(())
        }
        Scenario::RoomTimeline => {
            need_text(&tree, "Did the new Synapse image come up")?;
            need_text(&tree, "Encrypted message")?;
            need_text(&tree, "This message type isn't supported yet.")?;
            // Four messages were unread when the room was opened: the line is above them.
            need_text(&tree, names::composer::UNREAD)?;
            // No row is under the pointer and none was opened: no actions show, and each
            // row keeps the button that opens them for the keyboard.
            if find_by_role_name(&tree, "group", Some(names::message::ACTIONS)).is_some() {
                return Err("message actions show on a row nobody pointed at".to_owned());
            }
            need(&tree, "button", names::message::ACTIONS)?;
            Ok(())
        }
        Scenario::RoomComposer => {
            need(&tree, "button", names::composer::SEND)?;
            let area =
                find_by_role_name(&tree, "multiline_text_input", Some(names::composer::INPUT))
                    .ok_or("missing composer")?;
            if area.value.as_deref() != Some(DRAFT) {
                return Err(format!("composer holds {:?}", area.value));
            }
            need_text(&tree, names::composer::ENCRYPTED)?;
            need_text(&tree, "Bob")?;
            need(&tree, "button", names::composer::ATTACH)?;
            need(&tree, "button", names::composer::EMOJI)?;
            // A draft with words has Send where the microphone was, and no microphone.
            if has_button(&tree, names::recording::RECORD) {
                return Err("the microphone shows beside Send".to_owned());
            }
            Ok(())
        }
        Scenario::ComposerReply => {
            need_text(&tree, &names::composer::replying("Bob"))?;
            need(&tree, "button", names::composer::CANCEL_REPLY)?;
            need(&tree, "button", names::composer::SEND)?;
            // The first words of the answered message, in the bar and in the timeline.
            let quoted = flat(&tree)
                .into_iter()
                .filter(|n| n.name.as_deref() == Some("The release is out. Thank you all."))
                .count();
            if quoted != 2 {
                return Err(format!(
                    "the answered message shows {quoted} times, not in the timeline and the bar"
                ));
            }
            Ok(())
        }
        Scenario::ComposerEdit => {
            need_text(&tree, names::composer::EDITING)?;
            need(&tree, "button", names::composer::CANCEL_EDIT)?;
            need(&tree, "button", names::composer::SAVE)?;
            // An edit takes no file, place or poll: their buttons stay in place, greyed, so
            // the field does not move. Save takes the voice message's square.
            need_disabled_as(&tree, "button", names::composer::ATTACH)?;
            if has_button(&tree, names::recording::RECORD) {
                return Err("Record shows while a message is edited".to_owned());
            }
            if find_by_role_name(&tree, "button", Some(names::composer::SEND)).is_some() {
                return Err("Send shows beside Save".to_owned());
            }
            let area =
                find_by_role_name(&tree, "multiline_text_input", Some(names::composer::INPUT))
                    .ok_or("missing composer")?;
            if area.value.as_deref() != Some("Changelog is up, with the fix for the sync loop.") {
                return Err(format!("composer holds {:?}", area.value));
            }
            Ok(())
        }
        Scenario::TypingOne | Scenario::TypingTwo | Scenario::TypingSeveral => {
            check_typing(scenario, &tree, &built.ui)
        }
        Scenario::ComposerMention => {
            need(&tree, "list", names::composer::MENTIONS)?;
            need(&tree, "button", &names::composer::mention_row("@room", ""))?;
            need(
                &tree,
                "button",
                &names::composer::mention_row("Bob", "@bob:synapse.test"),
            )?;
            if find_by_role_name(
                &tree,
                "button",
                Some(&names::composer::mention_row(
                    "Alice",
                    "@alice:synapse.test",
                )),
            )
            .is_some()
            {
                return Err("the user is offered to mention themself".into());
            }
            match built.ui.mention_key() {
                Some((rows, 1)) if rows.len() == 3 => Ok(()),
                other => Err(format!("the list is {other:?}, the keys not on row two")),
            }
        }
        Scenario::ComposerRoomMention => {
            need(&tree, "list", names::composer::MENTIONS)?;
            need(
                &tree,
                "button",
                &names::composer::mention_row("#general:synapse.test", "general"),
            )
        }
        Scenario::RoomFormattedMention => {
            let names = flatten_names(&tree);
            // The pills stand in the flow of the words, each name in the text.
            for pill in ["Alice", "Carol", "#general"] {
                need_text(&tree, pill)?;
            }
            need_text(&tree, "Heads up")?;
            need_text(&tree, "the notes are in")?;
            let lit = names
                .iter()
                .filter(|n| n.as_str() == names::composer::MENTIONS_YOU)
                .count();
            if lit != 1 {
                return Err(format!(
                    "{lit} messages stand out as mentioning the user, not 1"
                ));
            }
            // The quote of Carol's answer names who acts. The emote itself stands under Dave's
            // name line, so it does not name him a second time.
            let acts = flat(&tree)
                .into_iter()
                .filter(|n| {
                    [&n.name, &n.value].iter().any(|s| {
                        s.as_deref()
                            .is_some_and(|s| s.contains("* Dave waves at everyone"))
                    })
                })
                .count();
            if acts != 1 {
                return Err(format!(
                    "the emote reads as one by Dave {acts} times, not once in the quote"
                ));
            }
            need_text(&tree, "waves at everyone")
        }
        Scenario::RoomMentions => {
            // The pills stand in the flow of the words, each name in the text, and the
            // sentence around them reads as one.
            for pill in ["Carol", "Alice", "#general", gacast_core::EVERYONE] {
                need_text(&tree, pill)?;
            }
            need_text(&tree, "the notes are in")?;
            need_text(&tree, "See you there")?;
            let lit = flatten_names(&tree)
                .iter()
                .filter(|n| n.as_str() == names::composer::MENTIONS_YOU)
                .count();
            if lit != 2 {
                return Err(format!(
                    "{lit} messages stand out as mentioning the user, not 2"
                ));
            }
            Ok(())
        }
        Scenario::ComposerEmoji => {
            need(&tree, "group", names::composer::PICKER)?;
            let search = find_by_role_name(&tree, "text_input", Some(names::composer::SEARCH))
                .ok_or("missing emoji search")?;
            if search.value.as_deref().is_some_and(|v| !v.is_empty()) {
                return Err(format!("the search holds {:?}", search.value));
            }
            // A tab for each group, named by the group, and the first group's cells.
            for group in crate::emoji::GROUPS {
                need(
                    &tree,
                    "button",
                    &built.ui.t(&format!("picker.group.{}", group.id)),
                )?;
            }
            need(&tree, "button", "\u{1F600}")?;
            // The two picked before show as used last, the newer one first.
            need(&tree, "group", names::composer::RECENT)?;
            let recent: Vec<_> = built.ui.emoji_recent().iter().map(|e| e.glyph).collect();
            if recent != ["\u{1F389}", "\u{1F44D}"] {
                return Err(format!("the emoji used last are {recent:?}"));
            }
            // The panel is as large as its content: narrower than a third of the pane.
            let panel = rect_of(&built.app, Role::Group, Some(names::composer::PICKER))?;
            let limit = size::emoji_grid_w() + 4.0 * crate::theme::space::s();
            if panel.width > limit {
                return Err(format!("the picker {panel:?} is wider than {limit}"));
            }
            Ok(())
        }
        Scenario::RoomSending => {
            need_text(&tree, names::composer::SENDING)?;
            need_text(&tree, names::composer::FAILED)?;
            // The transport's words wait behind Details.
            need(&tree, "button", names::composer::DETAILS)?;
            if has_text(&tree, "connection refused") {
                return Err("the reason of the failed send shows before Details".to_owned());
            }
            let retries = flat(&tree)
                .into_iter()
                .filter(|n| n.role == "button" && n.name.as_deref() == Some(names::composer::RETRY))
                .count();
            if retries != 1 {
                return Err(format!("expected one Retry button, found {retries}"));
            }
            Ok(())
        }
        Scenario::RoomReactions => check_reactions(&tree),
        Scenario::RoomEditHistory => check_edit_history(&tree),
        Scenario::RoomEditHistoryLoading => check_edit_history_loading(&tree),
        Scenario::RoomEditHistoryFailed => check_edit_history_failed(&tree),
        Scenario::RoomForward => check_forward(&tree),
        Scenario::RoomForwardFiltered => {
            need_text(&tree, names::forward::TITLE)?;
            need_text(&tree, "this-months-book")?;
            if has_button(&tree, "Dave") {
                return Err("the filter leaves Dave out".into());
            }
            Ok(())
        }
        Scenario::RoomForwardFailed => {
            need_text(&tree, names::forward::TITLE)?;
            need_text(&tree, names::forward::FAILED)
        }
        Scenario::RoomPinned => check_pinned(&tree, false),
        Scenario::RoomPinnedAll => check_pinned(&tree, true),
        Scenario::RoomForwardSending => {
            need_text(&tree, names::forward::TITLE)?;
            need_text(&tree, &names::forward::sending("general"))
        }
        Scenario::RoomForwardNoRooms => {
            need_text(&tree, names::forward::TITLE)?;
            need_text(&tree, names::forward::NO_ROOMS)
        }
        Scenario::RoomStickerLocation => check_sticker_location(&tree),
        Scenario::RoomLocationDialog => {
            need_text(&tree, names::location::TITLE)?;
            need(&tree, "text_input", names::location::LATITUDE)?;
            need(&tree, "text_input", names::location::LONGITUDE)?;
            need(&tree, "text_input", names::location::GEO_URI)?;
            need(&tree, "text_input", names::location::DESCRIPTION)?;
            need(&tree, "button", names::location::SEND)
        }
        Scenario::RoomLocationError => {
            need_text(&tree, names::location::TITLE)?;
            need_text(&tree, "The latitude must be between -90 and 90")
        }
        Scenario::RoomLocationFailed => {
            need_text(&tree, names::location::TITLE)?;
            need_text(&tree, "The location could not be sent")?;
            need_text(&tree, "Too many attempts. Try again in a moment")
        }
        Scenario::RoomPinnedLoading => {
            need_text(&tree, &names::pins::count(3))?;
            need_text(&tree, names::pins::LOADING)
        }
        Scenario::RoomPinnedFailed => {
            need_text(&tree, &names::pins::count(3))?;
            need_text(&tree, "Too many attempts. Try again in a moment")?;
            // A failed pin or unpin is tried again at the message, not here.
            if has_button(&tree, names::pins::RETRY) {
                return Err("only a failed jump offers Try again".into());
            }
            Ok(())
        }
        Scenario::RoomPinnedJumpFailed => {
            need_text(&tree, "The pinned message could not be shown")?;
            need(&tree, "button", names::pins::RETRY)?;
            if has_text(&tree, names::pins::LOADING) {
                return Err("the wait line ends with the failure".into());
            }
            Ok(())
        }
        Scenario::RoomPinnedOne => {
            let line = "Bob: Thanks. I will tag it tonight.";
            need(&tree, "button", &names::pins::jump(line))?;
            // One pin has its count and the same toggle as more pins: Unpin waits in the list.
            need_text(&tree, &names::pins::count(1))?;
            need(&tree, "button", names::pins::SHOW_ALL)?;
            if has_button(&tree, &names::pins::unpin(line)) {
                return Err("the shut bar has no Unpin".into());
            }
            Ok(())
        }
        Scenario::RoomPinnedUnpinned => {
            need_text(&tree, &names::pins::count(2))?;
            need_text(&tree, names::pins::UNPINNED)?;
            need(&tree, "button", names::pins::UNDO)?;
            if has_button(
                &tree,
                &names::pins::unpin("Bob: Thanks. I will tag it tonight."),
            ) {
                return Err("the pin taken off is gone from the list".into());
            }
            Ok(())
        }
        Scenario::RoomReply => check_reply(&tree),
        Scenario::RoomAttachments => check_attachments(&tree),
        Scenario::RoomPastePictureSpoiler => {
            need(&tree, "dialog", names::paste::TITLE)?;
            if !has_state(&tree, "checkbox", names::paste::SPOILER, "checked") {
                return Err("Mark as spoiler is not ticked".to_owned());
            }
            if !built.ui.paste_spoiler() {
                return Err("the picture would go without the spoiler mark".to_owned());
            }
            Ok(())
        }
        Scenario::ComposerSpoiler => {
            need(&tree, "button", names::composer::SPOILER_ON)?;
            need(&tree, "button", names::composer::SPOILER_CANCEL)?;
            need_text(&tree, "Spoiler")?;
            if has(&tree, "button", names::composer::SPOILER) {
                return Err("the toggle still offers to mark the message".to_owned());
            }
            Ok(())
        }
        Scenario::RoomPastePicture => {
            need(&tree, "dialog", names::paste::TITLE)?;
            need(&tree, "button", names::paste::SEND)?;
            if has_state(&tree, "checkbox", names::paste::SPOILER, "checked") {
                return Err("Mark as spoiler is ticked by default".to_owned());
            }
            if built
                .sink
                .commands()
                .iter()
                .any(|c| matches!(c, Command::SendPicture { .. }))
            {
                return Err("the picture went before Send".to_owned());
            }
            Ok(())
        }
        Scenario::ComposerEditLast => {
            if built.ui.composing_edit().is_none() {
                return Err("the composer changes no message".to_owned());
            }
            need(&tree, "button", names::composer::CANCEL_EDIT)
        }
        Scenario::RoomPictureEnlarged => {
            need(&tree, "dialog", "sync-flow.png")?;
            need(&tree, "button", names::viewer::CLOSE)?;
            // The viewer is modal: the reader has its picture, not the row's under the scrim.
            let pictures = flat(&tree)
                .into_iter()
                .filter(|n| n.role == "image" && n.name.as_deref() == Some("Picture sync-flow.png"))
                .count();
            if pictures != 1 {
                return Err(format!(
                    "expected the picture once, found it {pictures} times"
                ));
            }
            Ok(())
        }
        Scenario::RoomAudioIdle => {
            need_text(&tree, "standup-notes.ogg")?;
            need_text(&tree, "0:00 / 0:45")?;
            need_text(&tree, "Voice message")?;
            need_text(&tree, "0:00 / 0:12")?;
            need(&tree, "button", names::audio::PLAY)?;
            need(&tree, "slider", names::audio::SEEK)?;
            if has_button(&tree, names::audio::PAUSE) {
                return Err("a clip plays".to_owned());
            }
            Ok(())
        }
        Scenario::RoomAudioPlaying => {
            need(&tree, "button", names::audio::PAUSE)?;
            need_text(&tree, "0:12 / 0:45")?;
            // The voice message waits with its own Play.
            need(&tree, "button", names::audio::PLAY)
        }
        Scenario::RoomAudioPaused => {
            need_text(&tree, "0:12 / 0:45")?;
            if has_button(&tree, names::audio::PAUSE) {
                return Err("the clip still plays".to_owned());
            }
            need(&tree, "button", names::audio::PLAY)
        }
        Scenario::RoomAudioVoice => {
            need(&tree, "button", names::audio::PAUSE)?;
            need_text(&tree, "Voice message")?;
            need_text(&tree, "0:05 / 0:12")
        }
        Scenario::RoomAudioFailed => {
            need_text(&tree, "standup-notes.ogg")?;
            need_text(&tree, "This audio can't play here.")?;
            // The reason waits behind Details, as a video's does.
            need(&tree, "button", "Details")?;
            need(&tree, "button", &names::message::save("standup-notes.ogg"))
        }
        Scenario::RoomVideoIdle => {
            need_text(&tree, "harbour-walk.mp4")?;
            need_text(&tree, "The ferry at dusk")?;
            need_text(&tree, "screen-recording.webm")?;
            // A video not started has its one Play over the picture; the bar with the
            // slider and the times comes with the first Play.
            need(&tree, "button", names::film::PLAY_VIDEO)?;
            need(&tree, "button", &names::message::save("harbour-walk.mp4"))?;
            if has_button(&tree, names::audio::PAUSE) {
                return Err("a video plays".to_owned());
            }
            Ok(())
        }
        Scenario::RoomVideoPlaying => {
            need(&tree, "button", names::audio::PAUSE)?;
            need_text(&tree, "0:08 / 0:32")?;
            need(&tree, "image", "Video harbour-walk.mp4")?;
            // The screen recording waits with its own Play over its picture.
            need(&tree, "button", names::film::PLAY_VIDEO)
        }
        Scenario::RoomVideoEnlarged => {
            need(&tree, "dialog", "harbour-walk.mp4")?;
            need(&tree, "button", names::viewer::CLOSE)?;
            // The viewer plays the row's clip: its frame and its Pause, once, as the viewer
            // is modal.
            for (role, name) in [
                ("image", "Video harbour-walk.mp4"),
                ("button", names::audio::PAUSE),
            ] {
                let found = flat(&tree)
                    .into_iter()
                    .filter(|n| n.role == role && n.name.as_deref() == Some(name))
                    .count();
                if found != 1 {
                    return Err(format!("expected {role} {name:?} once, found {found}"));
                }
            }
            need_text(&tree, "0:08 / 0:32")
        }
        Scenario::RoomVideoFailed => {
            need_text(&tree, "harbour-walk.mp4")?;
            need_text(&tree, "This video can't play here.")?;
            // The reason (FFmpeg missing) waits behind Details: the chat has the short line.
            need(&tree, "button", "Details")?;
            need(&tree, "button", &names::message::save("harbour-walk.mp4"))
        }
        Scenario::RoomVoiceIdle => {
            need(&tree, "button", names::recording::RECORD)?;
            // The microphone stands in Send's place while the draft is empty.
            if has_button(&tree, names::composer::SEND) {
                return Err("Send shows beside the microphone on an empty draft".to_owned());
            }
            if has_button(&tree, names::recording::CANCEL) {
                return Err("a recording shows".to_owned());
            }
            Ok(())
        }
        Scenario::RoomVoiceRecording => {
            need(&tree, "button", names::recording::CANCEL)?;
            need(&tree, "button", names::recording::SEND)?;
            need_text(&tree, "0:07")?;
            need_text(&tree, names::recording::RECORDING)?;
            // The bar takes the field's place.
            if has_button(&tree, names::recording::RECORD) {
                return Err("the microphone button shows while recording".to_owned());
            }
            Ok(())
        }
        Scenario::RoomVoiceNoMicrophone => {
            // The reason stands above the field, which stays to type into.
            need(&tree, "button", "Dismiss")?;
            need(&tree, "multiline_text_input", names::composer::INPUT)?;
            need_text(&tree, "No microphone found. Connect one, then try again.")?;
            if has_text(&tree, "no input device") {
                return Err("the system's reason shows in the composer".to_owned());
            }
            // The microphone is off until the notice is dismissed.
            need_disabled_as(&tree, "button", names::recording::RECORD)?;
            if has_button(&tree, names::recording::SEND) {
                return Err("a failed recording offers Send".to_owned());
            }
            Ok(())
        }
        Scenario::RoomMessageActions => check_message_actions(&tree),
        Scenario::RoomFormatted => {
            need_text(&tree, "Release notes")?;
            need_text(&tree, "Fewer requests")?;
            need_text(&tree, "fn main() {}")?;
            // The link is a link of its own, which a click opens in the browser.
            need(&tree, "link", "the changelog")
        }
        Scenario::RoomSpoiler => {
            need(&tree, "link", names::message::SPOILER)?;
            if has_text(&tree, "the butler did it") {
                return Err("the spoiler shows its words before a click".into());
            }
            Ok(())
        }
        Scenario::RoomSpoilerRevealed => {
            need_text(&tree, "the butler did it")?;
            if has_text(&tree, names::message::SPOILER) {
                return Err("the spoiler still hides its words".into());
            }
            Ok(())
        }
        Scenario::RoomEmoteNotice => {
            // Under Dave's name line the emote is the action alone, not "* Dave waves".
            need_text(&tree, "waves")?;
            if has_text(&tree, "* Dave waves") {
                return Err("the emote names Dave under his own name line".into());
            }
            need_text(&tree, "Nightly build passed")
        }
        Scenario::RoomReadReceipts
        | Scenario::RoomUnreadMarker
        | Scenario::RoomListMarkedUnread
        | Scenario::SettingsReceiptsOff => check_read_state(scenario, &tree),
        Scenario::SettingsOsNotifications | Scenario::SettingsOsNotificationsOff => {
            check_notifications(scenario, &tree)
        }
        Scenario::RoomListTagged | Scenario::RoomTombstone | Scenario::RoomPredecessor => {
            check_tags_tombstone(scenario, &tree)
        }
        Scenario::RoomListMuted
        | Scenario::SettingsNotifications
        | Scenario::SettingsNotificationsLoading => check_push_rules(scenario, &tree),
        Scenario::RoomLinkPreview | Scenario::RoomLinkPreviewNoImage => {
            need_named(&tree, PREVIEW_TITLE)?;
            need_text(&tree, PREVIEW_ABOUT)?;
            let picture = format!("Link preview {PREVIEW_TITLE}");
            match (
                scenario == Scenario::RoomLinkPreview,
                marks(&tree, &picture) > 0,
            ) {
                (true, false) => Err("the preview has no picture".to_owned()),
                (false, true) => Err("a preview without a picture shows one".to_owned()),
                _ => Ok(()),
            }
        }
        Scenario::RoomTrust => {
            need_text(&tree, "Unverified")?;
            need_text(&tree, "Warning")?;
            need_text(&tree, names::composer::NOT_ENCRYPTED)?;
            Ok(())
        }
        Scenario::DmInvites => {
            // The DM's partner is named by their user id, under their name.
            need_text(&tree, "@erin:synapse.test")?;
            need_text(&tree, "@frank:synapse.test")?;
            let count = |name: &str| {
                flat(&tree)
                    .into_iter()
                    .filter(|n| n.role == "button" && n.name.as_deref() == Some(name))
                    .count()
            };
            if count(names::invites::ACCEPT) != 2 || count(names::invites::DECLINE) != 2 {
                return Err("expected an Accept and a Decline button per invite".to_owned());
            }
            Ok(())
        }
        Scenario::GoTo | Scenario::GoToTyped => {
            need(&tree, "dialog", names::switcher::TITLE)?;
            let field = find_by_role_name(&tree, "text_input", Some(names::switcher::FILTER))
                .ok_or("missing Go to field")?;
            let typed = scenario == Scenario::GoToTyped;
            if field.value.as_deref().unwrap_or_default() != if typed { "b" } else { "" } {
                return Err(format!("Go to field holds {:?}", field.value));
            }
            if typed {
                // Bob's chat and the Book Club rooms start with the letter; the second is picked.
                need(&tree, "button", "Bob")
            } else {
                need(&tree, "button", "help")
            }
        }
        Scenario::NewDm => {
            need(&tree, "dialog", names::new_dm::DIALOG)?;
            need(&tree, "button", names::new_dm::START)?;
            let field = find_by_role_name(&tree, "text_input", Some(names::new_dm::USER))
                .ok_or("missing user id field")?;
            if field.value.as_deref() != Some("b") {
                return Err(format!("user id field holds {:?}", field.value));
            }
            need(&tree, "button", "Bob")
        }
        Scenario::NewRoom => {
            need(&tree, "dialog", names::new_room::TITLE)?;
            need(&tree, "button", names::new_room::CREATE)?;
            let field = find_by_role_name(&tree, "text_input", Some(names::new_room::NAME))
                .ok_or("missing room name field")?;
            if field.value.as_deref() != Some("release-notes") {
                return Err(format!("room name field holds {:?}", field.value));
            }
            need_radio(&tree, names::new_room::SPACE_MEMBERS, true)?;
            need_radio(&tree, names::new_room::PRIVATE, false)?;
            need_radio(&tree, names::new_room::KNOCK, false)?;
            need_radio(&tree, names::new_room::PUBLIC, false)?;
            no_node(&tree, "text_input", names::new_room::ADDRESS)
        }
        Scenario::NewRoomPublic => {
            need(&tree, "dialog", names::new_room::TITLE)?;
            need_radio(&tree, names::new_room::PUBLIC, true)?;
            need_radio(&tree, names::new_room::SPACE_MEMBERS, false)?;
            let field = find_by_role_name(&tree, "text_input", Some(names::new_room::ADDRESS))
                .ok_or("missing address field")?;
            if field.value.as_deref() != Some("release-notes") {
                return Err(format!("address field holds {:?}", field.value));
            }
            need_text(&tree, ":synapse.test")
        }
        Scenario::NewRoomAdvanced => {
            need(&tree, "dialog", names::new_room::TITLE)?;
            need_text(&tree, "@bob:synapse.test")?;
            need(&tree, "button", names::new_room::ADD_FOUNDER)?;
            // A private room is encrypted unless the user turns it off.
            for (name, on) in [
                (names::new_room::ENCRYPTION, true),
                (names::new_room::FEDERATION, false),
            ] {
                let node = find_by_role_name(&tree, "switch", Some(name))
                    .ok_or_else(|| format!("missing switch named {name:?}"))?;
                if node.state.iter().any(|s| s == "checked") != on {
                    return Err(format!("switch {name:?} should be on: {on}"));
                }
            }
            Ok(())
        }
        Scenario::NewSpace => {
            need(&tree, "dialog", names::new_room::TITLE)?;
            // A new space starts at the top level, so there is no Space members choice.
            need_radio(&tree, names::new_room::PRIVATE, true)?;
            no_node(&tree, "radio", names::new_room::SPACE_MEMBERS)?;
            let field = find_by_role_name(&tree, "text_input", Some(names::new_room::SPACE_NAME))
                .ok_or("missing space name field")?;
            if field.value.as_deref() != Some("Weekend hikers") {
                return Err(format!("space name field holds {:?}", field.value));
            }
            Ok(())
        }
        Scenario::HomeAccounts => {
            need_home_page(&tree)?;
            need_text(&tree, names::home::NOTHING_NEW)?;
            let nodes = flat(&tree);
            let row = |id: &str| {
                nodes
                    .iter()
                    .find(|n| n.role == "button" && n.name.as_deref() == Some(id))
            };
            let alice = row("@alice:synapse.test").ok_or("no row for alice")?;
            let carol = row("@carol:other.test").ok_or("no row for carol")?;
            if alice.value.as_deref() != Some(names::home::ACTIVE) {
                return Err("alice should be marked active".to_owned());
            }
            if carol.value.is_some() {
                return Err("carol must not be marked active".to_owned());
            }
            no_dialog(&tree)
        }
        Scenario::HomeNotifications => {
            need_home_page(&tree)?;
            if has_text(&tree, names::home::NOTHING_NEW) {
                return Err("Nothing new shows beside the notices".to_owned());
            }
            // The page is open, so the notices count as read and the badge is gone.
            need(&tree, "button", &fixtures::homeserver_button())?;
            for name in [
                names::trust::ACCEPT.to_owned(),
                names::trust::DECLINE.to_owned(),
                names::home::accept_invite("rust-newcomers"),
                names::home::decline_invite("rust-newcomers"),
                names::home::withdraw("@bob:synapse.test"),
                names::home::verify_again("@bob:synapse.test"),
                names::home::verify_session().to_owned(),
                names::home::SET_UP_RECOVERY.to_owned(),
                fixtures::finished_verification_dismiss(),
            ] {
                need(&tree, "button", &name)?;
            }
            // The verification request opened nothing by itself.
            no_dialog(&tree)
        }
        Scenario::NoticeIdentityDisplayName => {
            need_home_page(&tree)?;
            // The card names the person, and the id is the line under it.
            need_text(&tree, "Bob's identity changed")?;
            need_text(&tree, "@bob:synapse.test")?;
            if has_text(&tree, "@bob:synapse.test's identity changed") {
                return Err("the title names the id instead of the display name".to_owned());
            }
            no_dialog(&tree)
        }
        Scenario::NoticeRemovedFromRoom => {
            need_home_page(&tree)?;
            need_text(&tree, "Carol removed you from \"help\"")?;
            need_text(&tree, "Reason: spamming the hall")?;
            no_dialog(&tree)
        }
        Scenario::NoticeUpdateAvailable => {
            need_home_page(&tree)?;
            need_text(&tree, "gacast 0.2.0 is available")?;
            need(
                &tree,
                "button",
                &names::home::install_update(UPDATE_VERSION),
            )?;
            check_update_notice(scenario, &tree, &built.ui)?;
            no_dialog(&tree)
        }
        Scenario::NoticeUpdateByHand => {
            need_home_page(&tree)?;
            need(&tree, "button", &names::home::release_page(UPDATE_VERSION))?;
            if has_button(&tree, &names::home::install_update(UPDATE_VERSION)) {
                return Err("a copy that does not update itself offers Install".to_owned());
            }
            check_update_notice(scenario, &tree, &built.ui)?;
            no_dialog(&tree)
        }
        Scenario::NoticeUpdateInstalled => {
            need_home_page(&tree)?;
            need_text(&tree, "gacast 0.2.0 is installed")?;
            need_text(&tree, "Restart gacast to use it.")?;
            check_update_notice(scenario, &tree, &built.ui)?;
            no_dialog(&tree)
        }
        Scenario::VerifyPanelStarting => {
            need(&tree, "group", names::trust::PANEL)?;
            need_text(&tree, "Preparing emoji…")?;
            need_text(
                &tree,
                "You and Bob will each see emoji in a moment to compare.",
            )?;
            need(&tree, "button", names::trust::CANCEL_FLOW)?;
            if has_button(&tree, names::trust::COMPARE_EMOJI) {
                return Err("the choice of methods stays after Compare emoji".to_owned());
            }
            no_dialog(&tree)
        }
        Scenario::VerifyPanelSending => {
            need(&tree, "group", names::trust::PANEL)?;
            need_text(&tree, "Sending verification request…")?;
            need_text(&tree, "The request goes to Bob.")?;
            let (width, _) = Scenario::VerifyPanelSending.size();
            if (width as f32) < size::dock_beside() {
                // Under a layout with larger sizes the room list steps aside for the panel, as
                // in VerifyPanelEmoji.
                panel_shares(&tree, width)?;
            } else {
                need(&tree, "button", &names::people::members(5))?;
                need_text(&tree, "Did the new Synapse image come up")?;
            }
            no_dialog(&tree)
        }
        Scenario::RailHiddenServers => {
            need(&tree, "button", "HQ Developers")?;
            no_node(&tree, "button", "Matrix HQ")?;
            need(&tree, "menu_item", "Matrix HQ")
        }
        Scenario::RailBadge => {
            // Two notices: the home entry is named with the count and its badge reads 2.
            need(&tree, "button", &fixtures::homeserver_button_with(2))?;
            let nodes = flat(&tree);
            if !nodes
                .iter()
                .any(|n| n.role == "status" && n.value.as_deref() == Some("2"))
            {
                return Err("no badge with the value 2 on the home entry".to_owned());
            }
            no_dialog(&tree)
        }
        Scenario::AddSpace => {
            need(&tree, "dialog", names::add::TITLE)?;
            need(&tree, "button", names::add::CREATE_SPACE)?;
            need(&tree, "button", names::add::JOIN)?;
            no_node(&tree, "text_input", names::new_room::SPACE_NAME)
        }
        Scenario::Explore => {
            need_text(&tree, "4 public rooms")?;
            need(&tree, "button", "Join Rust Community")?;
            need(&tree, "button", "Join Matrix HQ")?;
            // A room the account is in already opens instead.
            need(&tree, "button", "Open general")?;
            no_node(&tree, "button", "Join general")?;
            // Nothing searched yet: the search is empty, the server field shows the
            // homeserver, and there is no search to drop.
            need_field(&tree, names::explore::SEARCH, "")?;
            need_field(&tree, names::explore::SERVER, "synapse.test")?;
            need(&tree, "button", names::explore::GO)?;
            if has_button(&tree, names::explore::CLEAR) {
                return Err("nothing to clear before a search".to_owned());
            }
            Ok(())
        }
        Scenario::RoomListFilter => {
            need_field(&tree, names::rooms::FILTER, FILTER_TERM)?;
            need(&tree, "button", names::rooms::CLEAR_FILTER)?;
            // The case of the letters does not matter.
            need(&tree, "button", "help")?;
            for name in ["general", "async-wg"] {
                if has_button(&tree, name) {
                    return Err(format!("{name} does not match the filter"));
                }
            }
            if has_text(&tree, names::rooms::NO_MATCH) {
                return Err("a room matches, the list must not say none does".to_owned());
            }
            // The row under the filter still says what was said last.
            need_text(&tree, "Carol: Pushed the fix.")?;
            Ok(())
        }
        Scenario::RoomListFilterEmpty => {
            need_field(&tree, names::rooms::FILTER, FILTER_NO_MATCH)?;
            need(&tree, "button", names::rooms::CLEAR_FILTER)?;
            need_text(&tree, names::rooms::NO_MATCH)?;
            for name in ["general", "help", "async-wg"] {
                if has_button(&tree, name) {
                    return Err(format!("{name} does not match the filter"));
                }
            }
            Ok(())
        }
        Scenario::ExploreSearch => {
            need_field(&tree, names::explore::SEARCH, SEARCH_TERM)?;
            need(&tree, "button", names::explore::CLEAR)?;
            assert_enabled(&tree, "button", Some(names::explore::GO))?;
            need_text(&tree, "1 public room")?;
            need(&tree, "button", "Join Rust Community")?;
            if has_button(&tree, "Join Matrix HQ") {
                return Err("Matrix HQ does not match the search".to_owned());
            }
            if built.sink.commands().last()
                != Some(&gacast_core::Command::SearchExplore {
                    term: SEARCH_TERM.to_owned(),
                    server: None,
                })
            {
                return Err("the search was not sent".to_owned());
            }
            Ok(())
        }
        Scenario::SpaceHierarchy => {
            need_text(&tree, "Rooms in Rust Lang")?;
            // The server has more pages: the count says it is what was read so far.
            need_text(&tree, "Showing 4 rooms and spaces")?;
            need_text(&tree, "Suggested")?;
            need(&tree, "button", &names::hierarchy::open("general"))?;
            need(&tree, "button", &names::hierarchy::browse("Rust Embedded"))?;
            need(&tree, "button", &names::hierarchy::join("Rust Embedded"))?;
            need(&tree, "button", &names::hierarchy::join("Announcements"))?;
            need_disabled(&tree, &names::hierarchy::joining("Rust Beginners"))?;
            need(&tree, "button", names::hierarchy::MORE)?;
            if has_button(&tree, &names::hierarchy::join("general")) {
                return Err("a joined room offers Join".to_owned());
            }
            // The suggested room comes first, though the server listed it last.
            let nodes = flat(&tree);
            let at = |name: &str| nodes.iter().position(|n| n.name.as_deref() == Some(name));
            match (
                at(&names::hierarchy::join("Announcements")),
                at(&names::hierarchy::open("general")),
            ) {
                (Some(a), Some(g)) if a < g => Ok(()),
                other => Err(format!("the suggested room is not first: {other:?}")),
            }
        }
        Scenario::SpaceHierarchyLoading => {
            need_text(&tree, "Loading rooms in this space…")?;
            // The space's own list stays beside the page.
            need(&tree, "button", "general")
        }
        Scenario::SpaceHierarchyEmpty => {
            need_text(&tree, "No rooms to join yet")?;
            if has_button(&tree, names::hierarchy::MORE) {
                return Err("an empty list has no more".to_owned());
            }
            Ok(())
        }
        Scenario::SpaceHierarchyError => {
            need_text(&tree, "Could not connect: connection refused")?;
            need(&tree, "button", names::hierarchy::RETRY)?;
            if has_text(&tree, "No rooms to join yet") {
                return Err("a failure is not an empty space".to_owned());
            }
            if has_text(&tree, "0 rooms and spaces") {
                return Err("a failed page counts no rooms".to_owned());
            }
            Ok(())
        }
        Scenario::ExploreSearchEmpty => {
            need_field(&tree, names::explore::SEARCH, SEARCH_NO_MATCH)?;
            need(&tree, "button", names::explore::CLEAR)?;
            need_text(&tree, "No public rooms match \"pottery\"")?;
            if has_button(&tree, "Join Rust Community") {
                return Err("the old list stayed under an empty search".to_owned());
            }
            Ok(())
        }
        Scenario::SettingsAccount => {
            need_tabs(&tree, SettingsTab::Account)?;
            need_text(&tree, "Protected by your system keyring")?;
            need_text(&tree, "@alice:synapse.test")?;
            // Label and value, like Display name and Homeserver.
            need_text(&tree, names::profile::SYNC)?;
            need_text(&tree, "Uses sliding sync.")?;
            if has_text(&tree, "Sync: ") {
                return Err("Sync is a label and a value, not one line".to_owned());
            }
            // The fixture's server does not offer QR login, and Link is another tab anyway.
            if has_button(&tree, names::link::TITLE) {
                return Err("Link a new device belongs to Security".to_owned());
            }
            if has_text(&tree, names::trust::SESSIONS) {
                return Err("Sessions belong to Security".to_owned());
            }
            need(&tree, "button", names::profile::SIGN_OUT)?;
            // The fixture account signed in with a password, so it gives the old one.
            need(&tree, "password_input", names::profile::CURRENT_PASSWORD)?;
            need(&tree, "password_input", names::profile::NEW_PASSWORD)?;
            need(&tree, "password_input", names::profile::CONFIRM_PASSWORD)?;
            need(&tree, "button", names::profile::CHANGE_PASSWORD)?;
            need(&tree, "button", names::profile::DOWNLOAD)?;
            Ok(())
        }
        Scenario::SettingsAccountClassicSync => {
            need_tabs(&tree, SettingsTab::Account)?;
            need_text(&tree, names::profile::SYNC)?;
            need_text(&tree, "Standard")?;
            if has_text(&tree, "Sliding") {
                return Err("classic sync must not read sliding".to_owned());
            }
            Ok(())
        }
        Scenario::SettingsSecurity => {
            need_tabs(&tree, SettingsTab::Security)?;
            need_text(&tree, names::trust::SESSIONS)?;
            need_text(&tree, "This session")?;
            need_text(&tree, "Alice's phone")?;
            need_text(&tree, "Old laptop")?;
            let nodes = flat(&tree);
            let count = |word: &str| {
                nodes
                    .iter()
                    .filter(|n| n.name.as_deref() == Some(word))
                    .count()
            };
            // Words carry the state: two verified rows, one not verified.
            if count(names::trust::VERIFIED) != 2 || count(names::trust::NOT_VERIFIED) != 1 {
                return Err("expected two Verified rows and one Not verified row".to_owned());
            }
            need(&tree, "button", "Verify OLDLAP03")?;
            need(&tree, "button", "Sign out OLDLAP03")?;
            need(&tree, "button", "Sign out PHONE002")?;
            if has_text(&tree, names::trust::CARD_TITLE) {
                return Err("a verified session must not show the unverified card".to_owned());
            }
            need_text(&tree, names::trust::RECOVERY)?;
            need_text(&tree, "Recovery is on.")?;
            if has_button(&tree, names::profile::SIGN_OUT) {
                return Err("Sign out belongs to Account".to_owned());
            }
            Ok(())
        }
        Scenario::SettingsSecurityUnverified => {
            need_tabs(&tree, SettingsTab::Security)?;
            need_text(&tree, names::trust::CARD_TITLE)?;
            need(&tree, "button", names::trust::VERIFY_WITH_SESSION)?;
            need(&tree, "button", names::trust::ENTER_KEY)?;
            need_text(&tree, names::trust::NOT_VERIFIED)?;
            Ok(())
        }
        Scenario::SettingsNarrow => {
            need_tabs(&tree, SettingsTab::Security)?;
            // Each tab is its icon over a small label. The window is under the breakpoint, so
            // the wide list is not in the tree.
            let nodes = flat(&tree);
            let tabs = nodes.iter().filter(|n| n.role == "tab").count();
            if tabs != SettingsTab::ALL.len() {
                return Err(format!("the narrow list has {tabs} tabs"));
            }
            // Each tab is named by its label, which the tooltip shows too.
            let labels: Vec<&str> = nodes
                .iter()
                .filter(|n| n.role == "tab")
                .filter_map(|n| n.name.as_deref())
                .collect();
            let expected: Vec<&str> = SettingsTab::ALL.iter().map(|t| t.label()).collect();
            if labels != expected {
                return Err(format!("the narrow tabs are {labels:?}"));
            }
            need_text(&tree, SettingsTab::Audio.label())?;
            let (width, _) = Scenario::SettingsNarrow.size();
            let list = built
                .app
                .find_widget(Role::TabList, Some(names::settings::TABS))
                .and_then(|id| built.app.scene().layout(id))
                .ok_or("no tab list laid out")?;
            if list.rect.width > crate::theme::settings_tabs_words() + 1.0 {
                return Err(format!("the tab list is {} wide", list.rect.width));
            }
            if (width as f32) >= crate::theme::settings_tabs_fold() {
                return Err("the scenario window is not narrow".to_owned());
            }
            Ok(())
        }
        Scenario::DehydrationOff
        | Scenario::DehydrationOn
        | Scenario::DehydrationStale
        | Scenario::DehydrationUnavailable => {
            let switch = find_by_role_name(&tree, "switch", Some(names::trust::DEHYDRATION))
                .ok_or("no dehydration switch")?;
            let checked = switch.state.iter().any(|s| s == "checked");
            let on = matches!(
                scenario,
                Scenario::DehydrationOn | Scenario::DehydrationStale
            );
            if checked != on {
                return Err(format!("dehydration switch checked: {checked}"));
            }
            if scenario == Scenario::DehydrationUnavailable {
                need_disabled_as(&tree, "switch", names::trust::DEHYDRATION)?;
                need_text(&tree, "Your server does not offer this.")?;
            } else {
                assert_enabled(&tree, "switch", Some(names::trust::DEHYDRATION))?;
            }
            let stale = has(&tree, "button", "Enter recovery key");
            if stale != (scenario == Scenario::DehydrationStale) {
                return Err(format!("the refresh button shows: {stale}"));
            }
            if stale {
                need_text(&tree, "Enter your recovery key to refresh it.")?;
            }
            Ok(())
        }
        Scenario::RecoveryKey => {
            need(&tree, "dialog", names::trust::KEY_TITLE)?;
            need_text(&tree, fixtures::RECOVERY_KEY)?;
            need(&tree, "button", names::trust::COPY)?;
            need(&tree, "button", names::trust::SAVED)?;
            Ok(())
        }
        Scenario::VerificationIncoming => {
            // The request is a notice behind the home entry, and a banner over the list the
            // user is looking at says who asks. Nothing opened by itself.
            no_dialog(&tree)?;
            need(&tree, "button", &fixtures::homeserver_button_with(1))?;
            need(&tree, "button", names::trust::ACCEPT)?;
            need(&tree, "button", names::trust::DECLINE)?;
            let (notices, selection) = built.ui.with_state(|s| {
                (
                    s.active_notices().count(),
                    s.selection == gacast_core::Selection::Dms,
                )
            });
            if notices != 1 || !selection {
                return Err("one notice and the DM list should be there".to_owned());
            }
            Ok(())
        }
        Scenario::VerificationEmoji => emoji_panel(&tree),
        Scenario::VerifyPanelEmoji => {
            emoji_panel(&tree)?;
            let (width, _) = Scenario::VerifyPanelEmoji.size();
            if (width as f32) < size::dock_beside() {
                // A layout with larger sizes (Large) makes this window narrower than
                // `size::dock_beside()`: the room list steps aside for the panel, and the rail
                // stays.
                need(&tree, "button", names::sidebar::PROFILE)?;
                return panel_shares(&tree, width);
            }
            // The room stays: its timeline and composer and the rail, and the panel is a
            // region of its own at the right edge. The room list stays: this window is
            // as wide as `size::dock_beside()` or wider, so the panel sits beside the room.
            need_text(&tree, "Did the new Synapse image come up")?;
            need(&tree, "multiline_text_input", names::composer::INPUT)?;
            need(&tree, "button", "help")?;
            need(&tree, "button", names::sidebar::PROFILE)?;
            // The room header counts its members.
            need(&tree, "button", &names::people::members(5))?;
            let panel = rect_of(&built.app, Role::Group, Some(names::trust::PANEL))?;
            let composer = rect_of(
                &built.app,
                Role::MultilineTextInput,
                Some(names::composer::INPUT),
            )?;
            // The room's pane is what the rail and the list leave left of the panel: its
            // timeline is narrower by the pane's own margins.
            let timeline = rect_of(&built.app, Role::ScrollView, Some("Timeline"))?;
            let pane = panel.x - size::sidebar() - size::room_list();
            if pane < size::main_comfortable() - 0.5 || timeline.x + timeline.width > panel.x {
                return Err(format!(
                    "the room ({pane} px, timeline {timeline:?}) is narrower than {} beside \
                     the panel",
                    size::main_comfortable()
                ));
            }
            if composer.x + composer.width > panel.x + 0.5
                || panel.x + panel.width > width as f32 + 0.5
                || (panel.width - size::dock()).abs() > 0.5
            {
                return Err(format!(
                    "the panel {panel:?} squeezes the room {composer:?} or leaves the window"
                ));
            }
            Ok(())
        }
        Scenario::VerifyPanelNarrow => {
            emoji_panel(&tree)?;
            // The panel replaces the room: no timeline, no composer. The rail stays.
            need(&tree, "button", names::sidebar::PROFILE)?;
            if has_text(&tree, "Did the new Synapse image come up")
                || find_by_role_name(&tree, "multiline_text_input", Some(names::composer::INPUT))
                    .is_some()
            {
                return Err("the room shows beside the panel in a narrow window".to_owned());
            }
            let panel = rect_of(&built.app, Role::Group, Some(names::trust::PANEL))?;
            let rail = rect_of(&built.app, Role::Button, Some(names::sidebar::PROFILE))?;
            let (width, _) = Scenario::VerifyPanelNarrow.size();
            if panel.x < rail.x + rail.width
                || panel.x + panel.width > width as f32 + 0.5
                || panel.width < size::dock_narrow_min()
            {
                return Err(format!("the panel {panel:?} does not fit beside the rail"));
            }
            // The room list gives way too, so the panel keeps its minimum.
            if find_by_role_name(&tree, "button", Some("help")).is_some() {
                return Err("the room list shows beside the panel in a narrow window".to_owned());
            }
            Ok(())
        }
        Scenario::VerificationDone => {
            need(&tree, "group", names::trust::PANEL)?;
            no_dialog(&tree)?;
            need_text(&tree, names::trust::VERIFIED)?;
            need(&tree, "button", names::trust::DONE)?;
            Ok(())
        }
        Scenario::RoomListVoice => {
            // Each room for calls has its control: Leave for the call Alice is in, Join for
            // the others, the empty one too.
            need(&tree, "button", &calls::leave_in("Standup"))?;
            for room in ["Pairing", "Lounge"] {
                let join = calls::join_in(room);
                need(&tree, "button", &join)?;
                assert_enabled(&tree, "button", Some(&join))?;
            }
            if has_button(&tree, &calls::join_in("Standup")) {
                return Err("the call Alice is in is offered again".to_owned());
            }
            // The rooms for chat have none.
            if has_button(&tree, &calls::join_in("general")) {
                return Err("a room for chat offers a call from its row".to_owned());
            }
            // Lounge's menu offers the same, for the keyboard.
            need_named(&tree, calls::JOIN)
        }
        Scenario::CallAvailable => {
            // Bob is in the call, so the button carries the count and is enabled.
            let join = calls::join(1);
            need(&tree, "button", &join)?;
            assert_enabled(&tree, "button", Some(&join))?;
            // The DM row says so too, in its accessible value. Nothing says Alice is in a call.
            let row =
                find_by_role_name(&tree, "button", Some("Bob")).ok_or("missing the Bob row")?;
            let marker = crate::views::row_marker(&built.ui, 1).to_lowercase();
            if !row
                .value
                .as_deref()
                .is_some_and(|v| v.to_lowercase().contains(&marker))
            {
                return Err(format!("the Bob row says {:?}, not {marker:?}", row.value));
            }
            if has_button(&tree, calls::MUTE) || has_button(&tree, calls::LEAVE) {
                return Err("the call bar shows although Alice is in no call".to_owned());
            }
            Ok(())
        }
        Scenario::CallActive => {
            // The header does not offer joining a call Alice is in.
            if has_button(&tree, calls::JOIN) || has_button(&tree, &calls::join(3)) {
                return Err("Join call shows in the call Alice is in".to_owned());
            }
            // The call bar: Alice is muted, so the button offers Unmute.
            need(&tree, "button", calls::UNMUTE)?;
            need(&tree, "button", calls::DEAFEN)?;
            need(&tree, "button", calls::LEAVE)?;
            if has_button(&tree, calls::MUTE) {
                return Err("Mute shows although Alice is muted".to_owned());
            }
            need_text(&tree, "In call")?;
            // The dock says how long the call has run.
            need_text(&tree, CALL_RAN)?;
            // Someone else's tile has a volume button; our own has none.
            need(&tree, "button", &names::call_volume::menu("Bob"))?;
            if has_button(&tree, &names::call_volume::menu("Alice")) {
                return Err("our own tile has a volume button".to_owned());
            }
            // The call's card has the controls, once; the bar in the list column keeps the
            // call's name and time, the microphone and Leave. Counted (in the card, in the bar).
            fn count(node: &a11y::A11yNodeDump, name: &str, in_bar: bool) -> (usize, usize) {
                let in_bar =
                    in_bar || (node.role == "group" && node.name.as_deref() == Some(calls::BAR));
                let here = usize::from(node.role == "button" && node.name.as_deref() == Some(name));
                node.children.iter().map(|c| count(c, name, in_bar)).fold(
                    if in_bar { (0, here) } else { (here, 0) },
                    |(a, b), (c, d)| (a + c, b + d),
                )
            }
            for name in [calls::LEAVE, calls::UNMUTE] {
                let found = tree
                    .root
                    .as_ref()
                    .map_or((0, 0), |root| count(root, name, false));
                if found != (1, 1) {
                    return Err(format!(
                        "{name}: {found:?} in the card and the bar, one in each wanted"
                    ));
                }
            }
            // The room's row counts the same three people the call panel lists.
            let marker = crate::views::row_marker(&built.ui, 3).to_lowercase();
            let row =
                find_by_role_name(&tree, "button", Some("Bob")).ok_or("missing the Bob row")?;
            if !row
                .value
                .as_deref()
                .is_some_and(|v| v.to_lowercase().contains(&marker))
            {
                return Err(format!("the Bob row says {:?}, not {marker:?}", row.value));
            }
            // Three participants, each by name.
            for name in ["Alice", "Bob", "Carol"] {
                need_text(&tree, name)?;
            }
            // The marks under the tiles, not the word "Muted" under the muted microphone's
            // control.
            let count = |word: &str| {
                flat(&tree)
                    .iter()
                    .filter(|n| {
                        n.name.as_deref() == Some(word)
                            && !(word == calls::MUTED && n.role == "label")
                    })
                    .count()
            };
            for (word, want) in [
                (calls::SPEAKING, 1),
                (calls::MUTED, 1),
                (calls::NOT_ENCRYPTED, 1),
            ] {
                let found = count(word);
                if found != want {
                    return Err(format!(
                        "expected {want} nodes named {word:?}, found {found}"
                    ));
                }
            }
            // One device does not encrypt, so its tile warns and the call's card has no
            // Encrypted mark. The room header says Encrypted for the room.
            let said = flat(&tree)
                .iter()
                .filter(|n| n.name.as_deref() == Some(calls::ENCRYPTED))
                .count();
            if said != 1 {
                return Err("only the room header should say Encrypted".to_owned());
            }
            need(&tree, "button", &built.ui.t("call.fold"))?;
            Ok(())
        }
        Scenario::SettingsAudio => {
            need_tabs(&tree, SettingsTab::Audio)?;
            for title in [calls::MICROPHONE, calls::SPEAKERS, calls::PROCESSING] {
                need_text(&tree, title)?;
            }
            // Each kind of device is one dropdown that reads the device in use. The fixture
            // picks a microphone only.
            for (name, value) in [
                (calls::MICROPHONE, "USB Headset"),
                (calls::SPEAKERS, calls::SYSTEM_DEFAULT),
            ] {
                let node = find_by_role_name(&tree, "combo_box", Some(name))
                    .ok_or_else(|| format!("missing dropdown named {name:?}"))?;
                if node.value.as_deref() != Some(value) {
                    return Err(format!("{name} reads {:?}, expected {value:?}", node.value));
                }
            }
            // Closed lists show no options.
            if find_by_role_name(&tree, "list_box_option", None).is_some() {
                return Err("a closed dropdown shows its options".to_owned());
            }
            Ok(())
        }
        Scenario::AudioCallServer => {
            need_tabs(&tree, SettingsTab::Audio)?;
            need(&tree, "text_input", calls::CALL_SERVER)?;
            need(&tree, "button", calls::SAVE_SERVER)?;
            need_text(&tree, AUDIO_NOTE)?;
            let field = find_by_role_name(&tree, "text_input", Some(calls::CALL_SERVER))
                .ok_or("missing the Call server field")?;
            if field.value.as_deref() != Some("https://call.example.org") {
                return Err(format!("the Call server field shows {:?}", field.value));
            }
            if !fully_visible(&built.app, Role::Label, Some(AUDIO_NOTE))? {
                return Err("the note under Call server is cut off".to_owned());
            }
            if !fully_visible(&built.app, Role::Button, Some(calls::SAVE_SERVER))? {
                return Err("Save call server is outside the visible scroll rect".to_owned());
            }
            Ok(())
        }
        Scenario::NoiseSettings => {
            need_tabs(&tree, SettingsTab::Audio)?;
            for name in [
                calls::NOISE_SUPPRESSION,
                calls::ECHO_CANCELLATION,
                calls::GAIN_CONTROL,
            ] {
                need(&tree, "switch", name)?;
            }
            need_text(&tree, NOISE_BACKEND)?;
            need_text(&tree, "Removes background noise from your voice.")?;
            need_text(
                &tree,
                "Keeps what your speakers play out of your microphone.",
            )?;
            need_text(&tree, "Brings your voice to a steady level")?;
            for (name, on) in [
                (calls::NOISE_SUPPRESSION, true),
                (calls::ECHO_CANCELLATION, false),
                (calls::GAIN_CONTROL, true),
            ] {
                let node = find_by_role_name(&tree, "switch", Some(name))
                    .ok_or_else(|| format!("missing the {name} switch"))?;
                let checked = node.state.iter().any(|s| s == "checked");
                if checked != on {
                    return Err(format!(
                        "{name} should be {} but its state is {:?}",
                        if on { "on" } else { "off" },
                        node.state
                    ));
                }
            }
            for (role, name) in [
                (Role::Switch, calls::NOISE_SUPPRESSION),
                (Role::Switch, calls::ECHO_CANCELLATION),
                (Role::Switch, calls::GAIN_CONTROL),
                (Role::Label, NOISE_BACKEND),
            ] {
                if !fully_visible(&built.app, role, Some(name))? {
                    return Err(format!("{name} is outside the visible scroll rect"));
                }
            }
            Ok(())
        }
        Scenario::AudioMicTest => {
            need_tabs(&tree, SettingsTab::Audio)?;
            need(&tree, "button", calls::STOP_TEST)?;
            need_text(&tree, calls::METER_INPUT)?;
            need_text(&tree, calls::METER_OUTPUT)?;
            if !built.ui.shows_mic_meter() {
                return Err("the host is not told to draw the meter".to_owned());
            }
            Ok(())
        }
        Scenario::EchoSetup
        | Scenario::EchoSetupRunning
        | Scenario::EchoSetupOthers
        | Scenario::EchoSetupDetails => {
            let ui = &built.ui;
            need_tabs(&tree, SettingsTab::Audio)?;
            // The page is a step under the tab: the crumb of the tab leads back to it.
            need(&tree, "button", &ui.tab_label(SettingsTab::Audio))?;
            need(&tree, "label", &ui.t("echo.title"))?;
            need_text(&tree, &ui.f("echo.microphone", &[("name", &"USB Headset")]))?;
            need_text(
                &tree,
                &ui.f("echo.speakers", &[("name", &"Built-in Speakers")]),
            )?;
            // The profile opens with its verdict; the numbers wait behind Details.
            let measured = [
                ui.t("echo.speaker.left"),
                ui.t("echo.speaker.right"),
                ui.t("echo.change.stronger"),
            ];
            if scenario == Scenario::EchoSetupDetails {
                for words in &measured {
                    need_text(&tree, words)?;
                }
            } else if has_text(&tree, &measured[0]) {
                return Err("the measured numbers show with Details closed".to_owned());
            }
            if scenario == Scenario::EchoSetupRunning {
                need(&tree, "button", names::echo::CANCEL)?;
                need_text(&tree, &ui.f("echo.step.check", &[("n", &2)]))?;
                // The old profile makes way while the run measures again.
                need_text(&tree, &ui.t("echo.profile_running"))?;
            } else {
                need_text(&tree, &ui.f("echo.verdict.good", &[("db", &28)]))?;
                need(&tree, "button", names::echo::START)?;
                need(&tree, "button", names::echo::REMOVE)?;
            }
            // The other setups' profiles, each with its own remove button.
            need(&tree, "label", &ui.t("echo.others"))?;
            need_text(&tree, &ui.t("echo.other_unheard"))?;
            need_text(&tree, &ui.f("echo.other_removes", &[("db", &24)]))?;
            need(
                &tree,
                "button",
                &names::echo::remove_other("Built-in Microphone", "Built-in Speakers"),
            )?;
            need(
                &tree,
                "button",
                &names::echo::remove_other("USB Headset", "USB Headset"),
            )?;
            Ok(())
        }
        Scenario::AudioGateMeter => {
            need_tabs(&tree, SettingsTab::Audio)?;
            need_text(&tree, calls::METER_GATE)?;
            need_text(&tree, "Closed")?;
            Ok(())
        }
        Scenario::AudioDenoiseDevice => {
            let uhd = gacast_core::GpuDevice {
                name: "Intel UHD 770".to_owned(),
                kind: gacast_core::GpuKind::Integrated,
            };
            let choices = [
                "Automatic".to_owned(),
                "CPU".to_owned(),
                calls::gpu(&built.ui, &uhd),
                "NVIDIA GeForce RTX 4070 (dedicated)".to_owned(),
            ];
            need_tabs(&tree, SettingsTab::Audio)?;
            need(&tree, "group", calls::DENOISE_DEVICE)?;
            for choice in &choices {
                need(&tree, "radio", &calls::denoise_choice(choice))?;
            }
            // One line of state: the reason. The chosen row says what runs in its place.
            need_text(&tree, DENOISE_REASON)?;
            if has_text(&tree, DENOISE_BACKEND) {
                return Err("two lines of state under the device list".to_owned());
            }
            // The saved choice stays checked while the CPU runs in its place.
            let saved = find_by_role_name(
                &tree,
                "radio",
                Some(&calls::denoise_choice(&calls::gpu(&built.ui, &uhd))),
            )
            .ok_or("missing the saved GPU")?;
            if !saved.state.iter().any(|s| s == "checked") {
                return Err("the saved GPU is not checked".to_owned());
            }
            for (role, name) in [
                (Role::Label, calls::DENOISE_DEVICE.to_owned()),
                (Role::Radio, calls::denoise_choice("Automatic")),
                (Role::Radio, calls::denoise_choice("CPU")),
                (Role::Label, DENOISE_REASON.to_owned()),
            ] {
                if !fully_visible(&built.app, role, Some(&name))? {
                    return Err(format!("{name} is outside the visible scroll rect"));
                }
            }
            Ok(())
        }
        Scenario::CallVideo => {
            // The tiles are named images that draw pixels.
            let tiles = [
                video::camera_tile("Bob"),
                video::camera_tile("Carol"),
                video::screen_tile("Bob"),
            ];
            for name in &tiles {
                need_picture(&built.app, name)?;
            }
            // The share is the large tile and comes first.
            let screen = rect_of(&built.app, Role::Image, Some(&video::screen_tile("Bob")))?;
            let camera = rect_of(&built.app, Role::Image, Some(&video::camera_tile("Carol")))?;
            if screen.width <= camera.width || screen.y >= camera.y {
                return Err(format!(
                    "the screen {screen:?} is not the large first tile {camera:?}"
                ));
            }
            // Alice's camera is off: no picture of hers, and her own avatar tile stands first in
            // the row of the other tiles, with her name under it.
            for name in [
                video::OWN_CAMERA.to_owned(),
                video::camera_tile("Alice"),
                video::screen_tile("Alice"),
            ] {
                if find_by_role_name(&tree, "image", Some(&name)).is_some() {
                    return Err(format!("unexpected tile {name:?}"));
                }
            }
            // Two to a row beside the screen: hers first, then Bob's.
            let camera = rect_of(&built.app, Role::Image, Some(&video::camera_tile("Bob")))?;
            if camera.x <= screen.x + screen.width {
                return Err(format!(
                    "the people {camera:?} are not beside the screen {screen:?}"
                ));
            }
            let own = rect_of(&built.app, Role::Label, Some("Alice (you)"))?;
            let under = camera.y + camera.height;
            if (own.y - under).abs() > 40.0 || own.x >= camera.x {
                return Err(format!(
                    "our own tile caption {own:?} is not first under the row of {camera:?}"
                ));
            }
            // A caption never grows wider than its tile.
            let long = rect_of(&built.app, Role::Label, Some(LONG_NAME))?;
            if long.width > size::tile_w() {
                return Err(format!("the caption {long:?} is wider than a tile"));
            }
            let share = rect_of(&built.app, Role::Label, Some(&video::screen_tile("Bob")))?;
            if share.width > screen.width {
                return Err(format!("the caption {share:?} is wider than its tile"));
            }
            // The room's row counts the four people in the call.
            let marker = crate::views::row_marker(&built.ui, 4).to_lowercase();
            let row =
                find_by_role_name(&tree, "button", Some("Bob")).ok_or("missing the Bob row")?;
            if !row
                .value
                .as_deref()
                .is_some_and(|v| v.to_lowercase().contains(&marker))
            {
                return Err(format!("the Bob row says {:?}, not {marker:?}", row.value));
            }
            // The bar offers to turn the camera back on and to share.
            need(&tree, "button", video::CAMERA_ON)?;
            need(&tree, "button", video::SHARE)?;
            if has_button(&tree, video::STOP_SHARE) {
                return Err("Stop sharing shows although Alice shares nothing".to_owned());
            }
            // Bob speaks, Carol is muted, in words on their tiles.
            need_text(&tree, calls::SPEAKING)?;
            need_text(&tree, calls::MUTED)?;
            Ok(())
        }
        Scenario::CallWide => {
            let screen = rect_of(&built.app, Role::Image, Some(&video::screen_tile("Bob")))?;
            // The call has the room: the share is larger than it is over the chat.
            if screen.width <= size::screen_w() {
                return Err(format!("the shared screen {screen:?} did not grow"));
            }
            // The chat is a column to the right of the call, not under it.
            let composer = rect_of(
                &built.app,
                Role::MultilineTextInput,
                Some(names::composer::INPUT),
            )?;
            if composer.x < screen.x + screen.width || composer.width > size::chat_side() {
                return Err(format!(
                    "the composer {composer:?} is not beside the screen {screen:?}"
                ));
            }
            for name in [video::camera_tile("Bob"), video::camera_tile("Carol")] {
                let tile = rect_of(&built.app, Role::Image, Some(&name))?;
                if tile.y + tile.height > WIDE_HEIGHT as f32 {
                    return Err(format!("{name} {tile:?} is under the window's edge"));
                }
            }
            // The chat column has the room's name at its top and no line about loading.
            let title = built.ui.header_key().name;
            let titles = flat(&tree)
                .into_iter()
                .filter(|n| n.role == "label" && n.name.as_deref() == Some(title.as_str()))
                .count();
            if titles < 2 {
                return Err(format!("the chat column has no header named {title:?}"));
            }
            // The chat beside the call shows its history.
            need_text(&tree, "Can you push the fix today?")?;
            // Alice's microphone is open, so the control shows its level.
            need(&tree, "button", calls::MUTE)?;
            if !built.ui.shows_mic_level() {
                return Err("the microphone level does not show in an open call".to_owned());
            }
            Ok(())
        }
        Scenario::CallTheater | Scenario::CallTheaterNoChat => {
            // The room list is gone: the call's card starts right of the rail. Its tiles
            // stand in the middle of the card.
            if has_role_named(&tree, "group", calls::BAR) {
                return Err("the room list and its call bar show in theater mode".to_owned());
            }
            let title = rect_of(
                &built.app,
                Role::Label,
                Some(&built.ui.t("call.participants")),
            )?;
            if title.x > size::sidebar() + size::room_list() / 2.0 {
                return Err(format!(
                    "the call's title {title:?} does not start by the rail"
                ));
            }
            let screen = rect_of(&built.app, Role::Image, Some(&video::screen_tile("Bob")))?;
            // The call has its own controls, since the call bar went with the list.
            need(&tree, "button", calls::MUTE)?;
            need(&tree, "button", calls::LEAVE)?;
            need(&tree, "button", calls::LEAVE_THEATER)?;
            // The controls are one group in the middle of the card, Leave at its end.
            let mute = rect_of(&built.app, Role::Button, Some(calls::MUTE))?;
            let leave = rect_of(&built.app, Role::Button, Some(calls::LEAVE))?;
            let pane = (WIDE_WIDTH as f32 + size::sidebar()) / 2.0;
            let middle = (mute.x + leave.x + leave.width) / 2.0;
            if leave.x < mute.x
                || leave.x - mute.x > 8.0 * size::call_button()
                || (middle - pane).abs() > size::call_button()
            {
                return Err(format!(
                    "the controls from {mute:?} to {leave:?} are not one group in the middle"
                ));
            }
            // Without the chat the tiles take the card's width: no blank column beside the
            // people. With it the height is the limit, and the tiles stand in the middle.
            let carol = rect_of(&built.app, Role::Image, Some(&video::camera_tile("Carol")))?;
            if scenario == Scenario::CallTheaterNoChat && carol.width <= size::tile_w() {
                return Err(format!("Carol's tile {carol:?} did not grow with the card"));
            }
            need_text(&tree, CALL_RAN)?;
            let composer = has_role_named(&tree, "multiline_text_input", names::composer::INPUT);
            if scenario == Scenario::CallTheater {
                need(&tree, "button", calls::HIDE_CHAT)?;
                let composer = rect_of(
                    &built.app,
                    Role::MultilineTextInput,
                    Some(names::composer::INPUT),
                )?;
                if composer.y < screen.y + screen.height {
                    return Err(format!(
                        "the composer {composer:?} is not under the screen {screen:?}"
                    ));
                }
                if composer.y + composer.height > WIDE_HEIGHT as f32 {
                    return Err(format!(
                        "the composer {composer:?} is under the window's edge"
                    ));
                }
            } else {
                need(&tree, "button", calls::SHOW_CHAT)?;
                if composer {
                    return Err("the chat shows although it is hidden".to_owned());
                }
            }
            for name in [video::camera_tile("Bob"), video::camera_tile("Carol")] {
                let tile = rect_of(&built.app, Role::Image, Some(&name))?;
                if tile.y + tile.height > WIDE_HEIGHT as f32 {
                    return Err(format!("{name} {tile:?} is under the window's edge"));
                }
            }
            Ok(())
        }
        Scenario::CallFocus => {
            let carol = rect_of(&built.app, Role::Image, Some(&video::camera_tile("Carol")))?;
            let screen = rect_of(&built.app, Role::Image, Some(&video::screen_tile("Bob")))?;
            if carol.width <= screen.width {
                return Err(format!(
                    "Carol's camera {carol:?} is not larger than the screen {screen:?}"
                ));
            }
            need(
                &tree,
                "button",
                &video::unfocus(&video::camera_tile("Carol")),
            )?;
            need(&tree, "button", &calls::full(&video::camera_tile("Carol")))?;
            Ok(())
        }
        Scenario::CallFull => {
            let screen = rect_of(&built.app, Role::Image, Some(&video::screen_tile("Bob")))?;
            // Edge to edge: the rail and the pane's padding are gone.
            if screen.x > size::RULE || screen.width < WIDE_WIDTH as f32 - 8.0 {
                return Err(format!("the screen {screen:?} does not fill the window"));
            }
            if has_role_named(&tree, "button", names::sidebar::EXPLORE) {
                return Err("the rail shows beside the whole-window picture".to_owned());
            }
            for name in [video::camera_tile("Bob"), video::camera_tile("Carol")] {
                if rect_of(&built.app, Role::Image, Some(&name)).is_ok() {
                    return Err(format!(
                        "{name} shows beside the screen in the whole window"
                    ));
                }
            }
            need(&tree, "button", calls::LEAVE_FULL)?;
            need(&tree, "button", calls::MUTE)?;
            if has_role_named(&tree, "group", calls::BAR) {
                return Err("the room list shows beside the whole-window picture".to_owned());
            }
            Ok(())
        }
        Scenario::CallVolumeMenu => {
            let name = names::call_volume::menu("Bob");
            need(&tree, "menu", &name)?;
            need(&tree, "slider", &names::call_volume::slider("Bob"))?;
            need(&tree, "menu_item", names::call_volume::MUTE)?;
            // The menu opens under its button or beside it, a gap off it, inside the window:
            // over it, it covered the tile whose volume it sets.
            let button = rect_of(&built.app, Role::Button, Some(&name))?;
            let menu = rect_of(&built.app, Role::Menu, Some(&name))?;
            let under = menu.y >= button.y + button.height + 1.0;
            let beside =
                menu.x >= button.x + button.width + 1.0 || menu.x + menu.width <= button.x - 1.0;
            if !(under || beside) || menu.x + menu.width > WIDTH as f32 {
                return Err(format!(
                    "the menu {menu:?} is not under or beside its button {button:?}"
                ));
            }
            let tile = rect_of(&built.app, Role::Button, Some(&video::focus("Bob")))?;
            let picture_foot = tile.y + tile.height - size::glyph_nav();
            if menu.y < picture_foot && menu.x < tile.x + tile.width && menu.x + menu.width > tile.x
            {
                return Err(format!("the menu {menu:?} covers Bob's tile {tile:?}"));
            }
            Ok(())
        }
        Scenario::CallNarrow => {
            // The triangle, named "Not encrypted", inside Carol's tile; the card's title line
            // says it in words. Her tile is as tall as Bob's: a line of its own under her name
            // made the row ragged.
            let mark = rect_of(&built.app, Role::Image, Some(calls::NOT_ENCRYPTED))?;
            let tile = rect_of(&built.app, Role::Button, Some(&video::focus("Carol")))?;
            if mark.x < tile.x || mark.x + mark.width > tile.x + tile.width + 1.0 {
                return Err(format!(
                    "\"Not encrypted\" {mark:?} is not inside Carol's tile {tile:?}"
                ));
            }
            let bob = rect_of(&built.app, Role::Button, Some(&video::focus("Bob")))?;
            // Bob speaks: his button stands inside the green ring, a ring's width in.
            if (bob.height + size::RING_WIDTH - tile.height).abs() > 1.0 {
                return Err(format!(
                    "Carol's tile {tile:?} is not as tall as Bob's {bob:?}"
                ));
            }
            need_text(&tree, &built.ui.t("call.partly_encrypted"))?;
            Ok(())
        }
        Scenario::CallSearch | Scenario::CallSearchNarrow => check_call_search(scenario, built),
        Scenario::RoomHistoryLoading | Scenario::RoomHistoryFailed => {
            // The room's start shows only once its first event is in.
            if find_by_role_name(&tree, "label", Some(crate::views::timeline::names::START))
                .is_some()
            {
                return Err("the room's start shows while older messages may exist".to_owned());
            }
            let asked = Command::LoadOlder {
                room: fixtures::room_id("help"),
            };
            if !built.sink.commands().contains(&asked) {
                return Err("the first message in view asked for no older ones".to_owned());
            }
            if scenario == Scenario::RoomHistoryLoading {
                need_text(&tree, crate::views::timeline::names::LOADING_OLDER)
            } else {
                need(&tree, "button", crate::views::timeline::names::OLDER_RETRY)
            }
        }
        Scenario::CallVideoNarrow => {
            let screen = rect_of(&built.app, Role::Image, Some(&video::screen_tile("Bob")))?;
            // People's tiles would be narrower than a face reads: they are name chips under
            // or beside the screen, and the screen takes the card's width the height allows.
            // A strip of tiles 64 px wide showed nobody and kept the screen at 128 px.
            if find_by_role_name(&tree, "image", Some(&video::camera_tile("Bob"))).is_some() {
                return Err("Bob shows as a tile, not as a name chip".to_owned());
            }
            let chip = |name: &str| {
                rect_of(
                    &built.app,
                    Role::Button,
                    Some(&video::focus(&video::camera_tile(name))),
                )
            };
            let (bob, carol) = (chip("Bob")?, chip("Carol")?);
            if bob.y < screen.y + screen.height && bob.x < screen.x + screen.width {
                return Err(format!("Bob's chip {bob:?} is on the screen {screen:?}"));
            }
            if screen.width < 1.5 * size::thumb_w() {
                return Err(format!("the screen {screen:?} is still small"));
            }
            if bob.height >= size::thumb_h() {
                return Err(format!("Bob's chip {bob:?} is as high as a tile"));
            }
            // Bob speaks and Carol is muted: their chips say so.
            let names = flatten_names(&tree);
            for mark in [built.ui.t("call.speaking"), built.ui.t("call.muted")] {
                if !names.contains(&mark) {
                    return Err(format!("no chip says {mark:?}"));
                }
            }
            // The card keeps to about half of the window, and the chat has 200 px or more.
            let composer = rect_of(
                &built.app,
                Role::MultilineTextInput,
                Some(names::composer::INPUT),
            )?;
            let bottom = (carol.y + carol.height).max(screen.y + screen.height);
            let people_end = bottom + 2.0 * crate::theme::space::xl();
            let tiles = bottom - screen.y;
            if tiles > HEIGHT as f32 * 0.4 {
                return Err(format!(
                    "the tiles are {tiles} high, over two fifths of the window"
                ));
            }
            if composer.y + composer.height - people_end < 200.0 {
                return Err(format!(
                    "the chat from {people_end} to {composer:?} has under 200 px"
                ));
            }
            // The card ends a padding under the word under Leave, and the messages between it
            // and the line of who is typing over the composer keep 160 pixels at least.
            let word = rect_of(
                &built.app,
                Role::Label,
                Some(&built.ui.t("call.label.leave")),
            )?;
            let card_end = word.y + word.height + crate::theme::space::l();
            if composer.y - size::typing_line() - card_end < 160.0 - 1.0 {
                return Err(format!(
                    "the chat from the card's end {card_end} to {composer:?} is too low"
                ));
            }
            Ok(())
        }
        Scenario::ScreenPicker => {
            need(&tree, "dialog", video::PICKER_TITLE)?;
            need(&tree, "button", &video::share_source("Screen 1"))?;
            need(&tree, "button", &video::share_source("Terminal window"))?;
            need(&tree, "button", video::PICKER_CANCEL)?;
            need(&tree, "button", video::PICKER_SHARE)?;
            // A card is chosen, so nothing says that Share waits for one.
            if has_text(&tree, &built.ui.t("video.picker_none")) {
                return Err("the picker still says nothing is chosen".to_owned());
            }
            if built.sink.commands().last() != Some(&Command::StartScreenShare(None)) {
                return Err(format!(
                    "Share screen sent {:?}, not StartScreenShare(None)",
                    built.sink.commands()
                ));
            }
            Ok(())
        }
        Scenario::VideoSettings => {
            need_tabs(&tree, SettingsTab::Audio)?;
            need(&tree, "combo_box", calls::CAMERA)?;
            need(&tree, "button", video::HIDE_PREVIEW)?;
            need_picture(&built.app, video::PREVIEW)?;
            if !fully_visible(&built.app, Role::Image, Some(video::PREVIEW))? {
                return Err("the preview is outside the visible scroll rect".to_owned());
            }
            if built.sink.commands() != [Command::PreviewCamera(true)] {
                return Err(format!("Show preview sent {:?}", built.sink.commands()));
            }
            Ok(())
        }
        Scenario::VerifyQrShow => {
            need(&tree, "group", names::trust::PANEL)?;
            no_dialog(&tree)?;
            need_text(&tree, names::trust::SCAN_THIS)?;
            need_named_image(&tree, names::trust::QR_CODE)?;
            need(&tree, "button", names::trust::OTHER_WAYS)?;
            need(&tree, "button", names::trust::CANCEL_FLOW)?;
            if has_button(&tree, names::trust::SHOW_QR) {
                return Err("Show QR code shows while the code is on screen".to_owned());
            }
            Ok(())
        }
        Scenario::VerifyQrScan => {
            need(&tree, "group", names::trust::PANEL)?;
            no_dialog(&tree)?;
            need_picture(&built.app, video::SCAN_VIEW)?;
            need(&tree, "button", names::trust::STOP_SCANNING)?;
            for camera in ["Integrated Camera", "USB Webcam"] {
                need(&tree, "radio", &video::camera(camera))?;
            }
            if built.sink.commands() != [Command::StartQrScan(gacast_core::QrPurpose::Verification)]
            {
                return Err(format!("Scan their code sent {:?}", built.sink.commands()));
            }
            Ok(())
        }
        Scenario::LockScreen => {
            only_the_lock_screen(built, &tree)?;
            need_text(&tree, names::lock::TITLE)?;
            need_text(&tree, names::lock::SCREEN_FINGERPRINT)?;
            need(&tree, "button", names::lock::UNLOCK)?;
            assert_enabled(&tree, "button", Some(names::lock::UNLOCK))?;
            need(&tree, "button", names::lock::USE_PASSPHRASE)?;
            if find_by_role_name(&tree, "password_input", Some(names::lock::PASSPHRASE)).is_some() {
                return Err("the passphrase field waits for Use lock passphrase".to_owned());
            }
            if has_text(&tree, names::lock::IN_CALL) {
                return Err("no call, so no call controls".to_owned());
            }
            Ok(())
        }
        Scenario::LockError => {
            only_the_lock_screen(built, &tree)?;
            need_text(&tree, "Fingerprint did not match")?;
            assert_enabled(&tree, "button", Some(names::lock::UNLOCK))?;
            if built.sink.commands() != [Command::Unlock] {
                return Err(format!("Unlock sent {:?}", built.sink.commands()));
            }
            Ok(())
        }
        Scenario::LockPassphrase => {
            only_the_lock_screen(built, &tree)?;
            need(&tree, "password_input", names::lock::PASSPHRASE)?;
            need(&tree, "button", names::lock::UNLOCK_PASSPHRASE)?;
            if has_button(&tree, names::lock::USE_PASSPHRASE) {
                return Err("the fallback button goes once the field is open".to_owned());
            }
            if !built.sink.commands().is_empty() {
                return Err("typing sends nothing".to_owned());
            }
            Ok(())
        }
        Scenario::LockInCall => {
            only_the_lock_screen(built, &tree)?;
            need_text(&tree, names::lock::IN_CALL)?;
            // The card stands in the middle of the window, down as well as across.
            let title = rect_of(&built.app, Role::Label, Some(names::lock::TITLE))?;
            let last = rect_of(&built.app, Role::Button, Some(names::lock::HANG_UP))?;
            let (m, l) = (crate::theme::space::m(), crate::theme::space::l());
            let top = title.y - size::ACTION - m - l;
            let bottom = last.y + last.height + l;
            if ((top + bottom) / 2.0 - HEIGHT as f32 / 2.0).abs() > crate::theme::space::xl() {
                return Err(format!(
                    "the lock card from {top} to {bottom} is not in the middle of the window"
                ));
            }
            // The fixture's call has us muted.
            need(&tree, "button", names::lock::UNMUTE)?;
            need(&tree, "button", names::lock::HANG_UP)?;
            for name in ["Bob", "Carol"] {
                if has_text(&tree, name) {
                    return Err(format!("{name:?} shows on the lock screen"));
                }
            }
            Ok(())
        }
        Scenario::SettingsSecurityLock => {
            need_tabs(&tree, SettingsTab::Lock)?;
            need_text(&tree, names::lock::CARD)?;
            need(&tree, "switch", names::lock::SWITCH)?;
            need_text(&tree, &names::lock::method_line(Some("Fingerprint"), true))?;
            let last_idle = names::lock::idle_label(60);
            lock_card_shows(built, &lock_card_controls(&last_idle))?;
            need(&tree, "group", names::lock::IDLE)?;
            let nodes = flat(&tree);
            let radios: Vec<_> = nodes.iter().filter(|n| n.role == "radio").collect();
            let on: Vec<_> = radios
                .iter()
                .filter(|n| n.state.iter().any(|s| s == "checked"))
                .filter_map(|n| n.name.as_deref())
                .collect();
            if on != [names::lock::idle_label(15)] {
                return Err(format!("checked idle choices: {on:?}"));
            }
            for minutes in gacast_core::IDLE_CHOICES {
                need(&tree, "radio", &names::lock::idle_label(minutes))?;
            }
            need(&tree, "button", names::lock::LOCK_NOW)?;
            need(&tree, "button", names::lock::CHANGE_PASSPHRASE)?;
            need(&tree, "button", names::lock::REMOVE_PASSPHRASE)?;
            need(&tree, "password_input", names::lock::NEW_PASSPHRASE)?;
            need(&tree, "password_input", names::lock::CONFIRM_PASSPHRASE)?;
            Ok(())
        }
        Scenario::SettingsAccountPasswordBrowser => {
            need_tabs(&tree, SettingsTab::Account)?;
            need_text(&tree, names::profile::PASSWORD)?;
            need_text(&tree, PASSWORD_PAGE)?;
            need(&tree, "button", names::profile::OPEN_AGAIN)?;
            need(&tree, "button", names::profile::STOP_WAITING)?;
            // The new password is on its way: there is nothing left to type or submit.
            if has_button(&tree, names::profile::CHANGE_PASSWORD) {
                return Err("Change password shows while the browser is open".to_owned());
            }
            if find_by_role_name(&tree, "password_input", None).is_some() {
                return Err("a password field shows while the browser is open".to_owned());
            }
            let sent = built.sink.commands();
            match sent.as_slice() {
                [Command::ChangePassword { current: None, .. }] => Ok(()),
                other => Err(format!("an sso account sends no old password: {other:?}")),
            }
        }
        Scenario::SettingsAccountDownload => {
            need_tabs(&tree, SettingsTab::Account)?;
            need_text(&tree, names::profile::DATA)?;
            need_text(&tree, "The file is not encrypted.")?;
            need_text(&tree, DOWNLOAD_PATH)?;
            need(&tree, "button", names::profile::DOWNLOAD_AGAIN)?;
            if has_button(&tree, names::profile::CANCEL_DOWNLOAD) {
                return Err("a finished download cannot be cancelled".to_owned());
            }
            for (role, name) in [
                (Role::Label, DOWNLOAD_PATH),
                (Role::Button, names::profile::DOWNLOAD_AGAIN),
            ] {
                if !fully_visible(&built.app, role, Some(name))? {
                    return Err(format!("{name} is outside the visible scroll rect"));
                }
            }
            Ok(())
        }
        Scenario::SettingsAccountIdentity
        | Scenario::SettingsAccountIdentityAvatar
        | Scenario::SettingsAccountIdentitySaving
        | Scenario::SettingsAccountIdentityError => check_identity(scenario, &tree, built),
        Scenario::SettingsAccountDeactivate => {
            need_text(&tree, names::account::DEACTIVATE)?;
            need_text(&tree, "This cannot be undone")?;
            need(&tree, "password_input", names::account::PASSWORD)?;
            need(&tree, "button", names::account::CONFIRM)?;
            need_disabled_as(&tree, "button", names::account::CONFIRM)?;
            if built.ui.erase() {
                return Err("Erase my messages is on before the user chose it".to_owned());
            }
            Ok(())
        }
        Scenario::SettingsAccountDeactivateOauth => {
            need_text(&tree, DEACTIVATE_PAGE)?;
            need(&tree, "button", names::account::OPEN_PAGE)?;
            if find_by_role_name(&tree, "password_input", None).is_some() {
                return Err("an OAuth account has no password to give".to_owned());
            }
            match built.sink.commands().last() {
                Some(Command::ManageDeactivate) => Ok(()),
                other => Err(format!("Open account page sent {other:?}")),
            }
        }
        Scenario::SettingsAccountThreepidsEmpty => {
            need_text(&tree, names::account::THREEPIDS)?;
            need_text(&tree, names::account::NONE)?;
            need(&tree, "button", names::account::SEND_LINK)
        }
        Scenario::SettingsAccountThreepids => {
            need_text(&tree, SCENARIO_EMAIL)?;
            need_text(&tree, "4915112345678")?;
            need(&tree, "button", &names::account::remove(SCENARIO_EMAIL))?;
            need(&tree, "button", &names::account::remove("4915112345678"))
        }
        Scenario::SettingsAccountEmailSending => {
            need_text(&tree, "Sending verification link")?;
            match built.sink.commands().last() {
                Some(Command::RequestEmailToken { email }) if email == SCENARIO_EMAIL => Ok(()),
                other => Err(format!("Send link sent {other:?}")),
            }
        }
        Scenario::SettingsAccountEmailSent => {
            need_text(&tree, SCENARIO_EMAIL)?;
            need(&tree, "password_input", names::account::EMAIL_PASSWORD)?;
            need(&tree, "button", names::account::CLICKED)
        }
        Scenario::SettingsAccountEmailFailed => {
            need_text(
                &tree,
                "That link has expired, so no address is linked yet. Send a new one.",
            )?;
            need(&tree, "button", names::account::SEND_LINK)
        }
        Scenario::SettingsGeneral => check_general(&tree, built),
        Scenario::SettingsLogs
        | Scenario::SettingsLogsFiltered
        | Scenario::SettingsLogsLoading
        | Scenario::SettingsLogsNoMatch => check_logs(scenario, &tree, built),
        Scenario::SettingsUpdates | Scenario::SettingsUpdatesUnsupported => {
            check_tabs(&tree, built, SettingsTab::General)?;
            need_text(&tree, "Updates")?;
            if scenario == Scenario::SettingsUpdates {
                need_text(&tree, "gacast 0.2.0 is available.")?;
                need(&tree, "button", names::settings::CHECK_UPDATES)?;
                need(&tree, "button", names::settings::INSTALL_UPDATE)?;
                need(&tree, "switch", names::settings::UPDATE_CHECK)?;
                need(&tree, "switch", names::settings::UPDATE_AUTO)?;
            } else {
                need_text(&tree, &built.ui.t("settings.updates.unsupported"))?;
                if has_button(&tree, names::settings::CHECK_UPDATES) {
                    return Err("a build without updates offers Check now".to_owned());
                }
            }
            check_update_card(scenario, &tree, &built.ui)
        }
        Scenario::SettingsAppearance => check_appearance(&tree, built),
        Scenario::LayoutEditor | Scenario::LayoutEditorNarrow => {
            check_layout_editor(scenario, &tree, built)
        }
        Scenario::LayoutImportError => check_layout_import_error(&tree, built),
        Scenario::SettingsChangelog => {
            check_changelog(&tree, built)?;
            let version = built
                .ui
                .f("changelog.version", &[("version", &changelog::APP_VERSION)]);
            for name in [names::changelog::CARD, version.as_str()] {
                if !fully_visible(&built.app, Role::Label, Some(name))? {
                    return Err(format!("{name} is outside the visible scroll rect"));
                }
            }
            Ok(())
        }
        Scenario::SettingsLicenses => {
            check_licenses(&tree, built)?;
            // The tab opens on the parts, the filter and the start of the list, every group
            // closed.
            let first = licenses::groups()[0].license.as_str();
            for (role, name) in [
                (Role::Label, names::licenses::CARD),
                (Role::Label, names::licenses::MODEL),
                (Role::Label, names::licenses::LIBRARIES),
                (Role::TextInput, names::licenses::FILTER),
                (Role::Button, first),
            ] {
                if !fully_visible(&built.app, role, Some(name))? {
                    return Err(format!("{name} is outside the visible scroll rect"));
                }
            }
            Ok(())
        }
        Scenario::SettingsLicensesEnd => {
            check_licenses(&tree, built)?;
            // The scenario is at the end of the list with the last group open: the last
            // library of it lies fully inside the pane.
            let last = licenses::groups()
                .last()
                .expect("one license group")
                .members
                .last()
                .expect("one library in the group")
                .member_name();
            if !fully_visible(&built.app, Role::Label, Some(&last))? {
                return Err(format!("{last} is outside the visible scroll rect"));
            }
            Ok(())
        }
        Scenario::SetupLanguage
        | Scenario::SetupAppearance
        | Scenario::SetupSignIn
        | Scenario::SetupDone
        | Scenario::SetupNarrow => check_setup(scenario, &tree, built),
        // Checked by `check_leave_invite` above.
        Scenario::RoomLeave
        | Scenario::RoomLeaveLastAdmin
        | Scenario::RoomLeavePrivate
        | Scenario::SpaceMenu
        | Scenario::SpaceLeave
        | Scenario::SpaceSettings
        | Scenario::SpaceSettingsAccess
        | Scenario::SpaceSettingsEdited
        | Scenario::SpaceSettingsSaved
        | Scenario::RoomInvite
        | Scenario::RoomInviteResults
        | Scenario::RoomInvitePreview
        | Scenario::RoomInviteFailed => Ok(()),
        Scenario::RoomSettingsAdmin
        | Scenario::RoomSettingsMember
        | Scenario::RoomSettingsEncryption
        | Scenario::RoomSettingsSaveError
        | Scenario::RoomSettingsAccess
        | Scenario::RoomSettingsAddresses
        | Scenario::RoomSettingsMessages => check_room_settings(scenario, &tree),
        Scenario::SettingsKeysExport
        | Scenario::SettingsKeysExportMismatch
        | Scenario::SettingsKeysExportRunning
        | Scenario::SettingsKeysImport
        | Scenario::SettingsKeysImportDone
        | Scenario::SettingsKeysImportWrongPassphrase
        | Scenario::SettingsKeysImportBadFile => check_keys(scenario, &tree),
        Scenario::RoomIdentityWarning => {
            need_text(&tree, "Bob's identity changed")?;
            // Bob was verified: OK would do nothing. What does is in his panel, and the
            // banner sends there.
            need(&tree, "button", names::trust::IDENTITY_REVIEW)?;
            if has_button(&tree, names::trust::IDENTITY_OK) {
                return Err("OK shows for a user that was verified".to_owned());
            }
            if has_button(&tree, names::trust::IDENTITY_WITHDRAW) {
                return Err("the banner repeats the panel's actions".to_owned());
            }
            Ok(())
        }
        Scenario::UserPanel
        | Scenario::UserPanelViolation
        | Scenario::MemberList
        | Scenario::MemberListCompact
        | Scenario::TimelineSenderMarks => check_people(scenario, built, &tree),
        Scenario::UserPanelIgnored
        | Scenario::IgnoreConfirm
        | Scenario::SettingsIgnoredEmpty
        | Scenario::SettingsIgnored => check_ignore(scenario, built, &tree),
        Scenario::MemberListRoles
        | Scenario::MemberListCreator
        | Scenario::MemberListModeration
        | Scenario::MemberMenu
        | Scenario::MemberKick
        | Scenario::MemberBanFailed
        | Scenario::MemberUnbanSending
        | Scenario::ReportMessage
        | Scenario::RoomMenu
        | Scenario::ReportRoomFailed => check_moderation(scenario, &tree),
        Scenario::ThreadPanel
        | Scenario::ThreadList
        | Scenario::ThreadListLoadingMore
        | Scenario::ThreadListEnd
        | Scenario::ThreadListMoreFailed
        | Scenario::ThreadListFirstPageFailed
        | Scenario::ThreadMention => check_thread(scenario, built, &tree),
        Scenario::ThreadPanelCompact
        | Scenario::ThreadListCompact
        | Scenario::RoomSearchCompact => check_alone_title(scenario, built, &tree),
        Scenario::ThreadSpoiler => {
            need(&tree, "button", names::composer::SPOILER_CANCEL)?;
            need(&tree, "button", "Add to the message")?;
            if !built.ui.thread_spoiler() {
                return Err("the thread's next reply would go without the mark".to_owned());
            }
            Ok(())
        }
        Scenario::RoomMediaSpoiler | Scenario::RoomMediaSpoilerShown => {
            check_media_spoiler(&tree, scenario == Scenario::RoomMediaSpoilerShown)
        }
        Scenario::RoomSearchResults
        | Scenario::RoomSearchEmpty
        | Scenario::RoomSearchLoading
        | Scenario::RoomSearchEncrypted
        | Scenario::RoomSearchError
        | Scenario::RoomSearchJumping
        | Scenario::RoomSearchJumpFailed => check_search(scenario, built, &tree),
        Scenario::SettingsExtensions => {
            need_tabs(&tree, SettingsTab::Extensions)?;
            need_text(&tree, ext::INSTALLED)?;
            need_text(&tree, ext::ADD_TITLE)?;
            need(&tree, "text_input", ext::PATH)?;
            need(&tree, "button", ext::ADD)?;
            // Each state is said in words.
            need_text(&tree, "Running")?;
            need_text(&tree, "Stopped: took longer than 100 ms")?;
            need_text(&tree, "Invalid: unknown capability")?;
            need_text(&tree, "Read messages in chosen rooms")?;
            need_text(&tree, "Send messages in chosen rooms")?;
            need_text(&tree, "Allowed in: Bob")?;
            need_text(&tree, "Not allowed in any room")?;
            // Ping and Spin have a switch, the invalid one cannot be enabled.
            need(&tree, "switch", &ext::enable("Ping"))?;
            need(&tree, "switch", &ext::enable("Spin"))?;
            if find_by_role_name(&tree, "switch", Some(&ext::enable("org.example.broken")))
                .is_some()
            {
                return Err("an invalid extension must not have a switch".to_owned());
            }
            // Only the stopped one can be restarted.
            need(&tree, "button", &ext::restart("Spin"))?;
            if has_button(&tree, &ext::restart("Ping")) {
                return Err("a running extension has no Restart".to_owned());
            }
            for name in ["Ping", "Spin", "org.example.broken"] {
                need(&tree, "button", &ext::remove(name))?;
            }
            need(
                &tree,
                "button",
                &ext::rooms("Ping", Capability::MessagesSend),
            )?;
            Ok(())
        }
        Scenario::ExtensionGrants => {
            need(&tree, "dialog", ext::PICKER_TITLE)?;
            need(&tree, "button", ext::PICKER_DONE)?;
            // Bob's DM is granted, the other rooms are not.
            let dialog = find_by_role_name(&tree, "dialog", Some(ext::PICKER_TITLE))
                .ok_or("missing the picker")?;
            let mut rows = Vec::new();
            collect_buttons(dialog, &mut rows);
            if rows.iter().any(|n| n.role == "checkbox") {
                return Err("a room row must not have a separate box".to_owned());
            }
            // Every joined room is exactly one row. Done is the dialog's only other button.
            let rooms: Vec<_> = rows
                .iter()
                .filter(|n| n.name.as_deref() != Some(ext::PICKER_DONE))
                .collect();
            let joined = fixtures::rooms().len();
            if rooms.len() != joined {
                return Err(format!(
                    "expected {joined} rows, one per joined room, found {}",
                    rooms.len()
                ));
            }
            let checked = |name: &str| {
                rows.iter()
                    .find(|n| n.name.as_deref() == Some(name))
                    .map(|n| n.state.iter().any(|s| s == "selected"))
            };
            if checked("Bob") != Some(true) {
                return Err("Bob should be ticked".to_owned());
            }
            if checked("general") != Some(false) {
                return Err("general should not be ticked".to_owned());
            }
            need_text(&tree, "Ping")?;
            Ok(())
        }
        Scenario::ExtensionPanel => {
            need_text(&tree, "Count: 2")?;
            need(&tree, "button", "Add one")?;
            need(&tree, "button", names::settings::BACK)?;
            need(&tree, "button", names::settings::ROOT)?;
            need(&tree, "button", ext::TITLE)?;
            need(&tree, "label", "Counter")?;
            // The pane replaced the profile.
            if has_text(&tree, names::profile::SIGN_OUT) {
                return Err("the panel should replace the profile".to_owned());
            }
            Ok(())
        }
        Scenario::PollCreate | Scenario::PollCreateInvalid => check_poll_create(scenario, &tree),
        Scenario::PollOpenDisclosed | Scenario::PollOpenUndisclosed | Scenario::PollEnded => {
            check_poll(scenario, &tree)
        }
        Scenario::PollEndAsk => {
            need(&tree, "button", names::poll::END)?;
            need(&tree, "button", names::poll::KEEP_OPEN)?;
            need_text(&tree, "End the poll for everyone?")
        }
        Scenario::KnockRequests => {
            need_text(&tree, names::knock::REQUESTS)?;
            need(&tree, "button", &names::knock::approve("Frank"))?;
            need(&tree, "button", &names::knock::deny("Frank"))?;
            need(&tree, "button", &names::knock::approve("Grace"))?;
            need_text(&tree, "Message: I run the Thursday meetup")?;
            // The reason field opens in a request's row once Deny is pressed there.
            no_node(&tree, "text_input", names::knock::DENY_REASON)
        }
        Scenario::KnockPreview => {
            need(&tree, "dialog", &names::knock::ask("Book club"))?;
            need_field(&tree, names::knock::REASON, KNOCK_REASON)?;
            need(&tree, "button", names::knock::SEND)
        }
        Scenario::KnockInvited => {
            need(&tree, "button", &names::knock::accept("Book club"))?;
            if has_button(&tree, &names::knock::ask("Book club")) {
                return Err("Ask to join shows while the user holds an invite".to_owned());
            }
            Ok(())
        }
        Scenario::KnockPending => {
            need(&tree, "dialog", &names::knock::sent("Book club"))?;
            if has_button(&tree, names::knock::SEND) {
                return Err("Send request shows after the request went".to_owned());
            }
            need_text(
                &tree,
                "Your request is pending approval. The room will appear in your list once a member accepts it.",
            )
        }
        Scenario::PowerLevelsAdmin
        | Scenario::PowerLevelsReadOnly
        | Scenario::PowerLevelsModerator
        | Scenario::PowerLevelsLowerSelf
        | Scenario::PowerLevelsLastAdmin
        | Scenario::PowerLevelsCreator => check_power_levels(scenario, &tree),
        Scenario::PresenceMembers
        | Scenario::PresenceUserPanel
        | Scenario::PresenceDms
        | Scenario::PresenceNone
        | Scenario::PresenceStatus => check_presence(scenario, built, &tree),
    }
}

/// The presence the presence scenarios report: Bob online, Carol away, Dave offline.
fn presence_events(ui: &Ui, bob: gacast_core::PresenceKind, bob_minutes: u64) {
    use gacast_core::{Presence, PresenceKind};
    let at = |minutes: u64| Some(fixtures::NOW_MS - minutes * 60_000);
    for (local, presence) in [
        (
            "bob",
            Presence {
                kind: bob,
                last_active: at(bob_minutes),
                currently_active: bob == PresenceKind::Online,
            },
        ),
        (
            "carol",
            Presence {
                kind: PresenceKind::Unavailable,
                last_active: at(5),
                currently_active: false,
            },
        ),
        (
            "dave",
            Presence {
                kind: PresenceKind::Offline,
                last_active: at(2 * 24 * 60),
                currently_active: false,
            },
        ),
    ] {
        ui.apply_event(Event::PresenceChanged {
            user: fixtures::user_id(local),
            presence,
        });
    }
}

/// The presence scenarios: the help room's member list, Bob's panel, the direct messages,
/// a server without presence, and the Status card.
#[inline(never)]
fn presence_scenario(scenario: Scenario) -> Result<Built, String> {
    use gacast_core::PresenceKind;
    match scenario {
        Scenario::PresenceStatus => {
            let mut built = open_settings(fixtures::signed_in_with_spaces(), SettingsTab::Account)?;
            click(
                &built.ui,
                &mut built.app,
                Role::Radio,
                names::profile::STATUS_AWAY,
            )?;
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        Scenario::PresenceDms => {
            let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
            presence_events(&ui, PresenceKind::Online, 0);
            settle(&ui, &mut app);
            Ok(Built { ui, app, sink })
        }
        Scenario::PresenceUserPanel => {
            let mut built = people_room(false)?;
            presence_events(&built.ui, PresenceKind::Unavailable, 60);
            settle(&built.ui, &mut built.app);
            let sender = names::people::show("Bob");
            click(&built.ui, &mut built.app, Role::Button, &sender)?;
            Ok(built)
        }
        Scenario::PresenceNone => {
            // Dots showed, then the adapter's probe found that the server does not track
            // presence (it answers plain offline to an online state): every dot goes.
            let mut built = member_list_scenario()?;
            presence_events(&built.ui, PresenceKind::Online, 0);
            settle(&built.ui, &mut built.app);
            if !built.ui.with_state(|s| s.presence_supported) {
                return Err("the presence reports did not turn the dots on".into());
            }
            built.ui.apply_event(Event::PresenceSupported(false));
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
        _ => {
            let mut built = member_list_scenario()?;
            presence_events(&built.ui, PresenceKind::Online, 0);
            settle(&built.ui, &mut built.app);
            Ok(built)
        }
    }
}

/// The value of the button named `name`, or an error.
fn button_value(tree: &a11y::A11yTreeDump, name: &str) -> Result<String, String> {
    find_by_role_name(tree, "button", Some(name))
        .map(|n| n.value.clone().unwrap_or_default())
        .ok_or_else(|| format!("missing button named {name:?}"))
}

/// Each dot says its state and last-active time in the row's words and its hover tooltip; no
/// dot without presence.
#[inline(never)]
fn check_presence(
    scenario: Scenario,
    built: &Built,
    tree: &a11y::A11yTreeDump,
) -> Result<(), String> {
    let ends = |name: &str, words: &str| -> Result<(), String> {
        let value = button_value(tree, name)?;
        if !value.ends_with(words) {
            return Err(format!("{name} reads {value:?}, not ending in {words:?}"));
        }
        let tip = built
            .app
            .tooltip_label(find(&built.app, Role::Button, name)?);
        // A member's tooltip names the whole id after the presence. A row whose preview the
        // ellipsis cuts shows the whole preview first, then the row's own words.
        let after_cut = format!(" · {words}");
        if tip
            .as_deref()
            .is_some_and(|tip| tip.starts_with(words) || tip.contains(&after_cut))
        {
            Ok(())
        } else {
            Err(format!(
                "{name}'s tooltip is {tip:?}, not starting with {words:?}"
            ))
        }
    };
    let no_words = |name: &str| -> Result<(), String> {
        let value = button_value(tree, name)?;
        for word in ["Online", "Away", "Appear offline"] {
            if value.contains(word) {
                return Err(format!("{name} shows presence without a server: {value:?}"));
            }
        }
        let tip = built
            .app
            .tooltip_label(find(&built.app, Role::Button, name)?);
        // The tooltip may name the user id, but no presence.
        if let Some(tip) = &tip
            && ["Online", "Away", "Appear offline"]
                .iter()
                .any(|word| tip.contains(word))
        {
            return Err(format!(
                "{name} has a presence tooltip without a server: {tip:?}"
            ));
        }
        Ok(())
    };
    match scenario {
        Scenario::PresenceMembers => {
            ends("Bob", "Online, active now")?;
            ends("Carol", "Away, active 5 minutes ago")?;
            ends("Dave", "Offline, active 2 days ago")?;
            no_words("Erin")
        }
        Scenario::PresenceUserPanel => {
            need(tree, "group", names::people::USER_PANEL)?;
            need_text(tree, "Away, active 1 hour ago")
        }
        Scenario::PresenceDms => {
            ends("Bob", "Online, active now")?;
            ends("Carol", "Away, active 5 minutes ago")?;
            ends("Dave", "Offline, active 2 days ago")
        }
        Scenario::PresenceNone => {
            for name in ["Bob", "Carol", "Dave", "Erin"] {
                no_words(name)?;
            }
            Ok(())
        }
        _ => {
            need_radio(tree, names::profile::STATUS_AWAY, true)?;
            need_radio(tree, names::profile::STATUS_ONLINE, false)?;
            need_radio(tree, names::profile::STATUS_OFFLINE, false)
        }
    }
}

/// The help room's people with the power levels editor open. Alice is the user.
#[inline(never)]
fn build_power_levels(scenario: Scenario) -> Result<Built, String> {
    let mut built = people_room(false)?;
    let room = fixtures::room_id("help");
    let alice = fixtures::user_id("alice");
    let mut levels = gacast_core::PowerLevels::default();
    let own = match scenario {
        Scenario::PowerLevelsReadOnly => 0,
        Scenario::PowerLevelsModerator => 50,
        _ => 100,
    };
    if scenario == Scenario::PowerLevelsModerator {
        levels.ban = 75;
        levels.settings = 100;
        // A level that is no role's, which the moderator may change: Custom and its field.
        levels.redact = 25;
    }
    levels.users.insert(alice.clone(), own);
    if scenario == Scenario::PowerLevelsCreator {
        levels.creators.insert(fixtures::user_id("bob"));
    } else {
        levels.users.insert(fixtures::user_id("bob"), 50);
    }
    if scenario != Scenario::PowerLevelsLastAdmin {
        levels.users.insert(fixtures::user_id("carol"), 100);
    }
    let for_self = matches!(
        scenario,
        Scenario::PowerLevelsLowerSelf | Scenario::PowerLevelsLastAdmin
    );
    if for_self {
        built
            .ui
            .open_power_levels(room.clone(), Some(alice.clone()));
    } else {
        click(
            &built.ui,
            &mut built.app,
            Role::Button,
            &names::people::show("Bob"),
        )?;
        settle(&built.ui, &mut built.app);
        click(
            &built.ui,
            &mut built.app,
            Role::Button,
            &names::power::open_named("Bob"),
        )?;
    }
    settle(&built.ui, &mut built.app);
    built.ui.apply_event(Event::PowerLevelsLoaded {
        room,
        result: Ok(gacast_core::LoadedPowers {
            levels,
            own: alice,
            editable: scenario != Scenario::PowerLevelsReadOnly,
        }),
    });
    settle(&built.ui, &mut built.app);
    if for_self {
        click(
            &built.ui,
            &mut built.app,
            Role::Radio,
            names::power::MODERATOR,
        )?;
        settle(&built.ui, &mut built.app);
        click(&built.ui, &mut built.app, Role::Button, names::power::SAVE)?;
        settle(&built.ui, &mut built.app);
    }
    Ok(built)
}

fn check_power_levels(scenario: Scenario, tree: &a11y::A11yTreeDump) -> Result<(), String> {
    use names::power as p;
    need_text(tree, p::TITLE)?;
    let fields = [
        p::MESSAGES,
        p::INVITE,
        p::KICK,
        p::BAN,
        p::REDACT,
        p::SETTINGS,
        p::NOTIFY_ROOM,
    ];
    // A moderator's level does not reach these two: they are roles with a lock.
    let locked: &[&str] = if scenario == Scenario::PowerLevelsModerator {
        &[p::BAN, p::SETTINGS]
    } else {
        &[]
    };
    // While the dialog asks about a member's new level, the requirements stay out of it.
    let asking = matches!(
        scenario,
        Scenario::PowerLevelsLowerSelf | Scenario::PowerLevelsLastAdmin
    );
    if asking {
        if let Some(f) = fields
            .into_iter()
            .find(|f| find_by_role_name(tree, "combo_box", Some(f)).is_some())
        {
            return Err(format!("{f:?} shows under the question about a level"));
        }
    } else if !matches!(
        scenario,
        Scenario::PowerLevelsReadOnly | Scenario::PowerLevelsAdmin
    ) {
        // Each requirement is a choice of roles, not a bare number to type.
        for f in fields.into_iter().filter(|f| !locked.contains(f)) {
            need(tree, "combo_box", f)?;
        }
    }
    match scenario {
        Scenario::PowerLevelsCreator => {
            need_text(tree, "Bob's role")?;
            need_text(tree, p::CREATOR)?;
            for r in [p::ADMIN, p::MODERATOR, p::DEFAULT, p::CUSTOM] {
                if find_by_role_name(tree, "radio", Some(r)).is_some() {
                    return Err(format!("a creator's role offers {r:?}"));
                }
            }
            if find_by_role_name(tree, "text_input", Some(p::LEVEL)).is_some() {
                return Err("a creator's level shows as a number to type".to_owned());
            }
            Ok(())
        }
        Scenario::PowerLevelsAdmin => {
            need_text(tree, "Bob's role")?;
            for r in [p::ADMIN, p::MODERATOR, p::DEFAULT, p::CUSTOM] {
                need(tree, "radio", r)?;
            }
            // Opened to change Bob's role, the room's requirements wait behind Show.
            need(tree, "button", p::SHOW_RULES)?;
            if let Some(f) = fields
                .into_iter()
                .find(|f| find_by_role_name(tree, "combo_box", Some(f)).is_some())
            {
                return Err(format!(
                    "{f:?} shows before the room's permissions were asked for"
                ));
            }
            // Nothing changed yet, so there is nothing to save.
            need_disabled(tree, p::SAVE)?;
            if has_text(tree, p::READ_ONLY) {
                return Err("an admin may edit".to_owned());
            }
            Ok(())
        }
        Scenario::PowerLevelsModerator => {
            need_text(tree, "Bob's role")?;
            if find_by_role_name(tree, "radio", Some(p::ADMIN)).is_some() {
                return Err("a peer's role shows as text, not as choices".to_owned());
            }
            for f in locked {
                if find_by_role_name(tree, "combo_box", Some(f)).is_some() {
                    return Err(format!("{f:?} is a choice a moderator may not use"));
                }
            }
            // Why they are locked is said once, under the list.
            need_text(tree, p::LOCKED_NOTE)?;
            for f in [p::MESSAGES, p::INVITE, p::KICK, p::REDACT, p::NOTIFY_ROOM] {
                assert_enabled(tree, "combo_box", Some(f))?;
            }
            // A level that is no role's is Custom, with its number in a field under it.
            assert_enabled(tree, "text_input", Some(&p::custom_field(p::REDACT)))?;
            need_text(tree, p::LEVEL_MODERATORS)?;
            need_disabled(tree, p::SAVE)
        }
        Scenario::PowerLevelsReadOnly => {
            need_text(tree, p::READ_ONLY)?;
            // The levels are role names to read, not choices that never open.
            for f in fields {
                if find_by_role_name(tree, "combo_box", Some(f)).is_some()
                    || find_by_role_name(tree, "text_input", Some(f)).is_some()
                {
                    return Err(format!("{f:?} is a control nobody here may use"));
                }
            }
            need_text(tree, p::LEVEL_MODERATORS)?;
            if find_by_role_name(tree, "button", Some(p::SAVE)).is_some() {
                return Err("Save shows where nothing can change".to_owned());
            }
            if find_by_role_name(tree, "radio", Some(p::ADMIN)).is_some() {
                return Err("the role shows as text, not as choices".to_owned());
            }
            Ok(())
        }
        _ => {
            let warning = if scenario == Scenario::PowerLevelsLowerSelf {
                p::WARN_LOWER_SELF
            } else {
                p::WARN_LAST_ADMIN
            };
            need_text(tree, warning)?;
            need(tree, "button", p::CONFIRM)?;
            need(tree, "button", p::BACK)?;
            // The keyboard starts on the way back, not on the red button.
            if !has_state(tree, "button", p::BACK, "focused") {
                return Err("Go back does not have the keyboard".to_owned());
            }
            Ok(())
        }
    }
}

/// The reason typed in the knock-preview scenario.
const KNOCK_REASON: &str = "I met Alice at the reading on Friday";

/// The help room's member list with two requests to join.
#[inline(never)]
fn knock_requests_scenario() -> Result<Built, String> {
    let mut built = people_room(true)?;
    let request = |name: &str, reason: Option<&str>| gacast_core::KnockRequest {
        user: fixtures::user_id(&name.to_lowercase()),
        name: Some(name.to_owned()),
        avatar: None,
        reason: reason.map(str::to_owned),
    };
    built
        .ui
        .apply_event(Event::KnockRequestsChanged(gacast_core::KnockRequests {
            room: fixtures::room_id("help"),
            // People who are not in the room: a member cannot knock.
            requests: vec![
                request("Frank", Some("I run the Thursday meetup")),
                request("Grace", None),
            ],
            can_invite: true,
            can_kick: true,
        }));
    let members = names::people::members(5);
    click(&built.ui, &mut built.app, Role::Button, &members)?;
    Ok(built)
}

/// Explore with a knock room, its Ask to join preview open and a reason typed. With
/// `sent`, the request went and the preview says it waits.
#[inline(never)]
fn knock_preview_scenario(sent: bool) -> Result<Built, String> {
    let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
    click(&ui, &mut app, Role::Button, names::sidebar::EXPLORE)?;
    let mut rooms = fixtures::public_rooms();
    rooms.insert(1, fixtures::knock_public_room());
    ui.apply_event(Event::PublicRooms(rooms));
    settle(&ui, &mut app);
    click(&ui, &mut app, Role::Button, &names::knock::ask("Book club"))?;
    type_into(&ui, &mut app, names::knock::REASON, KNOCK_REASON)?;
    if sent {
        click(&ui, &mut app, Role::Button, names::knock::SEND)?;
        ui.apply_event(Event::Knocked {
            room: fixtures::knock_public_room().id,
            result: Ok(()),
        });
        settle(&ui, &mut app);
    }
    Ok(Built { ui, app, sink })
}

/// Explore with the knock room after a member let the user in: the knock left the server's
/// pending set and the room came in as an invite.
#[inline(never)]
fn knock_invited_scenario() -> Result<Built, String> {
    let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
    click(&ui, &mut app, Role::Button, names::sidebar::EXPLORE)?;
    let mut rooms = fixtures::public_rooms();
    rooms.insert(1, fixtures::knock_public_room());
    ui.apply_event(Event::PublicRooms(rooms));
    ui.apply_event(Event::Knocked {
        room: fixtures::knock_public_room().id,
        result: Ok(()),
    });
    settle(&ui, &mut app);
    ui.apply_event(Event::KnockedRooms(std::collections::BTreeSet::new()));
    ui.apply_event(Event::RoomsChanged(ListDiff::PushBack(fixtures::invited(
        "pub-books",
        "Book club",
        false,
        "Alice",
    ))));
    settle(&ui, &mut app);
    Ok(Built { ui, app, sink })
}

/// The help room with the create-poll dialog open. For [`Scenario::PollCreate`] a question
/// and three answers are typed; for [`Scenario::PollCreateInvalid`] only one answer, and
/// Create is clicked.
fn build_poll_create(scenario: Scenario) -> Result<Built, String> {
    let mut built = open_help(fixtures::action_messages())?;
    click(&built.ui, &mut built.app, Role::Button, names::poll::OPEN)?;
    settle(&built.ui, &mut built.app);
    if scenario == Scenario::PollCreate {
        type_into(
            &built.ui,
            &mut built.app,
            names::poll::QUESTION,
            "Which day do we ship?",
        )?;
        click(
            &built.ui,
            &mut built.app,
            Role::Button,
            names::poll::ADD_ANSWER,
        )?;
        settle(&built.ui, &mut built.app);
        for (n, day) in ["Thursday evening", "Friday noon", "Next Monday"]
            .iter()
            .enumerate()
        {
            type_into(&built.ui, &mut built.app, &names::poll::answer(n + 1), day)?;
        }
    } else {
        type_into(
            &built.ui,
            &mut built.app,
            &names::poll::answer(1),
            "Thursday evening",
        )?;
        click(&built.ui, &mut built.app, Role::Button, names::poll::CREATE)?;
    }
    settle(&built.ui, &mut built.app);
    Ok(built)
}

fn check_poll_create(scenario: Scenario, tree: &a11y::A11yTreeDump) -> Result<(), String> {
    need_text(tree, names::poll::TITLE)?;
    need(tree, "text_input", names::poll::QUESTION)?;
    need(tree, "button", names::poll::CREATE)?;
    need(tree, "button", names::poll::CANCEL)?;
    need(tree, "radio", names::poll::DISCLOSED)?;
    need(tree, "radio", names::poll::UNDISCLOSED)?;
    if scenario == Scenario::PollCreate {
        for n in 1..=3 {
            need(tree, "text_input", &names::poll::answer(n))?;
            need(tree, "button", &names::poll::remove(n))?;
        }
        if has_text(tree, names::poll::ERR_QUESTION) {
            return Err("no problem shows before Create".to_owned());
        }
        Ok(())
    } else {
        need(tree, "text_input", &names::poll::answer(2))?;
        // Two answers are the fewest: the bins stay in their column, off.
        need_disabled(tree, &names::poll::remove(1))
            .map_err(|_| "two answers are the fewest: none can go".to_owned())?;
        need_text(tree, names::poll::ERR_QUESTION)
    }
}

/// The help room with Bob's poll in it.
fn build_poll(kind: gacast_core::PollKind, ended: bool) -> Result<Built, String> {
    let mut items = fixtures::action_messages();
    items.push(fixtures::poll_message(kind, ended));
    open_help(items)
}

fn check_poll(scenario: Scenario, tree: &a11y::A11yTreeDump) -> Result<(), String> {
    need_text(tree, "Which day do we ship the release?")?;
    need_text(tree, names::poll::OWN_VOTE)?;
    need_text(tree, &names::poll::votes(4))?;
    match scenario {
        Scenario::PollOpenDisclosed => {
            need(tree, "button", "Friday noon")?;
            need_text(tree, &names::poll::result(3, 75))?;
            need_text(tree, &names::poll::result(1, 25))?;
            need(tree, "button", names::poll::END)?;
            if has_text(tree, names::poll::WINNER) {
                return Err("an open poll has no winner".to_owned());
            }
        }
        Scenario::PollOpenUndisclosed => {
            need(tree, "button", "Friday noon")?;
            need_text(tree, names::poll::HIDDEN)?;
            if has_text(tree, &names::poll::result(3, 75)) {
                return Err("an undisclosed poll shows no counts while open".to_owned());
            }
        }
        _ => {
            need_text(tree, names::poll::ENDED)?;
            need_text(tree, names::poll::WINNER)?;
            need_text(tree, &names::poll::result(3, 75))?;
            need_text(tree, "Friday noon")?;
            if has_button(tree, "Friday noon") || has_button(tree, names::poll::END) {
                return Err("an ended poll takes no vote and no end".to_owned());
            }
        }
    }
    Ok(())
}

/// The help room open while others and the user type in it.
#[inline(never)]
fn typing_scenario(scenario: Scenario) -> Result<Built, String> {
    let others: &[(&str, &str)] = match scenario {
        Scenario::TypingOne => &[("bob", "Bob")],
        Scenario::TypingTwo => &[("bob", "Bob"), ("dave", "Dave")],
        _ => &[("bob", "Bob"), ("dave", "Dave"), ("erin", "Erin")],
    };
    let mut built = open_help(fixtures::conversation())?;
    let me = fixtures::account();
    let mut typers = vec![gacast_core::Typer {
        user: me.id.clone().into(),
        name: me.display_name.unwrap_or_default(),
    }];
    typers.extend(others.iter().map(|(local, name)| gacast_core::Typer {
        user: fixtures::user_id(local),
        name: (*name).to_owned(),
    }));
    built.ui.apply_event(Event::TypingChanged {
        room: fixtures::room_id("help"),
        typers,
    });
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// The typing line of a typing scenario: its words, and never the user.
#[inline(never)]
fn check_typing(scenario: Scenario, tree: &a11y::A11yTreeDump, ui: &Ui) -> Result<(), String> {
    let words = match scenario {
        Scenario::TypingOne => ui.f("composer.typing_one", &[("name", &"Bob")]),
        Scenario::TypingTwo => ui.f(
            "composer.typing_two",
            &[("first", &"Bob"), ("second", &"Dave")],
        ),
        _ => ui.n(
            "composer.typing_more",
            1,
            &[("first", &"Bob"), ("second", &"Dave")],
        ),
    };
    need_text(tree, &words)?;
    let own = flat(tree).iter().any(|n| {
        n.name
            .as_deref()
            .is_some_and(|t| t.contains("Alice") && t.ends_with('\u{2026}'))
    });
    if own {
        return Err("the user shows as typing".to_owned());
    }
    Ok(())
}

/// A press of the Down arrow, as the window hands it to the focused field.
fn arrow_down() -> schnellui::RawKeyEvent {
    use schnellui::raw_keyboard::{Key, KeyCode, KeyLocation, NamedKey, PhysicalKey};
    schnellui::RawKeyEvent {
        logical_key: Key::Named(NamedKey::ArrowDown),
        physical_key: PhysicalKey::Code(KeyCode::ArrowDown),
        key_without_modifiers: Key::Named(NamedKey::ArrowDown),
        location: KeyLocation::Standard,
        modifiers: schnellui::RawModifiers::default(),
        state: schnellui::RawInputState::Pressed,
        repeat: false,
        text: None,
        text_with_all_modifiers: None,
    }
}

/// The names of every node of `tree`.
fn flatten_names(tree: &a11y::A11yTreeDump) -> Vec<String> {
    fn walk(node: &a11y::A11yNodeDump, out: &mut Vec<String>) {
        if let Some(name) = &node.name {
            out.push(name.clone());
        }
        for child in &node.children {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    if let Some(root) = &tree.root {
        walk(root, &mut out);
    }
    out
}

/// The help room open, its rights reported: the user may invite, is the last admin when
/// `last_admin` says so, and the room is public when `public` says so.
fn open_help_with_rights(last_admin: bool, public: bool) -> Result<Built, String> {
    let mut built = open_help(fixtures::action_messages())?;
    built.ui.apply_event(Event::RoomRightsChanged {
        room: fixtures::room_id("help"),
        rights: gacast_core::RoomRights {
            can_invite: true,
            last_admin,
            public,
        },
    });
    settle(&built.ui, &mut built.app);
    Ok(built)
}

/// The Leave question and the Invite dialog, or `None` for another scenario.
fn build_leave_invite(scenario: Scenario) -> Option<Result<Built, String>> {
    let leave = |last_admin, public| -> Result<Built, String> {
        let mut built = open_help_with_rights(false, true)?;
        click(&built.ui, &mut built.app, Role::Button, "Room options")?;
        click(
            &built.ui,
            &mut built.app,
            Role::MenuItem,
            names::leave::BUTTON,
        )?;
        // The question reads the room's rights afresh.
        built.ui.apply_event(Event::RoomRightsChanged {
            room: fixtures::room_id("help"),
            rights: gacast_core::RoomRights {
                can_invite: true,
                last_admin,
                public,
            },
        });
        settle(&built.ui, &mut built.app);
        Ok(built)
    };
    // The menu of the Rust Lang entry in the sidebar, and the question its last row asks.
    let space = |then: Option<&str>| -> Result<Built, String> {
        let (ui, mut app, sink) = fresh(fixtures::signed_in_with_spaces());
        // The space is open behind its menu, as when the user works in it, so the page
        // behind the menu is the one the menu is about.
        ui.dispatch(Command::SelectSpace(fixtures::room_id("rust")));
        settle(&ui, &mut app);
        let id = find(&app, Role::Group, "Rust Lang")?;
        app.dispatch_action(&ActionRequest {
            action: Action::ShowContextMenu,
            target_tree: TreeId::ROOT,
            target_node: to_access_id(id),
            data: None,
        });
        settle(&ui, &mut app);
        if let Some(row) = then {
            click(&ui, &mut app, Role::MenuItem, row)?;
        }
        if then == Some(names::room_settings::SPACE_OPEN) {
            ui.apply_event(Event::RoomSettingsChanged {
                room: fixtures::room_id("rust"),
                settings: gacast_core::RoomSettings {
                    name: "Rust Lang".into(),
                    topic: "Everything about Rust".into(),
                    avatar: Some("mxc://synapse.test/rust".into()),
                    join_rule: gacast_core::JoinRule::Public,
                    history: gacast_core::HistoryVisibility::Shared,
                    canonical_alias: Some("#rust:synapse.test".into()),
                    alt_aliases: vec![],
                    encrypted: false,
                    published: Some(true),
                    server: "synapse.test".into(),
                    power: gacast_core::SettingsPower {
                        name: true,
                        topic: true,
                        avatar: true,
                        join_rule: true,
                        history: true,
                        aliases: true,
                        encryption: true,
                        directory: true,
                    },
                },
            });
            settle(&ui, &mut app);
        }
        if then == Some(names::leave::SPACE_MENU) {
            ui.apply_event(Event::RoomRightsChanged {
                room: fixtures::room_id("rust"),
                rights: gacast_core::RoomRights {
                    can_invite: true,
                    last_admin: true,
                    public: false,
                },
            });
            settle(&ui, &mut app);
        }
        Ok(Built { ui, app, sink })
    };
    let found = || {
        vec![
            gacast_core::UserProfile {
                user: fixtures::user_id("bob"),
                name: Some("Bob".into()),
                avatar: None,
            },
            gacast_core::UserProfile {
                user: fixtures::user_id("bobby"),
                name: None,
                avatar: None,
            },
        ]
    };
    let invite = |stage: u8| -> Result<Built, String> {
        let mut built = open_help_with_rights(false, true)?;
        click(
            &built.ui,
            &mut built.app,
            Role::Button,
            names::invite::BUTTON,
        )?;
        if stage == 1 {
            // The room's members are known: Bob is in it already, and his row says so.
            built.ui.apply_event(Event::MembersChanged {
                room: fixtures::room_id("help"),
                members: fixtures::members(),
            });
        }
        if stage >= 1 {
            type_into(&built.ui, &mut built.app, names::invite::FIELD, "bob")?;
            built.ui.apply_event(Event::UsersFound {
                room: fixtures::room_id("help"),
                term: "bob".into(),
                result: Ok(found()),
            });
            settle(&built.ui, &mut built.app);
        }
        if stage >= 2 {
            click(&built.ui, &mut built.app, Role::Button, "Bob")?;
        }
        if stage >= 3 {
            click(&built.ui, &mut built.app, Role::Button, names::invite::SEND)?;
            built.ui.apply_event(Event::InviteSent {
                room: fixtures::room_id("help"),
                user: fixtures::user_id("bob"),
                error: Some(gacast_core::Message::new("err.forbidden")),
            });
        }
        settle(&built.ui, &mut built.app);
        Ok(built)
    };
    Some(match scenario {
        Scenario::RoomLeave => leave(false, true),
        Scenario::RoomLeaveLastAdmin => leave(true, true),
        Scenario::RoomLeavePrivate => leave(false, false),
        Scenario::SpaceMenu => space(None),
        Scenario::SpaceLeave => space(Some(names::leave::SPACE_MENU)),
        Scenario::SpaceSettings => space(Some(names::room_settings::SPACE_OPEN)),
        Scenario::SpaceSettingsAccess => {
            space(Some(names::room_settings::SPACE_OPEN)).and_then(|mut built| {
                click(
                    &built.ui,
                    &mut built.app,
                    Role::Tab,
                    names::room_settings::ACCESS,
                )?;
                settle(&built.ui, &mut built.app);
                Ok(built)
            })
        }
        Scenario::SpaceSettingsEdited | Scenario::SpaceSettingsSaved => {
            // A new name typed and sent with Enter: the field keeps the keyboard and says
            // Saving under it. Saved: the server took it.
            space(Some(names::room_settings::SPACE_OPEN)).and_then(|mut built| {
                let field = find(
                    &built.app,
                    Role::TextInput,
                    names::room_settings::SPACE_NAME,
                )?;
                built.app.pointer_focus(Some(field));
                type_into(
                    &built.ui,
                    &mut built.app,
                    names::room_settings::SPACE_NAME,
                    "Rust Language",
                )?;
                built.app.dispatch_key(schnellui::UiKey::Enter);
                settle(&built.ui, &mut built.app);
                if scenario == Scenario::SpaceSettingsSaved {
                    built.ui.apply_event(Event::RoomSettingSaved {
                        room: fixtures::room_id("rust"),
                        field: gacast_core::SettingsField::Name,
                        error: None,
                    });
                    settle(&built.ui, &mut built.app);
                }
                Ok(built)
            })
        }
        Scenario::RoomInvite => invite(0),
        Scenario::RoomInviteResults => invite(1),
        Scenario::RoomInvitePreview => invite(2),
        Scenario::RoomInviteFailed => invite(3),
        _ => return None,
    })
}

fn check_leave_invite(scenario: Scenario, tree: &a11y::A11yTreeDump) -> Option<Result<(), String>> {
    let leave = |last_admin: bool, private: bool| -> Result<(), String> {
        need_text(tree, &names::leave::title("help"))?;
        need(tree, "button", names::leave::CONFIRM)?;
        if has_text(tree, names::leave::LAST_ADMIN) != last_admin {
            return Err(format!("the last admin warning shows: {}", !last_admin));
        }
        if has_text(tree, names::leave::PRIVATE) != private {
            return Err(format!("the private room warning shows: {}", !private));
        }
        Ok(())
    };
    let invite = || -> Result<(), String> { need_text(tree, &names::invite::title("help")) };
    Some(match scenario {
        Scenario::RoomLeave => leave(false, false),
        Scenario::RoomLeaveLastAdmin => leave(true, false),
        Scenario::RoomLeavePrivate => leave(false, true),
        Scenario::SpaceMenu => [
            "Move up",
            "Move down",
            names::rooms::MARK_READ,
            names::hierarchy::BROWSE,
            names::space_children::ADD_EXISTING,
            names::invite::BUTTON,
            "Copy link",
            names::room_settings::SPACE_OPEN,
            "Unpin from sidebar",
            names::rooms::NOTIFY_DEFAULT,
            names::rooms::MUTE,
            names::leave::SPACE_MENU,
        ]
        .into_iter()
        .try_for_each(|row| need(tree, "menu_item", row)),
        Scenario::SpaceLeave => need_text(tree, &names::leave::title("Rust Lang"))
            .and_then(|()| need(tree, "button", names::leave::CONFIRM))
            .and_then(|()| need_text(tree, names::leave::ABOUT_SPACE))
            .and_then(|()| need_text(tree, names::leave::LAST_ADMIN_SPACE))
            .and_then(|()| need_text(tree, names::leave::PRIVATE_SPACE)),
        // Enter in the name sends it at once: the field says Saving, so does the foot, which
        // keeps Done alone.
        Scenario::SpaceSettingsEdited => need(tree, "dialog", names::room_settings::SPACE_OPEN)
            .and_then(|()| need_text(tree, names::room_settings::SAVING))
            .and_then(|()| need(tree, "button", names::room_settings::DONE))
            .and_then(|()| only_done(tree)),
        // The name went through: the foot says all is saved, and Saving is gone.
        Scenario::SpaceSettingsSaved => need(tree, "dialog", names::room_settings::SPACE_OPEN)
            .and_then(|()| need_text(tree, names::room_settings::ALL_SAVED))
            .and_then(|()| {
                if has_text(tree, names::room_settings::SAVING) {
                    Err("Saving still shows".to_owned())
                } else {
                    Ok(())
                }
            }),
        // A space has three pages, and opens on the first: its name, topic and picture.
        // Before any change the foot says that changes save on their own.
        Scenario::SpaceSettings => need(tree, "dialog", names::room_settings::SPACE_OPEN)
            .and_then(|()| need(tree, "button", names::room_settings::DONE))
            .and_then(|()| only_done(tree))
            .and_then(|()| need_text(tree, names::room_settings::SAVES_ITSELF))
            .and_then(|()| need(tree, "text_input", names::room_settings::SPACE_NAME))
            .and_then(|()| need_tab(tree, names::room_settings::GENERAL, true))
            .and_then(|()| need_tab(tree, names::room_settings::ACCESS, false))
            .and_then(|()| need_tab(tree, names::room_settings::ADDRESSES, false))
            .and_then(|()| {
                if has(tree, "tab", names::room_settings::MESSAGES) {
                    Err("a space has a Messages page".to_owned())
                } else {
                    Ok(())
                }
            }),
        // Public is chosen: the space whose members may join asks nothing then, so its
        // dropdown waits for Space members. A space has no history to read back.
        Scenario::SpaceSettingsAccess => need(tree, "dialog", names::room_settings::SPACE_OPEN)
            .and_then(|()| need_tab(tree, names::room_settings::ACCESS, true))
            .and_then(|()| need_radio(tree, names::room_settings::PUBLIC, true))
            .and_then(|()| {
                if has(tree, "combo_box", names::room_settings::SPACE) {
                    Err("the space dropdown shows while Public is chosen".to_owned())
                } else {
                    Ok(())
                }
            })
            .and_then(|()| {
                let room_only = [
                    names::room_settings::HISTORY,
                    names::room_settings::ENCRYPT,
                    names::rooms::NOTIFY_DEFAULT,
                ];
                match room_only.into_iter().find(|words| has_text(tree, words)) {
                    Some(words) => Err(format!("a space's settings show {words:?}")),
                    None => Ok(()),
                }
            }),
        Scenario::RoomInvite => invite().and_then(|()| {
            need(tree, "text_input", names::invite::FIELD)?;
            if has_button(tree, names::invite::SEND) {
                return Err("Send invite shows before anyone is picked".into());
            }
            Ok(())
        }),
        Scenario::RoomInviteResults => invite().and_then(|()| {
            // Bob is in the room already: his row says so and is not a way to invite him.
            need_text(tree, "Bob")?;
            need_text(tree, "In room")?;
            need(tree, "button", "Invite bobby")?;
            // Someone without a display name shows by the first part of their id, with the
            // whole id under it as every row has.
            need(tree, "button", "bobby")
        }),
        Scenario::RoomInvitePreview => invite().and_then(|()| {
            need(tree, "group", names::invite::PREVIEW)?;
            need_text(tree, "@bob:synapse.test")?;
            need(tree, "button", names::invite::SEND)
        }),
        Scenario::RoomInviteFailed => invite().and_then(|()| {
            need(tree, "group", names::invite::PREVIEW)?;
            need_text(tree, names::invite::FAILED)?;
            // The same invite again, or back to the search with the person still found.
            need(tree, "button", "Send the invite to Bob again")?;
            need(tree, "button", names::invite::BACK)
        }),
        _ => return None,
    })
}
