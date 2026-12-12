//! The room list's own state: the filter typed above the rows, the line under a room's name
//! that says what was said last, and the search of the Explore page.

use gacast_core::{Command, RoomGroups, RoomId, RoomSummary, TimelineBody};
use schnellui::SubtreeReplacement;

use super::{Ui, set_if};
use crate::format::Recency;
use crate::views;

/// The component key of the filter field, so a cleared field keeps the keyboard.
pub(crate) const ROOM_FILTER_FOCUS: &str = "room-filter";
/// The component key of the search field of Explore.
pub(crate) const EXPLORE_SEARCH_FOCUS: &str = "explore-search";

/// A group of the room list under a caption the user can fold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomGroup {
    /// The rooms for calls.
    Voice,
    /// The rooms for chat, which have a caption only where voice rooms share the list.
    Chats,
}

impl RoomGroup {
    /// The catalog key of the group's caption.
    pub(crate) fn caption(self) -> &'static str {
        match self {
            Self::Voice => "rooms.voice",
            Self::Chats => "rooms.text",
        }
    }

    pub(crate) fn folded(self, groups: RoomGroups) -> bool {
        match self {
            Self::Voice => groups.voice_folded,
            Self::Chats => groups.chats_folded,
        }
    }

    /// `groups` with this group folded or open.
    pub(crate) fn with_folded(self, mut groups: RoomGroups, folded: bool) -> RoomGroups {
        match self {
            Self::Voice => groups.voice_folded = folded,
            Self::Chats => groups.chats_folded = folded,
        }
        groups
    }
}

/// The group whose caption stands over `room` in `rows`, the rows of the list: the voice
/// rooms' caption over the first of them, and the caption of the rooms for chat over the
/// first of those where voice rooms are in the list too. Invites belong to neither group.
pub(crate) fn group_head(rows: &[RoomSummary], room: &RoomId) -> Option<RoomGroup> {
    let first = |call: bool| rows.iter().find(|r| !r.is_invited() && r.is_call == call);
    let voice = first(true);
    if voice.is_some_and(|r| r.id == *room) {
        Some(RoomGroup::Voice)
    } else if voice.is_some() && first(false).is_some_and(|r| r.id == *room) {
        Some(RoomGroup::Chats)
    } else {
        None
    }
}

/// `rows` with the folded groups closed. A folded group keeps its first room, whose row then
/// shows only the group's caption, so the caption stays to open it again. The rooms for chat
/// fold only where they have a caption: with voice rooms in the list.
pub(crate) fn fold(rows: Vec<RoomSummary>, groups: RoomGroups) -> Vec<RoomSummary> {
    let voice = rows.iter().any(|r| !r.is_invited() && r.is_call);
    let (mut voice_seen, mut chats_seen) = (false, false);
    let mut out = Vec::with_capacity(rows.len());
    for room in rows {
        if !room.is_invited() {
            let (folded, seen) = if room.is_call {
                (groups.voice_folded, &mut voice_seen)
            } else {
                (groups.chats_folded && voice, &mut chats_seen)
            };
            let hidden = folded && *seen;
            *seen = true;
            if hidden {
                continue;
            }
        }
        out.push(room);
    }
    out
}

impl Ui {
    /// `visible` with the folded groups closed. While a filter narrows the list every group
    /// is open, so a room the filter found is never folded away.
    pub(super) fn folded_rooms(&self, visible: Vec<RoomSummary>) -> Vec<RoomSummary> {
        if !self.inner.room_filter.borrow().trim().is_empty() {
            return visible;
        }
        fold(visible, self.with_state(|s| s.room_groups))
    }

    /// Whether `group` shows folded: the user folded it and no filter opens it.
    pub(crate) fn group_folded(&self, group: RoomGroup) -> bool {
        self.inner.room_filter.borrow().trim().is_empty()
            && group.folded(self.with_state(|s| s.room_groups))
    }

    /// Folds or opens `group` of the room list. The choice is saved for the account.
    pub fn fold_room_group(&self, group: RoomGroup, folded: bool) {
        let groups = group.with_folded(self.with_state(|s| s.room_groups), folded);
        self.set_room_groups(groups);
    }

    /// Sets the order and the folds of the room list's groups. The choice is saved for the
    /// account.
    pub fn set_room_groups(&self, groups: RoomGroups) {
        self.dispatch(Command::SetRoomGroups(groups));
        self.refresh_room_rows();
    }

    /// Builds every row of the room list again: a caption stands over the first room of its
    /// group, which may be another row now.
    pub(crate) fn refresh_room_rows(&self) {
        for room in self.inner.rooms.keys() {
            self.inner.rooms.refresh(&room);
        }
    }

    /// What the filter field of the room list holds.
    #[must_use]
    pub fn room_filter(&self) -> String {
        self.inner.room_filter.borrow().clone()
    }

    /// Narrows the room list to the rooms whose name contains `text`, whatever the case. The
    /// rows follow at once: core is not asked.
    pub fn set_room_filter(&self, text: &str) {
        if *self.inner.room_filter.borrow() == text {
            return;
        }
        text.clone_into(&mut self.inner.room_filter.borrow_mut());
        self.reconcile_lists();
    }

    /// Empties the filter and its field. Returns whether there was a filter.
    pub fn clear_room_filter(&self) -> bool {
        if self.inner.room_filter.borrow().is_empty() {
            return false;
        }
        self.inner.room_filter.borrow_mut().clear();
        let serial = &self.inner.room_filter_serial;
        serial.set(serial.get() + 1);
        self.reconcile_lists();
        true
    }

    /// Enter in the filter opens the first room it leaves, the one at the top of the list, so
    /// a few letters and Enter switch rooms without the pointer.
    pub fn open_first_filtered(&self) {
        if self.inner.room_filter.borrow().trim().is_empty() {
            return;
        }
        let visible = self.with_state(super::visible_rooms);
        if let Some(room) = self.filtered_rooms(visible).into_iter().next() {
            self.dispatch(Command::SelectRoom(room.id));
        }
    }

    /// `visible` narrowed by the filter. A list other than the one the filter was typed in
    /// starts with no filter.
    pub(super) fn filtered_rooms(&self, visible: Vec<RoomSummary>) -> Vec<RoomSummary> {
        let key = self.list_key();
        if self.inner.room_filter_list.borrow().as_ref() != Some(&key) {
            *self.inner.room_filter_list.borrow_mut() = Some(key);
            self.inner.room_filter.borrow_mut().clear();
        }
        let needle = self.inner.room_filter.borrow().trim().to_lowercase();
        set_if(self.inner.sig.rooms_filtered, !needle.is_empty());
        if needle.is_empty() {
            return visible;
        }
        visible
            .into_iter()
            .filter(|room| {
                let name = if room.name.trim().is_empty() {
                    room.id.as_str()
                } else {
                    room.name.as_str()
                };
                name.to_lowercase().contains(&needle)
            })
            .collect()
    }

    /// The list has no row and no filter narrows it: there is nothing to filter, so the field
    /// is not shown. An empty list under a field read as a search that found nothing.
    #[must_use]
    pub(crate) fn room_filter_hidden(&self) -> bool {
        self.inner.sig.rooms_shown.get() == 0 && self.inner.room_filter.borrow().trim().is_empty()
    }

    /// The key of the filter field's region: the serial of its last clear, and whether it is
    /// hidden, so it is built again when the list empties or gets its first row.
    #[must_use]
    pub(crate) fn room_filter_key(&self) -> u64 {
        self.inner.room_filter_serial.get() * 2 + u64::from(self.room_filter_hidden())
    }

    /// The filter field and its clear button, when one of them has to be built again.
    pub(super) fn filter_updates(&self, out: &mut Vec<SubtreeReplacement>) {
        let regions = &self.inner.regions;
        let serial = self.room_filter_key();
        if let Some(reference) = regions.filter_field.update(&serial) {
            // The emptied field keeps the keyboard, so the user can type the next filter.
            out.push(
                SubtreeReplacement::new(
                    reference,
                    views::room_filter_field(self),
                    "gacast room filter",
                )
                .with_focus_after(self.kept_ref(ROOM_FILTER_FOCUS)),
            );
        }
        let filled = !self.inner.room_filter.borrow().is_empty();
        if let Some(reference) = regions.filter_clear.update(&filled) {
            // The clear button goes with the text it cleared. The keyboard it had goes to
            // the field, not to the list around it.
            out.push(
                SubtreeReplacement::new(
                    reference,
                    views::room_filter_clear(self, filled),
                    "gacast room filter clear",
                )
                .with_focus_after(self.kept_ref(ROOM_FILTER_FOCUS)),
            );
        }
    }

    /// When a room's last message came, as short as the list needs it: the time today, the
    /// weekday within a week, else the day and the month. Days go by the window's time zone,
    /// like every time the app shows.
    #[must_use]
    pub fn preview_time(&self, timestamp_ms: u64) -> String {
        let now = self.wall_ms((self.inner.clock.borrow())());
        let wall = self.wall_ms(timestamp_ms);
        match crate::format::recency(wall, now) {
            Recency::Today => self.clock(timestamp_ms),
            Recency::ThisWeek => self.t(&format!(
                "date.weekday_short.{}",
                crate::format::weekday(wall)
            )),
            Recency::Older => {
                let (_, month, day) = crate::format::day_parts(wall);
                let month = self.t(&format!("date.month_short.{month}"));
                self.f("rooms.preview.date", &[("day", &day), ("month", &month)])
            }
        }
    }

    /// The line under a room's name: who said what last. `None` for a room with no message
    /// read yet.
    #[must_use]
    pub fn preview_line(&self, room: &RoomSummary) -> Option<String> {
        let preview = room.preview.as_deref()?;
        // A change to the room names who did it already.
        if let TimelineBody::Notice(words) = &preview.body {
            return Some(self.m(words));
        }
        let name = || {
            preview
                .sender_name
                .clone()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| preview.sender.as_str().to_owned())
        };
        // An emote names who acts already: "* Alice waves".
        if let TimelineBody::Rich(rich) = &preview.body
            && rich.kind == gacast_core::TextKind::Emote
        {
            let said = rich.plain.split_whitespace().collect::<Vec<_>>().join(" ");
            return Some(self.emote_line(&name(), &said));
        }
        let said = match &preview.body {
            // One line, however many the message has.
            TimelineBody::Text(text) => text.split_whitespace().collect::<Vec<_>>().join(" "),
            TimelineBody::Rich(rich) => rich.plain.split_whitespace().collect::<Vec<_>>().join(" "),
            TimelineBody::Encrypted => self.t("rooms.preview.encrypted"),
            TimelineBody::File(file) => self.f("rooms.preview.file", &[("name", &file.name)]),
            TimelineBody::Image(_) => self.t("rooms.preview.image"),
            TimelineBody::Sticker(file) => self.f("rooms.preview.sticker", &[("name", &file.name)]),
            TimelineBody::Location(location) => crate::views::location_words(self, location),
            TimelineBody::Audio(audio) => self.audio_preview(audio),
            TimelineBody::Video(video) => {
                self.f("rooms.preview.video", &[("name", &video.file.name)])
            }
            TimelineBody::Other(kind) if kind.id() == "timeline.kind.deleted" => {
                self.t("rooms.preview.deleted")
            }
            TimelineBody::Poll(poll) => self.f("poll.line", &[("question", &poll.question)]),
            TimelineBody::Notice(kind) | TimelineBody::Other(kind) => self.m(kind),
        };
        let sender = if preview.own {
            Some(self.t("rooms.preview.you"))
        } else if room.is_dm {
            // The row already names the only other person.
            None
        } else {
            Some(name())
        };
        Some(match sender {
            Some(sender) => self.f(
                "rooms.preview.line",
                &[("sender", &sender), ("text", &said)],
            ),
            None => said,
        })
    }

    /// Sends the search typed in Explore to the directory.
    pub fn search_explore(&self) {
        let (term, server) = {
            let forms = self.inner.forms.borrow();
            (
                forms.explore_term.trim().to_owned(),
                forms.explore_server.trim().to_owned(),
            )
        };
        let serial = &self.inner.explore_serial;
        serial.set(serial.get() + 1);
        self.dispatch(Command::SearchExplore {
            term,
            server: (!server.is_empty()).then_some(server),
        });
    }

    /// Drops the search and lists the whole directory of the homeserver again.
    pub fn clear_explore_search(&self) {
        {
            let mut forms = self.inner.forms.borrow_mut();
            forms.explore_term.clear();
            forms.explore_server.clear();
        }
        let serial = &self.inner.explore_serial;
        serial.set(serial.get() + 1);
        self.dispatch(Command::SearchExplore {
            term: String::new(),
            server: None,
        });
    }

    /// Whether the Explore list answers a search and not the whole directory.
    #[must_use]
    pub fn explore_searching(&self) -> bool {
        self.with_state(|s| !s.explore.term.is_empty() || s.explore.server.is_some())
    }

    pub(crate) fn explore_search_key(&self) -> (u64, bool, u32) {
        (
            self.inner.explore_serial.get(),
            self.explore_searching(),
            self.explore_name_width(),
        )
    }

    /// Width of Explore's name field in this window: the page column less the Server field
    /// and Search where all three fit on one line. Where they do not, Server and Search wrap
    /// under it and the field takes the column's whole width, so the row and the list under it
    /// share one right edge.
    pub(crate) fn explore_name_width(&self) -> u32 {
        use crate::theme::{size, space};
        // The row ends where the list's rows do, short of the scrollbar's strip and the air
        // before it (`views::explore::beside_gutter`), in a wide pane as in a narrow one. A
        // wide pane once gave the field the whole column, so Search wrapped under the fields
        // from 1280 up.
        let column = crate::theme::page_column();
        // No window yet: the column's own width. The row ends where the list's rows do, short of the
        // scrollbar strip and the air before it, in a wide pane as in a narrow one: without the air in a wide pane the
        // row was a few pixels too wide and Search fell to a line of its own.
        let column = if self.inner.window.get().0 > 0.0 {
            column.min(self.main_pane_width() - size::GUTTER - 2.0 * space::l())
        } else {
            column
        } - space::s();
        let beside = column - crate::theme::explore_search_rest();
        let width = if beside >= crate::theme::explore_search_least() {
            beside
        } else {
            column
        };
        width.max(space::none()).floor() as u32
    }

    /// The search fields of Explore, when a search or a clear changed them.
    /// The words of Explore's spinner line, or `None` when nothing is on its way.
    pub(crate) fn explore_loading_key(&self) -> Option<String> {
        let sig = self.inner.sig;
        let term = self.with_state(|s| s.explore.term.clone());
        if sig.join_pending.get() {
            Some(self.t("explore.joining"))
        } else if sig.explore_pending.get() && !term.is_empty() {
            Some(self.f("explore.searching", &[("term", &term)]))
        } else if sig.explore_pending.get() || !sig.explore_loaded.get() {
            Some(self.t("explore.loading"))
        } else {
            None
        }
    }

    pub(super) fn explore_updates(&self, out: &mut Vec<SubtreeReplacement>) {
        let loading = self.explore_loading_key();
        if let Some(reference) = self.inner.regions.explore_loading.update(&loading) {
            out.push(SubtreeReplacement::new(
                reference,
                views::explore_loading(&loading),
                "gacast explore loading",
            ));
        }
        let key = self.explore_search_key();
        if let Some(reference) = self.inner.regions.explore_search.update(&key) {
            out.push(
                SubtreeReplacement::new(
                    reference,
                    views::explore_search(self),
                    "gacast explore search",
                )
                .with_focus_after(self.kept_ref(EXPLORE_SEARCH_FOCUS)),
            );
        }
    }
}
