//! What a call brings besides its window: the ring and the OS notification when someone else
//! starts a call, and the short sounds when people come and go in the call the user is in.
//!
//! The Matrix adapter reports a call that just began in a joined room as
//! [`crate::Event::CallStarted`], once per call and never for calls that ran before it started
//! watching. The app asks [`call_alert_for`] on the UI thread before core applies the event, as
//! it does for messages with [`crate::notification_for`]. Core then remembers the room, so a
//! second report of the same call rings no more. For the call the user is in, the app hands
//! [`call_sound`] the call before and after a change and plays what it returns. Both are pure.

use crate::{
    ActiveCall, AppState, CallMember, CallPhase, Message, NotificationMode, RoomId, Selection,
};

/// The sounds of calls. Each is short; none repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallSound {
    /// Someone else started a call in one of the user's rooms.
    Ring,
    /// Someone joined the call the user is in.
    Join,
    /// Someone left the call the user is in, or the user left it.
    Leave,
}

/// What a call that someone else started brings: the ring always, and an OS notification
/// unless `title` is `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallAlert {
    /// The room a click opens.
    pub room: RoomId,
    /// The OS notification's text. `None` when only the ring plays: "Show notifications" is
    /// off, or the room is open in a focused window.
    pub title: Option<Message>,
}

/// The alert for the call `caller` started in `room`, or `None` when it brings nothing:
/// "Call notifications" is off, the caller is the user or someone ignored, the user is in that
/// call already (on any device), the room is muted or not joined, or this call rang before.
#[must_use]
pub fn call_alert_for(
    s: &AppState,
    room: &RoomId,
    caller: &CallMember,
    window_focused: bool,
) -> Option<CallAlert> {
    let me = s.active_account.as_ref()?.as_str();
    if !s.notifications.calls || caller.user.as_str() == me || s.call_alerts.contains(room) {
        return None;
    }
    if s.ignored_users.contains(&caller.user) {
        return None;
    }
    let summary = s
        .rooms
        .iter()
        .find(|r| r.id == *room && r.membership == crate::Membership::Joined)?;
    let joined = matches!(
        &s.active_call,
        Some(c) if c.room == *room && !matches!(c.state, CallPhase::Failed(..))
    );
    let on_other_device = s
        .calls
        .iter()
        .any(|c| c.room == *room && c.members.iter().any(|m| m.user.as_str() == me));
    if joined || on_other_device {
        return None;
    }
    let mode = crate::push_rules::room_mode(s, room).unwrap_or_else(|| {
        let rules = s.push_rules.clone().unwrap_or_default();
        if summary.is_dm {
            rules.dm_default
        } else {
            rules.group_default
        }
    });
    if mode == NotificationMode::Mute {
        return None;
    }
    let open = matches!(&s.selection, Selection::Room(r) if r == room);
    let title = if !s.notifications.enabled || (open && window_focused) {
        None
    } else if s.lock.locked {
        // The lock screen hides who calls and where: the OS shows notifications over it.
        Some(Message::new("notify.call_locked"))
    } else {
        let caller = caller
            .display_name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| caller.user.as_str().to_owned());
        Some(if !summary.is_dm && !summary.name.is_empty() {
            Message::new("notify.call_room")
                .with("caller", caller)
                .with("room", summary.name.clone())
        } else {
            Message::new("notify.call").with("caller", caller)
        })
    };
    Some(CallAlert {
        room: room.clone(),
        title,
    })
}

/// Whether the user is in `call` as far as sounds go: it connected and has not failed.
fn live(call: &ActiveCall) -> bool {
    matches!(call.state, CallPhase::Connected | CallPhase::Reconnecting)
}

/// The sound a change of the user's call is due, from the call `before` to the call `after`:
///
/// - [`CallSound::Leave`] when the user left a call that was live, or it was lost.
/// - [`CallSound::Leave`] or [`CallSound::Join`] when a device left or joined the live call,
///   unless the call sound is off. The first list of people, on joining, is no news.
///
/// A leave wins when both happened at once.
#[must_use]
pub fn call_sound(before: Option<&ActiveCall>, after: Option<&ActiveCall>) -> Option<CallSound> {
    let before = before.filter(|b| live(b))?;
    let after = match after {
        Some(a) if a.room == before.room && !matches!(a.state, CallPhase::Failed(..)) => a,
        // Gone, failed or replaced by a call elsewhere: the user left this one.
        _ => return Some(CallSound::Leave),
    };
    if after.deafened || before.participants.is_empty() {
        return None;
    }
    let key = |p: &crate::CallParticipant| (p.user.clone(), p.device.clone());
    let had: std::collections::BTreeSet<_> = before.participants.iter().map(key).collect();
    let has: std::collections::BTreeSet<_> = after.participants.iter().map(key).collect();
    if had.difference(&has).next().is_some() {
        Some(CallSound::Leave)
    } else if has.difference(&had).next().is_some() {
        Some(CallSound::Join)
    } else {
        None
    }
}
