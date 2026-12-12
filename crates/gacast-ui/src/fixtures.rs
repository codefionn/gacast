//! States for scenarios and tests, built from core types only.

use gacast_core::{
    Account, AccountId, AudioSettings, CallMember, CallParticipant, CallPhase, Capability,
    CapabilityGrant, Core, CrossSigning, DeviceTrust, Event, ExtStatus, ExtensionInfo, Identity,
    ListDiff, MediaRef, Member, Membership, Message, MessageTrust, Panel, PanelItem, Protection,
    PublicRoom, Recovery, RoomId, RoomPreview, RoomSummary, SendState, Session, SignIn, Space,
    Thumbnail, TimelineBody, TimelineId, TimelineItem, TrustPart, UserId, Verification,
    VerificationPhase, VideoSettings,
};
use std::collections::HashMap;
use std::sync::Arc;

use crate::pictures::{Picture, PictureKind, PictureSpot, Pictures};

const AVATAR_EDGE: u32 = 64;

pub fn room_id(local: &str) -> RoomId {
    RoomId::new(format!("!{local}:synapse.test")).expect("fixture room id")
}

pub fn user_id(local: &str) -> UserId {
    UserId::new(format!("@{local}:synapse.test")).expect("fixture user id")
}

/// The signed-in account of the fixtures, protected by the OS secret store.
pub fn account() -> Account {
    Account {
        id: AccountId::new("@alice:synapse.test").expect("fixture account id"),
        homeserver: "https://synapse.test".to_owned(),
        display_name: Some("Alice".to_owned()),
        protection: Protection::SecretStore {
            backend: "Secret Service".to_owned(),
        },
        sign_in: SignIn::Password,
    }
}

/// A second account on another homeserver.
pub fn second_account() -> Account {
    Account {
        id: AccountId::new("@carol:other.test").expect("fixture account id"),
        homeserver: "https://other.test".to_owned(),
        display_name: Some("Carol Danvers".to_owned()),
        protection: Protection::Passphrase,
        sign_in: SignIn::Password,
    }
}

/// The accessible name of the homeserver among the servers, for [`account`].
pub fn homeserver_rooms_button() -> String {
    crate::views::names::sidebar::homeserver_rooms("synapse.test")
}

/// The accessible name of the home server entry for [`account`].
pub fn homeserver_button() -> String {
    "Homeserver synapse.test".to_owned()
}

/// The same account, protected by a passphrase.
pub fn passphrase_account() -> Account {
    Account {
        protection: Protection::Passphrase,
        ..account()
    }
}

/// The same account, signed in through an identity provider or the authorization server.
pub fn account_signed_in_by(sign_in: SignIn) -> Account {
    Account {
        sign_in,
        ..account()
    }
}

/// A signed-in core with nothing in it, for an account that signed in the given way.
pub fn signed_in_by(sign_in: SignIn) -> Core {
    let mut core = Core::new();
    core.apply(Event::SignedIn(account_signed_in_by(sign_in)));
    // The account's saved settings are in, as after a real sign-in.
    core.apply(Event::SendReadReceipts(true));
    // The fixture account verifies with other people (off by default), so its panels and
    // notices show Verify.
    core.apply(Event::PeerVerificationLoaded(true));
    core
}

/// A deterministic square avatar: a diagonal blend of two colors.
pub fn thumbnail(from: [u8; 3], to: [u8; 3]) -> Thumbnail {
    let edge = AVATAR_EDGE as usize;
    let mut rgba = Vec::with_capacity(edge * edge * 4);
    for y in 0..edge {
        for x in 0..edge {
            let t = (x + y) as f32 / (2 * edge - 2) as f32;
            for c in 0..3 {
                let v = f32::from(from[c]) * (1.0 - t) + f32::from(to[c]) * t;
                rgba.push(v.round() as u8);
            }
            rgba.push(u8::MAX);
        }
    }
    Thumbnail {
        rgba,
        width: AVATAR_EDGE,
        height: AVATAR_EDGE,
    }
}

pub fn space(local: &str, name: &str, avatar: Option<Thumbnail>) -> Space {
    Space {
        id: room_id(local),
        name: name.to_owned(),
        avatar: Some(MediaRef {
            mxc: format!("mxc://synapse.test/{local}"),
            thumbnail: avatar,
        })
        .filter(|m| m.thumbnail.is_some()),
        can_add_children: true,
        can_invite: true,
        // The first space says what it is about; the others have no topic.
        topic: (local == "rust").then(|| "Everything about Rust".to_owned()),
        members: match local {
            "rust" => 412,
            "books" => 12,
            _ => 0,
        },
    }
}

/// The saved pins of an account that pinned each of `spaces` to the sidebar.
pub fn pinned(spaces: &[Space]) -> Event {
    Event::PinnedSpaces(spaces.iter().map(|s| s.id.clone()).collect())
}

/// Four servers: two with an avatar, two that show initials.
pub fn spaces() -> Vec<Space> {
    vec![
        space(
            "rust",
            "Rust Lang",
            Some(thumbnail([0xE8, 0x7D, 0x3E], [0x8A, 0x2B, 0x0F])),
        ),
        space("books", "Book Club", None),
        space(
            "hq",
            "Matrix HQ",
            Some(thumbnail([0x3E, 0x8E, 0xE8], [0x1B, 0x2A, 0x6B])),
        ),
        space("garden", "Gardeners", None),
    ]
}

pub fn room(local: &str, name: &str, is_dm: bool, unread: u32, parents: &[&str]) -> RoomSummary {
    RoomSummary {
        id: room_id(local),
        name: name.to_owned(),
        is_dm,
        unread,
        highlight: 0,
        parent_spaces: parents.iter().map(|p| room_id(p)).collect(),
        encrypted: is_dm || local != "general",
        membership: Membership::Joined,
        dm_peer: is_dm
            .then(|| local.strip_prefix("dm-").map(user_id))
            .flatten(),
        avatar: None,
        can_join_call: true,
        marked_unread: false,
        alias: (!is_dm).then(|| format!("#{local}:synapse.test")),
        can_notify_room: !is_dm,
        can_pin: true,
        can_redact: true,
        is_call: false,
        preview: None,
    }
}

/// A room the user was invited to.
pub fn invited(local: &str, name: &str, is_dm: bool, inviter: &str) -> RoomSummary {
    RoomSummary {
        membership: Membership::Invited {
            inviter: inviter.to_owned(),
        },
        ..room(local, name, is_dm, 0, &[])
    }
}

/// Noon of the day the fixture messages were sent. The scenarios set their clock to it, so the
/// room list shows the times of that morning and not a date.
pub const NOW_MS: u64 = 1_779_926_400_000 + 12 * 3_600_000;

/// The last message of a fixture room: `text` from `sender`, `minutes` before [`NOW_MS`].
pub fn preview(sender: &str, name: &str, text: &str, minutes: u64) -> Option<Box<RoomPreview>> {
    said(sender, name, TimelineBody::Text(text.to_owned()), minutes)
}

/// Like [`preview`], for a last message that is not text.
pub fn said(
    sender: &str,
    name: &str,
    body: TimelineBody,
    minutes: u64,
) -> Option<Box<RoomPreview>> {
    Some(Box::new(RoomPreview {
        sender: user_id(sender),
        sender_name: Some(name.to_owned()),
        // Alice is the user of every fixture.
        own: sender == "alice",
        body,
        timestamp_ms: NOW_MS - minutes * 60_000,
    }))
}

pub fn rooms() -> Vec<RoomSummary> {
    const HOUR: u64 = 60;
    const DAY: u64 = 24 * HOUR;
    let with =
        |room: RoomSummary, preview: Option<Box<RoomPreview>>| RoomSummary { preview, ..room };
    vec![
        with(
            room("dm-bob", "Bob", true, 2, &[]),
            preview("bob", "Bob", "Can you push the fix today?", 2 * HOUR + 46),
        ),
        with(
            room("dm-carol", "Carol", true, 1, &[]),
            preview("carol", "Carol", "See you at the review.", 3 * HOUR + 5),
        ),
        // The user wrote last, the evening before.
        with(
            room("dm-dave", "Dave", true, 0, &[]),
            preview("alice", "Alice", "Sent you the notes.", 17 * HOUR),
        ),
        with(
            room("general", "general", false, 0, &["rust"]),
            preview("bob", "Bob", "Welcome to the room.", 3 * DAY),
        ),
        // The last message of the fixture timeline.
        with(
            room("help", "help", false, 4, &["rust"]),
            preview(
                "carol",
                "Carol",
                "Pushed the fix. Tagging the release after lunch.",
                2 * HOUR + 48,
            ),
        ),
        // An older message this device cannot read.
        with(
            room("async", "async-wg", false, 0, &["rust"]),
            said("bob", "Bob", TimelineBody::Encrypted, 9 * DAY),
        ),
        // No message read yet: the row keeps one line.
        room("reading", "this-months-book", false, 0, &["books"]),
    ]
}

pub fn message(sender: &str, name: &str, text: &str, minute: u64) -> TimelineItem {
    // Nine in the morning of the day the sessions were last seen, so the date line over the
    // messages names a real day.
    const BASE_MS: u64 = 1_779_926_400_000 + 9 * 3_600_000;
    TimelineItem {
        id: TimelineId::new(format!("fixture-{sender}-{minute}")),
        send_state: SendState::Sent,
        // The signed-in user is Alice: her messages are her own.
        own: sender == "alice",
        trust: MessageTrust::Encrypted,
        // A message of someone else came from the server, so it has its event id there.
        event_id: Some(
            gacast_core::EventId::new(format!("$fixture-{sender}-{minute}"))
                .expect("fixture event id"),
        ),
        sender: user_id(sender),
        sender_name: Some(name.to_owned()),
        sender_avatar: None,
        body: TimelineBody::Text(text.to_owned()),
        timestamp_ms: BASE_MS + minute * 60_000,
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

pub fn messages() -> Vec<TimelineItem> {
    vec![
        message(
            "bob",
            "Bob",
            "Morning. Did the new Synapse image come up for you?",
            2,
        ),
        // The user's own text on the server: core lets her edit it, so the fixture does too.
        TimelineItem {
            can_edit: true,
            ..message(
                "alice",
                "Alice",
                "Yes, pulled it an hour ago. Sliding sync works.",
                5,
            )
        },
        TimelineItem {
            body: TimelineBody::Encrypted,
            // The adapter marks an undecryptable event as a red warning.
            trust: MessageTrust::Warning(Message::new("trust.undecryptable")),
            ..message("bob", "Bob", "", 7)
        },
        TimelineItem {
            // An event the app does not draw: the adapter names it only as unsupported.
            body: TimelineBody::Other(Message::new("timeline.kind.unsupported_event")),
            ..message("carol", "Carol", "", 9)
        },
        message(
            "carol",
            "Carol",
            "Pushed the fix. Tagging the release after lunch.",
            12,
        ),
    ]
}

/// The evening before [`messages`], then that morning: enough talk to fill a window, the way
/// a room with history looks.
pub fn conversation() -> Vec<TimelineItem> {
    // Minutes from nine in the morning back to the evening before.
    const EVENING_MS: u64 = 15 * 3_600_000;
    let before = |sender: &str, name: &str, text: &str, minute: u64| {
        let item = message(sender, name, text, minute);
        remote(TimelineItem {
            timestamp_ms: item.timestamp_ms - EVENING_MS,
            id: TimelineId::new(format!("fixture-evening-{sender}-{minute}")),
            ..item
        })
    };
    let mut all = vec![
        before(
            "carol",
            "Carol",
            "The sliding sync proxy drops the connection after a restart.",
            4,
        ),
        before(
            "bob",
            "Bob",
            "Same here since the upgrade. I will try the new image tomorrow.",
            9,
        ),
        before(
            "alice",
            "Alice",
            "There is a fix on the branch. It needs one more review.",
            21,
        ),
        before("carol", "Carol", "I can look at it in the morning.", 23),
    ];
    all.extend(messages());
    all
}

/// Own messages: one on its way, one that failed.
pub fn sending_messages() -> Vec<TimelineItem> {
    let own = |minute: u64, text: &str, state: SendState| TimelineItem {
        own: true,
        // Only a sent message is on the server.
        event_id: message("alice", "Alice", text, minute)
            .event_id
            .filter(|_| state == SendState::Sent),
        send_state: state,
        ..message("alice", "Alice", text, minute)
    };
    vec![
        message("bob", "Bob", "Can you push the fix today?", 14),
        own(15, "Pushing it now.", SendState::Sent),
        own(16, "Also tagging the release.", SendState::Sending),
        own(
            17,
            "One more thing about the changelog.",
            SendState::Failed(Message::with_error(
                "err.external",
                "error sending request for url (http://synapse.test/): connection refused",
            )),
        ),
    ]
}

/// One message of each trust kind.
pub fn trust_messages() -> Vec<TimelineItem> {
    // The display names are capitalized, as the same people's are everywhere else.
    let with = |minute: u64, who: &str, text: &str, trust: MessageTrust| {
        let mut name = who.to_owned();
        if let Some(first) = name.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        TimelineItem {
            trust,
            ..message(who, &name, text, minute)
        }
    };
    vec![
        with(
            20,
            "bob",
            "Plain encrypted message.",
            MessageTrust::Encrypted,
        ),
        with(
            21,
            "carol",
            "Sent from a device nobody verified.",
            MessageTrust::Unverified(Message::new("trust.shield.unsigned_device")),
        ),
        with(
            22,
            "dave",
            "Sent from a device we do not know.",
            MessageTrust::Warning(Message::new("trust.shield.unknown_device")),
        ),
        with(
            23,
            "erin",
            "Sent without encryption.",
            MessageTrust::NotEncrypted,
        ),
    ]
}

/// A directory room whose join rule is `knock`.
pub fn knock_public_room() -> PublicRoom {
    PublicRoom {
        id: room_id("pub-books"),
        alias: Some("#books:synapse.test".to_owned()),
        name: Some("Book club".to_owned()),
        topic: Some("One book a month. Members let new readers in.".to_owned()),
        members: 12,
        is_space: false,
        knock: true,
    }
}

pub fn public_rooms() -> Vec<PublicRoom> {
    vec![
        PublicRoom {
            // Not the Rust Lang space of the rail: that one the account is in, and Explore
            // offers to open it.
            id: room_id("pub-rust"),
            alias: Some("#rust-community:synapse.test".to_owned()),
            name: Some("Rust Community".to_owned()),
            topic: Some("Questions, news and the occasional borrow checker story.".to_owned()),
            members: 4_218,
            is_space: true,
            knock: false,
        },
        // A room the account is in already: Explore offers to open it.
        PublicRoom {
            id: room_id("general"),
            alias: Some("#general:synapse.test".to_owned()),
            name: Some("general".to_owned()),
            topic: Some("Welcome to the room.".to_owned()),
            members: 57,
            is_space: false,
            knock: false,
        },
        PublicRoom {
            id: room_id("pub-matrix"),
            alias: Some("#matrix:synapse.test".to_owned()),
            name: Some("Matrix HQ".to_owned()),
            topic: Some("Talk about the protocol and its clients.".to_owned()),
            members: 31_902,
            is_space: false,
            knock: false,
        },
        PublicRoom {
            id: room_id("pub-quiet"),
            alias: None,
            name: None,
            topic: None,
            members: 1,
            is_space: false,
            knock: false,
        },
    ]
}

/// A signed-in core with no spaces and no rooms.
pub fn signed_in_empty() -> Core {
    let mut core = Core::new();
    core.apply(Event::SignedIn(account()));
    core.apply(Event::SendReadReceipts(true));
    // The fixture account verifies with other people (off by default), so its panels and
    // notices show Verify.
    core.apply(Event::PeerVerificationLoaded(true));
    core.apply(Event::KnockOffered(true));
    core
}

/// A signed-in core with the fixture spaces and rooms, DMs selected.
pub fn signed_in_with_spaces() -> Core {
    let mut core = signed_in_empty();
    core.apply(Event::SpacesChanged(ListDiff::Reset(spaces())));
    core.apply(pinned(&spaces()));
    core.apply(Event::RoomsChanged(ListDiff::Reset(rooms())));
    core
}

/// The fixture core with two more rooms that are in no space: `Lobby` and `off-topic`.
pub fn signed_in_with_homeserver_rooms() -> Core {
    let mut core = signed_in_empty();
    let mut all = rooms();
    all.push(room("lobby", "Lobby", false, 3, &[]));
    all.push(room("offtopic", "off-topic", false, 0, &[]));
    core.apply(Event::SpacesChanged(ListDiff::Reset(spaces())));
    core.apply(pinned(&spaces()));
    core.apply(Event::RoomsChanged(ListDiff::Reset(all)));
    core
}

/// An invite to a room that belongs to the space `parent`.
pub fn invited_in_space(local: &str, name: &str, inviter: &str, parent: &str) -> RoomSummary {
    RoomSummary {
        parent_spaces: vec![room_id(parent)],
        ..invited(local, name, false, inviter)
    }
}

/// The fixture core with two invited DMs and one invited room in a space.
pub fn signed_in_with_invites() -> Core {
    let mut core = signed_in_with_spaces();
    core.apply(Event::RoomsChanged(ListDiff::Append(vec![
        invited("dm-erin", "Erin", true, "Erin Example"),
        invited("dm-frank", "Frank", true, "@frank:synapse.test"),
        // Last, so the index of the first invited DM stays put.
        invited_in_space("newcomers", "rust-newcomers", "Dana Scully", "rust"),
    ])));
    core
}

/// The accessible name of the home server entry with `unread` notices.
pub fn homeserver_button_with(unread: u32) -> String {
    crate::views::names::sidebar::homeserver("synapse.test", unread)
}

/// The fixture core with two notices: an invite to Rust newcomers and an incoming request from
/// Bob to verify.
pub fn signed_in_with_two_notices() -> Core {
    let mut core = signed_in_with_spaces();
    core.apply(Event::RoomsChanged(ListDiff::PushBack(invited_in_space(
        "newcomers",
        "rust-newcomers",
        "Dana Scully",
        "rust",
    ))));
    core.apply(Event::VerificationChanged(Some(user_flow(
        true,
        VerificationPhase::Requested,
    ))));
    core
}

/// The fixture core with one notice of every kind: a finished verification, an incoming one
/// from Bob, an invite, a changed identity in the open room with Bob, this session not verified
/// and recovery off.
pub fn signed_in_with_notices() -> Core {
    let mut core = signed_in_unverified();
    // Oldest first: each event adds its notice at the top.
    core.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Disabled)));
    core.apply(Event::VerificationChanged(Some(self_flow(
        false,
        VerificationPhase::WaitingForOther,
    ))));
    core.apply(Event::VerificationChanged(Some(self_flow(
        false,
        VerificationPhase::Done,
    ))));
    core.apply(Event::VerificationChanged(None));
    core.dispatch(gacast_core::Command::SelectRoom(room_id("dm-bob")));
    core.apply(Event::IdentityWarnings {
        room: room_id("dm-bob"),
        users: vec![user_id("bob")],
        was_verified: vec![user_id("bob")],
    });
    core.apply(Event::RoomsChanged(ListDiff::PushBack(invited_in_space(
        "newcomers",
        "rust-newcomers",
        "Dana Scully",
        "rust",
    ))));
    core.apply(Event::VerificationChanged(Some(user_flow(
        true,
        VerificationPhase::Requested,
    ))));
    core
}

/// The accessible name of the Dismiss button on the finished verification of
/// [`signed_in_with_notices`].
pub fn finished_verification_dismiss() -> String {
    let core = signed_in_with_notices();
    let id = core
        .state
        .notices
        .iter()
        .find(|n| !n.kind.actionable())
        .map_or(0, |n| n.id);
    crate::views::names::home::dismiss(user_id("alice").as_ref(), id)
}

/// Two signed-in accounts, the first (alice) active.
pub fn signed_in_two_accounts() -> Core {
    let mut core = signed_in_empty();
    core.apply(Event::SignedIn(second_account()));
    // Switching clears the data, so the first account's lists load afterwards.
    core.dispatch(gacast_core::Command::SwitchAccount(account().id));
    core.apply(Event::SendReadReceipts(true));
    // The fixture account verifies with other people (off by default), so its panels and
    // notices show Verify.
    core.apply(Event::PeerVerificationLoaded(true));
    core.apply(Event::SpacesChanged(ListDiff::Reset(spaces())));
    core.apply(pinned(&spaces()));
    core.apply(Event::RoomsChanged(ListDiff::Reset(rooms())));
    core
}

// ---- trust ----

const SESSION_BASE_MS: u64 = 1_780_000_000_000;
const DAY_MS: u64 = 86_400_000;

/// A session of the fixture account.
pub fn session(
    device: &str,
    name: Option<&str>,
    this: bool,
    verified: bool,
    days_ago: Option<u64>,
) -> Session {
    Session {
        device_id: device.to_owned(),
        display_name: name.map(str::to_owned),
        this_session: this,
        verified,
        last_seen_ts: days_ago.map(|d| SESSION_BASE_MS - d * DAY_MS),
    }
}

/// This session, a verified phone and an unverified laptop.
pub fn sessions() -> Vec<Session> {
    vec![
        session(
            "GACAST01",
            Some("gacast on this computer"),
            true,
            true,
            Some(0),
        ),
        session("PHONE002", Some("Alice's phone"), false, true, Some(1)),
        session("OLDLAP03", Some("Old laptop"), false, false, Some(40)),
    ]
}

/// The fixture core where this session is verified and has a recovery key set
/// up, with [`sessions`] listed.
pub fn signed_in_with_sessions() -> Core {
    let mut core = signed_in_with_spaces();
    core.apply(Event::TrustChanged(TrustPart::CrossSigning(
        CrossSigning::Ready,
    )));
    core.apply(Event::TrustChanged(TrustPart::SessionVerified(true)));
    core.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Enabled)));
    core.apply(Event::SessionsChanged(sessions()));
    core
}

/// The fixture core right after signing in on a second device: the account
/// has an identity, this session is not trusted by it.
pub fn signed_in_unverified() -> Core {
    let mut core = signed_in_with_spaces();
    core.apply(Event::TrustChanged(TrustPart::CrossSigning(
        CrossSigning::Ready,
    )));
    core.apply(Event::TrustChanged(TrustPart::SessionVerified(false)));
    core.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Enabled)));
    core.apply(Event::SessionsChanged(vec![
        session(
            "NEWDEV04",
            Some("gacast on this computer"),
            true,
            false,
            Some(0),
        ),
        session("PHONE002", Some("Alice's phone"), false, true, Some(1)),
    ]));
    core
}

/// This session verified, recovery not set up yet.
pub fn signed_in_without_recovery() -> Core {
    let mut core = signed_in_with_sessions();
    core.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Disabled)));
    core
}

/// The recovery key the fixtures show.
pub const RECOVERY_KEY: &str = "EsTc LW2u 4rYF b9Gn Q3pK xZ7a MnV2 HcD8 jLk5 TrWq 9sEh";

/// Seven emoji with their names, as the homeserver spec lists them.
pub fn emoji() -> Vec<(String, String)> {
    [
        ("\u{1F436}", "Dog"),
        ("\u{1F355}", "Pizza"),
        ("\u{1F680}", "Rocket"),
        ("\u{1F512}", "Lock"),
        ("\u{1F3A9}", "Hat"),
        ("\u{1F34E}", "Apple"),
        ("\u{1F514}", "Bell"),
    ]
    .iter()
    .map(|(symbol, name)| ((*symbol).to_owned(), (*name).to_owned()))
    .collect()
}

/// A verification flow with another session of the fixture account.
pub fn self_flow(incoming: bool, phase: VerificationPhase) -> Verification {
    Verification {
        id: "flow-self".to_owned(),
        other_user: account().id.into(),
        other_device: Some("PHONE002".to_owned()),
        incoming,
        self_verification: true,
        phase,
    }
}

/// A verification flow with bob.
pub fn user_flow(incoming: bool, phase: VerificationPhase) -> Verification {
    Verification {
        id: "flow-bob".to_owned(),
        other_user: user_id("bob"),
        other_device: None,
        incoming,
        self_verification: false,
        phase,
    }
}

// ---- extensions ----

/// A capability the manifest asked for, granted for `rooms` (or, for a
/// capability without rooms, granted when `rooms` is not empty).
pub fn grant(capability: Capability, rooms: &[&str]) -> CapabilityGrant {
    CapabilityGrant {
        capability,
        granted: !rooms.is_empty(),
        rooms: rooms.iter().map(|r| room_id(r)).collect(),
    }
}

/// A capability that is granted and has no rooms.
pub fn granted(capability: Capability) -> CapabilityGrant {
    CapabilityGrant {
        granted: true,
        ..CapabilityGrant::requested(capability)
    }
}

pub fn extension(
    id: &str,
    name: &str,
    description: &str,
    enabled: bool,
    status: ExtStatus,
    capabilities: Vec<CapabilityGrant>,
) -> ExtensionInfo {
    ExtensionInfo {
        id: id.to_owned(),
        name: name.to_owned(),
        version: "1.0.0".to_owned(),
        description: description.to_owned(),
        enabled,
        status,
        capabilities,
        last_error: None,
    }
}

/// Ping asks to read and send. It may read bob's DM and send nowhere yet.
pub fn ping_extension() -> ExtensionInfo {
    extension(
        "org.gacast.ping",
        "Ping",
        "Answers !ping with pong.",
        true,
        ExtStatus::Running,
        vec![
            grant(Capability::MessagesRead, &["dm-bob"]),
            CapabilityGrant::requested(Capability::MessagesSend),
        ],
    )
}

/// One running, one that the watchdog stopped, one with a broken manifest.
pub fn extensions() -> Vec<ExtensionInfo> {
    vec![
        ping_extension(),
        extension(
            "org.gacast.spin",
            "Spin",
            "Loops in a handler, to try the watchdog.",
            true,
            ExtStatus::Stopped(Message::new("ext.reason.slice")),
            vec![grant(Capability::MessagesRead, &["dm-bob"])],
        ),
        ExtensionInfo {
            version: String::new(),
            description: String::new(),
            ..extension(
                "org.example.broken",
                "org.example.broken",
                "",
                false,
                ExtStatus::Invalid(
                    Message::new("ext.invalid.capability_unknown").with("name", "network"),
                ),
                Vec::new(),
            )
        },
    ]
}

/// The fixture core with [`extensions`] installed.
pub fn signed_in_with_extensions() -> Core {
    let mut core = signed_in_with_spaces();
    core.apply(Event::ExtensionsChanged(extensions()));
    core
}

pub const COUNTER_ID: &str = "org.gacast.panel-counter";

/// A running extension with the panel and storage grants.
pub fn counter_extension() -> ExtensionInfo {
    extension(
        COUNTER_ID,
        "Counter",
        "Counts button clicks and remembers the count.",
        true,
        ExtStatus::Running,
        vec![granted(Capability::Panel), granted(Capability::Storage)],
    )
}

/// The panel the counter shows after `count` clicks.
pub fn counter_panel(count: u32) -> Panel {
    Panel {
        extension: COUNTER_ID.to_owned(),
        title: "Counter".to_owned(),
        items: vec![
            PanelItem::Text(format!("Count: {count}")),
            PanelItem::Button {
                id: "add".to_owned(),
                label: "Add one".to_owned(),
            },
        ],
    }
}

/// The fixture core with the counter running and its panel set.
pub fn signed_in_with_counter() -> Core {
    let mut core = signed_in_with_spaces();
    core.apply(Event::ExtensionsChanged(vec![counter_extension()]));
    core.apply(Event::PanelChanged {
        id: COUNTER_ID.to_owned(),
        panel: Some(counter_panel(2)),
    });
    core
}

/// Someone in a call: the user, a device, the name to show.
pub fn call_member(local: &str, name: &str) -> CallMember {
    CallMember {
        user: user_id(local),
        device: "DEVICE".to_owned(),
        display_name: Some(name.to_owned()),
    }
}

/// The fixture core where Bob is in a call in his DM with Alice, and the homeserver advertises
/// a call server.
pub fn signed_in_with_call() -> Core {
    let mut core = signed_in_with_spaces();
    core.apply(Event::CallServerAdvertised(Some(true)));
    core.apply(Event::RoomCallsChanged {
        room: room_id("dm-bob"),
        members: vec![call_member("bob", "Bob")],
    });
    core
}

/// A room for calls in the space `parent`.
pub fn voice_room(local: &str, name: &str, parent: &str) -> RoomSummary {
    RoomSummary {
        is_call: true,
        ..room(local, name, false, 0, &[parent])
    }
}

/// The fixture core with three rooms for calls in Rust Lang: Alice is in the call of Standup
/// with Dave, Bob and Carol are in Pairing, which is muted, and nobody is in Lounge, which has
/// two unread messages.
pub fn signed_in_with_voice_rooms() -> Core {
    let mut core = signed_in_with_spaces();
    core.apply(Event::CallServerAdvertised(Some(true)));
    core.apply(Event::RoomsChanged(ListDiff::Append(vec![
        voice_room("standup", "Standup", "rust"),
        voice_room("pairing", "Pairing", "rust"),
        RoomSummary {
            unread: 2,
            preview: preview("carol", "Carol", "Anyone up for a game later?", 12),
            ..voice_room("lounge", "Lounge", "rust")
        },
    ])));
    core.apply(Event::RoomNotificationModeChanged {
        room: room_id("pairing"),
        mode: Some(gacast_core::NotificationMode::Mute),
    });
    core.apply(Event::RoomCallsChanged {
        room: room_id("pairing"),
        members: vec![call_member("bob", "Bob"), call_member("carol", "Carol")],
    });
    let standup = room_id("standup");
    core.dispatch(gacast_core::Command::JoinCall {
        room: standup.clone(),
    });
    core.apply(Event::CallState {
        room: standup.clone(),
        state: CallPhase::Connected,
    });
    core.apply(Event::RoomCallsChanged {
        room: standup,
        members: vec![call_member("alice", "Alice"), call_member("dave", "Dave")],
    });
    core
}

/// One person in the media room of a call.
pub fn participant(
    local: &str,
    name: &str,
    speaking: bool,
    muted: bool,
    encrypted: bool,
) -> CallParticipant {
    CallParticipant {
        user: user_id(local),
        device: "DEVICE".to_owned(),
        display_name: Some(name.to_owned()),
        speaking,
        muted,
        encrypted,
        camera: false,
        screen: false,
    }
}

/// The fixture core where Alice joined the call in her DM with Bob. Alice (muted herself),
/// Bob (speaking) and Carol (whose media is not encrypted) are in it.
pub fn signed_in_in_call() -> Core {
    let mut core = signed_in_with_call();
    let room = room_id("dm-bob");
    core.dispatch(gacast_core::Command::JoinCall { room: room.clone() });
    core.apply(Event::CallState {
        room: room.clone(),
        state: CallPhase::Connected,
    });
    core.dispatch(gacast_core::Command::SetMuted(true));
    // The room's call lists the same three people as the media room, so the row marker agrees.
    core.apply(Event::RoomCallsChanged {
        room: room.clone(),
        members: vec![
            call_member("alice", "Alice"),
            call_member("bob", "Bob"),
            call_member("carol", "Carol"),
        ],
    });
    core.apply(Event::CallParticipants {
        room,
        participants: vec![
            participant("alice", "Alice", false, true, true),
            participant("bob", "Bob", true, false, true),
            participant("carol", "Carol", false, false, false),
        ],
    });
    core
}

/// The lock settings of the lock fixtures: on, 15 minutes, a fingerprint reader and a lock
/// passphrase.
pub fn lock_settings() -> Event {
    Event::LockSettings(gacast_core::LockSettings {
        enabled: true,
        idle_minutes: 15,
        method: Some(Message::new("lock.method.fingerprint")),
        has_passphrase: true,
    })
}

/// What the app reports with no secret store in use: the storage key is the app's, with or
/// without a storage passphrase.
pub fn storage_settings(has_passphrase: bool) -> Event {
    Event::StorageSettings(gacast_core::StorageSettings {
        used: true,
        has_passphrase,
    })
}

/// The signed-in fixture core of an app with no secret store, whose account is protected by the
/// storage passphrase (or by none, after Skip).
pub fn signed_in_with_storage(has_passphrase: bool) -> Core {
    let mut core = signed_in_with_sessions();
    core.apply(Event::SignedIn(passphrase_account()));
    core.apply(Event::SendReadReceipts(true));
    // The fixture account verifies with other people (off by default), so its panels and
    // notices show Verify.
    core.apply(Event::PeerVerificationLoaded(true));
    core.apply(storage_settings(has_passphrase));
    core
}

/// The fixture core with the lock turned on, not locked.
pub fn signed_in_with_lock() -> Core {
    let mut core = signed_in_with_sessions();
    core.apply(lock_settings());
    core
}

/// The fixture core with the lock turned on and the call of [`signed_in_in_call`] running.
pub fn signed_in_in_call_with_lock() -> Core {
    let mut core = signed_in_in_call();
    core.apply(lock_settings());
    core
}

/// The fixture core with two microphones and two outputs, a call server set, and a
/// homeserver that advertises none. The CPU runs the noise suppression.
pub fn signed_in_with_audio() -> Core {
    let mut core = signed_in_with_audio_probing();
    core.apply(Event::DenoiseBackend(Message::new("denoise.backend.cpu")));
    core
}

/// The audio fixture with the system's default devices known and an echo profile for the
/// headset's microphone and the built-in speakers: both speakers heard, the first check fell
/// short, a stronger suppression passed the second. Two more profiles are for other
/// setups: the headset alone and the built-in microphone with the built-in speakers.
pub fn signed_in_with_echo_profile() -> Core {
    use gacast_core::{EchoChange, EchoProfile, EchoRound, EchoTuning, Speaker, SpeakerEcho};
    let mut core = signed_in_with_audio();
    core.apply(Event::DefaultAudioDevices {
        input: Some("Built-in Microphone".to_owned()),
        output: Some("Built-in Speakers".to_owned()),
        aliases: Vec::new(),
    });
    let speaker = |speaker, delay_ms, level_db, tail_ms| SpeakerEcho {
        speaker,
        heard: true,
        delay_ms,
        level_db,
        tail_ms,
        distortion_db: -31,
    };
    core.apply(Event::EchoProfilesLoaded(vec![
        EchoProfile {
            input: "USB Headset".to_owned(),
            output: "Built-in Speakers".to_owned(),
            noise_dbfs: -58,
            speakers: vec![
                speaker(Speaker::Left, 38, -14, 42),
                speaker(Speaker::Right, 41, -17, 36),
            ],
            tuning: EchoTuning {
                delay_ms: Some(38),
                length_ms: 64,
                echo_gain_percent: 100,
                suppression: 1,
            },
            rounds: vec![
                EchoRound {
                    removed_db: 19,
                    good: false,
                    change: Some(EchoChange::Stronger),
                    expected_db: Some(27),
                    below_noise: false,
                },
                EchoRound {
                    removed_db: 28,
                    good: true,
                    change: None,
                    expected_db: None,
                    below_noise: false,
                },
            ],
        },
        // Two other setups: the headset alone, whose speakers the microphone cannot hear, and
        // the built-in pair.
        EchoProfile {
            input: "USB Headset".to_owned(),
            output: "USB Headset".to_owned(),
            noise_dbfs: -64,
            speakers: vec![SpeakerEcho {
                heard: false,
                ..speaker(Speaker::Both, 0, 0, 0)
            }],
            tuning: EchoTuning {
                delay_ms: None,
                length_ms: 64,
                echo_gain_percent: 100,
                suppression: 0,
            },
            rounds: Vec::new(),
        },
        EchoProfile {
            input: "Built-in Microphone".to_owned(),
            output: "Built-in Speakers".to_owned(),
            noise_dbfs: -52,
            speakers: vec![
                speaker(Speaker::Left, 22, -9, 58),
                speaker(Speaker::Right, 24, -10, 55),
            ],
            tuning: EchoTuning {
                delay_ms: Some(22),
                length_ms: 96,
                echo_gain_percent: 100,
                suppression: 0,
            },
            rounds: vec![EchoRound {
                removed_db: 24,
                good: true,
                change: None,
                expected_db: None,
                below_noise: false,
            }],
        },
    ]));
    core
}

/// `signed_in_with_audio` before the app knows what runs the noise suppression.
pub fn signed_in_with_audio_probing() -> Core {
    let mut core = signed_in_with_spaces();
    core.apply(Event::AudioDevices(AudioSettings {
        inputs: vec!["Built-in Microphone".to_owned(), "USB Headset".to_owned()],
        outputs: vec!["Built-in Speakers".to_owned(), "USB Headset".to_owned()],
        input: Some("USB Headset".to_owned()),
        output: None,
        ..AudioSettings::default()
    }));
    core.apply(Event::CallServerChanged(Some(
        "https://call.example.org".to_owned(),
    )));
    core.apply(Event::CallServerAdvertised(Some(false)));
    core
}

/// The audio fixture with echo cancellation off and the denoiser on the GPU.
pub fn signed_in_with_noise_settings() -> Core {
    let mut core = signed_in_with_audio();
    core.apply(Event::AudioDevices(AudioSettings {
        inputs: vec!["Built-in Microphone".to_owned(), "USB Headset".to_owned()],
        outputs: vec!["Built-in Speakers".to_owned(), "USB Headset".to_owned()],
        input: Some("USB Headset".to_owned()),
        output: None,
        echo_cancellation: false,
        ..AudioSettings::default()
    }));
    // The picker lists the card that runs.
    core.apply(Event::DenoiseDevices(vec![gacast_core::GpuDevice {
        name: "Intel Arc B580".to_owned(),
        kind: gacast_core::GpuKind::Dedicated,
    }]));
    core.apply(Event::DenoiseBackend(
        Message::new("denoise.backend.gpu")
            .with("name", "Intel Arc B580")
            .with("kind", Message::new("denoise.kind.dedicated")),
    ));
    core
}

/// The audio fixture where the user chose the integrated GPU, which was too slow: the CPU
/// runs, and the saved choice stays.
pub fn signed_in_with_denoise_device() -> Core {
    use gacast_core::{DenoiseDevice, GpuDevice, GpuKind};
    let uhd = GpuDevice {
        name: "Intel UHD 770".to_owned(),
        kind: GpuKind::Integrated,
    };
    let mut core = signed_in_with_audio();
    core.apply(Event::AudioDevices(AudioSettings {
        inputs: vec!["Built-in Microphone".to_owned(), "USB Headset".to_owned()],
        outputs: vec!["Built-in Speakers".to_owned(), "USB Headset".to_owned()],
        input: Some("USB Headset".to_owned()),
        output: None,
        denoise_device: DenoiseDevice::Gpu(uhd.clone()),
        ..AudioSettings::default()
    }));
    core.apply(Event::DenoiseDevices(vec![
        uhd,
        GpuDevice {
            name: "NVIDIA GeForce RTX 4070".to_owned(),
            kind: GpuKind::Dedicated,
        },
    ]));
    core.apply(Event::DenoiseFallback(Some(
        Message::new("denoise.too_slow")
            .with("name", "Intel UHD 770")
            .with("per_hop", "9.1 ms")
            .with("limit", "8.0 ms"),
    )));
    core.apply(Event::DenoiseBackend(Message::new("denoise.backend.cpu")));
    core
}

/// The audio fixture where the saved GPU is gone: the probe lists another card, the CPU runs
/// in its place, and the saved choice stays.
pub fn signed_in_with_missing_denoise_device() -> Core {
    use gacast_core::{DenoiseDevice, GpuDevice, GpuKind};
    let mut core = signed_in_with_audio();
    core.apply(Event::AudioDevices(AudioSettings {
        inputs: vec!["Built-in Microphone".to_owned(), "USB Headset".to_owned()],
        outputs: vec!["Built-in Speakers".to_owned(), "USB Headset".to_owned()],
        input: Some("USB Headset".to_owned()),
        output: None,
        denoise_device: DenoiseDevice::Gpu(GpuDevice {
            name: "Intel Arc B580".to_owned(),
            kind: GpuKind::Dedicated,
        }),
        ..AudioSettings::default()
    }));
    core.apply(Event::DenoiseDevices(vec![GpuDevice {
        name: "Intel UHD 770".to_owned(),
        kind: GpuKind::Integrated,
    }]));
    core.apply(Event::DenoiseBackend(Message::new("denoise.backend.cpu")));
    core
}

// ---- video ----

/// Someone in a call who shows a camera, a screen share, or both.
pub fn presenter(
    local: &str,
    name: &str,
    (speaking, muted): (bool, bool),
    (camera, screen): (bool, bool),
) -> CallParticipant {
    CallParticipant {
        camera,
        screen,
        ..participant(local, name, speaking, muted, true)
    }
}

/// The fixture core where Alice, with her own camera on, is in a call with Bob (camera and
/// screen share, speaking) and Carol (camera, muted).
pub fn signed_in_in_video_call() -> Core {
    let mut core = signed_in_with_call();
    let room = room_id("dm-bob");
    core.dispatch(gacast_core::Command::JoinCall { room: room.clone() });
    core.apply(Event::CallState {
        room: room.clone(),
        state: CallPhase::Connected,
    });
    core.dispatch(gacast_core::Command::SetCamera(true));
    core.apply(Event::OpFinished {
        op: gacast_core::PendingOp::Camera,
        error: None,
    });
    core.apply(Event::RoomCallsChanged {
        room: room.clone(),
        members: vec![
            call_member("alice", "Alice"),
            call_member("bob", "Bob"),
            call_member("carol", "Carol"),
        ],
    });
    core.apply(Event::CallParticipants {
        room,
        participants: vec![
            presenter("alice", "Alice", (false, false), (true, false)),
            presenter("bob", "Bob", (true, false), (true, true)),
            presenter("carol", "Carol", (false, true), (true, false)),
        ],
    });
    core
}

/// Two cameras for the pickers.
pub fn cameras() -> VideoSettings {
    VideoSettings {
        cameras: vec!["Integrated Camera".to_owned(), "USB Webcam".to_owned()],
        camera: Some("Integrated Camera".to_owned()),
    }
}

/// The fixture core with two cameras, one chosen.
pub fn signed_in_with_video() -> Core {
    let mut core = signed_in_with_audio();
    core.apply(Event::VideoDevices(cameras()));
    core
}

/// The screens and windows a platform with its own picker lists.
pub fn screen_sources() -> Vec<gacast_core::ScreenSource> {
    vec![
        gacast_core::ScreenSource {
            id: gacast_core::ScreenSourceId("screen-1".to_owned()),
            name: Message::new("video.source_screen").with("number", 1_u32),
        },
        gacast_core::ScreenSource {
            id: gacast_core::ScreenSourceId("window-7".to_owned()),
            name: Message::new("video.source_named").with("name", "Terminal window"),
        },
    ]
}

/// A sample verification payload: the prefix, a version and mode, a transaction id and two keys.
pub fn verification_payload() -> Vec<u8> {
    let mut payload = b"MATRIX".to_vec();
    payload.extend_from_slice(&[2, 1]);
    let id = b"flow-self-7f3a9c";
    payload.extend_from_slice(&u16::try_from(id.len()).unwrap_or(0).to_be_bytes());
    payload.extend_from_slice(id);
    payload.extend((0u8..64).map(|i| i.wrapping_mul(53).wrapping_add(7)));
    payload
}

/// The fixture core of the verification screens, with two cameras.
pub fn signed_in_verifying() -> Core {
    let mut core = signed_in_with_sessions();
    core.apply(Event::VideoDevices(cameras()));
    core
}

/// A picture: `ground` with a lighter block and a darker bar, so it reads as a camera frame in
/// a screenshot.
pub fn swatch(width: u32, height: u32, ground: [u8; 3]) -> Picture {
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        for x in 0..width {
            let (cx, cy) = (x * 100 / width, y * 100 / height);
            let rgb = if (35..65).contains(&cx) && (20..70).contains(&cy) {
                ground.map(|c| c.saturating_add(70))
            } else if cy > 85 {
                ground.map(|c| c / 2)
            } else {
                ground
            };
            pixels.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
    }
    Picture {
        width,
        height,
        pixels: Arc::from(pixels),
    }
}

/// A camera frame of a phone-sized QR code held up in front of the lens: a grey room with the
/// code of `payload` in the middle.
pub fn scanner_frame(payload: &[u8]) -> Picture {
    let Some(code) = crate::qr::bitmap(payload, crate::theme::QR_INK, crate::theme::QR_PAPER)
    else {
        return swatch(320, 240, [90, 94, 100]);
    };
    let (code_w, code_h) = (code.width as usize, code.height as usize);
    let height = code_h + code_h / 4;
    let width = height * 4 / 3;
    let mut pixels = vec![0u8; width * height * 4];
    for px in pixels.chunks_exact_mut(4) {
        px.copy_from_slice(&[96, 100, 108, 255]);
    }
    let (left, top) = ((width - code_w) / 2, (height - code_h) / 2);
    for row in 0..code_h {
        let from = row * code_w * 4;
        let to = ((top + row) * width + left) * 4;
        pixels[to..to + code_w * 4].copy_from_slice(&code.rgba[from..from + code_w * 4]);
    }
    Picture {
        width: u32::try_from(width).unwrap_or(0),
        height: u32::try_from(height).unwrap_or(0),
        pixels: Arc::from(pixels),
    }
}

/// Pictures that never change, for scenarios and simulator tests.
#[derive(Default, Clone)]
pub struct StillPictures {
    shown: HashMap<PictureSpot, Picture>,
}

impl StillPictures {
    #[must_use]
    pub fn with(mut self, spot: PictureSpot, picture: Picture) -> Self {
        self.shown.insert(spot, picture);
        self
    }

    /// Bob's camera and screen, Carol's camera, our own camera.
    #[must_use]
    pub fn call() -> Self {
        let at = |local: &str, kind| PictureSpot::Participant {
            user: user_id(local).as_str().to_owned(),
            device: "DEVICE".to_owned(),
            kind,
        };
        Self::default()
            .with(
                at("bob", PictureKind::Camera),
                swatch(320, 180, [60, 120, 170]),
            )
            .with(
                at("bob", PictureKind::Screen),
                swatch(640, 360, [70, 80, 110]),
            )
            .with(
                at("carol", PictureKind::Camera),
                swatch(320, 180, [150, 90, 70]),
            )
            .with(
                PictureSpot::Own(PictureKind::Camera),
                swatch(320, 180, [80, 140, 90]),
            )
    }

    /// A camera preview.
    #[must_use]
    pub fn preview() -> Self {
        Self::default().with(PictureSpot::Preview, swatch(320, 180, [80, 140, 90]))
    }

    /// A scanner that sees `payload` as a code.
    #[must_use]
    pub fn scanning(payload: &[u8]) -> Self {
        Self::default().with(PictureSpot::Scanner, scanner_frame(payload))
    }
}

impl Pictures for StillPictures {
    fn revision(&self, spot: &PictureSpot) -> u64 {
        u64::from(self.shown.contains_key(spot))
    }

    fn picture(&self, spot: &PictureSpot) -> Option<Picture> {
        self.shown.get(spot).cloned()
    }
}

/// One device of another user.
pub fn device(id: &str, name: Option<&str>, verified: bool) -> DeviceTrust {
    DeviceTrust {
        device_id: id.to_owned(),
        display_name: name.map(str::to_owned),
        verified,
    }
}

/// What this account knows of a user's identity.
pub fn identity(verified: bool, was_verified: bool, devices: Vec<DeviceTrust>) -> Identity {
    Identity {
        verified,
        was_verified,
        needs_approval: false,
        devices,
    }
}

/// Bob's devices: a laptop this account trusts and a phone it does not.
pub fn bob_devices() -> Vec<DeviceTrust> {
    vec![
        device("BOBLAPTOP", Some("Bob's laptop"), true),
        device("BOBPHONE", None, false),
    ]
}

/// The members of the help room, with the name each shows.
pub fn members() -> Vec<Member> {
    [
        ("alice", "Alice"),
        ("bob", "Bob"),
        ("carol", "Carol"),
        ("dave", "Dave"),
        ("erin", "Erin"),
    ]
    .iter()
    .map(|(local, name)| Member {
        user: user_id(local),
        name: Some((*name).to_owned()),
        avatar: None,
    })
    .collect()
}

/// The power levels of `room` for the member list: Alice (the user) at `own`, Bob a
/// moderator, Carol at a custom 20, Dave and Erin at the default; Mallory is banned. Kick and
/// ban need 50.
pub fn moderation(room: &str, own: i64) -> gacast_core::Moderation {
    gacast_core::Moderation {
        room: room_id(room),
        own,
        kick: 50,
        ban: 50,
        users_default: 0,
        levels: [("alice", own), ("bob", 50), ("carol", 20)]
            .iter()
            .map(|(local, level)| (user_id(local), *level))
            .collect(),
        banned: vec![Member {
            user: user_id("mallory"),
            name: Some("Mallory".to_owned()),
            avatar: None,
        }],
    }
}

/// The window the layout editor's preview draws its views from: signed in, the help room of
/// Rust Lang open, its timeline loaded. It is never mounted and its commands go nowhere.
pub fn preview_window(language: crate::Language) -> crate::Ui {
    let ui = crate::Ui::new(signed_in_with_spaces(), crate::RecordingSink::new());
    ui.set_language(language, None);
    ui.dispatch(gacast_core::Command::SelectSpace(room_id("rust")));
    ui.dispatch(gacast_core::Command::SelectRoom(room_id("help")));
    ui.apply_event(Event::TimelineChanged {
        room: room_id("help"),
        diff: ListDiff::Reset(messages().into_iter().take(2).collect()),
    });
    ui
}

/// `item` as the server has it: it can take a reaction and an answer.
fn remote(item: TimelineItem) -> TimelineItem {
    let event = format!("${}", item.id.as_str());
    TimelineItem {
        event_id: Some(gacast_core::EventId::new(event).expect("fixture event id")),
        ..item
    }
}

/// An own message of the fixture account that the server has and the user may change.
fn own_message(text: &str, minute: u64) -> TimelineItem {
    remote(TimelineItem {
        own: true,
        can_edit: true,
        read_by: Vec::new(),
        mentions: Box::default(),
        mentioned: Box::default(),
        mentions_me: false,
        thread: None,
        ..message("alice", "Alice", text, minute)
    })
}

fn reaction(key: &str, own: bool, who: &[&str]) -> gacast_core::Reaction {
    gacast_core::Reaction {
        key: key.to_owned(),
        count: who.len() as u32,
        own,
        senders: who.iter().map(|w| user_id(w)).collect(),
    }
}

/// Messages people reacted to: a reaction of the user's own, ones of other people, a key the
/// app has no picture for, and an own message that was changed.
pub fn reaction_messages() -> Vec<TimelineItem> {
    vec![
        remote(TimelineItem {
            reactions: vec![
                reaction("\u{1F44D}", true, &["alice", "carol", "dave"]),
                reaction("\u{1F389}", false, &["carol"]),
                reaction("gg", false, &["dave", "erin"]),
            ],
            ..message("bob", "Bob", "The release is out. Thank you all.", 30)
        }),
        TimelineItem {
            edited: true,
            reactions: vec![reaction("\u{2764}\u{FE0F}", false, &["bob"])],
            ..own_message("Changelog is up, with the fix for the sync loop.", 32)
        },
        remote(message(
            "carol",
            "Carol",
            "Updating the staging server now.",
            34,
        )),
    ]
}

/// An own message the user may change and delete, and one of somebody else.
/// Three pinned messages of `help`, newest pin first: Bob's message of the action fixture, a
/// message that is not loaded, and an older one of Carol's.
pub fn pins() -> Vec<gacast_core::PinnedMessage> {
    // Bob's message of the action fixture, and one from nine days before.
    const PIN_NEWEST_MS: u64 = 1_779_926_400_000 + 9 * 3_600_000 + 62 * 60_000;
    const PIN_OLDEST_MS: u64 = 1_779_926_400_000 - 9 * DAY_MS + 15 * 3_600_000;
    let theirs = action_messages()
        .pop()
        .and_then(|i| i.event_id)
        .expect("the fixture message has an event");
    vec![
        gacast_core::PinnedMessage {
            event: theirs,
            sender: Some("Bob".into()),
            sender_id: Some(user_id("bob")),
            timestamp_ms: Some(PIN_NEWEST_MS),
            body: Some(TimelineBody::Text("Thanks. I will tag it tonight.".into())),
            thread_root: None,
        },
        gacast_core::PinnedMessage {
            event: gacast_core::EventId::new("$pin-missing:example.org").expect("event id"),
            sender: None,
            sender_id: None,
            timestamp_ms: None,
            body: None,
            thread_root: None,
        },
        gacast_core::PinnedMessage {
            event: gacast_core::EventId::new("$pin-old:example.org").expect("event id"),
            sender: Some("Carol".into()),
            sender_id: Some(user_id("carol")),
            timestamp_ms: Some(PIN_OLDEST_MS),
            body: Some(TimelineBody::Text(
                "Release checklist is in the wiki.".into(),
            )),
            thread_root: None,
        },
    ]
}

/// Bob's poll about the release day, with the user's vote on Friday. An undisclosed poll
/// that is still open carries no counts, as the adapter leaves them out.
pub fn poll_message(kind: gacast_core::PollKind, ended: bool) -> TimelineItem {
    let shows = ended || kind == gacast_core::PollKind::Disclosed;
    let answer = |id: &str, text: &str, votes: u32, own: bool| gacast_core::PollAnswer {
        id: id.to_owned(),
        text: text.to_owned(),
        votes: if shows { votes } else { 0 },
        own,
        voters: Vec::new(),
    };
    remote(TimelineItem {
        body: TimelineBody::Poll(Box::new(gacast_core::Poll {
            question: "Which day do we ship the release?".to_owned(),
            kind,
            answers: vec![
                answer("thu", "Thursday evening", 1, false),
                answer("fri", "Friday noon", 3, true),
                answer("mon", "Next Monday", 0, false),
            ],
            total_votes: 4,
            ended,
        })),
        ..message("bob", "Bob", "Which day do we ship the release?", 64)
    })
}

pub fn action_messages() -> Vec<TimelineItem> {
    vec![
        own_message("The build is green again, merging now.", 60),
        remote(message("bob", "Bob", "Thanks. I will tag it tonight.", 62)),
    ]
}

/// Three own messages a minute apart: one group, under one name line.
pub fn grouped_own_messages() -> Vec<TimelineItem> {
    vec![
        own_message("First I fixed the parser.", 60),
        own_message("Then the tests.", 61),
        own_message("Now the docs.", 62),
    ]
}

fn rich_message(
    sender: &str,
    name: &str,
    kind: gacast_core::TextKind,
    plain: &str,
    blocks: Vec<gacast_core::RichBlock>,
    minute: u64,
) -> TimelineItem {
    remote(TimelineItem {
        body: TimelineBody::Rich(Box::new(gacast_core::RichBody {
            kind,
            plain: plain.to_owned(),
            blocks,
        })),
        ..message(sender, name, plain, minute)
    })
}

fn styled(text: &str, f: impl FnOnce(&mut gacast_core::RichStyle)) -> gacast_core::RichSpan {
    let mut style = gacast_core::RichStyle::default();
    f(&mut style);
    gacast_core::RichSpan::styled(text, style)
}

/// The id of the message with the spoiler in [`formatted_messages`].
pub fn spoiler_message() -> TimelineId {
    TimelineId::new("fixture-carol-74")
}

/// A formatted message with every block and inline style, a link, a message with a spoiler,
/// an emote and a notice from a bot.
pub fn formatted_messages() -> Vec<TimelineItem> {
    use gacast_core::{RichBlock as B, RichSpan as S, TextKind};
    let formatted = rich_message(
        "bob",
        "Bob",
        TextKind::Text,
        "## Release notes",
        vec![
            B::Heading {
                level: 2,
                spans: vec![S::plain("Release notes")],
            },
            B::Paragraph(vec![
                styled("Bold", |s| s.bold = true),
                S::plain(", "),
                styled("italic", |s| s.italic = true),
                S::plain(", "),
                styled("underlined", |s| s.underline = true),
                S::plain(", "),
                styled("struck", |s| s.strike = true),
                S::plain(" and "),
                styled("cargo test", |s| s.code = true),
                S::plain(". See "),
                gacast_core::RichSpan {
                    link: Some("https://matrix.org/".into()),
                    ..S::plain("the changelog")
                },
                S::plain("."),
            ]),
            B::ListItem {
                depth: 0,
                number: None,
                spans: vec![S::plain("Faster sync")],
            },
            B::ListItem {
                depth: 1,
                number: Some(1),
                spans: vec![S::plain("Fewer requests")],
            },
            B::Quote(vec![S::plain("Ship it.")]),
            B::Code("fn main() {}".into()),
        ],
        70,
    );
    let emote = rich_message(
        "dave",
        "Dave",
        TextKind::Emote,
        "waves",
        vec![B::Paragraph(vec![S::plain("waves")])],
        72,
    );
    let spoiler = rich_message(
        "carol",
        "Carol",
        TextKind::Text,
        "The ending: the butler did it",
        vec![B::Paragraph(vec![
            S::plain("The ending: "),
            gacast_core::RichSpan {
                spoiler: Some(0),
                ..S::plain("the butler did it")
            },
        ])],
        74,
    );
    let notice = rich_message(
        "buildbot",
        "Build bot",
        TextKind::Notice,
        "Nightly build passed",
        vec![B::Paragraph(vec![S::plain("Nightly build passed")])],
        76,
    );
    vec![formatted, emote, spoiler, notice]
}

/// An answer to a message that is loaded, and one to a message that is not.
pub fn reply_messages() -> Vec<TimelineItem> {
    let asked = remote(message(
        "bob",
        "Bob",
        "Can someone review the sliding sync branch today?",
        40,
    ));
    let quoted = gacast_core::Quoted {
        sender: asked.sender.clone(),
        sender_name: asked.sender_name.clone(),
        body: asked.body.clone(),
    };
    let answer = TimelineItem {
        reply_to: Some(Box::new(gacast_core::ReplyTo {
            event_id: asked.event_id.clone().expect("the asked message is remote"),
            quoted: Some(quoted),
        })),
        ..own_message("I will look at it after lunch.", 42)
    };
    let lost = remote(TimelineItem {
        reply_to: Some(Box::new(gacast_core::ReplyTo {
            event_id: gacast_core::EventId::new("$fixture-not-loaded").expect("fixture event id"),
            quoted: None,
        })),
        ..message("carol", "Carol", "Same for me, it works since Tuesday.", 44)
    });
    vec![asked, answer, lost]
}

/// The media id of the picture in [`attachment_messages`].
pub fn picture_media() -> gacast_core::MediaId {
    gacast_core::MediaId::new("mxc://synapse.test/fixture-sync-flow.png")
}

/// A file to save, a picture with words under it, and an own file on its way to the server.
pub fn attachment_messages() -> Vec<TimelineItem> {
    let attachment = |name: &str, mime: &str, size: u64| gacast_core::Attachment {
        name: name.to_owned(),
        caption: None,
        mime: Some(mime.to_owned()),
        size: Some(size),
        width: None,
        height: None,
        media: Some(gacast_core::MediaId::new(format!(
            "mxc://synapse.test/fixture-{name}"
        ))),
        spoiler: false,
    };
    vec![
        remote(TimelineItem {
            body: TimelineBody::File(Box::new(attachment(
                "release-notes.pdf",
                "application/pdf",
                1_482_000,
            ))),
            ..message("bob", "Bob", "", 50)
        }),
        remote(TimelineItem {
            body: TimelineBody::Image(Box::new(gacast_core::Attachment {
                caption: Some("The new sync flow, as we drew it on Monday.".to_owned()),
                width: Some(PICTURE_W * PICTURE_SCALE),
                height: Some(PICTURE_H * PICTURE_SCALE),
                ..attachment("sync-flow.png", "image/png", 84_300)
            })),
            ..message("carol", "Carol", "", 52)
        }),
        TimelineItem {
            own: true,
            send_state: SendState::Sending,
            // Still on its way: the server has no event for it.
            event_id: None,
            body: TimelineBody::File(Box::new(gacast_core::Attachment {
                media: None,
                ..attachment("server-log.txt", "text/plain", 20_480)
            })),
            ..message("alice", "Alice", "", 54)
        },
    ]
}

/// The media id of the audio clip in [`audio_messages`].
pub fn clip_media() -> gacast_core::MediaId {
    gacast_core::MediaId::new("mxc://synapse.test/fixture-standup-notes.ogg")
}

/// The media id of the voice message in [`audio_messages`].
pub fn voice_media() -> gacast_core::MediaId {
    gacast_core::MediaId::new("mxc://synapse.test/fixture-voice.ogg")
}

/// The media id of the first video in [`video_messages`].
pub fn video_media() -> gacast_core::MediaId {
    gacast_core::MediaId::new("mxc://synapse.test/fixture-harbour-walk.mp4")
}

/// The media id of the poster of the first video in [`video_messages`].
pub fn video_poster_media() -> gacast_core::MediaId {
    gacast_core::MediaId::new("mxc://synapse.test/fixture-harbour-walk-poster.jpg")
}

/// A video of 32 seconds with its size, its poster and a caption, and a screen recording
/// whose sender said nothing about it.
pub fn video_messages() -> Vec<TimelineItem> {
    vec![
        remote(TimelineItem {
            body: TimelineBody::Video(Box::new(gacast_core::VideoAttachment {
                file: gacast_core::Attachment {
                    name: "harbour-walk.mp4".to_owned(),
                    caption: Some("The ferry at dusk".to_owned()),
                    mime: Some("video/mp4".to_owned()),
                    size: Some(4_200_000),
                    width: Some(1280),
                    height: Some(720),
                    media: Some(video_media()),
                    spoiler: false,
                },
                duration_ms: Some(32_000),
                thumbnail: Some(video_poster_media()),
            })),
            ..message("bob", "Bob", "", 50)
        }),
        remote(TimelineItem {
            body: TimelineBody::Video(Box::new(gacast_core::VideoAttachment {
                file: gacast_core::Attachment {
                    name: "screen-recording.webm".to_owned(),
                    caption: None,
                    mime: Some("video/webm".to_owned()),
                    size: None,
                    width: None,
                    height: None,
                    media: Some(gacast_core::MediaId::new(
                        "mxc://synapse.test/fixture-screen-recording.webm",
                    )),
                    spoiler: false,
                },
                duration_ms: None,
                thumbnail: None,
            })),
            ..message("carol", "Carol", "", 52)
        }),
    ]
}

/// A picture and a video their senders marked as spoilers, the video with its poster: both
/// show covered until clicked.
pub fn spoiler_media_messages() -> Vec<TimelineItem> {
    let mut items = attachment_messages();
    let picture = items.swap_remove(1);
    let mut videos = video_messages();
    let video = videos.swap_remove(0);
    let mark = |mut item: TimelineItem, id: &str| {
        match &mut item.body {
            TimelineBody::Image(file) => file.spoiler = true,
            TimelineBody::Video(video) => video.file.spoiler = true,
            _ => {}
        }
        remote(TimelineItem {
            id: gacast_core::TimelineId::new(id.to_owned()),
            ..item
        })
    };
    vec![
        mark(video, "spoiler-video"),
        mark(picture, "spoiler-picture"),
    ]
}

/// An audio clip of 45 seconds and a voice message of 12 with its waveform.
pub fn audio_messages() -> Vec<TimelineItem> {
    let clip = |name: &str, media: gacast_core::MediaId| gacast_core::Attachment {
        name: name.to_owned(),
        caption: None,
        mime: Some("audio/ogg".to_owned()),
        size: Some(182_000),
        width: None,
        height: None,
        media: Some(media),
        spoiler: false,
    };
    // A spoken sentence: rises, two louder words, a pause, and a tail.
    let waveform = (0u16..60)
        .map(|i| {
            let word = (i * 7 % 23) * 30;
            let pause = if (30..36).contains(&i) { 0 } else { 1 };
            (120 + word + (i % 5) * 60) * pause
        })
        .collect();
    vec![
        remote(TimelineItem {
            body: TimelineBody::Audio(Box::new(gacast_core::AudioAttachment {
                file: clip("standup-notes.ogg", clip_media()),
                duration_ms: Some(45_000),
                waveform: Vec::new(),
                voice: false,
            })),
            ..message("bob", "Bob", "", 50)
        }),
        remote(TimelineItem {
            body: TimelineBody::Audio(Box::new(gacast_core::AudioAttachment {
                file: clip("voice.ogg", voice_media()),
                duration_ms: Some(12_000),
                waveform,
                voice: true,
            })),
            ..message("carol", "Carol", "", 52)
        }),
    ]
}

const PICTURE_W: u32 = 80;
const PICTURE_H: u32 = 50;
/// The sender's picture is this many times the pixels the fixture draws.
const PICTURE_SCALE: u32 = 4;

/// Pixels for the picture in [`attachment_messages`]: a soft gradient with a band across it.
pub fn picture_pixels() -> Thumbnail {
    let mut rgba = Vec::with_capacity((PICTURE_W * PICTURE_H * 4) as usize);
    for y in 0..PICTURE_H {
        for x in 0..PICTURE_W {
            let band = (x + y) % 20 < 4;
            let red = 40 + (x * 150 / PICTURE_W) as u8;
            let green = 90 + (y * 110 / PICTURE_H) as u8;
            let blue = if band { 235 } else { 170 };
            rgba.extend_from_slice(&[red, green, blue, 255]);
        }
    }
    Thumbnail {
        rgba,
        width: PICTURE_W,
        height: PICTURE_H,
    }
}

/// The media id of the sticker in [`sticker_location_messages`].
pub fn sticker_media() -> gacast_core::MediaId {
    gacast_core::MediaId::new("mxc://synapse.test/fixture-sticker-wave")
}

/// A sticker from Bob, a named place from Carol and a bare `geo:` URI from Dave.
pub fn sticker_location_messages() -> Vec<TimelineItem> {
    vec![
        remote(TimelineItem {
            body: TimelineBody::Sticker(Box::new(gacast_core::Attachment {
                name: "A waving cat".to_owned(),
                caption: None,
                mime: Some("image/png".to_owned()),
                size: Some(4_200),
                width: Some(PICTURE_W * 2),
                height: Some(PICTURE_H * 2),
                media: Some(sticker_media()),
                spoiler: false,
            })),
            ..message("bob", "Bob", "", 50)
        }),
        remote(TimelineItem {
            body: TimelineBody::Location(Box::new(gacast_core::Location {
                body: "Brandenburg Gate".to_owned(),
                geo_uri: "geo:52.5163,13.3777".to_owned(),
            })),
            ..message("carol", "Carol", "", 52)
        }),
        remote(TimelineItem {
            body: TimelineBody::Location(Box::new(gacast_core::Location {
                body: "geo:-33.8568,151.2153".to_owned(),
                geo_uri: "geo:-33.8568,151.2153".to_owned(),
            })),
            ..message("dave", "Dave", "", 54)
        }),
    ]
}

/// The members of `help` that the composer's `@` suggests: the user and two others.
pub fn mention_members() -> Vec<gacast_core::Member> {
    [("alice", "Alice"), ("bob", "Bob"), ("carol", "Carol")]
        .into_iter()
        .map(|(local, name)| gacast_core::Member {
            user: user_id(local),
            name: Some(name.to_owned()),
            avatar: None,
        })
        .collect()
}

/// The conversation, then a message of Bob's with pills: Carol, the user and the `general`
/// room, over two lines. It mentions the user. Then Carol's `@room`, which mentions everyone.
pub fn mention_messages() -> Vec<TimelineItem> {
    use gacast_core::MentionTarget;
    let text = "Carol and Alice, the notes are in #general:synapse.test\nSee you there";
    let mut item = remote(message("bob", "Bob", text, 58));
    item.mentions = gacast_core::locate_mentions(
        text,
        &[
            ("Carol".to_owned(), MentionTarget::User(user_id("carol"))),
            ("Alice".to_owned(), MentionTarget::User(user_id("alice"))),
            (
                "#general:synapse.test".to_owned(),
                MentionTarget::Room("#general:synapse.test".to_owned()),
            ),
        ],
    )
    .into();
    item.mentioned = Box::new([user_id("carol"), user_id("alice")]);
    item.mentions_me = true;
    let text = "@room stand-up in five";
    let mut everyone = remote(message("carol", "Carol", text, 59));
    everyone.mentions = Box::new([gacast_core::Mention {
        start: 0,
        end: gacast_core::EVERYONE.len(),
        target: MentionTarget::Everyone,
    }]);
    everyone.mentions_me = true;
    let mut all = conversation();
    all.push(item);
    all.push(everyone);
    all
}

/// The conversation, then Bob's formatted message with pills of the user, Carol and the
/// `general` room among bold and italic words. It mentions the user. Then Carol's answer to
/// an emote of Dave's.
pub fn formatted_mention_messages() -> Vec<TimelineItem> {
    use gacast_core::{MentionTarget, RichBlock as B, RichSpan as S, TextKind};
    let pill = |text: &str, target: MentionTarget| S {
        link: Some(format!("https://matrix.to/#/{text}")),
        mention: Some(target),
        ..S::plain(text)
    };
    let plain = "Heads up Alice and Carol: the notes are in #general:synapse.test";
    let mut item = rich_message(
        "bob",
        "Bob",
        TextKind::Text,
        plain,
        vec![B::Paragraph(vec![
            styled("Heads up", |s| s.bold = true),
            S::plain(" "),
            pill("Alice", MentionTarget::User(user_id("alice"))),
            S::plain(" and "),
            pill("Carol", MentionTarget::User(user_id("carol"))),
            styled(": the notes are in ", |s| s.italic = true),
            pill(
                "#general:synapse.test",
                MentionTarget::Room("#general:synapse.test".to_owned()),
            ),
        ])],
        58,
    );
    item.mentioned = Box::new([user_id("alice"), user_id("carol")]);
    item.mentions_me = true;
    let emote = rich_message(
        "dave",
        "Dave",
        TextKind::Emote,
        "waves at everyone",
        vec![B::Paragraph(vec![S::plain("waves at everyone")])],
        59,
    );
    let answer = remote(TimelineItem {
        reply_to: Some(Box::new(gacast_core::ReplyTo {
            event_id: emote.event_id.clone().expect("the emote is remote"),
            quoted: Some(gacast_core::Quoted {
                sender: emote.sender.clone(),
                sender_name: emote.sender_name.clone(),
                body: TimelineBody::Rich(Box::new(gacast_core::RichBody::plain(
                    TextKind::Emote,
                    "waves at everyone",
                ))),
            }),
        })),
        ..message("carol", "Carol", "Hi Dave", 60)
    });
    let mut all = conversation();
    all.extend([item, emote, answer]);
    all
}

/// The edited message of [`edited_messages`].
pub fn edited_message() -> TimelineId {
    TimelineId::new("fixture-alice-32")
}

/// A message of Bob, then an own message that was changed twice.
pub fn edited_messages() -> Vec<TimelineItem> {
    vec![
        remote(message("bob", "Bob", "Is the changelog up yet?", 30)),
        TimelineItem {
            edited: true,
            ..own_message("Changelog is up, with the fix for the sync loop.", 32)
        },
    ]
}

/// The versions of [`edited_message`] as the server gives them back: in no set order, the
/// last one with formatting.
pub fn edit_versions() -> Vec<gacast_core::EditVersion> {
    use gacast_core::{EditVersion, RichBlock, RichBody, RichSpan, TextKind};
    let at = |minute: u64| message("alice", "Alice", "", minute).timestamp_ms;
    let alice = user_id("alice");
    vec![
        EditVersion {
            sender: alice.clone(),
            timestamp_ms: at(31),
            body: TimelineBody::Text("Changelog is up, with the fix.".into()),
            original: false,
        },
        EditVersion {
            sender: alice.clone(),
            timestamp_ms: at(30),
            body: TimelineBody::Text("Changelog is up.".into()),
            original: true,
        },
        EditVersion {
            sender: alice,
            timestamp_ms: at(32),
            body: TimelineBody::Rich(Box::new(RichBody {
                kind: TextKind::Text,
                plain: "Changelog is up, with the fix for the sync loop.".into(),
                blocks: vec![RichBlock::Paragraph(vec![
                    RichSpan::plain("Changelog is up, with the fix for the "),
                    styled("sync loop", |s| s.bold = true),
                    RichSpan::plain("."),
                ])],
            })),
            original: false,
        },
    ]
}

/// Bob's question that starts a thread: two replies, Carol's the latest.
pub fn thread_root() -> TimelineItem {
    remote(TimelineItem {
        thread: Some(Box::new(gacast_core::ThreadSummary {
            replies: 2,
            latest: Some(gacast_core::Quoted {
                sender: user_id("carol"),
                sender_name: Some("Carol".to_owned()),
                body: TimelineBody::Text("Same for me, it works since Tuesday.".to_owned()),
            }),
        })),
        ..message(
            "bob",
            "Bob",
            "Does anyone run the sliding sync branch against Conduit?",
            50,
        )
    })
}

/// The room with the thread's root under the conversation. Its replies are not in the room.
pub fn thread_messages() -> Vec<TimelineItem> {
    let mut all = conversation();
    all.push(thread_root());
    all
}

/// The open thread: the root, a formatted reply and one that mentions the user.
pub fn thread_replies() -> Vec<TimelineItem> {
    let mut root = thread_root();
    root.thread = None;
    let formatted = TimelineItem {
        id: TimelineId::new("fixture-thread-formatted"),
        event_id: Some(
            gacast_core::EventId::new("$fixture-thread-formatted").expect("fixture event id"),
        ),
        timestamp_ms: root.timestamp_ms + 60_000,
        ..formatted_messages()
            .into_iter()
            .next()
            .expect("a formatted message")
    };
    let mention = TimelineItem {
        id: TimelineId::new("fixture-thread-mention"),
        event_id: Some(
            gacast_core::EventId::new("$fixture-thread-mention").expect("fixture event id"),
        ),
        timestamp_ms: root.timestamp_ms + 120_000,
        ..mention_messages()
            .into_iter()
            .find(|i| i.mentions_me && i.sender == user_id("bob"))
            .expect("a message that mentions the user")
    };
    vec![root, formatted, mention]
}

/// The help room's threads, in the order the server gave them: oldest activity first.
pub fn thread_rows() -> Vec<gacast_core::ThreadRow> {
    let base = thread_root().timestamp_ms;
    // Each thread's last reply is its own, as the timeline's summary of the thread has it.
    let row = |root: &str, sender: &str, name: &str, body: &str, replies: u32, at: u64| {
        let last = match root {
            "$fixture-bob-50" => "Same for me, it works since Tuesday.",
            "$fixture-thread-mid" => "Retried, it passed this time.",
            _ => "Looks good, ship it.",
        };
        gacast_core::ThreadRow {
            root: gacast_core::EventId::new(root).expect("fixture event id"),
            sender: user_id(sender),
            sender_name: Some(name.to_owned()),
            body: TimelineBody::Text(body.to_owned()),
            replies,
            latest: Some(gacast_core::Quoted {
                sender: user_id("carol"),
                sender_name: Some("Carol".to_owned()),
                body: TimelineBody::Text(last.to_owned()),
            }),
            activity_ms: base + at * 60_000,
        }
    };
    vec![
        row(
            "$fixture-thread-old",
            "dave",
            "Dave",
            "Release notes draft",
            4,
            1,
        ),
        row(
            "$fixture-bob-50",
            "bob",
            "Bob",
            "Does anyone run the sliding sync branch against Conduit?",
            2,
            5,
        ),
        row(
            "$fixture-thread-mid",
            "erin",
            "Erin",
            "CI is flaky on macOS",
            7,
            3,
        ),
    ]
}

/// What a search for "sync" in the help room finds: Carol's message of the evening before,
/// which the timeline has loaded, and an older one by Dave that it has not.
pub fn search_hits() -> Vec<gacast_core::SearchHit> {
    let loaded = conversation()
        .into_iter()
        .find(|i| i.body.text().is_some_and(|t| t.contains("sliding sync")))
        .expect("a loaded message about sync");
    vec![
        gacast_core::SearchHit {
            event_id: loaded.event_id.clone().expect("a remote message"),
            sender: loaded.sender.clone(),
            sender_name: loaded.sender_name.clone(),
            timestamp_ms: loaded.timestamp_ms,
            body: loaded.body.text().unwrap_or_default().to_owned(),
            thread_root: None,
        },
        search_hit_older(),
    ]
}

/// What the search of an encrypted room finds for "sync": the loaded messages of
/// [`conversation`] whose words hold it in any case, newest first, as the adapter's local
/// search reads the event cache.
pub fn local_search_hits() -> Vec<gacast_core::SearchHit> {
    let mut hits: Vec<gacast_core::SearchHit> = conversation()
        .into_iter()
        .filter_map(|i| {
            let body = i.body.text()?.to_owned();
            if !body.to_lowercase().contains("sync") {
                return None;
            }
            Some(gacast_core::SearchHit {
                event_id: i.event_id.clone()?,
                sender: i.sender.clone(),
                sender_name: i.sender_name.clone(),
                timestamp_ms: i.timestamp_ms,
                body,
                thread_root: None,
            })
        })
        .collect();
    hits.reverse();
    hits
}

/// The hit of [`search_hits`] the timeline has not loaded.
pub fn search_hit_older() -> gacast_core::SearchHit {
    gacast_core::SearchHit {
        event_id: gacast_core::EventId::new("$fixture-dave-older-sync").expect("fixture event id"),
        sender: user_id("dave"),
        sender_name: Some("Dave".to_owned()),
        timestamp_ms: 1_779_926_400_000 - 3 * 86_400_000 + (14 * 60 + 10) * 60_000,
        body: "Sync stalls on Conduit when the room list is long. Restarting the client \
               helps, and so does a smaller timeline limit on the sliding sync request."
            .to_owned(),
        thread_root: None,
    }
}
