//! Whether a new message becomes an OS notification, and what it says.
//!
//! The Matrix adapter reports every new message of a joined room that the push rules mark as
//! notify as an [`crate::Event::NotifyCandidate`]. Core keeps none of them. The app asks
//! [`notification_for`] on the UI thread, where the state is, and hands the answer to the
//! platform notifier. Pure: the window focus comes in as an argument because only the UI knows
//! it.

use crate::{AppState, EventId, Message, RoomId, Selection, UserId};

/// The switches of the Notifications card. All on by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotifySettings {
    /// "Show notifications".
    pub enabled: bool,
    /// "Show message content": off shows who wrote where, never what.
    pub show_content: bool,
    /// "Call notifications": a call someone else starts rings, and shows an OS notification
    /// while "Show notifications" is on. See [`crate::call_alert_for`].
    pub calls: bool,
}

impl Default for NotifySettings {
    fn default() -> Self {
        Self {
            enabled: true,
            show_content: true,
            calls: true,
        }
    }
}

/// A new message the adapter saw, with what the push rules and the ignore list say about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifyCandidate {
    pub room: RoomId,
    pub event_id: EventId,
    pub sender: UserId,
    /// The sender's display name in the room, when it has one.
    pub sender_name: Option<String>,
    /// The plain text of the message. `None` for a message that has no text to show (an image,
    /// a file) or was not decrypted. Encrypted messages only reach the adapter decrypted.
    pub body: Option<String>,
    /// The push rules give the event the `notify` action.
    pub notify: bool,
    /// The sender is on the account's ignore list.
    pub sender_ignored: bool,
}

/// What the OS notification shows. The UI translates `title`; `body` is the message's own text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    /// The room a click opens.
    pub room: RoomId,
    pub event_id: EventId,
    /// `notify.locked` while the app is locked; otherwise the sender, and in a group room the
    /// room too.
    pub title: Message,
    /// The message text. `None` while locked or with "Show message content" off.
    pub body: Option<String>,
}

/// The notification for `candidate`, or `None` when it shows nothing: the setting is off, the
/// push rules do not say notify, the message is the user's own or from someone ignored, or the
/// room is open in a focused window.
#[must_use]
pub fn notification_for(
    s: &AppState,
    candidate: &NotifyCandidate,
    window_focused: bool,
) -> Option<Notification> {
    let own = s
        .active_account
        .as_ref()
        .is_some_and(|me| me.as_str() == candidate.sender.as_str());
    let open = matches!(&s.selection, Selection::Room(r) if *r == candidate.room);
    if !s.notifications.enabled
        || !candidate.notify
        || own
        || candidate.sender_ignored
        || (open && window_focused)
    {
        return None;
    }
    let base = Notification {
        room: candidate.room.clone(),
        event_id: candidate.event_id.clone(),
        title: Message::new("notify.locked"),
        body: None,
    };
    // The lock screen hides who wrote and what: the OS shows notifications over it.
    if s.lock.locked {
        return Some(base);
    }
    let sender = candidate
        .sender_name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| candidate.sender.as_str().to_owned());
    let room = s.rooms.iter().find(|r| r.id == candidate.room);
    let title = match room {
        Some(r) if !r.is_dm && !r.name.is_empty() => Message::new("notify.title_room")
            .with("sender", sender)
            .with("room", r.name.clone()),
        _ => Message::new("notify.title").with("sender", sender),
    };
    let body = if s.notifications.show_content {
        candidate.body.clone().filter(|b| !b.trim().is_empty())
    } else {
        None
    };
    Some(Notification {
        title,
        body,
        ..base
    })
}
