//! The main pane while a server or a space is open and no room is: its spaces and its rooms,
//! to pick from. The list column beside it shows the same rooms with what was said last; here
//! a room says what the list does not: whether it is encrypted.

use gacast_core::Command;
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Divider, Flex, Image, Justify, ListRow,
    Pad, Panel, Row, Scroll, Stack, Text, Theme, ThemeProvider, View as _, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, button, row_gap};
use crate::format::badge;
use crate::theme::{GROW, SHRINK, size, space, text};
use crate::ui::{AnyViewRef, HomeSpace, OverviewKey, OverviewRoom, Ui};

/// The page: the spaces of the server, then the rooms of the open list.
pub(super) fn overview(ui: &Ui, t: &Theme, key: &OverviewKey) -> AnyView {
    // Another server or space starts at its top.
    if *ui.inner.overview_of.borrow() != key.id {
        ui.inner.overview_scroll.set(space::none());
        ui.inner.overview_of.replace(key.id.clone());
    }
    // The sections stand as far apart as the list beside the page has its groups, so the two
    // read as one layout.
    let mut body = Column::new().gap(space::l()).align(Align::Stretch);
    if key.list_beside {
        body = body.child(beside(ui, t, key));
    } else {
        body = listed(ui, t, key, body);
    }
    let page = Pad::insets(EdgeInsets {
        top: space::m(),
        bottom: space::xxl(),
        ..EdgeInsets::default()
    })
    .child(super::home::centered(body));
    page_frame(ui, t, key, page)
}

/// With the room list beside the page, the page does not list the spaces and rooms again:
/// the same rows twice side by side told nothing new. It says where they are and, in a
/// space, offers the way to the rooms of the space the user is not in yet.
fn beside(ui: &Ui, t: &Theme, key: &OverviewKey) -> AnyView {
    let empty = key.spaces.is_empty() && key.all_rooms == 0;
    let words = if empty {
        "rooms.none_in_space"
    } else if key.head.space.is_some() {
        "overview.listed_space"
    } else {
        "overview.listed_home"
    };
    let mut column = Column::new()
        .gap(space::s())
        .align(Align::Start)
        .child(super::common::muted_wrapped(t, ui.t(words)));
    if let Some(space) = key.head.space.clone() {
        let (go, name) = (ui.clone(), key.title.clone());
        column = column.child(
            button(ui.t("overview.browse"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || {
                    go.dispatch(Command::BrowseSpace {
                        space: space.clone(),
                        name: name.clone(),
                    });
                }),
        );
    }
    boxed(column)
}

/// The spaces and rooms of the page, where the room list is folded away and the page is the
/// only place that shows them.
fn listed(ui: &Ui, t: &Theme, key: &OverviewKey, mut body: Column) -> Column {
    if !key.spaces.is_empty() {
        let mut rows = Column::new().align(Align::Stretch);
        for space in &key.spaces {
            rows = rows.child(space_row(ui, t, space, key.width));
        }
        // The line under the name counts them already.
        body = body.child(section(t, ui.t("spaces.heading"), None, boxed(rows)));
    }
    // The rooms follow the filter of the list beside the page, as its rows do. The caption
    // says how many of them the filter leaves, and a filter that leaves none says so: "No
    // rooms in this space yet" was not true then. Unfiltered, the line under the name has
    // the count, and the caption repeated it.
    let count = (!key.filter.is_empty()).then(|| {
        ui.f(
            "overview.rooms_filtered",
            &[("shown", &key.rooms.len()), ("all", &key.all_rooms)],
        )
    });
    if !key.rooms.is_empty() {
        let mut rows = Column::new().align(Align::Stretch);
        // Where one room is muted, every row keeps the room for its bell at the end, so the
        // times and counts of all rows stand in one column.
        let quiet = key.rooms.iter().any(|room| room.muted);
        for room in &key.rooms {
            rows = rows.child(room_row(ui, t, room, key.width, quiet));
        }
        body = body.child(section(t, ui.t("spaces.rooms_heading"), count, boxed(rows)));
    } else if !key.filter.is_empty() && key.all_rooms > 0 {
        // The list beside the page says that nothing matches, with its way back to every
        // room, under the filter it is about. Here one muted line at the caption's edge says
        // why the section is empty: the same empty state again, centered under a caption at
        // the left, read as a second, different state.
        // The way back to every room stands under the line, as it does under the list's own
        // empty state: the line alone said what was wrong and not what to do.
        let clear_ui = ui.clone();
        let line = boxed(
            Column::new()
                .gap(space::xs())
                .align(Align::Start)
                .child(super::common::muted_wrapped(
                    t,
                    ui.n("overview.filter_hides", key.all_rooms as u64, &[]),
                ))
                // An outlined button, as the list's own empty state has it.
                .child(
                    button(ui.t("rooms.show_all"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || {
                            clear_ui.clear_room_filter();
                        }),
                ),
        );
        // "0 of 3" beside the caption only repeated the line under it.
        body = body.child(section(t, ui.t("spaces.rooms_heading"), None, line));
    } else if key.spaces.is_empty() {
        body = body.child(super::common::muted(t, ui.t("rooms.none_in_space")));
    }
    body
}

/// The page around `page`: the head over a scrolling column.
fn page_frame(
    ui: &Ui,
    t: &Theme,
    key: &OverviewKey,
    page: impl schnellui::widgets::View + 'static,
) -> AnyView {
    let title = if key.title.trim().is_empty() {
        ui.t("rooms.unnamed_space")
    } else {
        key.title.clone()
    };
    let track = ui.clone();
    boxed(
        Column::new()
            .fill()
            .align(Align::Stretch)
            // The head stays while the rows scroll under its rule, over the same column.
            .child(
                Row::new()
                    .align(Align::Start)
                    .child(
                        Flex::new()
                            .grow(GROW)
                            .basis(space::none())
                            .child(super::home::centered(
                                Column::new()
                                    .gap(space::m())
                                    .align(Align::Stretch)
                                    .child(head(ui, t, key, &title))
                                    .child(Divider::new()),
                            )),
                    )
                    .child(Column::new().width(size::GUTTER)),
            )
            .child(
                Flex::new()
                    .grow(GROW)
                    .basis(space::none())
                    .child(super::common::scroll_edges(
                        t.page,
                        Scroll::new()
                            .label(ui.f("overview.page", &[("name", &title)]))
                            .scrollbar(true)
                            .fit_width()
                            .stable_gutter(true)
                            .initial_offset(ui.scroll_start(&ui.inner.overview_scroll))
                            .on_scroll(move |y| track.inner.overview_scroll.set(y))
                            .child(page),
                    )),
            ),
    )
}

/// The head of the page: the picture of what is open, its name, what it is about and how
/// much is in it, then what the user may do with it.
fn head(ui: &Ui, t: &Theme, key: &OverviewKey, title: &str) -> AnyView {
    let about = &key.head;
    let muted = t.text_muted;
    // The name keeps a readable width: where it and the pin button do not fit on one line,
    // the button wraps under the name. Beside a long button in a narrow pane the name was
    // only "...".
    let mut words = Column::new().gap(space::xs()).align(Align::Stretch).child(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .min_height(size::ACTION)
            .wrap()
            .child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .min_width(crate::theme::HEADER_TITLE_MIN)
                    .child(
                        Text::new(title.to_owned())
                            .size(text::title())
                            .bold()
                            .ellipsis(),
                    ),
            )
            .child(head_buttons(ui, key)),
    );
    if let Some(topic) = about.topic.clone().filter(|s| !s.trim().is_empty()) {
        words = words.child(Text::new(topic).size(text::body()).wrap(WrapMode::Word));
    }
    words = words.child(
        Text::new(facts(ui, key))
            .size(text::caption())
            .wrap(WrapMode::Word)
            .reactive_attr(Attribute::Color, move || muted),
    );
    // The actions stand in the column of the name, under what it holds, so the head has
    // one left edge for its words and buttons. Under the arrows they started left of the
    // picture, out of line with everything over them.
    let words = words.child(
        Pad::insets(EdgeInsets {
            top: space::s(),
            ..EdgeInsets::default()
        })
        .child(actions(ui, t, key)),
    );
    // Back and forward stand in the row of the picture and the name, as they stand before
    // the title of Explore: on a row of their own they floated over the page. They are
    // centred on the picture, as the arrows of Explore are on its title.
    boxed(
        Row::new()
            .gap(space::l())
            .align(Align::Start)
            .child(
                Row::new()
                    .height(crate::theme::overview_face())
                    .align(Align::Center)
                    .child(super::settings::nav_buttons(ui, t, key.back, key.forward)),
            )
            .child(face(t, key, title))
            .child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(words),
            ),
    )
}

/// The picture of the open space in the rail's shape, a rounded square, or its initials on
/// its color. The homeserver has its host's initials.
fn face(t: &Theme, key: &OverviewKey, title: &str) -> AnyView {
    let edge = crate::theme::overview_face();
    let radius = (edge * crate::server::SPACE_CORNER).round();
    if let Some(thumb) = &key.head.avatar {
        // Cut at the rail's largest size, as the space's entry there is, so the corners
        // stay smooth when the picture is drawn smaller.
        let cut = crate::server::RAIL_PICTURE;
        let (rgba, width, height) = crate::pictures::rounded(
            &thumb.rgba,
            (thumb.width, thumb.height),
            (cut, cut),
            cut * crate::server::SPACE_CORNER,
        );
        return boxed(Image::from_rgba(width, height, rgba).size(edge, edge));
    }
    let ink = crate::theme::avatar_ink(t, &key.id);
    boxed(
        Stack::new()
            .size(edge, edge)
            .child(
                Panel::new()
                    .width(edge)
                    .height(edge)
                    .no_outline()
                    .radius(radius)
                    .surface(crate::theme::avatar_tint(t, &key.id)),
            )
            .child(
                Column::new()
                    .size(edge, edge)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .child(
                        Text::new(gacast_core::space_initials(title))
                            .size(text::lead())
                            .bold()
                            .reactive_attr(Attribute::Color, move || ink),
                    ),
            ),
    )
}

/// The line under the name: what is open, how many people are in it and how much it holds.
fn facts(ui: &Ui, key: &OverviewKey) -> String {
    let mut parts = vec![ui.t(if key.head.space.is_some() {
        "overview.space_value"
    } else {
        "overview.homeserver"
    })];
    if key.head.members > 0 {
        parts.push(ui.n("explore.members", key.head.members, &[]));
    }
    if !key.spaces.is_empty() {
        parts.push(ui.n("overview.spaces", key.spaces.len() as u64, &[]));
    }
    // All the rooms, whatever the list's filter leaves.
    if key.all_rooms > 0 {
        parts.push(ui.n("overview.rooms", key.all_rooms as u64, &[]));
    }
    let mut line = parts.remove(0);
    for part in parts {
        line = ui.f("overview.facts", &[("first", &line), ("rest", &part)]);
    }
    line
}

/// What the user may do with what is open, in words, in a row that wraps where the pane is
/// narrow. In a space: Invite and Add existing rooms where the space lets them, and New
/// room. On the homeserver: New room, the public rooms and the way to another space.
fn actions(ui: &Ui, t: &Theme, key: &OverviewKey) -> AnyView {
    let mut row = Row::new().wrap().gap(space::s()).align(Align::Center);
    let outline = |words: &str| button(ui.t(words)).appearance(ButtonAppearance::Outline);
    let Some(space) = key.head.space.clone() else {
        let (new_ui, explore_ui, add_ui) = (ui.clone(), ui.clone(), ui.clone());
        return boxed(
            row.child(button(ui.t("create.room.title")).on_click(move || new_ui.open_new_room()))
                .child(
                    outline("welcome.explore")
                        .on_click(move || explore_ui.dispatch(Command::OpenExplore)),
                )
                .child(outline("welcome.add").on_click(move || add_ui.open_add())),
        );
    };
    // The one filled button is the first thing the user may do here.
    let mut first = true;
    let mut add = |row: Row, words: &str, act: Box<dyn FnMut()>| {
        let made = button(ui.t(words)).on_click(act);
        let made = if first {
            made
        } else {
            made.appearance(ButtonAppearance::Outline)
        };
        first = false;
        row.child(made)
    };
    if key.head.can_invite {
        let (go, id) = (ui.clone(), space.clone());
        row = add(
            row,
            "invite.button",
            Box::new(move || go.open_space_invite(&id)),
        );
    }
    // Browse rooms is the first button of the list's title bar beside the page, under the
    // same name. A second one here made four buttons in a row for one space, and the two
    // did the same thing a few centimetres apart.
    if key.head.can_add {
        let (go, id) = (ui.clone(), space.clone());
        row = add(
            row,
            "space_children.add_title",
            Box::new(move || go.open_add_to_space(&id)),
        );
    }
    let go = ui.clone();
    row = add(
        row,
        "create.room.title",
        Box::new(move || go.open_new_room()),
    );
    // The space's settings close the row of what the user may do with it, as an icon with
    // its name as the tooltip. At the far end of the name's line the gear stood apart from
    // the title and from these buttons.
    let (go, id) = (ui.clone(), space);
    row = row.child(super::common::header_icon_button(
        t,
        ui.t("spaces.settings"),
        MdIcon::outlined("settings", outlined::ICON_SETTINGS),
        move || go.open_space_settings(&id),
    ));
    boxed(row)
}

/// The button at the end of the name's line: Pin to sidebar, for a space opened from the
/// homeserver's list. The space's settings stand with the actions under the name.
fn head_buttons(ui: &Ui, key: &OverviewKey) -> AnyView {
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(pin_button(ui, key)),
    )
}

/// Pins the open space to the sidebar: an outlined button at the end of the name's line, for
/// a space opened from the homeserver's list. A pinned space has its entry in the sidebar, and
/// that entry's menu takes it off: "Unpin from sidebar" here was the largest button of the
/// head, for something rarely done. A space of another server is always there and has no
/// button.
fn pin_button(ui: &Ui, key: &OverviewKey) -> AnyView {
    let Some((space, pinned)) = key.pin.clone().filter(|(_, pinned)| !pinned) else {
        return boxed(Column::new());
    };
    let click_ui = ui.clone();
    let button = button(ui.t(super::rooms::pin_words(pinned))).on_click(move || {
        click_ui.dispatch(Command::SetSpacePinned {
            space: space.clone(),
            pinned: !pinned,
            all: Vec::new(),
        });
    });
    boxed(button.appearance(ButtonAppearance::Outline))
}

/// A part of the page: its caption, with how many rows a filter leaves when one is set, then
/// the rows.
fn section(t: &Theme, title: String, count: Option<String>, body: AnyView) -> AnyView {
    let muted = t.text_muted;
    // Muted, as the group headings of the list beside the page are: in the text color the
    // same words read as a different kind of heading there and here.
    let mut caption = Row::new().gap(space::s()).align(Align::Center).child(
        Text::new(title)
            .size(text::caption())
            .bold()
            .reactive_attr(Attribute::Color, move || muted),
    );
    if let Some(count) = count {
        caption = caption.child(
            Text::new(count)
                .size(text::caption())
                .reactive_attr(Attribute::Color, move || muted),
        );
    }
    boxed(
        Column::new()
            .gap(space::s())
            .align(Align::Stretch)
            .child(caption)
            .child(body),
    )
}

/// A row of the page with the mark of `seed` in front of `name`.
fn row(t: &Theme, name: &str, seed: &str, unread: u32, width: u32) -> ListRow {
    let mut row = ListRow::new(name.to_owned())
        .width(width as f32)
        .height(size::row())
        .title_size(text::body())
        .title_bold(unread > 0)
        .meta_size(text::caption())
        .padding(space::s())
        .leading_mark(
            gacast_core::space_initials(name),
            crate::theme::avatar_tint(t, seed),
            crate::theme::avatar_ink(t, seed),
            size::row_mark(),
        )
        .leading_mark_text(text::body())
        .selected_radius(size::ROW_RADIUS);
    if unread > 0 {
        let (color, ink) = crate::theme::strong_fill(t.accent);
        row = row.trailing(badge(unread)).trailing_pill_ink(color, ink);
    }
    row
}

/// The row with the gap under it. Its control keeps the keyboard when a new message builds
/// the page again.
fn finish(ui: &Ui, t: &Theme, kept: &str, row: ListRow) -> AnyView {
    boxed(row_gap(space::xs()).child(AnyViewRef::new(
        ui.kept_ref(kept),
        boxed(ThemeProvider::new(crate::theme::list_rows(*t), row)),
    )))
}

fn space_row(ui: &Ui, t: &Theme, space: &HomeSpace, width: u32) -> AnyView {
    let name = if space.name.trim().is_empty() {
        ui.t("rooms.unnamed_space")
    } else {
        space.name.clone()
    };
    let kept = format!("overview/{}", space.id.as_str());
    let (click_ui, target) = (ui.clone(), space.id.clone());
    let mut row = row(t, &name, space.id.as_str(), space.unread, width)
        .value(ui.t("overview.space_value"))
        .on_click(move || click_ui.dispatch(Command::SelectSpace(target.clone())))
        .context_menu(
            schnellui::widgets::ContextMenu::new()
                .text_size(text::control())
                .row_height(crate::theme::menu_row()),
        )
        .context_menu_item(schnellui::widgets::ContextMenuItem::heading(name.clone()));
    let about = super::rooms::SpaceMenu {
        can_add: space.can_add,
        can_invite: space.can_invite,
        pinned: Some(space.pinned),
        mode: space.mode,
    };
    for item in super::rooms::space_items(ui, &space.id, &name, about, Vec::new()) {
        row = row.context_menu_item(item);
    }
    if let Some(thumb) = &space.avatar {
        let (rgba, width, height) = crate::ui::avatars::round_face(thumb, size::row_mark());
        row = row.leading_mark_picture(width, height, rgba);
    }
    // How many people are in it, where the server said so.
    let members = (space.members > 0).then(|| ui.n("explore.members", space.members, &[]));
    if let Some(members) = &members {
        row = row.meta(members.clone()).value(ui.f(
            "overview.facts",
            &[("first", &ui.t("overview.space_value")), ("rest", members)],
        ));
    }
    if !space.pinned {
        return finish(ui, t, &kept, row);
    }
    // A pin at the row's end says it has an entry in the sidebar too. The row says it in
    // words to a screen reader and under the pointer.
    let pinned = ui.t("spaces.pinned_value");
    let said = match &members {
        Some(members) => ui.f("overview.facts", &[("first", members), ("rest", &pinned)]),
        None => pinned.clone(),
    };
    let row = row
        .value(ui.f(
            "overview.facts",
            &[("first", &ui.t("overview.space_value")), ("rest", &said)],
        ))
        .tooltip(pinned)
        .end_room(size::glyph_small() + space::s());
    // A stack has no size of its own: the row's, with the gap under it.
    boxed(
        Stack::new()
            .size(width as f32, size::row() + space::xs())
            .child(finish(ui, t, &kept, row))
            .child(pin_mark(t)),
    )
}

/// A room of the page. The list beside it has what was said last, so here the line under
/// the name says what the list does not: the room's address and whether it is encrypted.
/// A room with a call names who is in it, as the list does. `quiet`: some room of the page is
/// muted, so this row keeps the room for the bell at its end too.
fn room_row(ui: &Ui, t: &Theme, room: &OverviewRoom, width: u32, quiet: bool) -> AnyView {
    let kept = format!("overview/{}", room.id.as_str());
    let (click_ui, target) = (ui.clone(), room.id.clone());
    let mut row = row(t, &room.name, room.id.as_str(), room.unread, width)
        .title_bold((room.unread > 0 || room.marked) && !room.muted)
        .on_click(move || click_ui.dispatch(Command::SelectRoom(target.clone())));
    // A muted room is quiet here as in the list beside the page: its count in a quiet pill,
    // and the struck bell at its end.
    if room.muted && room.unread > 0 {
        let (color, ink) = crate::theme::mark_tint(t, t.text_muted, t.page);
        row = row
            .trailing(badge(room.unread))
            .trailing_pill_ink(color, ink);
    }
    if quiet {
        row = row.end_room(size::glyph_small() + space::s());
    }
    if let Some(thumb) = &room.avatar {
        let (rgba, width, height) = crate::ui::avatars::round_face(thumb, size::row_mark());
        row = row.leading_mark_picture(width, height, rgba);
    }
    let mut said = Vec::new();
    if room.in_call > 0 {
        let marker = super::calls::row_marker(ui, room.in_call);
        said.push(marker.clone());
        row = row
            .height(crate::theme::row_title())
            .subtitle(marker)
            .subtitle_color(t.positive);
    } else {
        let lock = ui.t(if room.encrypted {
            "timeline.encrypted"
        } else {
            "timeline.not_encrypted"
        });
        // Whether it is encrypted, which the list beside the page does not say. The address
        // is for a screen reader only: drawn, it was a long grey id on every row.
        let line = match &room.alias {
            Some(alias) => ui.f("overview.facts", &[("first", alias), ("rest", &lock)]),
            None => lock.clone(),
        };
        said.push(line);
        row = row.height(crate::theme::row_title()).subtitle(lock);
    }
    if let Some(time) = &room.time {
        row = row.meta(time.clone());
    } else if room.unread > 0 {
        // No time over the count: it stands in the middle of the row, as high as the
        // picture. An empty time put it on the second line, a few pixels under the middle,
        // and it read as out of line.
        row = row.trailing_centered();
    } else if room.marked {
        // The marked dot sits beside a time; an empty one gives it its place.
        row = row.meta(" ".to_owned());
    }
    if room.unread == 0 && room.marked {
        // The mark the list beside the page has for a room set aside: a dot before the time.
        let marked = ui.t("rooms.marked_unread");
        said.push(marked.clone());
        row = row.meta_dot(super::rooms::marked_dot(t)).tooltip(marked);
    }
    if room.muted {
        said.push(ui.t("rooms.notify.muted_value"));
    }
    let mut value = said.remove(0);
    for part in said {
        value = ui.f("overview.facts", &[("first", &value), ("rest", &part)]);
    }
    let row = finish(ui, t, &kept, row.value(value));
    if !room.muted {
        return row;
    }
    // The mark hangs over the room the row keeps at its end, as in the room list.
    boxed(
        Row::new().align(Align::Stretch).child(row).child(
            Column::new()
                .width(space::none())
                .align(Align::End)
                .justify(Justify::Center)
                .child(end_mark(
                    MdIcon::outlined("notifications_off", outlined::ICON_NOTIFICATIONS_OFF),
                    t.text_muted,
                )),
        ),
    )
}

/// The pin at the end of a row whose space is pinned to the sidebar, over the row and as
/// high as it is. It is only drawn: the row carries the words. Filled, as a pin that holds
/// something: the outline read as a button to pin it. In the text color: small and grey it
/// read as a faint control that shows under the pointer, not as a state.
pub(super) fn pin_mark(t: &Theme) -> AnyView {
    end_mark(
        MdIcon::outlined_filled("push_pin", outlined::filled::ICON_PUSH_PIN),
        t.text,
    )
}

/// A small `glyph` in `color` at the end of a row, over the row and as high as it is, in the
/// room the row keeps there with `end_room`. It is only drawn: the row carries the words.
pub(super) fn end_mark(glyph: MdIcon, color: schnellui::scene::Color) -> AnyView {
    boxed(
        Row::new().align(Align::Center).justify(Justify::End).child(
            Pad::insets(EdgeInsets {
                right: space::s(),
                // The row keeps a gap under it.
                bottom: space::xs(),
                ..EdgeInsets::default()
            })
            .child(glyph.size(size::glyph_small()).color(color)),
        ),
    )
}
