use crate::id::{AccountId, EventId, RoomId, UserId};
use crate::message::Message;
use unicode_segmentation::UnicodeSegmentation;

/// How an account's local data key is protected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Protection {
    SecretStore { backend: String },
    Passphrase,
}

/// How the account signed in, which is also who owns its password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignIn {
    /// Username and password. The homeserver changes the password and asks for the old one.
    Password,
    /// An identity provider behind `m.login.sso`. The homeserver changes the password after
    /// the user confirms with that provider in the browser.
    Sso,
    /// The server's authorization server (OAuth 2.0 / OIDC), also for a device grant or a QR
    /// sign-in. The password lives there, and so does the page that changes it.
    OAuth,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: AccountId,
    pub homeserver: String,
    pub display_name: Option<String>,
    pub protection: Protection,
    pub sign_in: SignIn,
}

/// Decoded RGBA thumbnail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumbnail {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// An `mxc://` uri plus, once fetched, a decoded thumbnail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaRef {
    pub mxc: String,
    pub thumbnail: Option<Thumbnail>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Space {
    pub id: RoomId,
    pub name: String,
    pub avatar: Option<MediaRef>,
    /// The user may add rooms to the space (the power to send `m.space.child` in it).
    pub can_add_children: bool,
    /// The power levels let the user invite people to the space.
    pub can_invite: bool,
    /// What the space says it is about. `None` when it has no topic.
    pub topic: Option<String>,
    /// How many people are in the space. 0 when not known.
    pub members: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomSummary {
    pub id: RoomId,
    pub name: String,
    pub is_dm: bool,
    pub unread: u32,
    pub highlight: u32,
    pub parent_spaces: Vec<RoomId>,
    pub encrypted: bool,
    pub membership: Membership,
    /// The other person of a direct message, when the room data names one.
    pub dm_peer: Option<UserId>,
    /// The `mxc://` uri of the room's picture. A direct message without one has its
    /// person's. [`crate::Command::LoadAvatar`] fetches the pixels.
    pub avatar: Option<String>,
    /// False when the room's power levels keep the user from sending the call member state
    /// event, so they cannot join its call. True when allowed or not known yet.
    pub can_join_call: bool,
    /// The latest message of the room, for the line under its name. `None` when the room has
    /// no message yet or the adapter has not read one.
    pub preview: Option<Box<RoomPreview>>,
    /// The user marked the room as unread (`m.marked_unread`). Reading the room clears it.
    pub marked_unread: bool,
    /// The room's canonical alias (`#name:server`), which a `#` pill links to.
    pub alias: Option<String>,
    /// The power levels let the user mention everyone with `@room`.
    pub can_notify_room: bool,
    /// The power levels let the user change `m.room.pinned_events`: pin and unpin messages.
    pub can_pin: bool,
    /// The power levels let the user redact other people's events, so they may end polls
    /// they did not start.
    pub can_redact: bool,
    /// The room is a place for a call, not for chat: its `m.room.create` says so. The room
    /// list shows such rooms in a group of their own.
    pub is_call: bool,
}

/// The latest message of a room as the room list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomPreview {
    pub sender: UserId,
    pub sender_name: Option<String>,
    /// The user sent it.
    pub own: bool,
    /// What the message says. An encrypted message this device cannot read is
    /// `TimelineBody::Encrypted`, never ciphertext.
    pub body: TimelineBody,
    pub timestamp_ms: u64,
}

/// How the user relates to a listed room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Membership {
    Joined,
    /// Someone invited the user. `inviter` is a display name, or the user id
    /// when the server gave no name.
    Invited {
        inviter: String,
    },
}

impl RoomSummary {
    pub fn is_invited(&self) -> bool {
        matches!(self.membership, Membership::Invited { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimelineBody {
    /// Plain words somebody wrote (`m.text` without a formatted body).
    Text(String),
    /// Words with formatting, or an emote or a notice a person or bot sent.
    /// Boxed so that a plain item stays small.
    Rich(Box<RichBody>),
    Encrypted,
    /// A file to download (`m.file`).
    File(Box<Attachment>),
    /// A picture (`m.image`). `Command::LoadMedia` fetches its pixels.
    Image(Box<Attachment>),
    /// A sticker (`m.sticker`): a picture with its body as the name. `Command::LoadMedia`
    /// fetches its pixels like a picture's.
    Sticker(Box<Attachment>),
    /// A shared location (`m.location`).
    Location(Box<crate::Location>),
    /// A sound clip (`m.audio`), a voice message among them. `Command::PlayAudio` plays it.
    Audio(Box<AudioAttachment>),
    /// A video (`m.video`). `Command::PlayAudio` plays it too, through the user's FFmpeg.
    Video(Box<VideoAttachment>),
    /// A change to the room or its members, said in a sentence that names who did it: Alice
    /// joined, Bob named the room. Nobody wrote it, so it shows as a quiet line, not a message.
    Notice(Message),
    /// A poll (MSC3381) with its answers and, where they show, the votes.
    Poll(Box<crate::Poll>),
    Other(Message),
}

impl TimelineBody {
    /// The plain words of a message somebody wrote, formatted or not: what a copy, a quote
    /// and an edit start from. `None` for files, pictures and notices about the room.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match self {
            TimelineBody::Text(text) => Some(text),
            TimelineBody::Rich(rich) => Some(&rich.plain),
            _ => None,
        }
    }
}

/// What kind of written message a [`RichBody`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextKind {
    /// An ordinary message (`m.text`).
    #[default]
    Text,
    /// An action in the third person (`m.emote`): "* Alice waves".
    Emote,
    /// A message from a bot (`m.notice`), shown in the muted style.
    Notice,
}

/// A written message with its formatting, as blocks of styled spans. The adapter builds it
/// from the safe HTML subset of `formatted_body`; core knows nothing of HTML.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RichBody {
    pub kind: TextKind,
    /// The plain `body` the sender gave. Copy, quote and edit use it.
    pub plain: String,
    pub blocks: Vec<RichBlock>,
}

impl RichBody {
    /// An unformatted message of `kind`: one paragraph per line of `plain`.
    #[must_use]
    pub fn plain(kind: TextKind, plain: &str) -> RichBody {
        RichBody {
            kind,
            plain: plain.to_owned(),
            blocks: vec![RichBlock::Paragraph(vec![RichSpan::plain(plain)])],
        }
    }

    /// The words of the blocks, one line per block, with spoilers left in. Tests and the
    /// accessible value read it.
    #[must_use]
    pub fn words(&self) -> String {
        self.blocks
            .iter()
            .map(RichBlock::words)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// How many spoilers the message hides. Each has an index below this.
    #[must_use]
    pub fn spoilers(&self) -> u16 {
        self.blocks
            .iter()
            .flat_map(|b| b.spans())
            .filter_map(|s| s.spoiler)
            .map(|i| i + 1)
            .max()
            .unwrap_or(0)
    }

    /// What the pills of the message name, in order.
    pub fn mention_targets(&self) -> impl Iterator<Item = &crate::MentionTarget> {
        self.blocks
            .iter()
            .flat_map(RichBlock::spans)
            .filter_map(|s| s.mention.as_ref())
    }
}

/// One block of a formatted message, in reading order. Nested quotes and lists are flattened
/// to these with a depth, so the view never recurses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RichBlock {
    Paragraph(Vec<RichSpan>),
    /// `level` is 1 to 6.
    Heading {
        level: u8,
        spans: Vec<RichSpan>,
    },
    /// Preformatted code, kept verbatim with its line breaks.
    Code(String),
    /// One list item. `number` is set in an ordered list. `depth` starts at 0.
    ListItem {
        depth: u8,
        number: Option<u32>,
        spans: Vec<RichSpan>,
    },
    /// A paragraph of a block quote.
    Quote(Vec<RichSpan>),
}

impl RichBlock {
    #[must_use]
    pub fn spans(&self) -> &[RichSpan] {
        match self {
            RichBlock::Paragraph(spans)
            | RichBlock::Heading { spans, .. }
            | RichBlock::ListItem { spans, .. }
            | RichBlock::Quote(spans) => spans,
            RichBlock::Code(_) => &[],
        }
    }

    /// The words of the block, styles dropped.
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            RichBlock::Code(code) => code.clone(),
            other => other.spans().iter().map(|s| s.text.as_str()).collect(),
        }
    }
}

/// A run of text with one style.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RichSpan {
    pub text: String,
    pub style: RichStyle,
    /// The target of a link. The adapter only lets http, https, mailto and matrix.to
    /// targets through.
    pub link: Option<String>,
    /// The index of the spoiler this span is part of, counted per message. A spoiler stays
    /// hidden until the user clicks it.
    pub spoiler: Option<u16>,
    /// What the span names when it is a pill: a `matrix.to` link to a user or a room, or
    /// `@room` in a message whose `m.mentions` mentions the room. The view draws it as a chip.
    pub mention: Option<crate::MentionTarget>,
}

impl RichSpan {
    #[must_use]
    pub fn plain(text: impl Into<String>) -> RichSpan {
        RichSpan {
            text: text.into(),
            ..RichSpan::default()
        }
    }

    #[must_use]
    pub fn styled(text: impl Into<String>, style: RichStyle) -> RichSpan {
        RichSpan {
            text: text.into(),
            style,
            ..RichSpan::default()
        }
    }
}

/// Inline style axes. They compose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct RichStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
}

/// Names one piece of media of the open room, so the UI can ask for its pixels. It is the
/// `mxc://` uri of the media. For encrypted media the adapter keeps the key and core never sees
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MediaId(pub String);

impl MediaId {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A file or picture in a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    /// The file name the sender gave.
    pub name: String,
    /// The text the sender wrote with it, when it is not just the file name.
    pub caption: Option<String>,
    pub mime: Option<String>,
    /// Size in bytes, when the sender said.
    pub size: Option<u64>,
    /// Width and height in pixels, for a picture whose sender said.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// `None` while the user's own file is still uploading.
    pub media: Option<MediaId>,
    /// The sender marked the picture or the video as a spoiler (MSC4193): it stays covered
    /// until the user reveals it. Always false for other files.
    pub spoiler: bool,
}

/// A sound clip in a message: the file and what the sender said about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioAttachment {
    pub file: Attachment,
    /// Length in milliseconds, when the sender said.
    pub duration_ms: Option<u64>,
    /// Loudness over the clip, each 0 to [`WAVEFORM_MAX`], from the event's
    /// `org.matrix.msc1767.audio` waveform. Empty when the sender gave none.
    pub waveform: Vec<u16>,
    /// A voice message (the MSC3245 voice marker).
    pub voice: bool,
}

/// A video in a message: the file, with its width and height when the sender said, and its
/// poster picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoAttachment {
    pub file: Attachment,
    /// Length in milliseconds, when the sender said.
    pub duration_ms: Option<u64>,
    /// The still picture the sender attached, which `Command::LoadMedia` fetches like a
    /// picture's pixels.
    pub thumbnail: Option<MediaId>,
}

/// The loudest value of [`AudioAttachment::waveform`].
pub const WAVEFORM_MAX: u16 = 1024;

/// Where the pixels of a picture are. Kept in `AppState::media` by [`MediaId`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaState {
    Loading,
    Ready(Thumbnail),
    Failed(Message),
}

/// One version of an edited message: the original or one `m.replace` edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditVersion {
    pub sender: UserId,
    /// When the sender sent this version, by the server's clock.
    pub timestamp_ms: u64,
    pub body: TimelineBody,
    /// The first version the sender sent, not an edit.
    pub original: bool,
}

/// Where loading the versions of an edited message is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditHistoryState {
    Loading,
    /// Newest first.
    Loaded(Vec<EditVersion>),
    Failed(Message),
}

/// The open edit history dialog. Kept in `AppState::edit_history`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditHistory {
    pub room: RoomId,
    pub item: TimelineId,
    pub state: EditHistoryState,
}

/// One pinned message of the open room, as the pinned bar shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedMessage {
    pub event: EventId,
    /// Who sent it, a display name or the user id. `None` while it is not loaded.
    pub sender: Option<String>,
    /// The sender's user id, which picks the colour of their name and badge as in the
    /// timeline. `None` while the message is not loaded.
    pub sender_id: Option<UserId>,
    /// When it was sent. `None` while it is not loaded.
    pub timestamp_ms: Option<u64>,
    /// What it says. `None` while it is not loaded, or when the server would not give it.
    pub body: Option<TimelineBody>,
    /// The thread root when the pin is a thread reply. The main timeline hides thread
    /// replies, so a jump to the pin goes to its root.
    pub thread_root: Option<EventId>,
}

impl PinnedMessage {
    /// The event a jump to this pin scrolls to in the main timeline: the pin itself, or its
    /// thread root for a thread reply.
    #[must_use]
    pub fn jump_target(&self) -> &EventId {
        self.thread_root.as_ref().unwrap_or(&self.event)
    }
}

/// The pinned messages of the open room. Kept in `AppState::pins`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pins {
    pub room: RoomId,
    /// Newest pin first.
    pub list: Vec<PinnedMessage>,
    /// Why the last pin or unpin failed.
    pub error: Option<Message>,
}

/// A jump of the open room's timeline to a message it had not loaded, from the pinned bar or
/// a search hit. Kept in `AppState::jump`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Jump {
    pub room: RoomId,
    /// The message the timeline scrolls to once it is loaded.
    pub event: EventId,
    /// Why older messages could not be loaded up to it. `None` while they load.
    pub error: Option<Message>,
}

/// Where the Forward dialog is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForwardState {
    /// The user picks the room.
    Picking,
    /// The copy is on its way to this room.
    Sending(RoomId),
    /// The copy could not be sent. The user can pick again.
    Failed(Message),
}

/// The open Forward dialog for a message of the open room. Kept in `AppState::forward`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardDialog {
    pub room: RoomId,
    pub item: TimelineId,
    pub state: ForwardState,
}

/// One message a search in a room found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub event_id: EventId,
    pub sender: UserId,
    /// The sender's display name in the room, if they set one.
    pub sender_name: Option<String>,
    /// When it was sent, by the server's clock.
    pub timestamp_ms: u64,
    /// The plain words of the message.
    pub body: String,
    /// The thread root when the hit is a thread reply. The main timeline hides thread
    /// replies, so a jump to the hit goes to its root.
    pub thread_root: Option<EventId>,
}

impl SearchHit {
    /// The event a jump to this hit scrolls to in the main timeline: the hit itself, or
    /// its thread root for a thread reply.
    #[must_use]
    pub fn jump_target(&self) -> &EventId {
        self.thread_root.as_ref().unwrap_or(&self.event_id)
    }
}

/// The search in the open room, shown in the side panel. Kept in `AppState::room_search`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomSearch {
    pub room: RoomId,
    /// What the hits answer, trimmed. Empty until the user searched.
    pub term: String,
    /// The room is encrypted: the search only looks at the messages this device has loaded.
    /// The server cannot read them, and gacast keeps no plaintext index of its own.
    pub local: bool,
    /// Newest first for the local search, in the server's order otherwise.
    pub hits: Vec<SearchHit>,
    /// The server's token for the next page of hits. `None` when there are no more.
    pub next_batch: Option<String>,
    /// An answer for `term` arrived. The pending op says whether more are on the way.
    pub loaded: bool,
}

/// How many characters around the first match a search hit shows.
pub const SEARCH_EXCERPT_CHARS: usize = 140;

/// `text` on one line, cut to about [`SEARCH_EXCERPT_CHARS`] characters around the first
/// match of a word of `term`, as runs of text with `true` for the parts that match a word of
/// `term`, ignoring case. Text that matches nothing (a server that stems words) comes back
/// whole, unmarked, cut from its start.
#[must_use]
pub fn search_excerpt(text: &str, term: &str) -> Vec<(String, bool)> {
    let flat: Vec<char> = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    let lower: Vec<char> = flat
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let words: Vec<Vec<char>> = term
        .split_whitespace()
        .map(|w| {
            w.chars()
                .map(|c| c.to_lowercase().next().unwrap_or(c))
                .collect()
        })
        .filter(|w: &Vec<char>| !w.is_empty())
        .collect();
    let mut marked = vec![false; flat.len()];
    for word in &words {
        let mut at = 0;
        while at + word.len() <= lower.len() {
            if lower[at..at + word.len()] == word[..] {
                marked[at..at + word.len()]
                    .iter_mut()
                    .for_each(|m| *m = true);
                at += word.len();
            } else {
                at += 1;
            }
        }
    }
    let first = marked.iter().position(|m| *m).unwrap_or(0);
    // A little of what came before the match, so it reads in context; more when the text ends
    // soon after it, so a short message shows whole and not with its first letters cut.
    let start = first
        .saturating_sub(SEARCH_EXCERPT_CHARS / 4)
        .min(flat.len().saturating_sub(SEARCH_EXCERPT_CHARS));
    let end = (start + SEARCH_EXCERPT_CHARS).min(flat.len());
    let mut out: Vec<(String, bool)> = Vec::new();
    if start > 0 {
        out.push(("\u{2026}".to_owned(), false));
    }
    for i in start..end {
        match out.last_mut() {
            Some((run, m)) if *m == marked[i] => run.push(flat[i]),
            _ => out.push((flat[i].to_string(), marked[i])),
        }
    }
    if end < flat.len() {
        match out.last_mut() {
            Some((run, false)) => run.push('\u{2026}'),
            _ => out.push(("\u{2026}".to_owned(), false)),
        }
    }
    out
}

/// Where saving an attachment to the Downloads folder is. Kept in `AppState::saves`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveState {
    Saving,
    /// The path of the written file.
    Saved(String),
    Failed(Message),
}

/// One emoji (or other key) people reacted with to a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reaction {
    pub key: String,
    pub count: u32,
    /// The user is one of them. `Command::ToggleReaction` with this key takes it back.
    pub own: bool,
    /// Who reacted, in the order the reactions came in.
    pub senders: Vec<UserId>,
}

/// The message a reply answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyTo {
    pub event_id: EventId,
    /// The sender and a short form of the answered message. `None` while the message is not
    /// loaded, or when the server no longer has it.
    pub quoted: Option<Quoted>,
}

/// The answered message, cut down for the line above a reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quoted {
    pub sender: UserId,
    pub sender_name: Option<String>,
    /// Text bodies are cut to [`EXCERPT_CHARS`] characters.
    pub body: TimelineBody,
}

/// How many characters of an answered message a reply quotes.
pub const EXCERPT_CHARS: usize = 120;

/// `text` cut to [`EXCERPT_CHARS`] characters on a grapheme boundary, with line breaks turned
/// into spaces.
pub fn excerpt(text: &str) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (n, g) in flat.graphemes(true).enumerate() {
        if n == EXCERPT_CHARS {
            out.push('\u{2026}');
            break;
        }
        out.push_str(g);
    }
    out
}

/// What the user is doing to a message that is not sent with it: an edit, a delete, a reaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemOpKind {
    Edit,
    Delete,
    React,
    /// A vote on a poll, or a changed vote.
    Vote,
    /// Ending a poll.
    EndPoll,
}

/// An edit, delete or reaction on its way, or the reason it failed. Kept in
/// `AppState::item_ops` by the item's id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemOp {
    pub kind: ItemOpKind,
    /// `None` while it is on its way.
    pub error: Option<Message>,
}

/// The SDK's unique timeline id: stable across local echo and remote echo.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TimelineId(pub String);

impl TimelineId {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for TimelineId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Where an own message is on its way to the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendState {
    Sent,
    Sending,
    Failed(Message),
}

/// What the shield on a message says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageTrust {
    NotEncrypted,
    /// Encrypted, no warning.
    Encrypted,
    /// Grey shield: the sender's device is not verified or similar.
    Unverified(Message),
    /// Red shield: unknown or deleted device, changed identity, or an
    /// unencrypted event in an encrypted room.
    Warning(Message),
}

/// What the header of the open room shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomHeader {
    pub name: String,
    pub topic: Option<String>,
    pub encrypted: bool,
    pub members: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineItem {
    pub id: TimelineId,
    pub send_state: SendState,
    pub own: bool,
    pub trust: MessageTrust,
    pub event_id: Option<EventId>,
    pub sender: UserId,
    pub sender_name: Option<String>,
    /// The `mxc://` uri of the sender's picture in the room.
    pub sender_avatar: Option<String>,
    pub body: TimelineBody,
    pub timestamp_ms: u64,
    /// The reactions to the message, in the order the first of each kind came in.
    pub reactions: Vec<Reaction>,
    /// The message this one answers.
    /// Boxed so that an item without an answer stays small.
    pub reply_to: Option<Box<ReplyTo>>,
    /// The sender changed the text after sending it.
    pub edited: bool,
    /// The user may change the text: an own text message the server has.
    pub can_edit: bool,
    /// Other members whose read receipt sits on this message, the last one each read.
    pub read_by: Vec<ReadReceipt>,
    /// The pills in a plain text body: byte ranges of the text that name a user, a room or
    /// everyone. Empty for anything else; a rich body marks its pills on its spans
    /// ([`RichSpan::mention`]). [`TimelineItem::pill_targets`] reads both.
    pub mentions: Box<[crate::Mention]>,
    /// The users the message's `m.mentions` names, pill or not.
    pub mentioned: Box<[UserId]>,
    /// The message mentions the user: by a pill, in `m.mentions`, or with `@room`.
    pub mentions_me: bool,
    /// The message starts a thread: how many replies it has and the latest one. Boxed so
    /// that an item without a thread stays small.
    pub thread: Option<Box<ThreadSummary>>,
}

/// What the root of a thread shows of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadSummary {
    /// The replies in the thread, the root not counted.
    pub replies: u32,
    /// The latest reply, cut down like a quote. `None` while the SDK has not loaded it.
    pub latest: Option<Quoted>,
}

/// Where paging through a room's thread list stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThreadsPaging {
    /// No page is loading and the server may have more.
    #[default]
    More,
    /// The next page is loading.
    Loading,
    /// The server has no more threads.
    End,
    /// The last page failed. Asking again retries it.
    Failed,
}

/// Where paging back through the open room's history stands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum HistoryPaging {
    /// No page is loading, and the server may have older messages.
    #[default]
    Idle,
    /// A page of older messages is on its way.
    Loading,
    /// The room's first event is loaded: there is nothing older.
    Start,
    /// The last page failed, and why. Asking again retries it.
    Failed(Message),
}

/// One thread of a room in the thread list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadRow {
    /// The event that starts the thread.
    pub root: EventId,
    pub sender: UserId,
    pub sender_name: Option<String>,
    /// The root's body, cut to an excerpt.
    pub body: TimelineBody,
    pub replies: u32,
    pub latest: Option<Quoted>,
    /// When the thread last changed: its latest reply, else the root.
    pub activity_ms: u64,
}

/// Another member's read receipt, shown as a small avatar under a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadReceipt {
    pub user: UserId,
    pub name: Option<String>,
}

impl TimelineItem {
    /// The server has the message, so it can take a reaction or a reply.
    pub fn is_remote(&self) -> bool {
        self.event_id.is_some()
    }

    /// What each pill of the message names, whether the body is plain or rich.
    pub fn pill_targets(&self) -> Box<dyn Iterator<Item = &crate::MentionTarget> + '_> {
        match &self.body {
            TimelineBody::Rich(rich) => Box::new(rich.mention_targets()),
            _ => Box::new(self.mentions.iter().map(|m| &m.target)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicRoom {
    pub id: RoomId,
    pub alias: Option<String>,
    pub name: Option<String>,
    pub topic: Option<String>,
    pub members: u64,
    pub is_space: bool,
    /// Its join rule is `knock`: the user asks to join instead of joining.
    pub knock: bool,
}

/// The first two alphanumeric grapheme clusters of `name`, the first
/// uppercased. A one-letter name gives one letter, no letters gives `?`.
pub fn space_initials(name: &str) -> String {
    let mut out = String::new();
    let letters = name
        .graphemes(true)
        .filter(|g| g.chars().next().is_some_and(char::is_alphanumeric))
        .take(2);
    for (i, g) in letters.enumerate() {
        if i == 0 {
            out.extend(g.chars().flat_map(char::to_uppercase));
        } else {
            out.push_str(g);
        }
    }
    if out.is_empty() {
        out.push('?');
    }
    out
}

/// The "Add existing rooms" picker of a space, or the confirm to remove a room from it. Kept in
/// `AppState::space_children`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpaceChildrenDialog {
    Add(AddToSpace),
    Remove(RemoveFromSpace),
}

/// The picker of joined rooms to add to `space`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddToSpace {
    pub space: RoomId,
    /// What the user typed to narrow the list. Matches room names, case folded.
    pub filter: String,
    /// The ticked rooms.
    pub selected: std::collections::BTreeSet<RoomId>,
    pub state: crate::moderation::DialogState,
}

/// The confirm to remove `room` from `space`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveFromSpace {
    pub space: RoomId,
    pub room: RoomId,
    pub state: crate::moderation::DialogState,
}

/// The rooms the picker offers for `space`: joined rooms, not direct messages, that are not
/// in the space yet. `filter` narrows them by name, case folded. List order is kept.
pub fn space_candidates<'a>(
    rooms: &'a [RoomSummary],
    space: &RoomId,
    filter: &str,
) -> Vec<&'a RoomSummary> {
    let filter = filter.trim().to_lowercase();
    rooms
        .iter()
        .filter(|r| {
            r.membership == Membership::Joined
                && !r.is_dm
                && !r.parent_spaces.contains(space)
                && (filter.is_empty() || r.name.to_lowercase().contains(&filter))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{RichBlock, RichBody, RichSpan, RichStyle, TextKind, TimelineBody, space_initials};

    #[test]
    fn plain_text_still_reads_as_text() {
        let body = TimelineBody::Text("hi".into());
        assert_eq!(body.text(), Some("hi"));
        assert_eq!(TimelineBody::Encrypted.text(), None);
    }

    #[test]
    fn rich_body_reads_as_its_plain_words() {
        let rich = RichBody {
            kind: TextKind::Text,
            plain: "**hi** there".into(),
            blocks: vec![
                RichBlock::Heading {
                    level: 1,
                    spans: vec![RichSpan::styled(
                        "hi",
                        RichStyle {
                            bold: true,
                            ..RichStyle::default()
                        },
                    )],
                },
                RichBlock::Code("let x;\nlet y;".into()),
            ],
        };
        assert_eq!(rich.words(), "hi\nlet x;\nlet y;");
        let body = TimelineBody::Rich(Box::new(rich));
        assert_eq!(body.text(), Some("**hi** there"));
    }

    #[test]
    fn spoilers_are_counted_per_message() {
        let mut rich = RichBody::plain(TextKind::Text, "a");
        assert_eq!(rich.spoilers(), 0);
        rich.blocks.push(RichBlock::Quote(vec![
            RichSpan {
                spoiler: Some(0),
                ..RichSpan::plain("x")
            },
            RichSpan {
                spoiler: Some(1),
                ..RichSpan::plain("y")
            },
        ]));
        assert_eq!(rich.spoilers(), 2);
    }

    #[test]
    fn an_emote_without_formatting_is_one_paragraph() {
        let rich = RichBody::plain(TextKind::Emote, "waves");
        assert_eq!(rich.kind, TextKind::Emote);
        assert_eq!(
            rich.blocks,
            vec![RichBlock::Paragraph(vec![RichSpan::plain("waves")])]
        );
    }

    #[test]
    fn pill_targets_read_plain_and_rich_bodies() {
        use crate::{Mention, MentionTarget, UserId};
        let bob = MentionTarget::User(UserId::new("@b:x").unwrap());
        let mut rich = RichBody::plain(TextKind::Text, "hi Bob");
        rich.blocks = vec![RichBlock::Paragraph(vec![
            RichSpan::plain("hi "),
            RichSpan {
                mention: Some(bob.clone()),
                ..RichSpan::plain("Bob")
            },
        ])];
        assert_eq!(rich.mention_targets().collect::<Vec<_>>(), [&bob]);
        let item = |body, mentions: Vec<Mention>| super::TimelineItem {
            id: crate::TimelineId::new("t"),
            send_state: crate::SendState::Sent,
            own: false,
            trust: super::MessageTrust::NotEncrypted,
            event_id: None,
            sender: UserId::new("@a:x").unwrap(),
            sender_name: None,
            body,
            timestamp_ms: 0,
            reactions: Vec::new(),
            reply_to: None,
            edited: false,
            can_edit: false,
            read_by: Vec::new(),
            mentions: mentions.into(),
            mentioned: Box::default(),
            mentions_me: false,
            thread: None,
            sender_avatar: None,
        };
        let rich_item = item(TimelineBody::Rich(Box::new(rich)), Vec::new());
        assert_eq!(rich_item.pill_targets().collect::<Vec<_>>(), [&bob]);
        let text_item = item(
            TimelineBody::Text("hi Bob".into()),
            vec![Mention {
                start: 3,
                end: 6,
                target: bob.clone(),
            }],
        );
        assert_eq!(text_item.pill_targets().collect::<Vec<_>>(), [&bob]);
    }

    #[test]
    fn ascii() {
        assert_eq!(space_initials("rust lang"), "Ru");
        assert_eq!(space_initials("  --Hello"), "He");
        assert_eq!(space_initials("a b"), "Ab");
    }

    #[test]
    fn unicode() {
        assert_eq!(space_initials("émile zola"), "Ém");
        assert_eq!(space_initials("日本語"), "日本");
        assert_eq!(space_initials("ßeta"), "SSe");
        // combining accent stays attached to its base letter
        assert_eq!(space_initials("e\u{301}x"), "E\u{301}x");
    }

    #[test]
    fn single_letter() {
        assert_eq!(space_initials("x"), "X");
        assert_eq!(space_initials("! x !"), "X");
    }

    #[test]
    fn excerpt_cuts_long_text_and_flattens_lines() {
        assert_eq!(super::excerpt("one\n two\tthree"), "one two three");
        let long = "x".repeat(super::EXCERPT_CHARS + 5);
        let cut = super::excerpt(&long);
        assert_eq!(cut.chars().count(), super::EXCERPT_CHARS + 1);
        assert!(cut.ends_with('\u{2026}'));
        let exact = "y".repeat(super::EXCERPT_CHARS);
        assert_eq!(super::excerpt(&exact), exact);
    }

    #[test]
    fn empty() {
        assert_eq!(space_initials(""), "?");
        assert_eq!(space_initials("  !! "), "?");
    }
}
