//! The Forward dialog: the message that goes, a filter, and the joined rooms. A click on a
//! room picks it and Forward sends the copy there, so a slip of the pointer sends nothing;
//! the dialog closes once the copy is in that room's send queue.

use gacast_core::ForwardState;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, ListRow, Panel, Row, Scroll, Spacer, Text,
    TextInput, Theme, View as _, WrapMode,
};

use schnellui_icons_md::{MdIcon, outlined};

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
        // Whose words they are over the words, in the sender's color, as a reply's quote has
        // them: the words alone did not say who the copy quotes.
        let mut quote = Column::new().gap(space::xs()).align(Align::Stretch);
        if let Some((name, seed)) = &key.sender {
            quote = quote.child(
                Text::new(name.clone())
                    .size(text::caption())
                    .bold()
                    .ellipsis()
                    .reactive_attr(Attribute::Color, {
                        let ink = crate::theme::sender_ink(t, seed);
                        move || ink
                    }),
            );
        }
        body = body.child(
            Panel::new()
                .padding(space::s())
                .radius(size::ROW_RADIUS)
                .no_outline()
                .surface(t.surface_muted)
                .child(
                    quote.child(
                        Text::new(key.excerpt.clone())
                            .size(text::body())
                            .wrap(WrapMode::Word),
                    ),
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
        // One height whatever the filter leaves, so the status line and the buttons under it
        // stay where they are while the user types: a list as tall as its matches moved
        // Forward by a few rows with every letter. More rooms scroll.
        .child(super::common::scroll_frame(
            // Air under the last row inside the scroll, so a list scrolled to its end does not
            // end on the rule: rows flush against it read as cut off, with more under the
            // rule. The list keeps its height, so the dialog still fits a short window.
            schnellui::widgets::Flex::new()
                .min_height(crate::theme::forward_list(ui.inner.window.get().1))
                .max_height(crate::theme::forward_list(ui.inner.window.get().1))
                .child(
                    Scroll::new()
                        .label(ui.t("forward.rooms"))
                        .scrollbar(true)
                        .fit_width()
                        .min_width(dialog_body())
                        .child(
                            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                                bottom: crate::theme::forward_list_air(),
                                ..schnellui::layout::EdgeInsets::default()
                            })
                            .child(AnyViewRef::new(rows, forward_rows(ui, t, &rows_key))),
                        ),
                ),
        ));
    // The words beside the buttons always say what Forward will do: nothing yet, which room
    // the copy goes to, or that it is on its way. A disabled Forward with nothing beside it
    // did not say why. They share the buttons' row: a band of their own over the buttons
    // stood empty, or held one short line, in most states. A failure, a headline and its
    // reason, takes the width over the buttons instead: beside them it wrapped to a column
    // of short lines.
    let mut failure = None;
    let status: AnyView = match &key.state {
        ForwardState::Picking => {
            let (status_ui, muted) = (ui.clone(), t.text_muted);
            let matches = ui.inner.sig.forward_matches;
            boxed(
                Row::new()
                    .min_height(size::status_line())
                    .align(Align::Center)
                    .child(
                        Text::dynamic(move || match pick.get() {
                            // Nothing to pick in an empty list: the list says why.
                            None if !matches.get() => String::new(),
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
            )
        }
        ForwardState::Sending(room) => {
            let name = ui.with_state(|s| {
                s.rooms
                    .iter()
                    .find(|r| r.id == *room)
                    .map_or_else(|| room.as_str().to_owned(), |r| r.name.clone())
            });
            // Close stands where Cancel stood: the line under the spinner says that closing
            // the dialog does not stop the copy, so Close is not read as Cancel.
            let muted = t.text_muted;
            boxed(
                Column::new()
                    .align(Align::Stretch)
                    .child(super::common::loading_line(
                        t,
                        ui.f("forward.sending", &[("room", &name)]),
                    ))
                    // Under the words, past the spinner and its gap, as a failure's reason
                    // stands under its headline.
                    .child(
                        schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                            left: crate::theme::forward_note_indent(),
                            ..schnellui::layout::EdgeInsets::default()
                        })
                        .child(
                            Text::new(ui.t("forward.sending_note"))
                                .size(text::caption())
                                .wrap(WrapMode::Word)
                                .reactive_attr(Attribute::Color, move || muted),
                        ),
                    ),
            )
        }
        // What failed and why as one block; the reason is a sentence of its own, as after
        // every failed action.
        ForwardState::Failed(why) => {
            failure = Some(super::common::error_with_cause(
                t,
                &ui.t("forward.failed"),
                &super::message::sentence(&ui.m(why)),
            ));
            boxed(Spacer::new())
        }
    };
    if let Some(failure) = failure {
        body = body.child(failure);
    }
    // Forward and Try again take one width, the longer label's, so after a failure Cancel
    // stays where the pointer left it.
    let send_width = crate::theme::swapping_button(
        [ui.t("forward.send"), ui.t("forward.retry")]
            .iter()
            .map(|label| label.chars().count())
            .max()
            .unwrap_or_default(),
    );
    let body = body.child(
        schnellui::widgets::Row::new()
            .gap(space::s())
            .width(dialog_body())
            .align(Align::Center)
            .child(
                schnellui::widgets::Flex::new()
                    .grow(crate::theme::GROW)
                    .shrink(crate::theme::SHRINK)
                    .min_width(space::none())
                    .child(status),
            )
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
            .child(if sending {
                // While the copy goes Forward has done its work: a greyed Forward beside Close
                // left it open whether it still runs. The line over the buttons says it does.
                super::common::nothing()
            } else {
                // After a failure the same button sends again, and says so.
                boxed(
                    button(ui.t(if matches!(key.state, ForwardState::Failed(_)) {
                        "forward.retry"
                    } else {
                        "forward.send"
                    }))
                    .width(send_width)
                    .on_click(move || send_ui.forward_picked())
                    .reactive_attr(Attribute::Disabled, move || pick.get().is_none()),
                )
            }),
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
    // list's filter says it. A filter that matches nothing has a button that empties it; an
    // account with no other room says that instead, since no filter is to blame.
    if key.rooms.is_empty() {
        let ink = t.text_muted;
        let filter = ui.forward_filter();
        let typed = !filter.trim().is_empty();
        let (line, hint) = if typed {
            (
                ui.f("forward.no_rooms", &[("term", &filter.trim())]),
                ui.t("forward.no_rooms_hint"),
            )
        } else {
            (ui.t("forward.none"), ui.t("forward.none_hint"))
        };
        // As tall as the list less the air the scroll adds under its rows, the words in its
        // middle, so the dialog keeps its height while the filter matches nothing and the
        // list has nothing to scroll: the air on top of the list's height gave the empty list
        // a scrollbar as tall as the list.
        // A muted glass over the words, as the search panel has when nothing matches, so the
        // block reads as the list's state and not as words left in a blank box.
        let glyph = if typed {
            MdIcon::outlined("search_off", outlined::ICON_SEARCH_OFF)
        } else {
            MdIcon::outlined("forum", outlined::ICON_FORUM)
        };
        let mut column = schnellui::widgets::Column::new()
            .width(crate::theme::dialog_form())
            .height(
                crate::theme::forward_list(ui.inner.window.get().1)
                    - crate::theme::forward_list_air(),
            )
            .gap(space::s())
            .align(Align::Center)
            .justify(schnellui::widgets::Justify::Center)
            .child(glyph.size(size::icon()).color(ink))
            .child(
                schnellui::widgets::Text::new(line)
                    .size(text::body())
                    .role(schnellui::a11y::Role::Status),
            )
            .child(
                schnellui::widgets::Text::new(hint)
                    .size(text::caption())
                    .reactive_attr(schnellui::widgets::Attribute::Color, move || ink),
            );
        if typed {
            let clear_ui = ui.clone();
            column = column.child(super::common::link_action(
                super::common::button(ui.t("forward.clear_filter"))
                    .on_click(move || clear_ui.clear_forward_filter()),
            ));
        }
        return boxed(column);
    }
    // The rows end before the strip of the list's scrollbar only when the list scrolls, so a
    // tag at their right edge stays whole. A list that fits has no scrollbar, and its picked
    // row's fill runs to the list's edge as the rule above it does.
    let dms = key.rooms.iter().filter(|(_, _, _, dm, _)| *dm).count();
    // A heading over the direct messages and one over the rooms when both are there.
    let groups = 1 + usize::from(dms > 0 && dms < key.rooms.len());
    // The air under the last row counts too: without it a list a little taller than its
    // place scrolled with rows that still ran under the scrollbar.
    let tall = (key.rooms.len() + groups) as f32 * size::field() + crate::theme::forward_list_air();
    let row_width = if tall > crate::theme::forward_list(ui.inner.window.get().1) {
        crate::theme::forward_row_scrolling()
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
        let picked = key.picked.as_ref() == Some(&room);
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
            .selected(picked);
        // The picked room also has the room list's bar at its left edge: the fill alone read
        // as the pointer's hover. While the copy goes it steps back with the rest of the
        // list, in the muted ink.
        if picked {
            row = row.accent_bar(if busy { t.text_muted } else { t.accent });
        }
        // A warning, not a detail: the copy goes there in the clear.
        if !encrypted {
            let (fill, ink) = crate::theme::clear_room_pill(t);
            row = row
                .trailing(ui.t("forward.not_encrypted"))
                .trailing_pill_ink(fill, ink);
        }
        // The picked room has the room list's selection fill, as every picked row has. While
        // the copy goes the rooms take no click, and their names are in the muted ink so the
        // list reads as done with: in full ink it looked as open to a pick as before.
        // The picked row's fill goes grey too: in the selection's blue it still looked open
        // to a change of mind while the rest of the list was done with.
        let mut look = crate::theme::rows(*t);
        if busy {
            look.text = look.text_muted;
            look.selection = look.surface_muted;
        }
        list = list.child(schnellui::widgets::ThemeProvider::new(
            look,
            row.on_click(move || {
                if !busy {
                    pick_ui.pick_forward_room(&room);
                }
            }),
        ));
    }
    boxed(list)
}
