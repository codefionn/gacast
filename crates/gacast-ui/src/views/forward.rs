//! The Forward dialog: the message that goes, a filter, and the joined rooms. A click on a
//! room picks it and Forward sends the copy there, so a slip of the pointer sends nothing;
//! the dialog closes once the copy is in that room's send queue.

use gacast_core::ForwardState;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, ListRow, Panel, Row, Scroll, Spacer, Text,
    TextInput, Theme, View as _, WrapMode,
};

use super::common::{body_wrapped, boxed, button};
use crate::theme::{dialog_body, size, space, text};
use crate::ui::{AnyViewRef, ForwardKey, ForwardRowsKey, Ui};

/// Names the tests look for.
pub mod names {
    pub const TITLE: &str = "Forward message";
    pub const FILTER: &str = "Find a room";
    pub const ROOMS: &str = "Rooms";
    pub const NO_ROOMS: &str = "No room matches";
    pub const FAILED: &str = "The message could not be forwarded";
    /// The mark on a room that would get the copy unencrypted.
    pub const NOT_ENCRYPTED: &str = "Not encrypted";
    /// The button that sends the copy to the picked room.
    pub const SEND: &str = "Forward";

    /// The status line while the copy goes to `room`.
    pub fn sending(room: &str) -> String {
        format!("Forwarding to {room}…")
    }
}

pub(super) fn dialog(ui: &Ui, t: &Theme, key: &ForwardKey) -> AnyView {
    let (input_ui, close_ui, dismiss_ui, send_ui, submit_ui) =
        (ui.clone(), ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let pick = ui.inner.sig.forward_pick;
    let sending = matches!(key.state, ForwardState::Sending(_));
    let rows_key = ui.forward_rows_key();
    let rows = ui.inner.regions.forward_rows.begin(rows_key.clone());
    let mut body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        .child(body_wrapped(ui.t("forward.about")));
    if !key.excerpt.trim().is_empty() {
        body = body.child(
            Panel::new()
                .padding(space::s())
                .radius(size::ROW_RADIUS)
                .no_outline()
                .surface(t.surface_muted)
                .child(
                    Text::new(key.excerpt.clone())
                        .size(text::body())
                        .wrap(WrapMode::Word),
                ),
        );
    }
    body = body
        .child(
            TextInput::new(ui.forward_filter())
                .hint(ui.t("forward.filter"))
                .text_size(text::body())
                .height(size::field())
                .width(dialog_body())
                .on_input(move |typed| input_ui.set_forward_filter(typed))
                // Enter forwards to the picked room, which a filter with one match picks.
                .on_submit(move || {
                    if !sending {
                        submit_ui.forward_picked();
                    }
                })
                // While the copy goes the room is chosen: the filter and the list wait.
                .reactive_attr(Attribute::Disabled, move || sending),
        )
        // As tall as the rooms the filter leaves, up to the list's height, then it scrolls:
        // a fixed height left one match, or the line that none matched, over a blank box.
        .child(super::common::scroll_frame(
            schnellui::widgets::Flex::new()
                .max_height(crate::theme::forward_list(ui.inner.window.get().1))
                .child(
                    Scroll::new()
                        .label(ui.t("forward.rooms"))
                        .scrollbar(true)
                        .fit_width()
                        .min_width(dialog_body())
                        .child(AnyViewRef::new(rows, forward_rows(ui, t, &rows_key))),
                ),
        ));
    // One line under the list always says what Forward will do: nothing yet, which room the
    // copy goes to, that it is on its way, or what failed. A disabled Forward with nothing
    // beside it did not say why, and a line that came only with a failure moved the buttons.
    match &key.state {
        ForwardState::Picking => {
            let (status_ui, muted) = (ui.clone(), t.text_muted);
            body = body.child(
                Row::new()
                    .min_height(size::status_line())
                    .align(Align::Center)
                    .child(
                        Text::dynamic(move || match pick.get() {
                            None => status_ui.t("forward.pick_first"),
                            Some(room) => {
                                let name = status_ui.with_state(|s| {
                                    s.rooms.iter().find(|r| r.id == room).map_or_else(
                                        || room.as_str().to_owned(),
                                        |r| r.name.clone(),
                                    )
                                });
                                status_ui.f("forward.goes_to", &[("room", &name)])
                            }
                        })
                        .size(text::caption())
                        .wrap(WrapMode::Word)
                        .role(schnellui::a11y::Role::Status)
                        .reactive_attr(Attribute::Color, move || muted),
                    ),
            );
        }
        ForwardState::Sending(room) => {
            let name = ui.with_state(|s| {
                s.rooms
                    .iter()
                    .find(|r| r.id == *room)
                    .map_or_else(|| room.as_str().to_owned(), |r| r.name.clone())
            });
            body = body.child(super::common::loading_line(
                t,
                ui.f("forward.sending", &[("room", &name)]),
            ));
        }
        ForwardState::Failed(why) => {
            // What failed and why as one block; the reason is a sentence of its own, as
            // after every failed action.
            body = body.child(super::common::error_with_cause(
                t,
                &ui.t("forward.failed"),
                &super::message::sentence(&ui.m(why)),
            ));
        }
    }
    let body = body.child(
        schnellui::widgets::Row::new()
            .gap(space::s())
            .width(dialog_body())
            .child(Spacer::new())
            .child(
                // While the copy goes, closing the dialog no longer stops it: the button says
                // Close, not Cancel.
                button(ui.t(if sending {
                    "dialog.close"
                } else {
                    "dialog.cancel"
                }))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || close_ui.close_forward()),
            )
            .child(
                // After a failure the same button sends again, and says so.
                button(ui.t(if matches!(key.state, ForwardState::Failed(_)) {
                    "forward.retry"
                } else {
                    "forward.send"
                }))
                .on_click(move || {
                    if !sending {
                        send_ui.forward_picked();
                    }
                })
                .reactive_attr(Attribute::Disabled, move || sending || pick.get().is_none()),
            ),
    );
    super::common::dialog_frame(ui, t, ui.t("forward.title"), body, move || {
        dismiss_ui.close_forward()
    })
}

/// The joined rooms the filter leaves, one row each. A room that is not encrypted says so, so
/// the user sees before the click that the copy goes there in the clear. A click picks the
/// room; the picked one has the selection fill.
pub(super) fn forward_rows(ui: &Ui, t: &Theme, key: &ForwardRowsKey) -> AnyView {
    let mut list = Column::new().align(Align::Start);
    // Nothing left: said in the middle of the list, with what to try next, as the room
    // list's filter says it.
    if key.rooms.is_empty() {
        let ink = t.text_muted;
        // As tall as a few rows, the words in its middle, so the dialog keeps most of its
        // height while the filter matches nothing and the line has air above and under it.
        return boxed(
            schnellui::widgets::Column::new()
                .width(crate::theme::dialog_form())
                .height(crate::theme::forward_empty())
                .gap(space::s())
                .align(Align::Center)
                .justify(schnellui::widgets::Justify::Center)
                .child(
                    schnellui::widgets::Text::new(
                        ui.f("forward.no_rooms", &[("term", &ui.forward_filter().trim())]),
                    )
                    .size(text::body())
                    .role(schnellui::a11y::Role::Status),
                )
                .child(
                    schnellui::widgets::Text::new(ui.t("forward.no_rooms_hint"))
                        .size(text::caption())
                        .reactive_attr(schnellui::widgets::Attribute::Color, move || ink),
                ),
        );
    }
    // The rows end before the strip of the list's scrollbar only when the list scrolls, so a
    // tag at their right edge stays whole. A list that fits has no scrollbar, and its picked
    // row's fill runs to the list's edge as the rule above it does.
    let dms = key.rooms.iter().filter(|(_, _, _, dm, _)| *dm).count();
    // A heading over the direct messages and one over the rooms when both are there.
    let groups = 1 + usize::from(dms > 0 && dms < key.rooms.len());
    let tall = (key.rooms.len() + groups) as f32 * size::field();
    let row_width = if tall > crate::theme::forward_list(ui.inner.window.get().1) {
        dialog_body() - size::GUTTER
    } else {
        dialog_body()
    };
    // Direct messages and rooms under their own headings, as the extension grants have them.
    let mut group = None;
    for (room, name, encrypted, dm, seed) in &key.rooms {
        if group != Some(*dm) {
            group = Some(*dm);
            list =
                list.child(
                    // A group's heading is as tall as a row, its words at the row's foot, so it
                    // stands clear of the rows above it and the list is whole rows at every
                    // stop: the area under it ends between two rows, not through an avatar.
                    schnellui::widgets::Row::new()
                        .height(size::field())
                        .align(Align::End)
                        .child(
                            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                                left: space::s(),
                                bottom: space::xs(),
                                ..schnellui::layout::EdgeInsets::default()
                            })
                            .child(super::common::label_line(
                                ui.t(if *dm { "forward.dms" } else { "forward.rooms" }),
                            )),
                        ),
                );
        }
        let (pick_ui, room) = (ui.clone(), room.clone());
        let busy = key.busy;
        let mut row = ListRow::new(name.clone())
            .width(row_width)
            .height(size::field())
            .leading_mark(
                gacast_core::space_initials(name),
                crate::theme::avatar_tint(t, seed),
                crate::theme::avatar_ink(t, seed),
                size::row_mark(),
            )
            .leading_mark_text(text::caption())
            .padding(space::s())
            .title_size(text::body())
            .meta_size(text::caption())
            .selected(key.picked.as_ref() == Some(&room));
        // The picked room also has the room list's bar at its left edge: the fill alone read
        // as the pointer's hover.
        if key.picked.as_ref() == Some(&room) {
            row = row.accent_bar(t.accent);
        }
        // A warning, not a detail: the copy goes there in the clear.
        if !encrypted {
            let (fill, ink) = crate::theme::clear_room_pill(t);
            row = row
                .trailing(ui.t("forward.not_encrypted"))
                .trailing_pill_ink(fill, ink);
        }
        // The picked room has the room list's selection fill, as every picked row has.
        list = list.child(schnellui::widgets::ThemeProvider::new(
            crate::theme::rows(*t),
            row.on_click(move || {
                if !busy {
                    pick_ui.pick_forward_room(&room);
                }
            }),
        ));
    }
    boxed(list)
}
