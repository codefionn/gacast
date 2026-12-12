use std::sync::Arc;

use eyeball_im::VectorDiff;
use futures_util::StreamExt;
use gacast_core::Message;
use gacast_core::{
    Attachment, AudioAttachment, Event, EventId, ListDiff, MediaId, MessageTrust, Quoted, Reaction,
    ReadReceipt, ReplyTo, RoomHeader, RoomId, SendState, TextKind, ThreadSummary, TimelineBody,
    TimelineId, TimelineItem, UserId, VideoAttachment, WAVEFORM_MAX, excerpt,
};
use matrix_sdk::{
    deserialized_responses::{VerificationLevel, VerificationState},
    ruma::events::room::{
        MediaSource,
        message::{FormattedBody, MessageFormat, MessageType},
    },
};
use matrix_sdk_ui::{
    Timeline,
    timeline::{
        EventSendState, EventTimelineItem, MsgLikeKind, TimelineEventShieldState,
        TimelineEventShieldStateCode, TimelineItem as SdkItem, TimelineItemContent,
        TimelineItemKind,
    },
};

use crate::service::EventSink;
use matrix_sdk::event_cache::RoomEventCacheUpdate;

/// The most waveform values core keeps of a voice message. Senders give about a hundred.
const MAX_WAVEFORM: usize = 1024;

/// The `mxc://` uri of a media source. For encrypted media it names the ciphertext; the key
/// stays in the SDK item.
pub(crate) fn media_id(source: &MediaSource) -> MediaId {
    match source {
        MediaSource::Plain(uri) => MediaId::new(uri.as_str()),
        MediaSource::Encrypted(file) => MediaId::new(file.url.as_str()),
    }
}

/// The poster picture a video message carries, with the video's file name.
pub(crate) fn thumbnail_of(msgtype: &MessageType) -> Option<(&MediaSource, &str)> {
    match msgtype {
        MessageType::Video(c) => c
            .info
            .as_deref()
            .and_then(|i| i.thumbnail_source.as_ref())
            .map(|s| (s, c.filename())),
        _ => None,
    }
}

/// The media source of a message that carries a file, with its file name.
pub(crate) fn media_of(msgtype: &MessageType) -> Option<(&MediaSource, &str)> {
    match msgtype {
        MessageType::Image(c) => Some((&c.source, c.filename())),
        MessageType::File(c) => Some((&c.source, c.filename())),
        MessageType::Audio(c) => Some((&c.source, c.filename())),
        MessageType::Video(c) => Some((&c.source, c.filename())),
        _ => None,
    }
}

/// The keys that mark a picture or a video as a spoiler (MSC4193): the unstable flag gacast
/// and Cinny send, the unstable reason beside it, and the `m.spoiler` object with a `reason`
/// the proposal names for when it is stable.
const SPOILER_KEYS: [&str; 3] = [
    crate::chat::MEDIA_SPOILER,
    "page.codeberg.everypizza.msc4193.spoiler.reason",
    "m.spoiler",
];

/// Whether the content of an event marks its media as a spoiler. A flag of `true`, an object
/// (`{"reason": …}`) or a reason in words marks it; `false` and anything else do not.
pub(crate) fn content_spoiler(content: &serde_json::Map<String, serde_json::Value>) -> bool {
    use serde_json::Value;
    SPOILER_KEYS.iter().any(|key| match content.get(*key) {
        Some(Value::Bool(on)) => *on,
        Some(Value::Object(_) | Value::String(_)) => true,
        _ => false,
    })
}

/// Whether the raw event marks its media as a spoiler. The typed content drops fields it
/// does not know, so the flag is read from the JSON.
pub(crate) fn raw_spoiler(
    raw: &matrix_sdk::ruma::serde::Raw<matrix_sdk::ruma::events::AnySyncTimelineEvent>,
) -> bool {
    raw.get_field::<serde_json::Map<String, serde_json::Value>>("content")
        .ok()
        .flatten()
        .is_some_and(|content| content_spoiler(&content))
}

/// Marks a picture or a video as a spoiler. Other bodies have none.
pub(crate) fn mark_spoiler(body: &mut TimelineBody) {
    match body {
        TimelineBody::Image(file) => file.spoiler = true,
        TimelineBody::Video(video) => video.file.spoiler = true,
        _ => {}
    }
}

/// How core shows a sticker: a picture named by its body.
pub(crate) fn sticker_body(
    content: &matrix_sdk::ruma::events::sticker::StickerEventContent,
) -> TimelineBody {
    let info = &content.info;
    TimelineBody::Sticker(Box::new(Attachment {
        name: content.body.clone(),
        caption: None,
        mime: info.mimetype.clone(),
        size: info.size.map(u64::from),
        width: dimension(info.width),
        height: dimension(info.height),
        media: Some(media_id(&MediaSource::from(content.source.clone()))),
        spoiler: false,
    }))
}

fn dimension(n: Option<matrix_sdk::ruma::UInt>) -> Option<u32> {
    n.and_then(|n| u32::try_from(u64::from(n)).ok())
}

/// The HTML of a formatted body, when it is in the one format the spec defines.
fn html_of(formatted: Option<&FormattedBody>) -> Option<&str> {
    formatted
        .filter(|f| f.format == MessageFormat::Html)
        .map(|f| f.body.as_str())
}

fn rich(kind: TextKind, body: &str, html: Option<&str>) -> TimelineBody {
    TimelineBody::Rich(Box::new(crate::html::rich_body(kind, body, html)))
}

/// How core shows a message body. Pictures become `Image`, audio clips `Audio`, videos
/// `Video`; other files become `File`, which the user can save.
pub(crate) fn message_body(msgtype: &MessageType) -> TimelineBody {
    let caption = |c: Option<&str>| c.filter(|c| !c.trim().is_empty()).map(str::to_owned);
    match msgtype {
        MessageType::Text(t) => match html_of(t.formatted.as_ref()) {
            Some(html) => rich(TextKind::Text, &t.body, Some(html)),
            None => TimelineBody::Text(t.body.clone()),
        },
        MessageType::Notice(t) => rich(TextKind::Notice, &t.body, html_of(t.formatted.as_ref())),
        MessageType::Emote(t) => rich(TextKind::Emote, &t.body, html_of(t.formatted.as_ref())),
        MessageType::Image(c) => {
            let info = c.info.as_deref();
            TimelineBody::Image(Box::new(Attachment {
                name: c.filename().to_owned(),
                caption: caption(c.caption()),
                mime: info.and_then(|i| i.mimetype.clone()),
                size: info.and_then(|i| i.size).map(u64::from),
                width: dimension(info.and_then(|i| i.width)),
                height: dimension(info.and_then(|i| i.height)),
                media: Some(media_id(&c.source)),
                spoiler: false,
            }))
        }
        MessageType::File(c) => {
            let info = c.info.as_deref();
            TimelineBody::File(Box::new(Attachment {
                name: c.filename().to_owned(),
                caption: caption(c.caption()),
                mime: info.and_then(|i| i.mimetype.clone()),
                size: info.and_then(|i| i.size).map(u64::from),
                width: None,
                height: None,
                media: Some(media_id(&c.source)),
                spoiler: false,
            }))
        }
        MessageType::Audio(c) => {
            let info = c.info.as_deref();
            let file = Attachment {
                name: c.filename().to_owned(),
                caption: caption(c.caption()),
                mime: info.and_then(|i| i.mimetype.clone()),
                size: info.and_then(|i| i.size).map(u64::from),
                width: None,
                height: None,
                media: Some(media_id(&c.source)),
                spoiler: false,
            };
            // MSC3245 voice messages carry the length and the waveform in the MSC1767 block.
            let details = c.audio.as_ref();
            let duration = details
                .map(|a| a.duration)
                .or_else(|| info.and_then(|i| i.duration));
            let waveform = details
                .map(|a| {
                    a.waveform
                        .iter()
                        .take(MAX_WAVEFORM)
                        .map(|v| {
                            u16::try_from(u64::from(v.get()))
                                .unwrap_or(WAVEFORM_MAX)
                                .min(WAVEFORM_MAX)
                        })
                        .collect()
                })
                .unwrap_or_default();
            TimelineBody::Audio(Box::new(AudioAttachment {
                file,
                duration_ms: duration.map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
                waveform,
                voice: c.voice.is_some(),
            }))
        }
        MessageType::Video(c) => {
            let info = c.info.as_deref();
            TimelineBody::Video(Box::new(VideoAttachment {
                file: Attachment {
                    name: c.filename().to_owned(),
                    caption: caption(c.caption()),
                    mime: info.and_then(|i| i.mimetype.clone()),
                    size: info.and_then(|i| i.size).map(u64::from),
                    width: dimension(info.and_then(|i| i.width)),
                    height: dimension(info.and_then(|i| i.height)),
                    media: Some(media_id(&c.source)),
                    spoiler: false,
                },
                duration_ms: info
                    .and_then(|i| i.duration)
                    .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
                thumbnail: info.and_then(|i| i.thumbnail_source.as_ref()).map(media_id),
            }))
        }
        // The extensible `m.text` and `m.location` fields win over `body` and `geo_uri`.
        MessageType::Location(l) => TimelineBody::Location(Box::new(gacast_core::Location {
            body: l.plain_text_representation().to_owned(),
            geo_uri: l.geo_uri().to_owned(),
        })),
        other => TimelineBody::Other(Message::new("timeline.kind.raw").with("body", other.body())),
    }
}

/// The reactions of an item, by key in the order the SDK keeps them.
///
/// `own` is left false here: the mirror knows who the user is and sets it.
fn reactions_of(content: &TimelineItemContent) -> Vec<Reaction> {
    let Some(by_key) = content.reactions() else {
        return Vec::new();
    };
    by_key
        .iter()
        .filter(|(_, senders)| !senders.is_empty())
        .map(|(key, senders)| Reaction {
            key: key.clone(),
            count: u32::try_from(senders.len()).unwrap_or(u32::MAX),
            own: false,
            senders: senders
                .keys()
                .filter_map(|u| UserId::new(u.to_string()).ok())
                .collect(),
        })
        .collect()
}

/// The message an item answers. The quoted part is there once the SDK has the answered
/// event.
fn reply_of(content: &TimelineItemContent) -> Option<ReplyTo> {
    use matrix_sdk_ui::timeline::TimelineDetails;
    let details = content.in_reply_to()?;
    let event_id = EventId::new(details.event_id.to_string()).ok()?;
    let quoted = match &details.event {
        TimelineDetails::Ready(ev) => quoted_of(ev),
        _ => None,
    };
    Some(ReplyTo { event_id, quoted })
}

/// An embedded event cut down to its sender and an excerpt, for a quote or a thread summary.
pub(crate) fn quoted_of(ev: &matrix_sdk_ui::timeline::EmbeddedEvent) -> Option<Quoted> {
    use matrix_sdk_ui::timeline::TimelineDetails;
    let sender = UserId::new(ev.sender.to_string()).ok()?;
    let sender_name = match &ev.sender_profile {
        TimelineDetails::Ready(p) => p.display_name.clone(),
        _ => None,
    };
    let body = body_of(
        &ev.content,
        &name_or_id(sender_name.as_deref(), sender.as_str()),
    );
    Some(Quoted {
        sender,
        sender_name,
        body: excerpt_body(body),
    })
}

/// A body as one plain line: text cut to an excerpt, rich text to its plain words.
pub(crate) fn excerpt_body(body: TimelineBody) -> TimelineBody {
    match body {
        TimelineBody::Text(text) => TimelineBody::Text(excerpt(&text)),
        // A quote is one plain line: the formatting stays with the message. An emote stays
        // an emote, so the quote can name who acts.
        TimelineBody::Rich(rich) if rich.kind == TextKind::Emote => TimelineBody::Rich(Box::new(
            gacast_core::RichBody::plain(TextKind::Emote, &excerpt(&rich.plain)),
        )),
        TimelineBody::Rich(rich) => TimelineBody::Text(excerpt(&rich.plain)),
        other => other,
    }
}

/// The thread a root starts: its reply count and latest reply. `None` for a message that
/// starts no thread.
fn thread_of(content: &TimelineItemContent) -> Option<ThreadSummary> {
    use matrix_sdk_ui::timeline::TimelineDetails;
    let summary = content.thread_summary()?;
    let latest = match &summary.latest_event {
        TimelineDetails::Ready(ev) => quoted_of(ev),
        _ => None,
    };
    Some(ThreadSummary {
        replies: summary.num_replies,
        latest,
    })
}

/// How core shows an item. `sender` is the name of whoever sent it, for the sentences that
/// say what changed in the room.
pub(crate) fn body_of(content: &TimelineItemContent, sender: &str) -> TimelineBody {
    match content {
        TimelineItemContent::MsgLike(m) => match &m.kind {
            MsgLikeKind::Message(msg) => match msg.msgtype() {
                // The body is a fallback for clients without in-room verification. gacast
                // has it, so it says what happened instead.
                MessageType::VerificationRequest(request) => TimelineBody::Notice(
                    Message::new("timeline.notice.verification_request")
                        .with("sender", sender)
                        .with("target", request.to.as_str()),
                ),
                other => message_body(other),
            },
            MsgLikeKind::UnableToDecrypt(_) => TimelineBody::Encrypted,
            MsgLikeKind::Sticker(sticker) => sticker_body(sticker.content()),
            MsgLikeKind::Poll(state) => crate::polls::poll_body(state),
            MsgLikeKind::Redacted => TimelineBody::Other("timeline.kind.deleted".into()),
            _ => TimelineBody::Other("timeline.kind.unsupported_message".into()),
        },
        TimelineItemContent::MembershipChange(change) => {
            TimelineBody::Notice(crate::notice::membership(change, sender))
        }
        TimelineItemContent::ProfileChange(change) => {
            TimelineBody::Notice(crate::notice::profile(change))
        }
        TimelineItemContent::OtherState(state) => {
            TimelineBody::Notice(crate::notice::room(state, sender))
        }
        // A call started in the room (MatrixRTC). The room's header has the button to join.
        TimelineItemContent::RtcNotification { .. } => TimelineBody::Notice(
            Message::new("timeline.notice.call_started").with("sender", sender),
        ),
        // A call of the kind before MatrixRTC, which gacast does not take.
        TimelineItemContent::CallInvite => {
            TimelineBody::Notice(Message::new("timeline.notice.call_legacy").with("sender", sender))
        }
        _ => TimelineBody::Other("timeline.kind.unsupported_event".into()),
    }
}

/// The name to show for `user`: the display name when there is one, else the user id.
pub(crate) fn name_or_id(name: Option<&str>, user: &str) -> String {
    name.map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(user)
        .to_owned()
}

fn shield_reason(code: TimelineEventShieldStateCode) -> Message {
    use TimelineEventShieldStateCode::*;
    match code {
        AuthenticityNotGuaranteed => Message::new("trust.shield.authenticity"),
        UnknownDevice => Message::new("trust.shield.unknown_device"),
        UnsignedDevice => Message::new("trust.shield.unsigned_device"),
        UnverifiedIdentity => Message::new("trust.shield.unverified_identity"),
        VerificationViolation => Message::new("trust.shield.identity_changed"),
        MismatchedSender => Message::new("trust.shield.mismatched_sender"),
        SentInClear => Message::new("trust.shield.sent_in_clear"),
    }
}

/// Maps the SDK shield to a message trust. gacast decides grey or red by the
/// code, not by the SDK's colour: a device that has not been cross-signed is
/// `Unverified` (grey) even though the SDK's lax mode paints it red.
pub(crate) fn trust_of(
    room_encrypted: bool,
    has_encryption_info: bool,
    message_like: bool,
    undecryptable: bool,
    shield: TimelineEventShieldState,
) -> MessageTrust {
    use TimelineEventShieldStateCode::*;
    // An event that cannot be decrypted was encrypted, whatever the room
    // flag says.
    if undecryptable {
        return MessageTrust::Warning("trust.undecryptable".into());
    }
    // An event that carries encryption info was decrypted, so it is encrypted
    // even when the room flag has not caught up (or was never set).
    if !room_encrypted && !has_encryption_info {
        return MessageTrust::NotEncrypted;
    }
    // State events are never encrypted, so the SDK shield would flag them
    // as sent in clear. Only messages carry a meaningful shield.
    if !message_like {
        return MessageTrust::Encrypted;
    }
    match shield {
        TimelineEventShieldState::None => MessageTrust::Encrypted,
        TimelineEventShieldState::Red { code } | TimelineEventShieldState::Grey { code } => {
            let reason = shield_reason(code);
            match code {
                AuthenticityNotGuaranteed | UnsignedDevice | UnverifiedIdentity => {
                    MessageTrust::Unverified(reason)
                }
                UnknownDevice | VerificationViolation | MismatchedSender | SentInClear => {
                    MessageTrust::Warning(reason)
                }
            }
        }
    }
}

fn send_state_of(ev: &EventTimelineItem) -> SendState {
    match ev.send_state() {
        None | Some(EventSendState::Sent { .. }) => SendState::Sent,
        Some(EventSendState::NotSentYet { .. }) => SendState::Sending,
        Some(EventSendState::SendingFailed { error, .. }) => {
            SendState::Failed(Message::with_error("err.external", error))
        }
    }
}

/// Maps an SDK item. Virtual items (date dividers, read marker) give `None`.
pub(crate) fn to_core(
    item: &SdkItem,
    room_encrypted: bool,
    fresh: Option<&VerificationState>,
) -> Option<TimelineItem> {
    let TimelineItemKind::Event(ev) = item.kind() else {
        return None;
    };
    let sender = UserId::new(ev.sender().to_string()).ok()?;
    let (sender_name, sender_avatar) = match ev.sender_profile() {
        matrix_sdk_ui::timeline::TimelineDetails::Ready(p) => (
            p.display_name.clone(),
            p.avatar_url.as_ref().map(ToString::to_string),
        ),
        _ => (None, None),
    };
    let body = body_of(
        ev.content(),
        &name_or_id(sender_name.as_deref(), sender.as_str()),
    );
    let undecryptable = matches!(
        ev.content(),
        TimelineItemContent::MsgLike(m) if matches!(m.kind, MsgLikeKind::UnableToDecrypt(_))
    );
    let message_like = matches!(ev.content(), TimelineItemContent::MsgLike(_));
    let shield = if !message_like {
        TimelineEventShieldState::None
    } else {
        // The lax shield reports changed identities and unknown devices. A
        // sender the user has not verified shows nothing there, but gacast
        // shows it, so the strict shield fills the gap.
        let (lax, strict) = match fresh {
            Some(vs) => (
                vs.to_shield_state_lax().into(),
                vs.to_shield_state_strict().into(),
            ),
            None => (ev.get_shield(false), ev.get_shield(true)),
        };
        if matches!(lax, TimelineEventShieldState::None) {
            strict
        } else {
            lax
        }
    };
    let mentioned = ev.content().as_message().and_then(|m| m.mentions());
    let room_mentioned = mentioned.is_some_and(|m| m.room);
    let mut body = body;
    if room_mentioned && let TimelineBody::Rich(rich) = &mut body {
        crate::html::mark_everyone(rich);
    }
    // A local echo has no JSON yet: it shows covered once the server has it.
    if ev.original_json().is_some_and(raw_spoiler) {
        mark_spoiler(&mut body);
    }
    Some(TimelineItem {
        id: TimelineId::new(item.unique_id().0.clone()),
        send_state: send_state_of(ev),
        own: ev.is_own(),
        trust: trust_of(
            room_encrypted,
            ev.encryption_info().is_some(),
            message_like,
            undecryptable,
            shield,
        ),
        event_id: ev.event_id().and_then(|e| EventId::new(e.to_string()).ok()),
        sender,
        sender_name,
        sender_avatar,
        body: body.clone(),
        timestamp_ms: u64::from(ev.timestamp().get()),
        reactions: reactions_of(ev.content()),
        reply_to: reply_of(ev.content()).map(Box::new),
        edited: ev.content().as_message().is_some_and(|m| m.is_edited()),
        // Only text: a caption edit is a different request, which the app does not make.
        can_edit: ev.is_editable() && ev.event_id().is_some() && body.text().is_some(),
        read_by: ev
            .read_receipts()
            .keys()
            .filter_map(|u| UserId::new(u.to_string()).ok())
            .map(|user| ReadReceipt { user, name: None })
            .collect(),
        mentions: pills_of(&body, room_mentioned).into(),
        mentioned: mentioned
            .iter()
            .flat_map(|m| &m.user_ids)
            .filter_map(|u| UserId::new(u.to_string()).ok())
            .collect(),
        // `@room` mentions everyone; `mark_own` adds the user's own name.
        mentions_me: room_mentioned,
        thread: thread_of(ev.content()).map(Box::new),
    })
}

/// The pills of a plain text: `@room` in it when `m.mentions` says the message mentions the
/// room. A plain text has no formatted body, so it has no links; a rich body marks its pills
/// on its spans (see [`crate::html`]).
fn pills_of(body: &TimelineBody, room: bool) -> Vec<gacast_core::Mention> {
    let mut pills = Vec::new();
    if let TimelineBody::Text(text) = body
        && room
    {
        crate::mention::add_everyone(text, &mut pills);
    }
    pills
}

/// Reads the verification state of decrypted events from the crypto store,
/// so a verification shows up in existing messages at once.
///
/// The crypto store keeps the sender of a Megolm session as "unverified" for
/// good once it was recorded so. Verifying the sender later does not upgrade
/// it. So an event that still reads unverified is checked against the
/// sender's device as it stands now (`Device::is_verified`, the SDK's own
/// cross-signing check).
async fn fresh_states(
    room: &matrix_sdk::Room,
    decrypted: Vec<(String, String, matrix_sdk::ruma::OwnedUserId)>,
) -> std::collections::HashMap<String, VerificationState> {
    let mut out = std::collections::HashMap::new();
    let enc = room.client().encryption();
    for (id, session, sender) in decrypted {
        let Some(info) = room.get_encryption_info(&session, &sender).await else {
            continue;
        };
        let mut state = info.verification_state.clone();
        // Only retroactively upgrade `UnverifiedIdentity` (never `UnsignedDevice`), and bind
        // the Megolm session's Curve25519 key (and claimed Ed25519 key, if present) to the
        // currently verified device while ensuring the key was not forwarded (`forwarder.is_none()`).
        if matches!(
            state,
            VerificationState::Unverified(VerificationLevel::UnverifiedIdentity)
        ) && let matrix_sdk::deserialized_responses::AlgorithmInfo::MegolmV1AesSha2 {
            curve25519_key,
            sender_claimed_keys,
            ..
        } = &info.algorithm_info
            && info.forwarder.is_none()
            && let Some(device) = &info.sender_device
            && enc
                .get_device(&sender, device)
                .await
                .ok()
                .flatten()
                .is_some_and(|d| {
                    let claimed_ed25519_ok = sender_claimed_keys
                        .get(&matrix_sdk::ruma::DeviceKeyAlgorithm::Ed25519)
                        .is_none_or(|claimed| {
                            d.ed25519_key().is_some_and(|k| k.to_base64() == *claimed)
                        });
                    d.is_verified()
                        && d.curve25519_key()
                            .is_some_and(|k| k.to_base64() == *curve25519_key)
                        && claimed_ed25519_ok
                })
        {
            state = VerificationState::Verified;
        }
        out.insert(id, state);
    }
    out
}

/// SDK timelines hold virtual items that core does not show. The mirror keeps
/// one slot per SDK item (`None` for virtual) and turns SDK diffs into diffs
/// over the visible items only.
pub(crate) struct Mirror<S: Source = Arc<SdkItem>> {
    /// The SDK items as they came, to convert again when the room's
    /// encryption flag changes.
    raw: eyeball_im::Vector<S>,
    items: Vec<Option<TimelineItem>>,
    /// Items that never reached the SDK send queue (it refused the send, for
    /// example because the room was left). They always come last.
    failed: Vec<TimelineItem>,
    /// Verification states read fresh from the crypto store, by unique item
    /// id, for events whose SDK item has not caught up with a verification.
    fresh: std::collections::HashMap<String, VerificationState>,
    /// Read for every converted item: a room can become encrypted later.
    encrypted: Box<dyn Fn() -> bool + Send>,
    /// The signed-in user, to mark the reactions that are theirs.
    me: Option<UserId>,
    /// What the event cache says about the polls the SDK holds as ended, by unique item id.
    /// See [`crate::polls`] for why the SDK's word is not enough.
    polls: std::collections::HashMap<String, crate::polls::Tally>,
    /// The users the account ignores. Their items do not show.
    ignored: std::collections::HashSet<String>,
    /// Put in front of every item id: [`THREAD_ID_PREFIX`] for a thread timeline.
    id_prefix: &'static str,
}

/// The start of the id of every item of a thread timeline. Each SDK timeline numbers its
/// items on its own, so a thread item and a main timeline item can have the same SDK id.
/// The prefix keeps them apart in core, and tells the adapter which timeline an id is from.
pub(crate) const THREAD_ID_PREFIX: &str = "thread:";

/// `item` with `prefix` in front of its id.
fn with_prefix(mut item: TimelineItem, prefix: &str) -> TimelineItem {
    if !prefix.is_empty() {
        item.id = TimelineId::new(format!("{prefix}{}", item.id));
    }
    item
}

/// Whether `id` names an item of the open thread rather than of the main timeline.
pub(crate) fn is_thread_id(id: &TimelineId) -> bool {
    id.as_str().starts_with(THREAD_ID_PREFIX)
}

/// The SDK's unique id behind `id`, for a lookup in the timeline [`is_thread_id`] names.
pub(crate) fn sdk_unique(id: &TimelineId) -> &str {
    id.as_str()
        .strip_prefix(THREAD_ID_PREFIX)
        .unwrap_or(id.as_str())
}

/// Marks the reactions `me` sent.
fn mark_own(item: Option<TimelineItem>, me: Option<&UserId>) -> Option<TimelineItem> {
    let mut item = item?;
    if let Some(me) = me {
        for reaction in &mut item.reactions {
            reaction.own = reaction.senders.contains(me);
        }
        // The user's own message mentions nobody to them.
        let mentions_me = !item.own
            && (item.mentions_me
                || item.mentioned.contains(me)
                || item.pill_targets().any(|t| match t {
                    gacast_core::MentionTarget::User(u) => u == me,
                    gacast_core::MentionTarget::Everyone => true,
                    gacast_core::MentionTarget::Room(_) => false,
                }));
        item.mentions_me = mentions_me;
    }
    crate::polls::mark_own_vote(&mut item.body, me);
    Some(item)
}

/// One SDK item as core shows it: its trust, what gacast trusts about a poll's end, and
/// the user's own reactions and vote marked.
fn convert_one<S: Source>(
    i: &S,
    encrypted: bool,
    fresh: &std::collections::HashMap<String, VerificationState>,
    polls: &std::collections::HashMap<String, crate::polls::Tally>,
    me: Option<&UserId>,
    ignored: &std::collections::HashSet<String>,
) -> Option<TimelineItem> {
    let unique = i.unique();
    let mut item = i.core(encrypted, fresh.get(&unique))?;
    if ignored.contains(item.sender.as_str()) {
        return None;
    }
    crate::polls::apply_tally(&mut item.body, polls.get(&unique));
    mark_own(Some(item), me)
}

/// What the mirror needs from an SDK item. The SDK's own item cannot be built
/// outside the SDK, so tests use a stand-in.
pub(crate) trait Source: Clone {
    /// The SDK's unique id of the item.
    fn unique(&self) -> String;
    /// The item as core shows it. `None` for virtual items.
    fn core(&self, encrypted: bool, fresh: Option<&VerificationState>) -> Option<TimelineItem>;
    /// Session id and sender, for a decrypted event.
    fn decrypted(&self) -> Option<(String, matrix_sdk::ruma::OwnedUserId)>;
    /// The poll the item is, when the SDK holds it as ended.
    fn ended_poll(&self) -> Option<crate::polls::EndedPoll> {
        None
    }
}

impl Source for Arc<SdkItem> {
    fn unique(&self) -> String {
        self.unique_id().0.clone()
    }

    fn core(&self, encrypted: bool, fresh: Option<&VerificationState>) -> Option<TimelineItem> {
        to_core(self, encrypted, fresh)
    }

    fn decrypted(&self) -> Option<(String, matrix_sdk::ruma::OwnedUserId)> {
        let ev = self.as_event()?;
        let session = ev.encryption_info()?.session_id()?.to_owned();
        Some((session, ev.sender().to_owned()))
    }

    fn ended_poll(&self) -> Option<crate::polls::EndedPoll> {
        let ev = self.as_event()?;
        let state = ev.content().as_poll()?;
        crate::polls::ended_poll(self.unique(), ev, state)
    }
}

impl<S: Source> Mirror<S> {
    pub fn new(encrypted: impl Fn() -> bool + Send + 'static) -> Self {
        Self {
            raw: eyeball_im::Vector::new(),
            items: Vec::new(),
            failed: Vec::new(),
            fresh: std::collections::HashMap::new(),
            encrypted: Box::new(encrypted),
            me: None,
            polls: std::collections::HashMap::new(),
            ignored: std::collections::HashSet::new(),
            id_prefix: "",
        }
    }

    /// Marks this as a thread's mirror: its item ids get [`THREAD_ID_PREFIX`].
    pub fn with_thread(mut self, thread: bool) -> Self {
        self.id_prefix = if thread { THREAD_ID_PREFIX } else { "" };
        self
    }

    /// Hides the items of `ignored` users and shows those of users no longer in it. A change
    /// resets the visible list.
    pub fn set_ignored(
        &mut self,
        ignored: std::collections::HashSet<String>,
    ) -> Vec<ListDiff<TimelineItem>> {
        if ignored == self.ignored {
            return Vec::new();
        }
        self.ignored = ignored;
        let encrypted = (self.encrypted)();
        self.items = self
            .raw
            .iter()
            .map(|i| self.convert(i, encrypted))
            .collect();
        vec![ListDiff::Reset(self.visible())]
    }

    /// Says who the user is, so their reactions are marked as theirs.
    pub fn with_me(mut self, me: UserId) -> Self {
        self.me = Some(me);
        self
    }

    /// Starts with refused sends kept from an earlier visit to the room.
    pub fn with_failed(mut self, failed: Vec<TimelineItem>) -> Self {
        self.failed = failed;
        self
    }

    pub fn failed(&self) -> Vec<TimelineItem> {
        self.failed.clone()
    }

    /// Converts everything again, for a changed room encryption flag, and
    /// reports the items that changed as `Set` diffs.
    pub fn refresh(&mut self) -> Vec<ListDiff<TimelineItem>> {
        let encrypted = (self.encrypted)();
        let new: Vec<Option<TimelineItem>> = self
            .raw
            .iter()
            .map(|i| self.convert(i, encrypted))
            .collect();
        let mut out = set_diffs(&self.items, &new, 0);
        self.items = new;
        let old = std::mem::take(&mut self.failed);
        self.failed = old
            .iter()
            .cloned()
            .map(|mut i| {
                i.trust = refused_trust(encrypted);
                i
            })
            .collect();
        let old: Vec<_> = old.into_iter().map(Some).collect();
        let new: Vec<_> = self.failed.iter().cloned().map(Some).collect();
        out.extend(set_diffs(&old, &new, self.sdk_len()));
        out
    }

    fn convert(&self, i: &S, encrypted: bool) -> Option<TimelineItem> {
        convert_one(
            i,
            encrypted,
            &self.fresh,
            &self.polls,
            self.me.as_ref(),
            &self.ignored,
        )
        .map(|item| with_prefix(item, self.id_prefix))
    }

    /// The polls the SDK holds as ended, for [`crate::polls::check_ends`].
    pub fn ended_polls(&self) -> Vec<crate::polls::EndedPoll> {
        self.raw.iter().filter_map(Source::ended_poll).collect()
    }

    /// Takes what the event cache says about the ended polls and reports the items that
    /// changed. Nothing changes when the answer is the same as last time.
    pub fn refresh_polls(
        &mut self,
        tallies: std::collections::HashMap<String, crate::polls::Tally>,
    ) -> Vec<ListDiff<TimelineItem>> {
        if tallies == self.polls {
            return Vec::new();
        }
        self.polls = tallies;
        self.refresh()
    }

    /// The decrypted events with their session id and sender, by unique id.
    pub fn decrypted(&self) -> Vec<(String, String, matrix_sdk::ruma::OwnedUserId)> {
        self.raw
            .iter()
            .filter_map(|i| {
                let (session, sender) = i.decrypted()?;
                Some((i.unique(), session, sender))
            })
            .collect()
    }

    /// Ids of decrypted events that have no fresh verification state yet.
    pub fn unchecked(&self) -> Vec<(String, String, matrix_sdk::ruma::OwnedUserId)> {
        self.decrypted()
            .into_iter()
            .filter(|(id, ..)| !self.fresh.contains_key(id))
            .collect()
    }

    /// Takes verification states read fresh from the crypto store and
    /// reports the items whose trust changed.
    pub fn refresh_trust(
        &mut self,
        fresh: std::collections::HashMap<String, VerificationState>,
    ) -> Vec<ListDiff<TimelineItem>> {
        self.fresh.extend(fresh);
        self.refresh()
    }

    pub fn visible(&self) -> Vec<TimelineItem> {
        self.sdk_visible()
            .into_iter()
            .chain(self.failed.iter().cloned())
            .collect()
    }

    /// The event ids of the answers whose answered message is not loaded and was not asked
    /// for yet. Marks them as asked.
    pub fn replies_to_fetch(&self, asked: &mut std::collections::HashSet<EventId>) -> Vec<EventId> {
        self.items
            .iter()
            .flatten()
            .filter(|i| matches!(&i.reply_to, Some(r) if r.quoted.is_none()))
            .filter_map(|i| i.event_id.clone())
            .filter(|id| asked.insert(id.clone()))
            .collect()
    }

    fn sdk_visible(&self) -> Vec<TimelineItem> {
        self.items.iter().flatten().cloned().collect()
    }

    fn sdk_len(&self) -> usize {
        self.items.iter().flatten().count()
    }

    /// Adds a failed local item at the end.
    pub fn push_failed(&mut self, item: TimelineItem) -> ListDiff<TimelineItem> {
        self.failed.push(item.clone());
        ListDiff::PushBack(item)
    }

    /// Removes a failed local item and gives back its text.
    pub fn take_failed(&mut self, id: &TimelineId) -> Option<(String, ListDiff<TimelineItem>)> {
        let pos = self.failed.iter().position(|i| i.id == *id)?;
        let item = self.failed.remove(pos);
        let TimelineBody::Text(text) = item.body else {
            return None;
        };
        let index = self.sdk_len() + pos;
        Some((text, ListDiff::Remove { index }))
    }

    /// Applies an SDK diff. Failed local items are lifted off the end first
    /// and put back after, so SDK indexes stay right.
    pub fn apply(&mut self, d: VectorDiff<S>) -> Vec<ListDiff<TimelineItem>> {
        self.apply_raw(d.clone());
        let old_len = self.sdk_len();
        let Some(diff) = self.apply_sdk(d) else {
            return Vec::new();
        };
        if self.failed.is_empty() || matches!(diff, ListDiff::Reset(_)) {
            return match diff {
                ListDiff::Reset(_) => vec![ListDiff::Reset(self.visible())],
                other => vec![other],
            };
        }
        vec![
            ListDiff::Truncate { length: old_len },
            diff,
            ListDiff::Append(self.failed.clone()),
        ]
    }

    /// Applies a diff to the raw vector. `VectorDiff::apply` panics on an
    /// index out of range, so such diffs are clamped or ignored like
    /// `apply_sdk` does.
    fn apply_raw(&mut self, d: VectorDiff<S>) {
        let len = self.raw.len();
        let d = match d {
            VectorDiff::Insert { index, value } => VectorDiff::Insert {
                index: index.min(len),
                value,
            },
            VectorDiff::Set { index, .. } | VectorDiff::Remove { index } if index >= len => {
                return;
            }
            other => other,
        };
        d.apply(&mut self.raw);
    }

    fn vis(&self, index: usize) -> usize {
        self.items.iter().take(index).flatten().count()
    }

    fn apply_sdk(&mut self, d: VectorDiff<S>) -> Option<ListDiff<TimelineItem>> {
        let encrypted = (self.encrypted)();
        let (fresh, polls, ignored) = (&self.fresh, &self.polls, &self.ignored);
        let (me, prefix) = (self.me.as_ref(), self.id_prefix);
        let conv = |i: &S| {
            convert_one(i, encrypted, fresh, polls, me, ignored).map(|i| with_prefix(i, prefix))
        };
        match d {
            VectorDiff::Append { values } => {
                let items: Vec<_> = values.iter().map(conv).collect();
                let out: Vec<_> = items.iter().flatten().cloned().collect();
                self.items.extend(items);
                (!out.is_empty()).then_some(ListDiff::Append(out))
            }
            VectorDiff::Clear => {
                self.items.clear();
                Some(ListDiff::Clear)
            }
            VectorDiff::PushFront { value } => {
                let s = conv(&value);
                self.items.insert(0, s.clone());
                s.map(ListDiff::PushFront)
            }
            VectorDiff::PushBack { value } => {
                let s = conv(&value);
                self.items.push(s.clone());
                s.map(ListDiff::PushBack)
            }
            VectorDiff::PopFront => {
                if self.items.is_empty() {
                    return None;
                }
                self.items.remove(0).map(|_| ListDiff::PopFront)
            }
            VectorDiff::PopBack => self.items.pop().flatten().map(|_| ListDiff::PopBack),
            VectorDiff::Insert { index, value } => {
                let index = index.min(self.items.len());
                let s = conv(&value);
                let vi = self.vis(index);
                self.items.insert(index, s.clone());
                s.map(|value| ListDiff::Insert { index: vi, value })
            }
            VectorDiff::Set { index, value } => {
                let vi = self.vis(index);
                let slot = self.items.get_mut(index)?;
                let old = slot.is_some();
                let new = conv(&value);
                *slot = new.clone();
                match (old, new) {
                    (true, Some(value)) => Some(ListDiff::Set { index: vi, value }),
                    (true, None) => Some(ListDiff::Remove { index: vi }),
                    (false, Some(value)) => Some(ListDiff::Insert { index: vi, value }),
                    (false, None) => None,
                }
            }
            VectorDiff::Remove { index } => {
                if index >= self.items.len() {
                    return None;
                }
                let vi = self.vis(index);
                self.items
                    .remove(index)
                    .map(|_| ListDiff::Remove { index: vi })
            }
            VectorDiff::Truncate { length } => {
                if length >= self.items.len() {
                    return None;
                }
                self.items.truncate(length);
                Some(ListDiff::Truncate {
                    length: self.sdk_len(),
                })
            }
            VectorDiff::Reset { values } => {
                self.items = values.iter().map(conv).collect();
                Some(ListDiff::Reset(self.sdk_visible()))
            }
        }
    }
}

/// `Set` diffs for the slots whose item changed. `base` is the index of the
/// first slot among the visible items.
fn set_diffs(
    old: &[Option<TimelineItem>],
    new: &[Option<TimelineItem>],
    base: usize,
) -> Vec<ListDiff<TimelineItem>> {
    let mut out = Vec::new();
    let mut index = base;
    for (o, n) in old.iter().zip(new) {
        if let (Some(o), Some(n)) = (o, n) {
            if o != n {
                out.push(ListDiff::Set {
                    index,
                    value: n.clone(),
                });
            }
            index += 1;
        } else if n.is_some() {
            index += 1;
        }
    }
    out
}

/// The trust of an item the send queue refused: it never left, so it has
/// no shield, only the room's state.
fn refused_trust(encrypted: bool) -> MessageTrust {
    if encrypted {
        MessageTrust::Encrypted
    } else {
        MessageTrust::NotEncrypted
    }
}

/// Refused sends of one room, shared between visits to it.
pub(crate) type Refused = Arc<std::sync::Mutex<Vec<TimelineItem>>>;

/// Ids of refused items stay unique across visits to a room.
static FAILED_IDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A message the send queue refused, as a failed own item.
pub(crate) fn failed_item(
    body: String,
    error: Message,
    me: UserId,
    encrypted: bool,
) -> TimelineItem {
    let n = FAILED_IDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    TimelineItem {
        id: TimelineId::new(format!("failed-{n}")),
        send_state: SendState::Failed(error),
        own: true,
        trust: refused_trust(encrypted),
        event_id: None,
        sender: me,
        sender_name: None,
        sender_avatar: None,
        body: TimelineBody::Text(body),
        timestamp_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
        reactions: Vec::new(),
        reply_to: None,
        edited: false,
        can_edit: false,
        read_by: Vec::new(),
        mentions: Box::default(),
        mentioned: Box::default(),
        mentions_me: false,
        thread: None,
    }
}

type TrustTicks = std::pin::Pin<Box<dyn futures_util::Stream<Item = ()> + Send>>;

/// The next trust change. Pending forever when there is no stream or it ended,
/// so only this select arm is off.
async fn next_trust_tick(s: &mut Option<TrustTicks>) {
    match s {
        Some(st) => {
            if st.next().await.is_none() {
                *s = None;
            }
        }
        None => std::future::pending().await,
    }
}

/// Things the send path tells the timeline task.
pub(crate) enum Local {
    /// The SDK refused to queue `body`. Show it as a failed own message.
    Fail { body: String, error: Message },
    /// Drop the failed item `id` and hand back its text for a retry.
    Take(TimelineId, tokio::sync::oneshot::Sender<Option<String>>),
    /// Send the whole list again as a reset, for a core that started the list over.
    Resend,
}

/// What the send path hands the timeline task.
pub(crate) struct Sends {
    /// Failed sends to show, from the send path.
    pub local: tokio::sync::mpsc::UnboundedReceiver<Local>,
    /// The room's refused sends, read by the caller under the slot's lock in
    /// the step that installs the task, so none is lost in between.
    pub seed: Vec<TimelineItem>,
    /// The slot the task writes its failed items back to.
    pub refused: Refused,
}

/// Subscribes to `timeline` and forwards diffs until the task is aborted. With `thread` set,
/// `timeline` is that thread's and its diffs go out as `Event::ThreadTimelineChanged`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run(
    room: RoomId,
    thread: Option<EventId>,
    sdk_room: matrix_sdk::Room,
    me: UserId,
    timeline: Arc<Timeline>,
    sends: Sends,
    sink: Arc<dyn EventSink>,
    tracker: Arc<crate::identities::Tracker>,
) {
    let Sends {
        mut local,
        seed,
        refused,
    } = sends;
    let (initial, mut stream) = timeline.subscribe().await;
    let encrypted_room = sdk_room.clone();
    let mut mirror = Mirror::new(move || encrypted_room.encryption_state().is_encrypted())
        .with_failed(seed)
        .with_me(me.clone())
        .with_thread(thread.is_some());
    let mut info = sdk_room.subscribe_info();
    // A verified user, a new device signature or a changed identity changes
    // what the shield of existing messages says. Ask the SDK to look at the
    // events' encryption info again; it answers with `Set` diffs.
    let enc = sdk_room.client().encryption();
    let mut trust_changes: Vec<TrustTicks> = Vec::new();
    if let Ok(s) = enc.user_identities_stream().await {
        trust_changes.push(Box::pin(s.map(|_| ())));
    }
    if let Ok(s) = enc.devices_stream().await {
        trust_changes.push(Box::pin(s.map(|_| ())));
    }
    // With no stream at all, `select_all` would end at once; `None` turns
    // the arm off without stalling the other arms.
    let mut trust_changes: Option<TrustTicks> = (!trust_changes.is_empty())
        .then(|| Box::pin(futures_util::stream::select_all(trust_changes)) as TrustTicks);
    let keep = |mirror: &Mirror<Arc<SdkItem>>| {
        if let Ok(mut r) = refused.lock() {
            *r = mirror.failed();
        }
    };
    // Dropped with the task: the senders are not followed once the room is closed.
    let senders = tracker.timeline(room.clone());
    let emit = |diff: ListDiff<TimelineItem>| {
        senders.add(crate::identities::senders(&diff));
        sink.send(match &thread {
            None => Event::TimelineChanged {
                room: room.clone(),
                diff,
            },
            Some(root) => Event::ThreadTimelineChanged {
                room: room.clone(),
                root: root.clone(),
                diff,
            },
        });
    };
    // Items of ignored users stay hidden, from the first frame on.
    let mut ignored_changes = sdk_room.client().subscribe_to_ignore_user_list_changes();
    mirror.set_ignored(crate::ignore::current(&sdk_room.client()).await);
    for diff in mirror.apply(VectorDiff::Reset { values: initial }) {
        emit(diff);
    }
    // A poll end that arrives after the poll changes no item when the SDK already took an
    // earlier end, so the polls are checked again whenever the event cache takes events.
    // Kept for the task: dropping the handles lets the cache shrink.
    let cache = sdk_room.event_cache().await.ok();
    let mut cache_updates = match &cache {
        Some((cache, _)) => cache.subscribe().await.ok().map(|(_, s)| s),
        None => None,
    };
    let check_polls = async |mirror: &mut Mirror<Arc<SdkItem>>| {
        let ended = mirror.ended_polls();
        let tallies = if ended.is_empty() {
            std::collections::HashMap::new()
        } else {
            crate::polls::check_ends(&sdk_room, ended).await
        };
        mirror.refresh_polls(tallies)
    };
    for diff in check_polls(&mut mirror).await {
        emit(diff);
    }
    // Pull a page of history in the background of the stream loop: once at the start, and
    // again whenever the SDK clears the timeline. The event cache drops what it held after a
    // gappy sync and the next sync brings only the newest events, so without a new page the
    // view would keep just those.
    let refill = Arc::new(tokio::sync::Notify::new());
    let backfill = {
        let timeline = timeline.clone();
        let refill = refill.clone();
        async move {
            loop {
                if let Err(e) = timeline.paginate_backwards(30).await {
                    tracing::debug!("backfill: {e}");
                }
                refill.notified().await;
            }
        }
    };
    // Items whose answered message was asked for, by event id of the answer.
    let mut asked: std::collections::HashSet<EventId> = std::collections::HashSet::new();
    let forward = async {
        loop {
            tokio::select! {
                changed = info.next() => {
                    if changed.is_none() {
                        std::future::pending::<()>().await;
                    }
                    for diff in mirror.refresh() {
                        emit(diff);
                    }
                }
                list = ignored_changes.next() => {
                    let Some(list) = list else {
                        std::future::pending::<()>().await;
                        continue;
                    };
                    for diff in mirror.set_ignored(list.into_iter().collect()) {
                        emit(diff);
                    }
                }
                () = next_trust_tick(&mut trust_changes) => {
                    timeline.retry_decryption(Vec::<String>::new()).await;
                    // The SDK's own update can lag or miss a change, so read the
                    // fresh verification state of every decrypted event too.
                    let fresh = fresh_states(&sdk_room, mirror.decrypted()).await;
                    for diff in mirror.refresh_trust(fresh) {
                        emit(diff);
                    }
                }
                batch = stream.next() => {
                    let Some(batch) = batch else { break };
                    if clears(&batch) {
                        refill.notify_one();
                    }
                    for d in batch {
                        for diff in mirror.apply(d) {
                            emit(diff);
                        }
                    }
                    // An answer whose answered message is not in the timeline shows only its
                    // id. Ask the SDK to fetch that message once; it answers with a `Set` diff.
                    for id in mirror.replies_to_fetch(&mut asked) {
                        let timeline = timeline.clone();
                        tokio::spawn(async move {
                            if let Ok(id) = matrix_sdk::ruma::EventId::parse(id.as_str())
                                && let Err(e) = timeline.fetch_details_for_event(&id).await
                            {
                                tracing::debug!("reply details: {e}");
                            }
                        });
                    }
                    let unchecked = mirror.unchecked();
                    if !unchecked.is_empty() {
                        let fresh = fresh_states(&sdk_room, unchecked).await;
                        for diff in mirror.refresh_trust(fresh) {
                            emit(diff);
                        }
                    }
                    for diff in check_polls(&mut mirror).await {
                        emit(diff);
                    }
                }
                update = next_cache_update(&mut cache_updates) => {
                    if matches!(update, Some(RoomEventCacheUpdate::UpdateTimelineEvents(_)) | None) {
                        for diff in check_polls(&mut mirror).await {
                            emit(diff);
                        }
                    }
                }
                msg = local.recv() => match msg {
                    Some(Local::Fail { body, error }) => {
                        let encrypted = sdk_room.encryption_state().is_encrypted();
                        let item = failed_item(body, error, me.clone(), encrypted);
                        emit(mirror.push_failed(item));
                        keep(&mirror);
                    }
                    Some(Local::Take(id, reply)) => {
                        let taken = mirror.take_failed(&id);
                        let text = taken.map(|(text, diff)| {
                            emit(diff);
                            text
                        });
                        keep(&mirror);
                        let _ = reply.send(text);
                    }
                    Some(Local::Resend) => emit(ListDiff::Reset(mirror.visible())),
                    None => std::future::pending::<()>().await,
                },
            }
        }
    };
    // Where paging back through the room stands, whoever pages: the first page, the user's
    // scroll to the top, a jump. Core shows the room's start only once the SDK says it is in;
    // before, the first page's top read "Beginning of message history" with years left on
    // the server. A thread's timeline has no such line.
    let paging = async {
        let status = match &thread {
            None => timeline.live_back_pagination_status().await,
            Some(_) => None,
        };
        if let Some((now, mut statuses)) = status {
            let send = |status| {
                sink.send(Event::HistoryPaging {
                    room: room.clone(),
                    paging: history_paging(status),
                });
            };
            send(now);
            while let Some(status) = statuses.next().await {
                send(status);
            }
        }
        std::future::pending::<()>().await;
    };
    tokio::select! {
        () = backfill => {}
        () = forward => {}
        () = paging => {}
    }
}

/// Core's word for where the SDK's back-pagination stands.
fn history_paging(status: matrix_sdk::event_cache::PaginationStatus) -> gacast_core::HistoryPaging {
    use matrix_sdk::event_cache::PaginationStatus;
    match status {
        PaginationStatus::Paginating => gacast_core::HistoryPaging::Loading,
        PaginationStatus::Idle {
            hit_timeline_start: true,
        } => gacast_core::HistoryPaging::Start,
        PaginationStatus::Idle {
            hit_timeline_start: false,
        } => gacast_core::HistoryPaging::Idle,
    }
}

/// Whether `batch` empties the timeline, after which its history has to be paged in again.
fn clears<T: Clone>(batch: &[VectorDiff<T>]) -> bool {
    batch.iter().any(|d| match d {
        VectorDiff::Clear => true,
        VectorDiff::Reset { values } => values.is_empty(),
        _ => false,
    })
}

/// The next update of the room's event cache, or `None` when updates were missed, which may
/// have been anything. Never resolves without a subscription, or once it closed.
async fn next_cache_update(
    updates: &mut Option<matrix_sdk::event_cache::Subscriber<RoomEventCacheUpdate>>,
) -> Option<RoomEventCacheUpdate> {
    use tokio::sync::broadcast::error::RecvError;
    let Some(rx) = updates.as_mut() else {
        return std::future::pending().await;
    };
    match rx.recv().await {
        Ok(update) => Some(update),
        Err(RecvError::Lagged(_)) => None,
        Err(RecvError::Closed) => {
            *updates = None;
            std::future::pending().await
        }
    }
}

/// Pushes the header of `room` now and whenever the room info changes.
pub(crate) async fn run_header(room: RoomId, sdk_room: matrix_sdk::Room, sink: Arc<dyn EventSink>) {
    let mut info = sdk_room.subscribe_info();
    let mut last: Option<RoomHeader> = None;
    loop {
        let name = match sdk_room.display_name().await {
            Ok(n) => n.to_string(),
            Err(_) => sdk_room.room_id().to_string(),
        };
        let header = RoomHeader {
            name,
            topic: sdk_room.topic().filter(|t| !t.is_empty()),
            encrypted: sdk_room.encryption_state().is_encrypted(),
            members: sdk_room.joined_members_count(),
        };
        if last.as_ref() != Some(&header) {
            last = Some(header.clone());
            sink.send(Event::RoomHeaderChanged {
                room: room.clone(),
                header,
            });
        }
        if info.next().await.is_none() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TimelineEventShieldStateCode as C;

    #[test]
    fn msc4193_marks_a_picture_or_a_video_as_a_spoiler() {
        let marks = |content: serde_json::Value| {
            let serde_json::Value::Object(content) = content else {
                panic!("an object")
            };
            content_spoiler(&content)
        };
        assert!(marks(serde_json::json!({
            "page.codeberg.everypizza.msc4193.spoiler": true
        })));
        assert!(marks(serde_json::json!({
            "page.codeberg.everypizza.msc4193.spoiler.reason": "the ending"
        })));
        assert!(marks(
            serde_json::json!({ "m.spoiler": { "reason": "the ending" } })
        ));
        assert!(marks(serde_json::json!({ "m.spoiler": {} })));
        assert!(!marks(serde_json::json!({
            "page.codeberg.everypizza.msc4193.spoiler": false
        })));
        assert!(!marks(
            serde_json::json!({ "body": "a.png", "msgtype": "m.image" })
        ));

        let raw = matrix_sdk::ruma::serde::Raw::<matrix_sdk::ruma::events::AnySyncTimelineEvent>::from_json_string(
            serde_json::json!({
                "type": "m.room.message",
                "event_id": "$a:x",
                "sender": "@bob:x",
                "origin_server_ts": 1,
                "content": {
                    "msgtype": "m.image",
                    "body": "a.png",
                    "url": "mxc://x/a",
                    "page.codeberg.everypizza.msc4193.spoiler": true
                }
            })
            .to_string(),
        )
        .unwrap();
        assert!(raw_spoiler(&raw));
        let mut body = message_body(&MessageType::Image(
            matrix_sdk::ruma::events::room::message::ImageMessageEventContent::plain(
                "a.png".to_owned(),
                "mxc://x/a".into(),
            ),
        ));
        assert!(matches!(&body, TimelineBody::Image(a) if !a.spoiler));
        mark_spoiler(&mut body);
        assert!(matches!(&body, TimelineBody::Image(a) if a.spoiler));
    }

    #[test]
    fn a_cleared_timeline_pages_its_history_in_again() {
        assert!(clears(&[
            VectorDiff::PushBack { value: 1 },
            VectorDiff::<i32>::Clear
        ]));
        assert!(clears(&[VectorDiff::<i32>::Reset {
            values: Vec::new().into()
        }]));
        assert!(!clears(&[VectorDiff::Reset {
            values: vec![1].into()
        }]));
        assert!(!clears(&[VectorDiff::PushBack { value: 1 }]));
    }

    fn red(code: C) -> TimelineEventShieldState {
        TimelineEventShieldState::Red { code }
    }

    #[test]
    fn a_voice_message_reads_its_marker_duration_and_waveform() {
        use matrix_sdk::ruma::events::room::message::RoomMessageEventContent;
        let voice: RoomMessageEventContent = serde_json::from_value(serde_json::json!({
            "msgtype": "m.audio",
            "body": "voice-message.ogg",
            "url": "mxc://x/voice",
            "info": { "mimetype": "audio/ogg", "duration": 9999, "size": 2000 },
            "org.matrix.msc1767.audio": { "duration": 2500, "waveform": [0, 512, 1024, 4000] },
            "org.matrix.msc3245.voice": {}
        }))
        .unwrap();
        let TimelineBody::Audio(a) = message_body(&voice.msgtype) else {
            panic!("m.audio is audio");
        };
        assert!(a.voice);
        // The MSC1767 block wins over `info.duration`.
        assert_eq!(a.duration_ms, Some(2500));
        // Values over the 1024 scale are capped.
        assert_eq!(a.waveform, vec![0, 512, 1024, 1024]);
        assert_eq!(a.file.mime.as_deref(), Some("audio/ogg"));

        // A plain audio file has no marker and takes its length from `info`.
        let plain: RoomMessageEventContent = serde_json::from_value(serde_json::json!({
            "msgtype": "m.audio",
            "body": "song.mp3",
            "url": "mxc://x/song",
            "info": { "mimetype": "audio/mpeg", "duration": 9999 }
        }))
        .unwrap();
        let TimelineBody::Audio(a) = message_body(&plain.msgtype) else {
            panic!("m.audio is audio");
        };
        assert!(!a.voice);
        assert_eq!(a.duration_ms, Some(9999));
        assert!(a.waveform.is_empty());
    }

    #[test]
    fn text_emote_and_notice_keep_their_kind_and_formatting() {
        use matrix_sdk::ruma::events::room::message::{
            EmoteMessageEventContent, NoticeMessageEventContent, TextMessageEventContent,
        };
        let plain = message_body(&MessageType::Text(TextMessageEventContent::plain("hi")));
        assert_eq!(plain, TimelineBody::Text("hi".into()));
        let TimelineBody::Rich(bold) = message_body(&MessageType::Text(
            TextMessageEventContent::html("**hi**", "<b>hi</b>"),
        )) else {
            panic!("formatted text is rich");
        };
        assert_eq!(bold.kind, TextKind::Text);
        assert_eq!(bold.plain, "**hi**");
        assert!(bold.blocks[0].spans()[0].style.bold);
        let TimelineBody::Rich(emote) = message_body(&MessageType::Emote(
            EmoteMessageEventContent::plain("waves"),
        )) else {
            panic!("an emote is rich");
        };
        assert_eq!(emote.kind, TextKind::Emote);
        let TimelineBody::Rich(notice) = message_body(&MessageType::Notice(
            NoticeMessageEventContent::html("done", "<i>done</i>"),
        )) else {
            panic!("a notice is rich");
        };
        assert_eq!(notice.kind, TextKind::Notice);
        assert!(notice.blocks[0].spans()[0].style.italic);
    }

    #[test]
    fn plain_room_is_not_encrypted() {
        assert_eq!(
            trust_of(false, false, true, false, TimelineEventShieldState::None),
            MessageTrust::NotEncrypted
        );
    }

    #[test]
    fn no_shield_is_encrypted() {
        assert_eq!(
            trust_of(true, false, true, false, TimelineEventShieldState::None),
            MessageTrust::Encrypted
        );
    }

    #[test]
    fn undecryptable_warns() {
        assert_eq!(
            trust_of(true, false, true, true, TimelineEventShieldState::None),
            MessageTrust::Warning("trust.undecryptable".into())
        );
    }

    #[test]
    fn unsigned_device_is_grey_even_when_sdk_says_red() {
        assert!(matches!(
            trust_of(true, false, true, false, red(C::UnsignedDevice)),
            MessageTrust::Unverified(_)
        ));
        assert!(matches!(
            trust_of(
                true,
                false,
                true,
                false,
                TimelineEventShieldState::Grey {
                    code: C::UnverifiedIdentity
                }
            ),
            MessageTrust::Unverified(_)
        ));
        assert!(matches!(
            trust_of(true, false, true, false, red(C::AuthenticityNotGuaranteed)),
            MessageTrust::Unverified(_)
        ));
    }

    #[test]
    fn dangerous_codes_warn() {
        for code in [
            C::UnknownDevice,
            C::VerificationViolation,
            C::MismatchedSender,
            C::SentInClear,
        ] {
            assert!(matches!(
                trust_of(true, false, true, false, red(code)),
                MessageTrust::Warning(_)
            ));
        }
    }

    #[test]
    fn state_item_in_encrypted_room_does_not_warn() {
        assert_eq!(
            trust_of(true, false, false, false, red(C::SentInClear)),
            MessageTrust::Encrypted
        );
        assert_eq!(
            trust_of(false, false, false, false, red(C::SentInClear)),
            MessageTrust::NotEncrypted
        );
    }

    #[test]
    fn undecryptable_is_checked_before_the_room_flag() {
        // The room flag has not caught up, but the event was encrypted.
        assert_eq!(
            trust_of(false, false, true, true, TimelineEventShieldState::None),
            MessageTrust::Warning("trust.undecryptable".into())
        );
        // Even a state-like slot cannot hide it.
        assert!(matches!(
            trust_of(true, false, false, true, TimelineEventShieldState::None),
            MessageTrust::Warning(_)
        ));
    }

    #[test]
    fn encryption_info_means_encrypted_whatever_the_room_flag() {
        assert_eq!(
            trust_of(false, true, true, false, TimelineEventShieldState::None),
            MessageTrust::Encrypted
        );
        assert!(matches!(
            trust_of(false, true, true, false, red(C::UnsignedDevice)),
            MessageTrust::Unverified(_)
        ));
        assert_eq!(
            trust_of(false, false, true, false, TimelineEventShieldState::None),
            MessageTrust::NotEncrypted
        );
    }

    fn core_item(id: &str, trust: MessageTrust) -> TimelineItem {
        TimelineItem {
            id: TimelineId::new(id),
            send_state: SendState::Sent,
            own: false,
            trust,
            event_id: None,
            sender: UserId::new("@a:x").unwrap(),
            sender_name: None,
            body: TimelineBody::Text(id.to_owned()),
            timestamp_ms: 0,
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

    #[test]
    fn a_changed_encryption_flag_sets_only_the_changed_visible_items() {
        let warn = MessageTrust::Warning("trust.undecryptable".into());
        let old = vec![
            None,
            Some(core_item("a", MessageTrust::NotEncrypted)),
            None,
            Some(core_item("b", warn.clone())),
            Some(core_item("c", MessageTrust::Encrypted)),
        ];
        let mut new = old.clone();
        new[1] = Some(core_item("a", MessageTrust::Encrypted));
        new[3] = Some(core_item("b", MessageTrust::Encrypted));
        let diffs = set_diffs(&old, &new, 0);
        assert_eq!(
            diffs,
            vec![
                ListDiff::Set {
                    index: 0,
                    value: core_item("a", MessageTrust::Encrypted)
                },
                ListDiff::Set {
                    index: 1,
                    value: core_item("b", MessageTrust::Encrypted)
                },
            ]
        );
        assert!(set_diffs(&new, &new, 0).is_empty());
    }

    #[test]
    fn a_mirror_without_items_refreshes_to_nothing_and_keeps_refused_sends() {
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let f = flag.clone();
        let mut m = Mirror::<Fake>::new(move || f.load(std::sync::atomic::Ordering::SeqCst))
            .with_failed(vec![core_item("failed-1", MessageTrust::NotEncrypted)]);
        assert_eq!(m.visible().len(), 1);
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
        let diffs = m.refresh();
        assert_eq!(
            diffs,
            vec![ListDiff::Set {
                index: 0,
                value: core_item("failed-1", MessageTrust::Encrypted)
            }]
        );
        assert_eq!(m.failed()[0].trust, MessageTrust::Encrypted);
    }

    /// A stand-in for an SDK item: `None` is a virtual item.
    #[derive(Clone, Debug)]
    struct Fake(Option<&'static str>);

    impl Source for Fake {
        fn unique(&self) -> String {
            self.0.unwrap_or("virtual").to_owned()
        }

        fn core(&self, _: bool, _: Option<&VerificationState>) -> Option<TimelineItem> {
            self.0.map(|id| core_item(id, MessageTrust::NotEncrypted))
        }

        fn decrypted(&self) -> Option<(String, matrix_sdk::ruma::OwnedUserId)> {
            None
        }
    }

    /// A stand-in for an SDK event item from `sender`.
    #[derive(Clone, Debug)]
    struct Sent(&'static str, &'static str);

    impl Source for Sent {
        fn unique(&self) -> String {
            self.0.to_owned()
        }

        fn core(&self, _: bool, _: Option<&VerificationState>) -> Option<TimelineItem> {
            let mut item = core_item(self.0, MessageTrust::NotEncrypted);
            item.sender = UserId::new(self.1).unwrap();
            Some(item)
        }

        fn decrypted(&self) -> Option<(String, matrix_sdk::ruma::OwnedUserId)> {
            None
        }
    }

    fn ids(items: &[TimelineItem]) -> Vec<String> {
        items.iter().map(|i| i.id.as_str().to_owned()).collect()
    }

    fn ignoring(users: &[&str]) -> std::collections::HashSet<String> {
        users.iter().map(|u| (*u).to_owned()).collect()
    }

    #[test]
    fn ignoring_a_sender_hides_their_items_and_unignoring_brings_them_back() {
        let mut m = Mirror::<Sent>::new(|| false);
        m.apply(VectorDiff::Append {
            values: vec![Sent("a1", "@a:x"), Sent("b1", "@b:x"), Sent("a2", "@a:x")].into(),
        });
        assert_eq!(ids(&m.visible()), ["a1", "b1", "a2"]);
        let d = m.set_ignored(ignoring(&["@a:x"]));
        assert_eq!(d.len(), 1);
        assert!(matches!(&d[0], ListDiff::Reset(v) if ids(v) == ["b1"]));
        // The same list again changes nothing.
        assert!(m.set_ignored(ignoring(&["@a:x"])).is_empty());
        let d = m.set_ignored(ignoring(&[]));
        assert!(matches!(&d[0], ListDiff::Reset(v) if ids(v) == ["a1", "b1", "a2"]));
    }

    #[test]
    fn items_of_an_ignored_sender_that_arrive_later_stay_hidden() {
        let mut m = Mirror::<Sent>::new(|| false);
        assert!(m.set_ignored(ignoring(&["@a:x"])).len() == 1);
        let d = m.apply(VectorDiff::Append {
            values: vec![Sent("a1", "@a:x"), Sent("b1", "@b:x")].into(),
        });
        assert!(matches!(&d[..], [ListDiff::Append(v)] if ids(v) == ["b1"]));
        // An insert before the visible item from the ignored sender sends nothing, and one
        // after it lands at the visible index.
        assert!(
            m.apply(VectorDiff::Insert {
                index: 0,
                value: Sent("a0", "@a:x"),
            })
            .is_empty()
        );
        let d = m.apply(VectorDiff::Insert {
            index: 3,
            value: Sent("b2", "@b:x"),
        });
        assert!(
            matches!(&d[..], [ListDiff::Insert { index: 1, value }] if value.id.as_str() == "b2")
        );
        // Unignoring shows them in SDK order, and refused sends stay last.
        m.push_failed(core_item("failed-1", MessageTrust::NotEncrypted));
        let d = m.set_ignored(ignoring(&[]));
        assert!(
            matches!(&d[0], ListDiff::Reset(v) if ids(v) == ["a0", "a1", "b1", "b2", "failed-1"])
        );
    }

    #[test]
    fn a_thread_item_never_shares_its_id_with_a_main_timeline_item() {
        // Both SDK timelines number their items from the same start.
        let mut main = Mirror::<Fake>::new(|| false);
        let mut thread = Mirror::<Fake>::new(|| false).with_thread(true);
        for m in [&mut main, &mut thread] {
            m.apply(VectorDiff::Append {
                values: vec![Fake(Some("0")), Fake(Some("1"))].into(),
            });
        }
        let (main, thread) = (main.visible(), thread.visible());
        assert_eq!(ids(&main), ["0", "1"]);
        assert_eq!(ids(&thread), ["thread:0", "thread:1"]);
        assert!(main.iter().all(|m| thread.iter().all(|t| t.id != m.id)));
        // The adapter finds each again in its own timeline, by the SDK's id.
        assert!(!is_thread_id(&main[1].id));
        assert!(is_thread_id(&thread[1].id));
        assert_eq!(sdk_unique(&main[1].id), "1");
        assert_eq!(sdk_unique(&thread[1].id), "1");
    }

    #[test]
    fn out_of_range_sdk_diffs_never_panic() {
        let mut m = Mirror::<Fake>::new(|| false);
        assert!(m.apply(VectorDiff::Remove { index: 3 }).is_empty());
        assert!(m.apply(VectorDiff::PopFront).is_empty());
        assert!(m.apply(VectorDiff::PopBack).is_empty());
        assert!(m.apply(VectorDiff::Truncate { length: 9 }).is_empty());
        assert!(
            m.apply(VectorDiff::Set {
                index: 5,
                value: Fake(Some("a")),
            })
            .is_empty()
        );
        assert!(m.raw.is_empty());
        assert!(m.items.is_empty());
        // An insert past the end lands at the end, in both vectors.
        let r = m.apply(VectorDiff::Insert {
            index: 7,
            value: Fake(Some("a")),
        });
        assert_eq!(
            r,
            vec![ListDiff::Insert {
                index: 0,
                value: core_item("a", MessageTrust::NotEncrypted)
            }]
        );
        let r = m.apply(VectorDiff::Insert {
            index: 9,
            value: Fake(Some("b")),
        });
        assert_eq!(
            r,
            vec![ListDiff::Insert {
                index: 1,
                value: core_item("b", MessageTrust::NotEncrypted)
            }]
        );
        assert_eq!(m.raw.len(), m.items.len());
        assert_eq!(m.raw.len(), 2);
        assert_eq!(m.raw[1].unique(), "b");
        // A set past the end is ignored and leaves both vectors alone.
        assert!(
            m.apply(VectorDiff::Set {
                index: 2,
                value: Fake(Some("c")),
            })
            .is_empty()
        );
        assert_eq!(m.raw.len(), m.items.len());
        assert_eq!(m.raw.len(), 2);
        // The mirror still works afterwards.
        let r = m.apply(VectorDiff::Append {
            values: Vec::new().into(),
        });
        assert!(r.is_empty());
    }
}
