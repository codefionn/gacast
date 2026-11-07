//! Presence: whether people are online, away or offline, when they were last active, the
//! user's own choice, and when the app goes away by itself.
//!
//! Core keeps the auto-away timing as a pure state machine. The app owns the clock and the
//! lock state and feeds them in as milliseconds. The adapter sends what the machine returns.

use crate::id::UserId;
use crate::message::Message;

/// Without input for this long, the app goes away by itself.
pub const AWAY_AFTER_MS: u64 = 5 * 60_000;

/// The three presence states of the spec.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PresenceKind {
    #[default]
    Online,
    /// `unavailable` in the spec; "Away" in the UI.
    Unavailable,
    Offline,
}

impl PresenceKind {
    /// The name the app stores the choice under. Matches the spec's wire names.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            PresenceKind::Online => "online",
            PresenceKind::Unavailable => "unavailable",
            PresenceKind::Offline => "offline",
        }
    }

    /// Reads [`Self::as_str`] back. Anything else is `None`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "online" => Some(PresenceKind::Online),
            "unavailable" => Some(PresenceKind::Unavailable),
            "offline" => Some(PresenceKind::Offline),
            _ => None,
        }
    }

    /// The word for the state: `presence.online`, `presence.away` or `presence.offline`.
    #[must_use]
    pub fn message(self) -> Message {
        Message::new(match self {
            PresenceKind::Online => "presence.online",
            PresenceKind::Unavailable => "presence.away",
            PresenceKind::Offline => "presence.offline",
        })
    }
}

/// Another user's presence as the server last reported it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Presence {
    pub kind: PresenceKind,
    /// When the user was last active, in milliseconds since the Unix epoch. The adapter turns
    /// the spec's `last_active_ago` into this when the event arrives.
    pub last_active: Option<u64>,
    /// The server says the user is active right now.
    pub currently_active: bool,
}

impl Presence {
    /// Whether `other` draws the same dot and words: the same state and activity, and a
    /// last-active time in the same minute.
    #[must_use]
    pub fn shows_same(&self, other: &Presence) -> bool {
        self.kind == other.kind
            && self.currently_active == other.currently_active
            && self.last_active.map(|t| t / 60_000) == other.last_active.map(|t| t / 60_000)
    }
}

/// "Active now", "Active 5 minutes ago", "Active 3 hours ago" or "Active 2 days ago" for a
/// user last active at `last_active`, seen at `now`.
#[must_use]
pub fn last_active_message(last_active: u64, now: u64) -> Message {
    let minutes = now.saturating_sub(last_active) / 60_000;
    match minutes {
        0 => Message::new("presence.active_now"),
        m if m < 60 => Message::new("presence.active_minutes").with("count", m),
        m if m < 60 * 24 => Message::new("presence.active_hours").with("count", m / 60),
        m => Message::new("presence.active_days").with("count", m / (60 * 24)),
    }
}

/// The state and, when known, the last-active words for `presence`: what the tooltip and
/// the accessible name say, as two messages.
#[must_use]
pub fn presence_messages(presence: &Presence, now: u64) -> (Message, Option<Message>) {
    let last = if presence.currently_active {
        Some(Message::new("presence.active_now"))
    } else {
        presence.last_active.map(|t| last_active_message(t, now))
    };
    (presence.kind.message(), last)
}

/// The dot to draw for `user`, or `None`: none while the server has shown no sign that it
/// tracks presence, and none for a user it never reported.
#[must_use]
pub fn presence_of<'a>(state: &'a crate::state::AppState, user: &UserId) -> Option<&'a Presence> {
    if !state.presence_supported {
        return None;
    }
    state.presence.get(user)
}

/// Decides when the app goes away by itself: when the app locks, or after
/// [`AWAY_AFTER_MS`] without input, but never during a call. Input while unlocked brings it
/// back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutoAway {
    /// When the last input came.
    last_input: u64,
    /// The app went away by itself.
    away: bool,
    /// The idle time after which it goes away.
    limit: u64,
}

impl AutoAway {
    /// Starts at `now`, as if input had just come.
    #[must_use]
    pub fn new(now: u64) -> Self {
        Self::with_limit(now, AWAY_AFTER_MS)
    }

    /// Like [`Self::new`], going away after `limit` milliseconds without input.
    #[must_use]
    pub fn with_limit(now: u64, limit: u64) -> Self {
        Self {
            last_input: now,
            away: false,
            limit,
        }
    }

    /// The window saw input at `now`.
    pub fn input(&mut self, now: u64) {
        self.last_input = self.last_input.max(now);
    }

    /// Checks at `now` with the app `locked` or not, and `in_call` or not. Returns
    /// `Some(true)` when the app goes away, `Some(false)` when it comes back, and `None` when
    /// nothing changes. A call counts as input: the user is there, and the idle time starts
    /// when the call ends.
    pub fn tick(&mut self, now: u64, locked: bool, in_call: bool) -> Option<bool> {
        if in_call {
            self.input(now);
        }
        let locked = locked && !in_call;
        let idle = now.saturating_sub(self.last_input) >= self.limit;
        let away = locked || idle;
        if away == self.away {
            return None;
        }
        self.away = away;
        Some(away)
    }

    /// Whether the app is away by itself.
    #[must_use]
    pub fn away(&self) -> bool {
        self.away
    }
}

/// What the server should show for the user: the choice, except that a user who chose
/// online shows as away while the app is away by itself.
#[must_use]
pub fn effective_presence(choice: PresenceKind, auto_away: bool) -> PresenceKind {
    match (choice, auto_away) {
        (PresenceKind::Online, true) => PresenceKind::Unavailable,
        (c, _) => c,
    }
}

/// The most users whose presence the adapter asks for at a time under sliding sync.
pub const WATCH_MAX: usize = 20;

/// The users whose dots the user can see, for the adapter to ask about under sliding sync,
/// which carries no presence: the user of an open person panel, the members of the open room
/// while its member panel or a person panel is open, then the peers of the joined direct
/// messages. Without the user, without repeats, at most [`WATCH_MAX`].
#[must_use]
pub fn watched(state: &crate::state::AppState) -> Vec<UserId> {
    use crate::state::SidePanel;
    let me = state.active_account.as_ref().map(|a| a.as_str());
    let (panel_user, panel_open) = match &state.side_panel {
        Some(SidePanel::User(user)) => (Some(user), true),
        Some(SidePanel::Members) => (None, true),
        _ => (None, false),
    };
    let open = state.timeline.as_ref().map(|(room, _)| room);
    let members = state
        .members
        .iter()
        .filter(|(room, _)| panel_open && Some(room) == open)
        .flat_map(|(_, list)| list.iter().map(|m| &m.user));
    let peers = state
        .rooms
        .iter()
        .filter(|r| r.is_dm && r.membership == crate::Membership::Joined)
        .filter_map(|r| r.dm_peer.as_ref());
    let mut out: Vec<UserId> = Vec::new();
    for user in panel_user.into_iter().chain(members).chain(peers) {
        if out.len() >= WATCH_MAX {
            break;
        }
        if Some(user.as_str()) != me && !out.contains(user) {
            out.push(user.clone());
        }
    }
    out
}
