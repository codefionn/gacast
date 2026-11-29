//! Go to: Ctrl+K (Cmd+K) opens a field that finds any room or direct message of the account,
//! whichever list it is in, and Enter opens the one picked with its list. Up and Down move the
//! pick. The rooms with something new come first while nothing is typed.

use gacast_core::RoomId;
use schnellui::UiKey;

use super::shortcuts::has_news;
use super::{Ui, in_no_space};

/// The component key of the Go to field, which takes the keyboard when the dialog opens.
pub(crate) const SWITCH_FOCUS: &str = "switch-filter";

/// One room the Go to dialog offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SwitchRow {
    pub id: RoomId,
    pub name: String,
    /// The list it is in: "Direct message", the homeserver's host or the space's name.
    pub place: String,
    /// What is new in it, for its count. Zero for a muted room.
    pub unread: u32,
    /// What its mark's color is made from, as the room list makes it.
    pub seed: String,
}

/// What the rows of the Go to dialog are built from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SwitchRowsKey {
    pub rows: Vec<SwitchRow>,
    /// The row Enter opens.
    pub pick: usize,
    /// What the field holds, for the line that says nothing matches.
    pub typed: String,
}

impl Ui {
    /// Ctrl+K: opens the Go to dialog, or closes it when it is open. Returns false while the
    /// app is locked or signed out, so the chord goes on to the focused field.
    pub fn toggle_switcher(&self) -> bool {
        if self.locked() || !self.signed_in() {
            return false;
        }
        let inner = &self.inner;
        if inner.switcher_open.get() {
            self.close_switcher();
            return true;
        }
        inner.switch_filter.borrow_mut().clear();
        inner.switch_pick.set(0);
        inner.room_focus.set(Some(SWITCH_FOCUS));
        inner.switcher_open.set(true);
        true
    }

    /// Closes the Go to dialog without opening anything.
    pub fn close_switcher(&self) {
        self.inner.switcher_open.set(false);
    }

    /// Whether the Go to dialog is open.
    #[must_use]
    pub fn switcher_is_open(&self) -> bool {
        self.inner.switcher_open.get()
    }

    /// What the Go to field holds.
    #[must_use]
    pub fn switch_filter(&self) -> String {
        self.inner.switch_filter.borrow().clone()
    }

    /// The user typed in the Go to field: the rows follow, and the pick goes back to the top.
    pub fn set_switch_filter(&self, text: &str) {
        text.clone_into(&mut self.inner.switch_filter.borrow_mut());
        self.inner.switch_pick.set(0);
    }

    /// Opens `room` from the Go to dialog, with its list, and closes the dialog.
    pub fn switch_to(&self, room: &RoomId) {
        self.close_switcher();
        self.go_to_room(room);
    }

    /// Enter in the Go to field: opens the picked room.
    pub fn switch_open_picked(&self) {
        let key = self.switch_rows_key();
        if let Some(row) = key.rows.get(key.pick) {
            self.switch_to(&row.id.clone());
        }
    }

    /// Up and Down in the Go to field move the pick, round at the ends. Returns false for
    /// every other key, and for every key while the dialog is closed.
    pub(crate) fn switch_key(&self, key: &UiKey<'_>) -> bool {
        if !self.switcher_is_open() {
            return false;
        }
        let forward = match key {
            UiKey::Down { shift: false } => true,
            UiKey::Up { shift: false } => false,
            _ => return false,
        };
        let len = self.switch_rows_key().rows.len();
        if len > 0 {
            let at = self.inner.switch_pick.get().min(len - 1);
            self.inner.switch_pick.set(if forward {
                (at + 1) % len
            } else {
                (at + len - 1) % len
            });
        }
        true
    }

    /// The rooms the Go to field finds, best first, as many as the list shows: while nothing
    /// is typed, the rooms with something new and then the rest, each in core's order; else
    /// the names that start with the words, then those with a word that does, then those that
    /// hold them anywhere, the address too. The open room is not among them.
    pub(crate) fn switch_rows_key(&self) -> SwitchRowsKey {
        let typed = self.switch_filter();
        let needle = typed.trim().to_lowercase();
        let open = self.open_room();
        let shown = crate::theme::switch_rows(self.inner.window.get().1);
        let rows = self.with_state(|s| {
            let host = super::active_account(s)
                .map(|a| crate::format::host(&a.homeserver).to_owned())
                .unwrap_or_default();
            let mut ranked: Vec<(u8, usize, SwitchRow)> = s
                .rooms
                .iter()
                .enumerate()
                .filter(|(_, r)| !r.is_invited() && open.as_ref() != Some(&r.id))
                .filter_map(|(at, r)| {
                    let name = if r.name.trim().is_empty() {
                        r.id.as_str().to_owned()
                    } else {
                        r.name.clone()
                    };
                    let news = has_news(s, r);
                    let rank = if needle.is_empty() {
                        u8::from(!news)
                    } else {
                        let lower = name.to_lowercase();
                        if lower.starts_with(&needle) {
                            0
                        } else if lower
                            .split(|c: char| !c.is_alphanumeric())
                            .any(|word| word.starts_with(&needle))
                        {
                            1
                        } else if lower.contains(&needle)
                            || r.alias
                                .as_ref()
                                .is_some_and(|a| a.to_lowercase().contains(&needle))
                        {
                            2
                        } else {
                            return None;
                        }
                    };
                    let place = if r.is_dm {
                        self.t("switcher.dm")
                    } else if in_no_space(s, r) {
                        host.clone()
                    } else {
                        r.parent_spaces
                            .iter()
                            .find_map(|p| s.spaces.iter().find(|space| space.id == *p))
                            .map_or_else(|| host.clone(), |space| space.name.clone())
                    };
                    let seed = r
                        .dm_peer
                        .as_ref()
                        .map_or_else(|| r.id.as_str().to_owned(), |p| p.as_str().to_owned());
                    Some((
                        rank,
                        at,
                        SwitchRow {
                            id: r.id.clone(),
                            name,
                            place,
                            unread: if news { r.unread } else { 0 },
                            seed,
                        },
                    ))
                })
                .collect();
            ranked.sort_by_key(|(rank, at, _)| (*rank, *at));
            ranked
                .into_iter()
                .take(shown)
                .map(|(_, _, row)| row)
                .collect::<Vec<_>>()
        });
        let pick = self
            .inner
            .switch_pick
            .get()
            .min(rows.len().saturating_sub(1));
        SwitchRowsKey { rows, pick, typed }
    }
}
