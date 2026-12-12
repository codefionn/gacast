//! The keyboard's way through the everyday steps, so they need no pointer: the room before or
//! after the open one, the next room with something new, the own message to change, the
//! search of the room and the call's microphone. Each step is what a click does, nothing more.

use gacast_core::{Command, NotificationMode, RoomId, RoomSummary};

use super::{Ui, in_no_space, visible_rooms};

/// Whether `room` has something the user has not read and does not want silenced.
pub(super) fn has_news(s: &gacast_core::AppState, room: &RoomSummary) -> bool {
    !room.is_invited()
        && (room.unread > 0 || room.marked_unread)
        && gacast_core::room_mode(s, &room.id) != Some(NotificationMode::Mute)
}

/// The room after (`forward`) or before `at` in `rows`, going round at the ends. With no
/// `at`, the first row going forward and the last going back. `fits` says which rows count.
fn step_in(
    rows: &[RoomSummary],
    at: Option<usize>,
    forward: bool,
    fits: impl Fn(&RoomSummary) -> bool,
) -> Option<RoomId> {
    let len = rows.len();
    if len == 0 {
        return None;
    }
    // Every other row once, in the direction of the step, ending on the open one's own place
    // only when it is not in the list.
    let start = match (at, forward) {
        (Some(i), true) => i + 1,
        (Some(i), false) => i + len - 1,
        (None, true) => 0,
        (None, false) => len - 1,
    };
    let count = if at.is_some() { len - 1 } else { len };
    (0..count)
        .map(|n| {
            if forward {
                (start + n) % len
            } else {
                (start + len - n % len) % len
            }
        })
        .map(|i| &rows[i])
        .find(|room| fits(room))
        .map(|room| room.id.clone())
}

impl Ui {
    /// Opens the room after (`forward`) or before the open one in the room list, as the list
    /// shows it under its filter (Alt+Down and Alt+Up). With `news_only` only a room with
    /// something new counts (Alt+Shift+Down and Alt+Shift+Up); when the list has none, the
    /// next one of the account's other lists opens, with its list. Returns whether a room
    /// opened.
    pub fn step_room(&self, forward: bool, news_only: bool) -> bool {
        if self.locked() || !self.signed_in() {
            return false;
        }
        let open = self.open_room();
        let rows = self.filtered_rooms(self.with_state(visible_rooms));
        let at = open
            .as_ref()
            .and_then(|open| rows.iter().position(|r| r.id == *open));
        let next = self.with_state(|s| {
            let here = step_in(&rows, at, forward, |r| !news_only || has_news(s, r));
            if here.is_some() || !news_only {
                return here;
            }
            // Nothing new in this list: the other lists of the account, in core's order.
            let all: Vec<RoomSummary> = s
                .rooms
                .iter()
                .filter(|r| !r.is_invited())
                .cloned()
                .collect();
            let at = open
                .as_ref()
                .and_then(|open| all.iter().position(|r| r.id == *open));
            step_in(&all, at, forward, |r| has_news(s, r))
        });
        let Some(room) = next else {
            return false;
        };
        self.go_to_room(&room);
        true
    }

    /// Opens `room` with the list it belongs to: the direct messages for a direct message,
    /// the homeserver's list for a room in no joined space, else the list of the first joined
    /// space it is in. A room the open list shows opens in it, as a click on its row does.
    /// One step back leads to where the user was, not to the list on the way.
    pub fn go_to_room(&self, room: &RoomId) {
        let list = self.with_state(|s| {
            if visible_rooms(s).iter().any(|r| r.id == *room) {
                return None;
            }
            let summary = s.rooms.iter().find(|r| r.id == *room)?;
            Some(if summary.is_dm {
                Command::SelectDms
            } else if in_no_space(s, summary) {
                Command::SelectHomeserver
            } else {
                summary
                    .parent_spaces
                    .iter()
                    .find(|p| s.spaces.iter().any(|space| space.id == **p))
                    .map_or(Command::SelectHomeserver, |p| {
                        Command::SelectSpace(p.clone())
                    })
            })
        });
        if let Some(list) = list {
            self.while_navigating(|| self.dispatch(list));
        }
        self.dispatch(Command::SelectRoom(room.clone()));
    }

    /// The DMs entry of the rail: the direct message open last, with the list of direct
    /// messages beside it. Before one was opened, or once it is gone, the list alone. One
    /// step back leads to where the user was, not to the list on the way.
    pub fn open_dms(&self) {
        let last = self.with_state(|s| {
            s.last_dm.clone().filter(|id| {
                s.rooms.iter().any(|r| {
                    r.id == *id && r.is_dm && r.membership == gacast_core::Membership::Joined
                })
            })
        });
        match last {
            Some(room) => {
                self.while_navigating(|| self.dispatch(Command::SelectDms));
                self.dispatch(Command::SelectRoom(room));
            }
            None => self.dispatch(Command::SelectDms),
        }
    }

    /// Up in an empty composer: the composer takes the newest own message the user may
    /// change, as Edit on that message does. Returns false, leaving the key to the field,
    /// when the composer holds text, already changes a message, or there is none to change.
    pub(crate) fn edit_last_own(&self) -> bool {
        if !self.inner.forms.borrow().composer.trim().is_empty() || self.composing_edit().is_some()
        {
            return false;
        }
        let last = self.with_state(|s| {
            s.timeline.as_ref().and_then(|(_, items)| {
                items
                    .iter()
                    .rev()
                    .find(|i| i.own && i.can_edit)
                    .map(|i| i.id.clone())
            })
        });
        let Some(id) = last else {
            return false;
        };
        self.begin_edit(&id);
        if let Some((key, _)) = self.message(&id) {
            self.inner.timeline.controller().scroll_to_key(&key);
        }
        true
    }

    /// Ctrl+F: opens the search of the open room. An open search stays open, so the chord
    /// never hides what it was pressed for. Returns false when no room is open.
    pub(crate) fn open_room_search(&self) -> bool {
        if self.locked() || self.open_room().is_none() {
            return false;
        }
        let open = self.with_state(|s| s.side_panel == Some(gacast_core::SidePanel::Search));
        if !open {
            self.toggle_room_search();
        }
        true
    }

    /// Ctrl+Shift+M: turns the microphone of the running call off, or on again, from
    /// anywhere in the app. Returns false when there is no call.
    pub(crate) fn toggle_call_mute(&self) -> bool {
        let muted = self.with_state(|s| s.active_call.as_ref().map(|c| c.muted));
        let Some(muted) = muted else {
            return false;
        };
        self.dispatch(Command::SetMuted(!muted));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(id: &str) -> RoomSummary {
        crate::fixtures::room(id, id, false, 0, &[])
    }

    /// The local part of the room a step leads to.
    fn ids(
        rows: &[RoomSummary],
        at: Option<usize>,
        forward: bool,
        only: &[&str],
    ) -> Option<String> {
        step_in(rows, at, forward, |r| {
            only.is_empty() || only.iter().any(|o| r.id == crate::fixtures::room_id(o))
        })
        .map(|r| {
            r.as_str()
                .trim_start_matches('!')
                .split(':')
                .next()
                .unwrap_or_default()
                .to_owned()
        })
    }

    #[test]
    fn steps_go_round_the_ends() {
        let rows = [room("a"), room("b"), room("c")];
        assert_eq!(ids(&rows, Some(0), true, &[]).as_deref(), Some("b"));
        assert_eq!(ids(&rows, Some(2), true, &[]).as_deref(), Some("a"));
        assert_eq!(ids(&rows, Some(0), false, &[]).as_deref(), Some("c"));
        assert_eq!(ids(&rows, None, true, &[]).as_deref(), Some("a"));
        assert_eq!(ids(&rows, None, false, &[]).as_deref(), Some("c"));
    }

    #[test]
    fn a_step_skips_rows_that_do_not_count_and_never_lands_on_the_open_one() {
        let rows = [room("a"), room("b"), room("c"), room("d")];
        assert_eq!(ids(&rows, Some(0), true, &["c"]).as_deref(), Some("c"));
        assert_eq!(ids(&rows, Some(0), false, &["b"]).as_deref(), Some("b"));
        assert_eq!(ids(&rows, Some(1), true, &["b"]), None);
        assert_eq!(ids(&[room("a")], Some(0), true, &[]), None);
    }
}
