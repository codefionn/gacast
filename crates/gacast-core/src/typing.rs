//! Typing notifications: when the composer sends `typing=true` and when it stops, and the
//! words above the composer that say who else is typing.
//!
//! Core keeps the timing as a pure state machine. The adapter owns the clock and the idle
//! timer, feeds them in as milliseconds, and sends what the throttle returns.

use crate::id::{RoomId, UserId};
use crate::message::Message;

/// The timeout sent with `typing=true`, in milliseconds.
pub const TYPING_TIMEOUT_MS: u64 = 30_000;

/// How long after the last `typing=true` a keystroke sends it again, so the server's
/// timeout never runs out while the user types.
pub const TYPING_RENEW_MS: u64 = 20_000;

/// Without a keystroke for this long, typing stops.
pub const TYPING_IDLE_MS: u64 = 5_000;

/// One typing notice to send: the room and whether the user is typing in it.
pub type TypingSend = (RoomId, bool);

/// Decides when typing notices go out for the one composer of the open room.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TypingThrottle {
    /// The room the last `typing=true` went to, and when.
    sent: Option<(RoomId, u64)>,
    /// When the last keystroke came.
    last_input: u64,
}

impl TypingThrottle {
    /// A keystroke in the composer of `room` at `now`; `empty` when it left the composer empty.
    /// Returns the notices to send, in order.
    pub fn input(&mut self, room: &RoomId, empty: bool, now: u64) -> Vec<TypingSend> {
        let mut out = Vec::new();
        if let Some((old, at)) = self.sent.take() {
            if &old != room || empty {
                out.push((old, false));
            } else {
                self.sent = Some((old, at));
            }
        }
        if empty {
            return out;
        }
        self.last_input = now;
        match &self.sent {
            Some((_, at)) if now.saturating_sub(*at) < TYPING_RENEW_MS => {}
            _ => {
                self.sent = Some((room.clone(), now));
                out.push((room.clone(), true));
            }
        }
        out
    }

    /// The idle timer fired at `now`: typing stops when no keystroke came for
    /// [`TYPING_IDLE_MS`].
    pub fn tick(&mut self, now: u64) -> Option<TypingSend> {
        if self.sent.is_some() && now.saturating_sub(self.last_input) >= TYPING_IDLE_MS {
            return self.stop();
        }
        None
    }

    /// Typing stops now: a send, a room switch or the setting turned off.
    pub fn stop(&mut self) -> Option<TypingSend> {
        self.sent.take().map(|(room, _)| (room, false))
    }

    /// Whether a `typing=true` is standing.
    #[must_use]
    pub fn typing(&self) -> bool {
        self.sent.is_some()
    }
}

/// Another member typing in a room: the id and the name to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Typer {
    pub user: UserId,
    pub name: String,
}

/// The line above the composer for `typers`, leaving out `me`: `composer.typing_one`,
/// `composer.typing_two`, or `composer.typing_more` with the first two names and the count of
/// the rest. `None` when nobody else types.
#[must_use]
pub fn typing_message(typers: &[Typer], me: Option<&UserId>) -> Option<Message> {
    let others: Vec<&Typer> = typers.iter().filter(|t| Some(&t.user) != me).collect();
    match others.as_slice() {
        [] => None,
        [one] => Some(Message::new("composer.typing_one").with("name", one.name.clone())),
        [a, b] => Some(
            Message::new("composer.typing_two")
                .with("first", a.name.clone())
                .with("second", b.name.clone()),
        ),
        [a, b, rest @ ..] => Some(
            Message::new("composer.typing_more")
                .with("first", a.name.clone())
                .with("second", b.name.clone())
                .with("count", rest.len()),
        ),
    }
}

/// The typing line of the open room, for the user of the active account.
#[must_use]
pub fn open_room_typing(state: &crate::state::AppState) -> Option<Message> {
    let (room, _) = state.timeline.as_ref()?;
    let me = state.active_account.clone().map(UserId::from);
    typing_message(state.typing.get(room)?, me.as_ref())
}
