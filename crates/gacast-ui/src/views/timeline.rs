//! The open room: header, timeline and composer.

use gacast_core::{Command, HistoryPaging, MessageTrust, SendState, TimelineBody, TimelineItem};
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Divider, Flex, HoverWithin, Justify, Pad,
    Panel, Row, Stack, Text, Theme, View, VirtualList, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, themed};
use crate::theme::{GROW, SHRINK, size, space, text};
use crate::ui::{AnyViewRef, HeaderKey, RoomLayout, Ui};

/// Names the tests click and type into.
pub mod names {
    /// The composer's accessible name.
    pub const INPUT: &str = "Message";
    pub const SEND: &str = "Send";
    pub const RETRY: &str = "Retry";
    pub const ENCRYPTED: &str = "Encrypted";
    pub const NOT_ENCRYPTED: &str = "Not encrypted";
    pub const SENDING: &str = "Sending";
    pub const FAILED: &str = "Not sent";
    /// The button that shows why a message was not sent.
    pub const DETAILS: &str = "Details";
    /// The line above the first message the user has not read.
    pub const UNREAD: &str = "New messages";
    /// The line over the first loaded message while older ones are on their way.
    pub const LOADING_OLDER: &str = "Loading older messages…";
    /// The button that asks again for older messages after a page failed.
    pub const OLDER_RETRY: &str = "Load older messages";
    /// The line under the room's name once its first event is loaded.
    pub const START: &str = "This is the beginning of the room.";
}

/// What the middle of the timeline shows while it has no rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmptyKey {
    /// The timeline has rows: nothing stands over them.
    Rows,
    /// The room has no messages.
    Empty,
    /// The room list shows a last message the timeline does not have yet.
    Loading,
}

impl Ui {
    /// What the middle of the open timeline shows.
    pub(crate) fn timeline_empty_key(&self) -> EmptyKey {
        self.with_state(|s| match &s.timeline {
            Some((_, items)) if !items.is_empty() => EmptyKey::Rows,
            Some((room, _)) => {
                // A room whose row has a last message has messages: they are still coming.
                if s.rooms.iter().any(|r| r.id == *room && r.preview.is_some()) {
                    EmptyKey::Loading
                } else {
                    EmptyKey::Empty
                }
            }
            None => EmptyKey::Rows,
        })
    }
}

/// The line and its hint in the middle of an empty list, in the room and in the chat beside
/// a call: at the top left they read as a message. A room with messages that have not come
/// yet says they are loading, not that there are none.
pub(super) fn empty_state(ui: &Ui, t: &Theme, key: EmptyKey) -> AnyView {
    let column = Column::new()
        .fill()
        .gap(space::xs())
        .align(Align::Center)
        .justify(Justify::Center);
    boxed(match key {
        EmptyKey::Rows => column,
        EmptyKey::Loading => column.child(super::common::loading_line(
            t,
            ui.t("timeline.loading_messages"),
        )),
        EmptyKey::Empty => column
            .child({
                // Centred, as the hint under it is.
                let ink = t.text_muted;
                Text::new(ui.t("timeline.empty"))
                    .size(text::body())
                    .wrap(schnellui::widgets::WrapMode::Word)
                    .align(schnellui::widgets::TextAlign::Center)
                    .reactive_attr(Attribute::Color, move || ink)
            })
            .child(
                Text::new(ui.t("timeline.empty_hint"))
                    .size(text::caption())
                    .reactive_attr(Attribute::Color, {
                        let ink = t.text_muted;
                        move || ink
                    }),
            ),
    })
}

/// `under_call`: the user is in this room's call, so its card stands over the messages.
pub(super) fn timeline(ui: &Ui, t: &Theme, layout: RoomLayout, under_call: bool) -> AnyView {
    if !layout.chat() {
        return call_alone(ui, layout);
    }
    let beside = layout == RoomLayout::Beside;
    let row_ui = ui.clone();
    let header_key = ui.header_key();
    let header_ref = ui.inner.regions.header.begin(header_key.clone());
    let panel_key = ui.call_panel_key();
    let panel_ref = ui.inner.regions.call_panel.begin(panel_key.clone());
    let banner_key = ui.room_banner_key();
    let banner_ref = ui.inner.regions.room_banner.begin(banner_key.clone());
    let tombstone_key = ui.tombstone_key();
    let tombstone_ref = ui.inner.regions.tombstone_bar.begin(tombstone_key.clone());
    let tombstone = AnyViewRef::new(tombstone_ref, super::tombstone_bar(ui, &tombstone_key));
    let pins_key = ui.pins_key();
    let pins_ref = ui.inner.regions.pinned_bar.begin(pins_key.clone());
    let pins = AnyViewRef::new(pins_ref, super::pinned_bar(ui, &pins_key));
    let composer_ref = ui.inner.regions.composer.begin(ui.composer_key());
    let head = AnyViewRef::new(header_ref, header(ui, &header_key));
    let call = AnyViewRef::new(panel_ref, super::call_panel(ui, &panel_key));
    let banner = AnyViewRef::new(banner_ref, super::room_banner(ui, &banner_key));
    // The messages take what is left and give it all up first: in a short window under a
    // call card the composer stays whole and the list scrolls in what remains.
    let messages = Flex::new()
        .grow(GROW)
        .shrink(SHRINK)
        .basis(space::none())
        .min_height(space::none())
        .child(
            // The empty-state line sits over the list, not above it:
            // a label above would keep its gap when it has no words.
            Stack::new()
                .fill()
                .child(
                    // The list and its scrollbar take the pane's width, so the wheel turns it
                    // anywhere over the pane. Each row stands in the room's column in the
                    // middle of it, as wide as the bars and the composer.
                    VirtualList::new(ui.inner.timeline.controller(), move |key| {
                        boxed(super::common::centered(
                            size::reading(),
                            message_row(&row_ui, *key, true),
                        ))
                    })
                    .label(ui.t("timeline.list"))
                    // One Tab stop for the whole conversation, entered at the first message in
                    // view; the arrow keys walk the names, links and buttons in the messages.
                    .roving(true)
                    .scrollbar(true)
                    // The bar's strip is always there, so the rows and the actions over them
                    // do not shift when the conversation starts to scroll.
                    .stable_gutter(true)
                    .follow_end(true)
                    // A short conversation sits right above the composer.
                    .align_end(true)
                    // Read receipts go out only while the newest message shows.
                    .on_end_change({
                        let ui = ui.clone();
                        move |at_end| ui.set_timeline_at_end(at_end)
                    })
                    // An edge with more messages beyond it fades into the page, so a row that
                    // scrolls out is not cut through. A list at its start or its end has a
                    // clear edge there.
                    // Under a call card the edge is the card's, a clear line already: there the
                    // fade lay on the first row whole, a date line read as broken at 2.4 to 1.
                    .edge_fade(
                        t.page,
                        if under_call {
                            crate::theme::timeline_fade_under_card()
                        } else {
                            crate::theme::timeline_edge_fade()
                        },
                    ),
                )
                .child({
                    // A container is transparent to the pointer, so the
                    // line covers only its own text, not the list rows.
                    let key = ui.timeline_empty_key();
                    let empty_ref = ui.inner.regions.timeline_empty.begin(key);
                    AnyViewRef::new(empty_ref, empty_state(ui, t, key))
                }),
        );
    let write = AnyViewRef::new(composer_ref, super::composer::composer(ui));
    // The list keeps a strip at its right edge for its scrollbar. What stands above and under
    // the list ends where its rows end, so the rules, the rows and the composer share one
    // right edge and the bar runs in the strip beside them. In a wide pane all of them stand
    // in the room's column in the middle of what the strip leaves.
    let edged = |view: AnyView| -> AnyView {
        boxed(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                right: size::GUTTER,
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(super::common::centered(size::reading(), view)),
        )
    };
    // In theater mode the call has the whole pane, as `stage::theater_box` sizes its tiles
    // for: the room's column would cut the tiles off at its edges. The bar above it goes
    // as wide, so the two keep one edge.
    let theater = matches!(layout, RoomLayout::Theater { .. });
    let full = |view: AnyView| -> AnyView {
        boxed(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                right: size::GUTTER,
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(view),
        )
    };
    // Beside the chat the call has its whole column, as `stage::stage_box` sizes its tiles
    // for: capped at the room's column, its tiles ran past the card in a wide window.
    let call = if theater {
        full(boxed(call))
    } else if beside {
        boxed(call)
    } else {
        edged(boxed(call))
    };
    let (banner, write) = (edged(boxed(banner)), edged(boxed(write)));
    let pins = edged(boxed(pins));
    let tombstone = edged(boxed(tombstone));
    // Who is typing stands in a strip of its own right above the rule, so it never lies on
    // the last message. While nobody types the strip takes no room.
    let typing = AnyViewRef::new(
        ui.inner.regions.typing.begin(ui.typing_key()),
        super::composer::typing_line(ui),
    );
    let rule = move || {
        edged(boxed(
            Column::new()
                .align(Align::Stretch)
                // A little air between the last row and the rule: the ground of a mention
                // or of a message that did not go ended on the rule and read as cut off.
                .child(Column::new().height(space::xs()))
                .child(typing)
                .child(Divider::new()),
        ))
    };
    if beside {
        // A wide window gives the call the middle and the chat a column at the right. The
        // room's bar runs over both, so the chat needs no title of its own. The call has the
        // whole height of its column: its card ends where the composer ends.
        // No gap under the bar: the rule between the call and the chat starts on the bar's
        // own rule. Each column starts with an empty line, so its gap puts the card and the
        // chat as far under the bar as in a narrow window.
        return boxed(
            Column::new()
                .fill()
                .align(Align::Stretch)
                .gap(space::none())
                .child(head)
                .child(
                    Flex::new().grow(GROW).basis(space::none()).child(
                        Row::new()
                            .fill()
                            .gap(space::l())
                            .align(Align::Stretch)
                            // The call gives way, so the chat column keeps its width inside
                            // the pane and its composer ends on the room bar's right edge.
                            .child(
                                Flex::new()
                                    .grow(GROW)
                                    .shrink(SHRINK)
                                    .basis(space::none())
                                    .min_width(space::none())
                                    .child(
                                        Column::new()
                                            .fill()
                                            .align(Align::Stretch)
                                            .gap(space::s())
                                            .child(Column::new().height(space::none()))
                                            .child(
                                                Flex::new()
                                                    .grow(GROW)
                                                    .basis(space::none())
                                                    .child(call),
                                            ),
                                    ),
                            )
                            // A rule from the room's bar down keeps the chat its own column.
                            // It never gives way: the call's tiles fill their column to the
                            // pixel.
                            .child(
                                Flex::new().shrink(space::none()).child(
                                    schnellui::widgets::Panel::new()
                                        .width(size::RULE)
                                        .padding(space::none())
                                        .radius(space::none())
                                        .no_outline()
                                        .surface(t.separator),
                                ),
                            )
                            // As wide as `stage::beside_split` leaves it: the call takes width
                            // from the chat while its tiles grow into the height.
                            .child(
                                Flex::new()
                                    .shrink(space::none())
                                    .basis(ui.inner.beside_chat.get())
                                    .min_width(ui.inner.beside_chat.get())
                                    .child(
                                        Column::new()
                                            .fill()
                                            .align(Align::Stretch)
                                            .gap(space::s())
                                            .child(Column::new().height(space::none()))
                                            .child(above_messages(
                                                vec![banner, tombstone, pins],
                                                messages,
                                            ))
                                            .child(rule())
                                            .child(write),
                                    )
                                    .reactive_attr(schnellui::widgets::Attribute::Basis, {
                                        let chat = ui.inner.beside_chat;
                                        move || chat.get()
                                    })
                                    .reactive_attr(schnellui::widgets::Attribute::MinWidth, {
                                        let chat = ui.inner.beside_chat;
                                        move || chat.get()
                                    }),
                            ),
                    ),
                ),
        );
    }
    boxed(
        Column::new()
            .fill()
            .align(Align::Stretch)
            .gap(space::s())
            // The bar keeps the strip of the scrollbar inside itself, so its column is that
            // much wider and its words start where the messages start.
            .child(if theater {
                boxed(head)
            } else {
                boxed(super::common::centered(
                    size::reading() + size::GUTTER,
                    head,
                ))
            })
            .child(above_messages(
                vec![call, banner, tombstone, pins],
                messages,
            ))
            .child(rule())
            .child(write),
    )
}

/// The messages with the bars that may stand over them: the call, the banners, the
/// tombstone and the pins. A bar that shows brings the gap under it itself
/// ([`gapped`]): a gap of the column would stand there for every bar that shows nothing, and
/// four empty ones put 32 pixels of nothing between the room's bar and the first message.
fn above_messages(bars: Vec<AnyView>, messages: Flex) -> AnyView {
    let mut column = Column::new().fill().align(Align::Stretch);
    for bar in bars {
        column = column.child(bar);
    }
    boxed(
        Flex::new()
            .grow(GROW)
            .shrink(SHRINK)
            .basis(space::none())
            .min_height(space::none())
            .child(column.child(messages)),
    )
}

/// A bar over the messages with the column's gap under it while it `shows`, and nothing at
/// all while it does not. See [`above_messages`].
pub(crate) fn gapped(bar: AnyView, shows: bool) -> AnyView {
    if !shows {
        return bar;
    }
    boxed(
        Pad::insets(EdgeInsets {
            bottom: crate::theme::gap_under_call_card(),
            ..EdgeInsets::default()
        })
        .child(bar),
    )
}

/// The pane of a call without the chat: in theater mode the room's bar and the call under it,
/// and one tile filling the window with no bar at all. The call's card has the call bar's
/// controls, since the room list column with the bar is gone.
fn call_alone(ui: &Ui, layout: RoomLayout) -> AnyView {
    let panel_key = ui.call_panel_key();
    let panel_ref = ui.inner.regions.call_panel.begin(panel_key.clone());
    // In theater mode the card ends where the room bar's rule ends, as it does over the chat.
    let gutter = if layout == RoomLayout::Full {
        space::none()
    } else {
        size::GUTTER
    };
    let call = Flex::new()
        .grow(GROW)
        .shrink(SHRINK)
        .basis(space::none())
        .min_height(space::none())
        .child(
            schnellui::widgets::Pad::insets(EdgeInsets {
                right: gutter,
                ..EdgeInsets::default()
            })
            .child(AnyViewRef::new(
                panel_ref,
                super::calls::call_panel(ui, &panel_key),
            )),
        );
    let mut column = Column::new().fill().align(Align::Stretch).gap(space::s());
    if layout != RoomLayout::Full {
        let header_key = ui.header_key();
        let header_ref = ui.inner.regions.header.begin(header_key.clone());
        column = column.child(AnyViewRef::new(header_ref, header(ui, &header_key)));
    }
    boxed(column.child(call))
}

/// The name, then the lock icon and the words for the encryption state. A
/// region of its own, so a header change leaves the composer alone.
pub(crate) fn header(ui: &Ui, key: &HeaderKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| header_view(&ui, t, &key)))
}

fn header_view(ui: &Ui, t: &Theme, key: &HeaderKey) -> AnyView {
    let title = if key.name.trim().is_empty() {
        ui.t("timeline.room")
    } else {
        key.name.clone()
    };
    let encrypted = key.encrypted;
    let mut column = Column::new()
        .gap(space::xs())
        .child(Text::new(title).size(text::title()).bold().ellipsis());
    // What is known about the room, on one line under its name: the encryption and, in a
    // direct message, the other person's identity. The bar keeps its height either way.
    let mut state = Row::new().gap(space::m()).align(Align::Center);
    let mut any_state = false;
    if let Some(encrypted) = encrypted {
        let (glyph, label) = if encrypted {
            (
                MdIcon::outlined("lock", outlined::ICON_LOCK),
                ui.t("timeline.encrypted"),
            )
        } else {
            (
                // Struck, as under a message: a small open lock reads as a closed one.
                MdIcon::outlined("no_encryption", outlined::ICON_NO_ENCRYPTION),
                ui.t("timeline.not_encrypted"),
            )
        };
        let color = if encrypted { t.positive } else { t.text_muted };
        state = state.child(marker(glyph, label, color));
        any_state = true;
    }
    // The actions share one line at the right of the name, the call last so it sits in the
    // corner. In a pane too narrow for them they wrap, so none reaches into the panel docked
    // beside the room.
    let mut actions = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .justify(Justify::End)
        .wrap();
    let mut any = false;
    // The other person of a direct message: their identity mark, and their panel. In a
    // crowded header the panel is an entry of the room's menu.
    if let Some((user, name)) = &key.peer {
        // The banner under the bar says that the identity changed, and what to do about it.
        // The bar does not say it a second time.
        let in_banner = key.peer_mark == crate::ui::IdentityMark::Changed
            && ui
                .room_banner_key()
                .warnings
                .iter()
                .any(|(warned, ..)| warned == user);
        let mark = if in_banner {
            crate::ui::IdentityMark::None
        } else {
            key.peer_mark
        };
        if let Some(mark) = super::people::mark_view(ui, t, mark) {
            state = state.child(mark);
            any_state = true;
        }
        if !key.crowded {
            actions = actions.child(super::people::person_button(ui, t, user, name));
        }
        any = true;
    }
    // In a narrow pane, Search and Threads are entries of the room's menu.
    if (key.peer.is_some() || key.members.is_some()) && !key.folded {
        actions = actions.child(super::search::search_button(ui));
        // Threads goes to the menu a step before Search does.
        if !key.no_threads {
            actions = actions.child(super::thread::threads_button(ui));
        }
    }
    if let Some(count) = key.members.filter(|_| !key.crowded) {
        actions = actions.child(super::people::members_button(ui, count));
        any = true;
    }
    if key.members.is_some() && key.can_invite && !key.crowded {
        let invite_ui = ui.clone();
        actions = actions.child(crate::views::common::icon_button(
            t,
            ui.t("invite.button"),
            MdIcon::outlined("person_add", outlined::ICON_PERSON_ADD),
            move || invite_ui.open_invite(),
        ));
    }
    if key.peer.is_some() || key.members.is_some() {
        actions = actions.child(super::members::room_menu_button(
            ui,
            t,
            key,
            key.members.is_some(),
        ));
        any = true;
    }
    if let Some(join) = &key.join {
        actions = actions.child(super::calls::join_button(ui, t, join));
        any = true;
    }
    if any_state {
        column = column.child(state);
    } else {
        // The line's room stays, so the name stands at one height whatever the room's state.
        column = column.child(Row::new().height(crate::theme::title_marks()));
    }
    let mut bar = Row::new()
        .height(size::header())
        .gap(space::m())
        .align(Align::Center);
    if key.list_folded {
        bar = bar.child(super::rooms::show_list_button(ui, t));
    }
    if key.no_forward && !key.no_nav {
        bar = bar.child(super::settings::back_button(ui, t, key.back));
    } else if !key.no_nav {
        bar = bar.child(super::settings::nav_buttons(ui, t, key.back, key.forward));
    }
    let mut bar = bar.child(
        Flex::new()
            .grow(GROW)
            .shrink(SHRINK)
            .basis(space::none())
            .min_width(space::none())
            .child(column),
    );
    if any {
        bar = bar.child(actions);
    }
    // One height for the bar, so the rule under it and the one under the room list's bar are
    // one line whatever the room's state is. Bar and rule end where the timeline's rules and
    // the composer end, before the strip of the timeline's scrollbar, so the pane has one
    // right edge.
    boxed(
        Pad::insets(EdgeInsets {
            right: size::GUTTER,
            ..EdgeInsets::default()
        })
        .child(
            Column::new()
                .gap(space::m())
                .align(Align::Stretch)
                .child(bar)
                .child(Divider::new()),
        ),
    )
}

/// An icon followed by words, both in `color`. The words carry the meaning.
pub(super) fn marker(
    glyph: MdIcon,
    label: String,
    color: schnellui::scene::Color,
) -> impl View + use<> {
    Row::new()
        .gap(space::xs())
        .align(Align::Center)
        .child(glyph.size(size::glyph_small()).color(color))
        .child(
            Text::new(label)
                .size(text::caption())
                .reactive_attr(Attribute::Color, move || color),
        )
}

/// Like `marker`, for a message row: the words wrap at the row's width, so a long reason cannot
/// widen the timeline past its pane.
fn wrapping_marker(
    glyph: MdIcon,
    label: String,
    color: schnellui::scene::Color,
) -> impl View + use<> {
    Row::new()
        .gap(space::xs())
        .align(Align::Center)
        .child(glyph.size(size::glyph_small()).color(color))
        .child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(
                    Text::new(label)
                        .size(text::caption())
                        .wrap(WrapMode::Word)
                        .reactive_attr(Attribute::Color, move || color),
                ),
        )
}

/// Like `marker`, with the words at body size, for warnings. The words wrap at the width the
/// parent gives, so a long German heading cannot run out of its card: put it in a container that
/// stretches its children. The heading is bold.
pub(super) fn marker_body(
    glyph: MdIcon,
    label: String,
    color: schnellui::scene::Color,
) -> impl View + use<> {
    Row::new()
        .gap(space::xs())
        .align(Align::Center)
        .child(glyph.size(size::glyph()).color(color))
        .child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(
                    Text::new(label)
                        .size(text::body())
                        .wrap(WrapMode::Word)
                        .bold()
                        .reactive_attr(Attribute::Color, move || color),
                ),
        )
}

/// The first messages of the preview window, as rows of the timeline.
pub(super) fn preview_rows(ui: &Ui) -> AnyView {
    let mut column = Column::new().align(Align::Stretch).gap(space::s());
    for key in ui
        .inner
        .timeline
        .keys()
        .into_iter()
        .take(size::PREVIEW_MESSAGES)
    {
        column = column.child(message_row(ui, key, false));
    }
    boxed(column)
}

/// One message of the open room. With `start`, the first one has the line that says where
/// the conversation starts above it. The preview of a layout has no such line.
fn message_row(ui: &Ui, key: u64, start: bool) -> AnyView {
    let ui = ui.clone();
    boxed(themed(move |t| {
        let Some(item) = ui.inner.timeline.get(&key) else {
            return boxed(Column::new());
        };
        if ui.hidden_notice(&item) {
            return boxed(Column::new());
        }
        let name = sender(&item);
        // A message right after one of the same sender continues it: no avatar and no name.
        let before = previous(&ui, key);
        // Nothing is loaded before the first one.
        let first = before.is_none();
        // The first message of a day gets the date above it, and starts a group of its own.
        let new_day = before
            .as_ref()
            .is_none_or(|b| !ui.same_day(b.timestamp_ms, item.timestamp_ms));
        // The first unread message starts a group too, under its line.
        let unread = ui.unread_starts_at(&item.id);
        // A change to the room is no message: one after it starts a group again.
        if let TimelineBody::Notice(words) = &item.body {
            let after_notice = before
                .as_ref()
                .is_some_and(|b| matches!(b.body, TimelineBody::Notice(_)));
            let line = notice_line(&ui, t, &item, words, after_notice && !new_day && !unread);
            return framed(&ui, t, &item, start && first, new_day, unread, line);
        }
        // A message that mentions the user starts a group of its own: its tinted row has the
        // face and the name, so the tint does not lie on an empty avatar column.
        let continues = !new_day
            && !unread
            && !item.mentions_me
            && before.is_some_and(|before| {
                !matches!(before.body, TimelineBody::Notice(_))
                    && before.sender == item.sender
                    && item.timestamp_ms.saturating_sub(before.timestamp_ms)
                        <= size::GROUP_WINDOW_MS
            });
        let mut column = Column::new().gap(space::xs()).align(Align::Stretch);
        if !continues {
            let mark = ui.with_state(|s| crate::ui::identity_mark(s, &item.sender));
            // Every group of a marked person carries the same icon at the same size, so the
            // time after the name never jumps. A verified person is the normal case: the
            // icon alone, its word under the pointer, so the room is not a column of
            // "Verified". A changed identity is a warning and always says so in words: words
            // on the first group of the day and a bare shield after it hid the rule from the
            // user, and the bare shield explained nothing.
            let mark = match mark {
                crate::ui::IdentityMark::Verified => Some(verified_icon(&ui, t, &item.sender)),
                mark => super::people::mark_view(&ui, t, mark),
            };
            // A notice (`m.notice`) is what a bot posts: a small tag on the name line says
            // so, and its words keep the text color.
            let bot = matches!(&item.body, TimelineBody::Rich(rich) if rich.kind == gacast_core::TextKind::Notice);
            let mark = if bot {
                let tag = bot_tag(&ui, t);
                Some(match mark {
                    Some(mark) => boxed(
                        Row::new()
                            .gap(space::s())
                            .align(Align::Center)
                            .child(tag)
                            .child(mark),
                    ),
                    None => tag,
                })
            } else {
                mark
            };
            column = column.child(sender_line(&ui, t, &item, &name, mark));
        }
        // The message this one answers comes first, the way it was said first.
        if let Some(reply) = &item.reply_to {
            column = column.child(super::message::quote(&ui, t, reply));
        }
        column = column.child(body(&ui, t, &item, !continues));
        if let Some(card) = super::preview::card(&ui, t, &item) {
            column = column.child(card);
        }
        // A message with no name line above it carries the mark itself.
        if item.edited && continues {
            column = column.child(super::message::edited(&ui, &item.id));
        }
        // A message this device cannot read says so in its body already.
        if !matches!(item.body, TimelineBody::Encrypted)
            && let Some(line) = trust_marker(&ui, t, &item.trust)
        {
            column = column.child(line);
        }
        // A file still on its way says "Uploading" in its own card. "Sending" under it would
        // say the same thing twice.
        let uploading = matches!(
            &item.body,
            TimelineBody::File(file) | TimelineBody::Image(file) if file.media.is_none()
        ) && item.send_state == SendState::Sending;
        if item.own
            && !uploading
            && let Some(line) = send_line(&ui, t, &item)
        {
            // Air under the line and none above: "Sending" belongs to the words over it, not
            // to the next message of the group. A failed message's ground ends under its line,
            // so its red rule is no taller than what it marks.
            let failed = matches!(item.send_state, SendState::Failed(_));
            column = column.child(
                schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                    bottom: if failed { space::none() } else { space::s() },
                    ..schnellui::layout::EdgeInsets::default()
                })
                .child(line),
            );
        }
        if let Some(line) = super::message::op_line(&ui, t, &item) {
            column = column.child(line);
        }
        if let Some(row) = super::message::reactions(&ui, t, &item) {
            column = column.child(row);
        }
        // A thread's root says how many replies it has and who wrote last.
        if let Some(thread) = &item.thread {
            column = column.child(super::thread::summary(&ui, t, &item, thread));
        }
        // Who read up to here sits at the end of the message's last line, beside the words
        // and not on a line of its own.
        let receipts = super::message::receipts(&ui, t, &item);
        let lead: AnyView = if continues {
            // Under the pointer or the keyboard a message with no name line shows its time in
            // the avatar's place, so it plainly is a message of its own and not more lines of
            // the one above it.
            let gutter = Column::new()
                .width(size::message_avatar())
                .align(Align::Center);
            if ui.message_hovered(key) && !ui.actions_elsewhere(&item.id) {
                boxed(
                    gutter.child(
                        Pad::insets(EdgeInsets {
                            top: crate::theme::caption_drop(),
                            ..EdgeInsets::default()
                        })
                        .child(subdued(t, ui.clock(item.timestamp_ms))),
                    ),
                )
            } else {
                boxed(gutter)
            }
        } else {
            super::common::face(
                t,
                ui.avatar_pixels(item.sender_avatar.as_deref()).as_ref(),
                item.sender.as_str(),
                &name,
                size::message_avatar(),
            )
        };
        // The list has no gap of its own. A new sender gets more air above than a continued
        // message, so the groups read as groups.
        // The fill of a row under the pointer starts a little above the sender's name and
        // ends a little under the words. That room is part of the gap, so the groups stay as
        // far apart as before. The rows of one group meet, so the fill goes from message to
        // message under the pointer with no gap where none shows.
        let inset = if continues {
            size::ROW_EDGE
        } else {
            size::ROW_TOP
        };
        let above = if continues {
            space::none()
        } else {
            (space::l() - inset - size::ROW_EDGE).max(space::none())
        };
        // The actions float over the row's top right corner, and the row under them has a
        // faint fill, so it is plain which message they belong to.
        let hovered = ui.message_hovered(key) && !ui.actions_elsewhere(&item.id);
        // The message the composer answers or edits keeps the tint too, and an accent rule
        // at its left edge, so the user sees which one it is while typing, even with the
        // pointer on another row.
        let target = ui.composer_target().as_ref() == Some(&item.id);
        let shown = hovered
            || ui.message_actions_open(&item.id)
            || ui.reaction_picker_open(&item.id)
            || target;
        // Laid over the page here the way the toolkit lays a row's hover wash, weighed so the
        // eye gets the mix the alpha says: the renderer blends a see-through fill in linear
        // light, which made the tint twice as strong on a dark page and half as strong on a
        // light one as a room row under the pointer.
        let mention = (!target && item.mentions_me).then(|| mention_ground(t));
        // A message of the user's that did not go has a thin red ground and a rule in the
        // attention red down its left edge, both only as tall as its words and its status
        // line, and its words in the full ink: in the grey of one still on its way, only the
        // small "Not sent" under them told the two apart.
        let failed = item.own && matches!(item.send_state, SendState::Failed(_));
        let ground = if target {
            schnellui::widgets::wash_over(crate::theme::target_tint(t), t.page)
        } else if let Some((tint, _)) = mention {
            if shown {
                schnellui::widgets::wash_over(crate::theme::row_tint(t), tint)
            } else {
                tint
            }
        } else if failed {
            let tint = crate::theme::composer_notice(t);
            if shown {
                schnellui::widgets::wash_over(crate::theme::row_tint(t), tint)
            } else {
                tint
            }
        } else if shown {
            schnellui::widgets::wash_over(crate::theme::row_tint(t), t.page)
        } else {
            crate::theme::CLEAR
        };
        let hover_ui = ui.clone();
        // A clear margin around the fill, as wide as a focus ring, taken from the row's own
        // air, so the focus bar below stands inside the row and the words stay where they
        // were.
        let ring = crate::theme::row_focus_ring();
        // The fill reaches a little past the avatar and the words on both sides. A row with a
        // ground that stays (a mention, a message that did not go) has as much under its
        // words as over its name: with the hover's thin foot its ground ended right under the
        // avatar and read as cut off, worst on the last row over the list's end.
        let lasting = mention.is_some() || failed;
        let sides = schnellui::layout::EdgeInsets {
            left: space::s() - ring,
            right: space::s() - ring,
            // A failed row's ground has as much air over its words as under its status line.
            top: if failed { size::ROW_TOP } else { inset } - ring,
            bottom: if lasting {
                size::ROW_TOP
            } else {
                size::ROW_EDGE
            } - ring,
        };
        let mut row = Panel::new()
            .padding(space::none())
            .radius(size::ROW_RADIUS)
            .no_outline()
            .surface(ground);
        if target {
            row = row.rail(t.accent).rail_width(size::QUOTE_RULE);
        } else if let Some((_, rule)) = mention {
            row = row.rail(rule).rail_width(size::QUOTE_RULE);
        } else if failed {
            row = row.rail(t.attention).rail_width(size::QUOTE_RULE);
        }
        let row = row.radius(size::ROW_RADIUS).child(
            schnellui::widgets::Pad::insets(sides).child(
                Row::new()
                    .gap(space::m())
                    .align(Align::Start)
                    .child(lead)
                    // The words have the whole width: the actions lie over the row
                    // and take no place in it.
                    .child(
                        Flex::new()
                            .grow(GROW)
                            .shrink(SHRINK)
                            .basis(space::none())
                            .min_width(space::none())
                            .child(match receipts {
                                None => boxed(column),
                                Some(receipts) => boxed(
                                    Row::new()
                                        .gap(space::s())
                                        .align(Align::End)
                                        .child(
                                            Flex::new()
                                                .grow(GROW)
                                                .shrink(SHRINK)
                                                .basis(space::none())
                                                .min_width(space::none())
                                                .child(column),
                                        )
                                        .child(receipts),
                                ),
                            }),
                    ),
            ),
        );
        // The row the keyboard is in has a bar in the focus color down its left edge, beside
        // the fill and the actions: those alone looked the same as the pointer resting on the
        // row, and a ring around the row beside the ring on the control in it was two rings
        // at once, with no telling which one Enter acts on. The bar's place is always there,
        // clear when the keyboard is elsewhere, so it comes and goes without building the row
        // again.
        let (ring_on, ring_ink) = (ui.inner.sig.message_ring, t.focus_color());
        // Left of the fill, in the margin a ring would take, as tall as the fill.
        let bar = Panel::new()
            .width(ring)
            .padding(space::none())
            .radius(size::ROUND.min(ring))
            .no_outline()
            .surface(crate::theme::CLEAR)
            .reactive_attr(Attribute::Color, move || {
                if ring_on.get() == Some(key) {
                    ring_ink
                } else {
                    crate::theme::CLEAR
                }
            });
        let row = Pad::insets(EdgeInsets {
            top: ring,
            bottom: ring,
            right: ring,
            ..EdgeInsets::default()
        })
        .child(
            Row::new().align(Align::Stretch).child(bar).child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(row),
            ),
        );
        // The actions float over the row's top right corner. With the pointer elsewhere the
        // place holds the button that opens them, which shows nothing until the keyboard is
        // on it.
        // A small gap in from the row's right end, so the bar stands on the row and is not
        // glued to its edge.
        // The menu of More opens above the bar on the last rows, so it stays inside the list.
        let menu_up = menu_up(&ui, key, &item.id);
        let toolbar = toolbar_view(&ui, t, key, &item, hovered);
        // The row the actions show on carries the reference that opening its menu builds
        // again, to hand the keyboard to the menu's first entry.
        // The next frame's `message_menu_focus` finds the reference only once the row is built.
        let built = &ui.inner.toolbar_built;
        if hovered {
            built.set(Some(key));
        } else if built.get() == Some(key) {
            built.set(None);
        }
        let toolbar = if hovered {
            boxed(crate::ui::AnyViewRef::new(
                ui.kept_ref(MESSAGE_TOOLBAR),
                toolbar,
            ))
        } else {
            toolbar
        };
        let actions_ui = ui.clone();
        // They straddle the top edge of the row's fill at its far right end, half over the gap
        // to the row before, as chat apps place them: from the fill's top edge they lay over
        // the first line of the row's own words. Over a row at the list's top edge the
        // top-in-view clamp slides them down into what shows.
        let bar_up = crate::theme::message_bar_straddle() - (above + ring);
        // A menu above the bar: the layer reaches far up and ends at the bar's foot, its
        // content at the bottom, so the bar stays where it is and the menu grows upward.
        // Shown over a row whose top lies under the list's edge, the bar slides down into what
        // shows, inside the row. Not with the menu open: it hangs from the bar.
        let clamp = shown && !ui.message_actions_open(&item.id);
        // As tall as the bar then, so it has room to slide inside the row.
        let (up, height) = if menu_up {
            let reach = crate::theme::menu_up_reach();
            (reach, Some(crate::theme::menu_up_layer(bar_up)))
        } else if clamp {
            (bar_up, Some(crate::theme::message_bar_h()))
        } else {
            (bar_up, None)
        };
        let actions = super::message::Layer {
            up,
            height,
            bottom: menu_up,
            left: false,
            // Shown, they lie over the row before and take the pointer from it: the way from
            // this row up to them does not hand the actions to that row on the way. The
            // pointer on them counts as on this message. At rest the button that opens
            // them shows nothing and leaves the row before alone.
            level: shown.then_some(crate::theme::FLOAT_LEVEL),
            top_in_view: clamp && !menu_up,
            // Their right end is a small gap inside the row's: the list keeps its scrollbar in
            // a strip of its own.
            child: if shown {
                hover_area(&actions_ui, key, toolbar)
            } else {
                toolbar
            },
        };
        // The gap above the row counts as the row for the pointer, so the way up to the
        // actions does not end the hover.
        let focus_ui = ui.clone();
        let hot = HoverWithin::new(
            Column::new()
                .align(Align::Stretch)
                // The list sizes a row by its content. A rule claims all the width there is,
                // so this one, too thin to see, makes the row as wide as the list and the
                // text beside the avatar wraps inside it.
                .child(
                    Column::new()
                        .height(above)
                        .align(Align::Stretch)
                        .child(Divider::new().thickness(space::none())),
                )
                .child(
                    Row::new().align(Align::Start).child(
                        Flex::new()
                            .grow(GROW)
                            .shrink(SHRINK)
                            .basis(space::none())
                            .min_width(space::none())
                            .child(row),
                    ),
                )
                .child(actions),
        )
        .on_change(move |inside| hover_ui.hover_message(key, inside));
        // The keyboard in the row, on the sender's name, a link or the button of the actions,
        // shows it as the pointer does: the tint and the actions.
        let hot = schnellui::widgets::FocusWithin::new(hot)
            .on_change(move |inside| focus_ui.focus_message(key, inside));
        framed(&ui, t, &item, start && first, new_day, unread, boxed(hot))
    }))
}

pub(crate) use super::message::{MESSAGE_MENU_FIRST, MESSAGE_MORE};

/// The kept reference of the actions of the message whose row shows them.
pub(crate) const MESSAGE_TOOLBAR: &str = "message-toolbar";

/// Whether the menu of More opens above the actions of the message `id` at list key `key`:
/// on the last rows, so it stays inside the list.
fn menu_up(ui: &Ui, key: u64, id: &gacast_core::TimelineId) -> bool {
    ui.message_actions_open(id)
        && ui
            .inner
            .timeline
            .keys()
            .iter()
            .rev()
            .take(crate::theme::MENU_UP_ROWS)
            .any(|k| *k == key)
}

/// The actions of `item` at list key `key`, a small gap in from the row's right end.
fn toolbar_view(ui: &Ui, t: &Theme, key: u64, item: &TimelineItem, hovered: bool) -> AnyView {
    boxed(
        Pad::insets(EdgeInsets {
            right: space::s(),
            ..EdgeInsets::default()
        })
        .child(super::message::toolbar(
            ui,
            t,
            item,
            hovered,
            menu_up(ui, key, &item.id),
        )),
    )
}

/// The actions of `item` at list key `key` with its menu open, built again in their place
/// when More opens it, so the keyboard can go to the menu's first entry in the same frame.
/// They say again where the pointer is: the area that did went with what they replaced.
pub(crate) fn toolbar_slot(ui: &Ui, key: u64, item: TimelineItem) -> AnyView {
    let slot_ui = ui.clone();
    hover_area(
        ui,
        key,
        boxed(super::common::themed(move |t| {
            toolbar_view(&slot_ui, t, key, &item, slot_ui.message_hovered(key))
        })),
    )
}

/// The shown actions of the message at list key `key`, telling whether the pointer is on
/// them.
fn hover_area(ui: &Ui, key: u64, actions: AnyView) -> AnyView {
    let ui = ui.clone();
    // Dropped with the actions when they are built again.
    let alive = std::rc::Rc::new(());
    boxed(
        HoverWithin::new(actions)
            .on_change(move |inside| ui.hover_message_actions(key, inside, &alive)),
    )
}

/// A row of the timeline under what stands above it: where the messages start (`top`), the
/// day, and the line of the first unread message.
fn framed(
    ui: &Ui,
    t: &Theme,
    item: &TimelineItem,
    top: bool,
    new_day: bool,
    unread: bool,
    row: AnyView,
) -> AnyView {
    // Both lines stand apart from the message above them. The gap under them is the
    // one every first message of a group has above it.
    let aired = |line: AnyView| -> AnyView {
        boxed(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                top: space::l(),
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(line),
        )
    };
    let mut column = Column::new().align(Align::Stretch);
    // Over the first loaded message: the room's start once the server says nothing is older,
    // else the page of older messages on its way, or why it failed.
    if top {
        column = column.child(history_top(ui, t));
    }
    if new_day {
        column = column.child(aired(ruled(
            subdued(t, ui.day_line(item.timestamp_ms)),
            None,
        )));
    }
    if unread {
        let color = t.accent;
        column = column.child(aired(ruled(
            Text::new(ui.t("timeline.unread"))
                .size(text::caption())
                .bold()
                .reactive_attr(Attribute::Color, move || color),
            Some(color),
        )));
    }
    boxed(column.child(row))
}

/// A change to the room or its members: one quiet line, the time first, in the column of the
/// words, so it reads as something that happened and not as something somebody said. Changes
/// in a row stand close together.
fn notice_line(
    ui: &Ui,
    t: &Theme,
    item: &TimelineItem,
    words: &gacast_core::Message,
    follows_notice: bool,
) -> AnyView {
    let color = t.text_muted;
    let above = if follows_notice {
        space::xs()
    } else {
        space::m()
    };
    let sides = schnellui::layout::EdgeInsets {
        left: space::s(),
        right: space::s(),
        top: above,
        ..schnellui::layout::EdgeInsets::default()
    };
    // The zero-thick rule makes the line as wide as the list, so long words wrap inside it.
    boxed(
        Column::new()
            .align(Align::Stretch)
            .child(Divider::new().thickness(space::none()))
            .child(
                schnellui::widgets::Pad::insets(sides).child(
                    Row::new()
                        .gap(space::m())
                        .align(Align::Start)
                        .child(Column::new().width(size::message_avatar()))
                        .child(
                            Flex::new()
                                .grow(GROW)
                                .shrink(SHRINK)
                                .basis(space::none())
                                .min_width(space::none())
                                .child(
                                    Row::new()
                                        .gap(space::s())
                                        .align(Align::Start)
                                        .child(subdued(t, ui.clock(item.timestamp_ms)))
                                        .child(
                                            Flex::new()
                                                .shrink(SHRINK)
                                                .min_width(space::none())
                                                .child(
                                                    Text::new(ui.m(words))
                                                        .size(text::caption())
                                                        .wrap(WrapMode::Word)
                                                        .reactive_attr(
                                                            Attribute::Color,
                                                            move || color,
                                                        ),
                                                ),
                                        ),
                                ),
                        ),
                ),
            ),
    )
}

/// The mark of a verified person without the word: the icon in the color of the mark, named
/// for a screen reader.
pub(super) fn verified_icon(ui: &Ui, t: &Theme, sender: &gacast_core::UserId) -> AnyView {
    mark_icon(
        ui,
        sender,
        ui.t("people.verified_mark"),
        MdIcon::outlined("verified_user", outlined::ICON_VERIFIED_USER),
        t.positive,
    )
}

/// An identity mark's glyph alone: its word under the pointer, and a click opens the person,
/// where their sessions and the verification are.
fn mark_icon(
    ui: &Ui,
    sender: &gacast_core::UserId,
    word: String,
    glyph: MdIcon,
    color: schnellui::scene::Color,
) -> AnyView {
    let (open_ui, user) = (ui.clone(), sender.clone());
    super::message::glyph_button(
        crate::theme::mark_target(),
        // The size it has beside its word, so a group with the word and one without look
        // alike.
        size::glyph_small(),
        word,
        glyph,
        color,
        move || open_ui.dispatch(Command::OpenUserPanel(user.clone())),
    )
}

/// What stands over the first loaded message. The room's start, the room's picture and name,
/// only once the server says no older event exists: the first page's top said "Beginning of
/// message history" over a day of a room with years on the server, and nothing loaded more.
/// Before that, building this row asks for the page before it: the list builds the rows
/// near what shows, so scrolling up to it, or a list too short to fill the pane, pages the
/// history in.
fn history_top(ui: &Ui, t: &Theme) -> AnyView {
    let paging = ui.with_state(|s| s.history.clone());
    let aired = |view: AnyView| -> AnyView {
        boxed(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                top: space::l(),
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(
                Row::new()
                    .justify(Justify::Center)
                    .align(Align::Center)
                    .child(view),
            ),
        )
    };
    match paging {
        HistoryPaging::Start => started(ui, t),
        HistoryPaging::Idle | HistoryPaging::Loading => {
            if paging == HistoryPaging::Idle {
                ui.want_older();
            }
            aired(super::common::loading_line(
                t,
                ui.t("timeline.loading_older"),
            ))
        }
        HistoryPaging::Failed(why) => {
            let retry_ui = ui.clone();
            let mut words = ui.t("timeline.older_failed");
            let why = ui.m(&why);
            if !why.trim().is_empty() {
                words = format!("{words} {why}");
            }
            aired(boxed(
                Column::new()
                    .gap(space::s())
                    .align(Align::Center)
                    .child(super::common::error_line(t, &words))
                    .child(
                        super::common::button(ui.t("timeline.older_retry"))
                            .appearance(ButtonAppearance::Outline)
                            .on_click(move || retry_ui.retry_older()),
                    ),
            ))
        }
    }
}

/// Where the messages start: the room's picture, its name and a quiet line under it, in the
/// columns of a message's avatar and words. At the list's left edge with no picture, the two
/// lines read as stray words left over the first message.
fn started(ui: &Ui, t: &Theme) -> AnyView {
    let name = ui.header_key().name;
    let color = t.text_muted;
    let room = ui.inner.timeline_room.borrow().clone();
    // The seed and picture the room list draws the room with, so the two discs match.
    let (seed, avatar) = ui
        .with_state(|s| {
            let id = room.as_ref()?;
            let room = s.rooms.iter().find(|r| &r.id == id)?;
            let seed = room
                .dm_peer
                .as_ref()
                .map_or(room.id.as_str(), |peer| peer.as_str())
                .to_owned();
            Some((seed, room.avatar.clone()))
        })
        .unwrap_or_default();
    let words = Column::new()
        .gap(space::xs())
        .align(Align::Start)
        .child(
            Text::new(name.clone())
                .size(text::lead())
                .bold()
                .wrap(WrapMode::Word),
        )
        .child(
            Text::new(ui.t("timeline.start"))
                .size(text::caption())
                .wrap(WrapMode::Word)
                .reactive_attr(Attribute::Color, move || color),
        );
    boxed(
        Pad::insets(EdgeInsets {
            left: space::s(),
            right: space::s(),
            ..EdgeInsets::default()
        })
        .child(
            Row::new()
                .gap(space::m())
                .align(Align::Center)
                .child(super::common::face(
                    t,
                    ui.avatar_pixels(avatar.as_deref()).as_ref(),
                    &seed,
                    &name,
                    size::message_avatar(),
                ))
                .child(
                    Flex::new()
                        .grow(GROW)
                        .shrink(SHRINK)
                        .basis(space::none())
                        .min_width(space::none())
                        .child(words),
                ),
        ),
    )
}

/// Words in the middle of a line across the timeline, with a rule on each side: the day, or
/// the mark of the first unread message. `color` paints the rules, for the unread mark.
pub(super) fn ruled(words: impl View, color: Option<schnellui::scene::Color>) -> AnyView {
    let rule = || -> AnyView {
        match color {
            Some(color) => boxed(
                Flex::new().grow(GROW).child(
                    Panel::new()
                        .padding(space::none())
                        .height(size::UNREAD_RULE)
                        .no_outline()
                        .surface(color),
                ),
            ),
            None => boxed(Flex::new().grow(GROW).child(Divider::new())),
        }
    };
    boxed(
        Row::new()
            .gap(space::m())
            .align(Align::Center)
            .child(rule())
            .child(words)
            .child(rule()),
    )
}

/// The tag on the name line of a notice (`m.notice`): a robot and "Bot" in the ink of the
/// words on a pale pill of the muted ink. The word alone on a grey pill was easy to miss, and
/// the notice then read as one more message of a person.
fn bot_tag(ui: &Ui, t: &Theme) -> AnyView {
    let (fill, _) = crate::theme::mark_tint(t, t.text_muted, t.surface);
    let ink = t.text;
    boxed(
        Panel::new()
            .no_outline()
            .radius(size::ROUND)
            .surface(fill)
            .child(
                Pad::insets(EdgeInsets {
                    left: space::xs(),
                    right: space::s(),
                    ..EdgeInsets::default()
                })
                .child(
                    Row::new()
                        .gap(space::xs())
                        .align(Align::Center)
                        .child(
                            MdIcon::outlined("smart_toy", outlined::ICON_SMART_TOY)
                                .size(size::glyph_small())
                                .color(ink),
                        )
                        .child(
                            Text::new(ui.t("timeline.bot"))
                                .size(text::caption())
                                .bold()
                                .reactive_attr(Attribute::Color, move || ink),
                        ),
                ),
            ),
    )
}

/// The message shown before `key`, when there is one.
fn previous(ui: &Ui, key: u64) -> Option<TimelineItem> {
    let keys = ui.inner.timeline.keys();
    let at = keys.iter().position(|k| *k == key)?;
    // A room change the timeline leaves out does not split a group.
    keys[..at]
        .iter()
        .rev()
        .filter_map(|k| ui.inner.timeline.get(k))
        .find(|item| !ui.hidden_notice(item))
}

/// The sender's name as a button, their identity mark and the time. A long name gives way in a
/// narrow timeline instead of widening the row.
fn sender_line(
    ui: &Ui,
    t: &Theme,
    item: &TimelineItem,
    name: &str,
    mark: Option<AnyView>,
) -> AnyView {
    let button = super::people::show_button(
        ui,
        &item.sender,
        name,
        name.to_owned(),
        ButtonAppearance::Link,
        text::body(),
    );
    // Each person has a color of their own, so the name is not mistaken for a link in the text.
    let button = schnellui::widgets::ThemeProvider::new(
        Theme {
            accent: crate::theme::sender_ink(t, item.sender.as_str()),
            ..*t
        },
        button,
    );
    // The name's focus ring stands a few pixels clear of it, so the time keeps a wider gap.
    let mut row = Row::new().gap(space::m()).align(Align::Center).child(
        Flex::new()
            .shrink(SHRINK)
            .min_width(space::none())
            .child(button),
    );
    // The time stands right after the name, so it keeps its place down a person's groups;
    // a mark such as "Identity changed" comes after it.
    // "(edited)" as far from the time as the time is from the name: the button keeps a few
    // pixels of its own at each side, so it stands at the smaller gap.
    row = if item.edited {
        row.child(
            Row::new()
                .gap(space::xs())
                .align(Align::Center)
                .child(subdued(t, ui.clock(item.timestamp_ms)))
                .child(super::message::edited(ui, &item.id)),
        )
    } else {
        row.child(subdued(t, ui.clock(item.timestamp_ms)))
    };
    if let Some(mark) = mark {
        row = row.child(mark);
    }
    boxed(
        Flex::new()
            .shrink(SHRINK)
            .min_width(space::none())
            .child(row),
    )
}

/// Icon and words for a message that is not plainly encrypted. Grey for unverified, amber
/// for a message sent in the clear, red for a warning, and always with the words.
pub(super) fn trust_marker(ui: &Ui, t: &Theme, trust: &MessageTrust) -> Option<AnyView> {
    let (glyph, word, reason, color) = match trust {
        MessageTrust::Encrypted => return None,
        // While verification with other people is off, nobody can be verified, so "the
        // sender is not verified" would sit under every message.
        MessageTrust::Unverified(reason)
            if reason.id() == "trust.shield.unverified_identity"
                && !ui.with_state(|s| s.peer_verification) =>
        {
            return None;
        }
        // The struck lock: at the marker's size the open shackle of `lock_open` read as a
        // closed padlock.
        MessageTrust::NotEncrypted => (
            MdIcon::outlined("no_encryption", outlined::ICON_NO_ENCRYPTION),
            ui.t("timeline.not_encrypted"),
            String::new(),
            // Amber, as the Forward dialog marks a room that gets a copy in the clear: in the
            // grey of "not verified" it read as harmless, though the words went out unsealed.
            crate::theme::caution(t),
        ),
        MessageTrust::Unverified(reason) => (
            MdIcon::outlined("shield", outlined::ICON_SHIELD),
            ui.t("timeline.unverified"),
            ui.m(reason),
            t.text_muted,
        ),
        MessageTrust::Warning(reason) => (
            MdIcon::outlined("warning", outlined::ICON_WARNING),
            ui.t("timeline.warning"),
            ui.m(reason),
            t.attention,
        ),
    };
    // On screen the reason alone: the icon and its color already say how bad it is, so
    // "Unverified:" before it said it twice. A screen reader has no icon, so it hears both.
    if reason.trim().is_empty() {
        return Some(boxed(wrapping_marker(glyph, word, color)));
    }
    let spoken = format!("{word}: {reason}");
    Some(boxed(super::common::with_label(
        wrapping_marker(glyph, reason, color),
        spoken,
    )))
}

/// "Sending", or "Not sent" with Retry and Details beside it. Nothing once sent.
pub(super) fn send_line(ui: &Ui, t: &Theme, item: &TimelineItem) -> Option<AnyView> {
    match &item.send_state {
        SendState::Sent => None,
        SendState::Sending => Some(boxed(marker(
            MdIcon::outlined("schedule", outlined::ICON_SCHEDULE),
            ui.t("timeline.sending"),
            t.text_muted,
        ))),
        SendState::Failed(reason) => {
            let (color, quiet) = (t.attention, t.text_muted);
            let why = ui.m(reason);
            let room = ui.inner.timeline_room.borrow().clone()?;
            let id = item.id.clone();
            let retry_ui = ui.clone();
            // One line: what happened and what to do about it. The reason is a server or OS
            // text, so it waits behind Details and wraps under the line in the quiet color.
            // The links stand a wider gap off "Not sent", so they do not read as its words.
            let mut line = Row::new()
                .gap(space::s())
                .align(Align::Center)
                .wrap()
                // The icon stands as close to its words as the clock of "Sending" does.
                .child(marker(
                    MdIcon::outlined("error", outlined::ICON_ERROR),
                    ui.t("timeline.failed"),
                    color,
                ))
                // Text buttons as tall as a small button, each with room of its own around
                // its word: as links packed on the caption's line they were hard to hit and
                // read as one run of words.
                .child(status_action(
                    t,
                    ui.t("timeline.retry"),
                    t.accent,
                    move || {
                        retry_ui.dispatch(Command::RetrySend {
                            room: room.clone(),
                            item: id.clone(),
                        });
                    },
                ));
            let has_why = !why.trim().is_empty();
            if has_why {
                let (details_ui, details_id) = (ui.clone(), item.id.clone());
                // In the link ink, as Retry: in bold grey it looked like a disabled button.
                // Retry comes first, so it is still the way on.
                line = line.child(status_action(
                    t,
                    ui.t("timeline.details"),
                    t.accent,
                    move || {
                        details_ui.toggle_send_details(&details_id);
                    },
                ));
            }
            // Last, so a reach for Retry does not land on it: a message the user no longer
            // wants leaves the room and is never sent.
            let (discard_ui, discard_room, discard_id) = (
                ui.clone(),
                ui.inner.timeline_room.borrow().clone()?,
                item.id.clone(),
            );
            // In the attention color, as every action that takes something away is, behind
            // a thin rule, as the action bar sets its kinds apart.
            line = line
                .child(super::message::action_rule(t))
                .child(status_action(
                    t,
                    ui.t("timeline.discard"),
                    t.attention,
                    move || {
                        discard_ui.dispatch(Command::DiscardSend {
                            room: discard_room.clone(),
                            item: discard_id.clone(),
                        });
                    },
                ));
            let mut lines = Column::new()
                .gap(space::xs())
                .align(Align::Stretch)
                .child(line);
            if has_why && ui.send_details_open(&item.id) {
                lines = lines.child(
                    Text::new(why)
                        .size(text::caption())
                        .wrap(WrapMode::Word)
                        .reactive_attr(Attribute::Color, move || quiet),
                );
            }
            Some(boxed(lines))
        }
    }
}

/// A text button on the status line of a message that did not go: its word in `ink`, a small
/// button's height and the side room of a ghost button, so its hover fill has air round the
/// word.
fn status_action(
    t: &Theme,
    label: String,
    ink: schnellui::scene::Color,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    boxed(schnellui::widgets::ThemeProvider::new(
        Theme { text: ink, ..*t },
        crate::views::common::inline_button(label)
            .appearance(ButtonAppearance::Ghost)
            .text_size(text::caption())
            .height(size::SMALL)
            .side_pad(space::s())
            .on_click(on_click),
    ))
}

pub(super) fn sender(item: &TimelineItem) -> String {
    item.sender_name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| item.sender.as_str().to_owned())
}

pub(super) fn subdued(t: &Theme, content: String) -> impl View + use<> {
    let color = t.text_muted;
    Text::new(content)
        .size(text::caption())
        .reactive_attr(Attribute::Color, move || color)
}

/// The words of `item`. `header`: its name line shows above them, so an emote does not name
/// the sender a second time.
pub(super) fn body(ui: &Ui, t: &Theme, item: &TimelineItem, header: bool) -> AnyView {
    let view = plain_body(ui, t, item, header);
    if !item.mentions_me {
        return view;
    }
    // A message that mentions the user, by a pill, `@room` or `m.mentions` alone, stands out:
    // its whole row is tinted where it is drawn ([`mention_ground`]), and the words say so to a
    // screen reader.
    boxed(super::common::with_label(
        view,
        ui.t("timeline.mentions_you"),
    ))
}

/// The ground and left rule of a message row that mentions the user: an amber wash, not the
/// red of an error, over the whole row with avatar, name and time, and an amber rule at its
/// left edge, so it does not read as a quote or a code block inside the message.
pub(super) fn mention_ground(t: &Theme) -> (schnellui::scene::Color, schnellui::scene::Color) {
    (crate::theme::mention_wash(t), crate::theme::caution(t))
}

pub(super) fn plain_body(ui: &Ui, t: &Theme, item: &TimelineItem, header: bool) -> AnyView {
    let color = t.text_muted;
    match &item.body {
        // Words on their way to the server are muted until it takes them, so they do not read
        // as words the room already has. Words that did not go keep the full ink on their red
        // ground: muted, they looked like the ones still on their way.
        TimelineBody::Text(content) if item.own && item.send_state == SendState::Sending => boxed(
            Text::new(content.clone())
                .size(text::body())
                .wrap(WrapMode::Word)
                .reactive_attr(Attribute::Color, move || color),
        ),
        TimelineBody::Text(content) if !item.mentions.is_empty() => {
            super::message::mention_text(ui, t, content, item)
        }
        TimelineBody::Text(content) if super::message::has_url(content) => {
            super::message::linked_text(ui, content)
        }
        TimelineBody::Text(content) => boxed(
            Text::new(content.clone())
                .size(text::body())
                .wrap(WrapMode::Word),
        ),
        TimelineBody::Rich(rich) => {
            let name = (!header).then(|| sender(item));
            super::message::rich(ui, t, item, rich, name.as_deref())
        }
        TimelineBody::File(file) => super::message::file(ui, t, item, file),
        TimelineBody::Image(file) => super::message::image(ui, t, item, file),
        TimelineBody::Sticker(file) => super::message::sticker(ui, t, file),
        TimelineBody::Location(location) => super::location::body(ui, t, item, location),
        TimelineBody::Poll(poll) => super::poll::poll(ui, t, item, poll),
        TimelineBody::Audio(audio) => super::audio::audio(ui, t, item, audio),
        TimelineBody::Video(video) => super::film::film(ui, t, item, video),
        // `message_row` draws a notice as a line of its own and never comes here.
        TimelineBody::Notice(words) => boxed(subdued(t, ui.m(words))),
        // A muted key in front of the words, and no second line under them that says
        // the same thing again: the words say what happened and that it may still change.
        // A key that has not come yet is common and mostly fixes itself: a muted key, not the
        // red triangle of a warning about a device.
        TimelineBody::Encrypted => placeholder(
            t,
            MdIcon::outlined("key", outlined::ICON_KEY),
            ui.t("timeline.undecryptable"),
        ),
        // Something the app cannot draw yet, a poll or a sticker: a muted line with a puzzle
        // mark, as the encrypted message has its key. A card like a file's read as a file
        // to open or save. A deleted message has the bin instead.
        TimelineBody::Other(kind) if kind.id() == "timeline.kind.deleted" => placeholder(
            t,
            MdIcon::outlined("delete", outlined::ICON_DELETE),
            super::message::other_words(ui, kind),
        ),
        TimelineBody::Other(kind) => placeholder(
            t,
            MdIcon::outlined("extension", outlined::ICON_EXTENSION),
            super::message::other_words(ui, kind),
        ),
    }
}

/// What stands in for a message the app cannot show: a muted mark and words on a chip of
/// the muted surface, as wide as its words. Bare muted words read as a caption of the next
/// message of the group under them.
fn placeholder(t: &Theme, glyph: MdIcon, words: String) -> AnyView {
    let color = t.text_muted;
    boxed(
        Row::new().child(
            Flex::new().shrink(SHRINK).min_width(space::none()).child(
                Panel::new()
                    .insets(EdgeInsets {
                        left: space::s(),
                        right: space::s(),
                        top: space::xs(),
                        bottom: space::xs(),
                    })
                    .radius(size::ROW_RADIUS)
                    .outline(crate::theme::chip_edge(t, t.surface_muted))
                    .surface(t.surface_muted)
                    .child(
                        Row::new()
                            .gap(space::xs())
                            .align(Align::Center)
                            .child(glyph.size(size::glyph_small()).color(color))
                            .child(
                                Flex::new().shrink(SHRINK).min_width(space::none()).child(
                                    // At the size of a status line, not of the words of a
                                    // message: it says what the app can't show, and at body size
                                    // it wrapped a lone "yet." in a narrow timeline.
                                    Text::new(words)
                                        .size(text::caption())
                                        .wrap(WrapMode::Word)
                                        .reactive_attr(Attribute::Color, move || color),
                                ),
                            ),
                    ),
            ),
        ),
    )
}
