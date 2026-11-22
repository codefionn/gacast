//! The main pane while a server or a space is open and no room is: its spaces and its rooms,
//! to pick from. The list column beside it shows the same rooms; here they have the room to
//! say more.

use gacast_core::Command;
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Column, Divider, Flex, ListRow, Pad, Row, Scroll, Text, Theme, ThemeProvider,
};

use super::common::{boxed, row_gap};
use crate::format::badge;
use crate::theme::{GROW, size, space, text};
use crate::ui::{AnyViewRef, HomeSpace, OverviewKey, OverviewRoom, Ui};

/// The page: the spaces of the server, then the rooms of the open list.
pub(super) fn overview(ui: &Ui, t: &Theme, key: &OverviewKey) -> AnyView {
    // Another server or space starts at its top.
    if *ui.inner.overview_of.borrow() != key.id {
        ui.inner.overview_scroll.set(space::none());
        ui.inner.overview_of.replace(key.id.clone());
    }
    let mut body = Column::new().gap(space::xl()).align(Align::Stretch);
    if !key.spaces.is_empty() {
        let mut rows = Column::new().align(Align::Stretch);
        for space in &key.spaces {
            rows = rows.child(space_row(ui, t, space, key.width));
        }
        body = body.child(section(ui.t("spaces.heading"), boxed(rows)));
    }
    if !key.rooms.is_empty() {
        let mut rows = Column::new().align(Align::Stretch);
        for room in &key.rooms {
            rows = rows.child(room_row(ui, t, room, key.width));
        }
        body = body.child(section(ui.t("spaces.rooms_heading"), boxed(rows)));
    } else if key.spaces.is_empty() {
        body = body.child(super::common::muted(t, ui.t("rooms.none_in_space")));
    }
    let page = Pad::insets(EdgeInsets {
        top: space::m(),
        bottom: space::xxl(),
        ..EdgeInsets::default()
    })
    .child(super::home::centered(body));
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
                                    .child(
                                        Row::new()
                                            .height(size::ACTION)
                                            .gap(space::m())
                                            .align(Align::Center)
                                            .child(super::settings::nav_buttons(
                                                ui,
                                                t,
                                                key.back,
                                                key.forward,
                                            ))
                                            .child(
                                                Flex::new()
                                                    .grow(GROW)
                                                    .shrink(crate::theme::SHRINK)
                                                    .basis(space::none())
                                                    .min_width(space::none())
                                                    .child(
                                                        Text::new(title.clone())
                                                            .size(text::title())
                                                            .bold(),
                                                    ),
                                            )
                                            .child(pin_button(ui, key)),
                                    )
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

/// Pins the open space to the sidebar or takes it off, in words at the end of the head. A
/// space of another server is always there and has no button.
fn pin_button(ui: &Ui, key: &OverviewKey) -> AnyView {
    let Some((space, pinned)) = key.pin.clone() else {
        return boxed(Column::new());
    };
    let click_ui = ui.clone();
    boxed(
        super::common::button(ui.t(super::rooms::pin_words(pinned)))
            .appearance(schnellui::widgets::ButtonAppearance::Outline)
            .on_click(move || {
                click_ui.dispatch(Command::SetSpacePinned {
                    space: space.clone(),
                    pinned: !pinned,
                    all: Vec::new(),
                });
            }),
    )
}

fn section(title: String, body: AnyView) -> AnyView {
    boxed(
        Column::new()
            .gap(space::s())
            .align(Align::Stretch)
            .child(Text::new(title).size(text::caption()).bold())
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
        boxed(ThemeProvider::new(crate::theme::rows(*t), row)),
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
        .subtitle(ui.t("overview.space_value"))
        .height(crate::theme::row_title())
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
    for item in super::rooms::space_items(ui, &space.id, &name, about) {
        row = row.context_menu_item(item);
    }
    if let Some(thumb) = &space.avatar {
        let (rgba, width, height) = crate::ui::avatars::round_face(thumb, size::row_mark());
        row = row.leading_mark_picture(width, height, rgba);
    }
    if space.pinned {
        row = row.meta(ui.t("spaces.pinned_value"));
    }
    finish(ui, t, &kept, row)
}

fn room_row(ui: &Ui, t: &Theme, room: &OverviewRoom, width: u32) -> AnyView {
    let kept = format!("overview/{}", room.id.as_str());
    let (click_ui, target) = (ui.clone(), room.id.clone());
    let mut row = row(t, &room.name, room.id.as_str(), room.unread, width)
        .on_click(move || click_ui.dispatch(Command::SelectRoom(target.clone())));
    if let Some(thumb) = &room.avatar {
        let (rgba, width, height) = crate::ui::avatars::round_face(thumb, size::row_mark());
        row = row.leading_mark_picture(width, height, rgba);
    }
    // Who is in the call, else what was said last.
    if room.in_call > 0 {
        let marker = super::calls::row_marker(ui, room.in_call);
        row = row
            .height(crate::theme::row_title())
            .subtitle(marker.clone())
            .subtitle_color(t.positive)
            .value(marker);
    } else if let Some(line) = &room.line {
        row = row
            .height(crate::theme::row_title())
            .subtitle(line.clone())
            .value(line.clone());
    }
    if let Some(time) = &room.time {
        row = row.meta(time.clone());
    }
    finish(ui, t, &kept, row)
}
