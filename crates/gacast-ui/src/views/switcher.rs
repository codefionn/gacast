//! The Go to dialog: one field and the rooms it finds, in every list of the account. Enter
//! opens the picked room, a click opens any row, and Escape closes the dialog.

use schnellui::widgets::{
    Align, AnyView, Attribute, Column, ListRow, Text, TextInput, Theme, View as _,
};

use super::common::boxed;
use crate::format::badge;
use crate::theme::{dialog_body, size, space, text};
use crate::ui::{AnyViewRef, SwitchRowsKey, Ui};

/// Names the tests look for.
pub mod names {
    pub const TITLE: &str = "Go to";
    pub const FILTER: &str = "Find a room or person";
}

pub(super) fn dialog(ui: &Ui, t: &Theme) -> AnyView {
    let (input_ui, submit_ui, dismiss_ui) = (ui.clone(), ui.clone(), ui.clone());
    let rows_key = ui.switch_rows_key();
    let rows = ui.inner.regions.switch_rows.begin(rows_key.clone());
    let muted = t.text_muted;
    let field = TextInput::new(ui.switch_filter())
        .hint(ui.t("switcher.filter"))
        .text_size(text::body())
        .height(size::field())
        .width(dialog_body())
        .on_input(move |typed| input_ui.set_switch_filter(typed))
        .on_submit(move || submit_ui.switch_open_picked());
    let body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        .child(AnyViewRef::new(ui.kept_ref(crate::ui::SWITCH_FOCUS), field))
        // As tall as the most rows it shows, so the line under it stays put while the user
        // types.
        .child(
            Column::new()
                .align(Align::Stretch)
                .min_height(
                    crate::theme::switch_row()
                        * crate::theme::switch_rows(ui.inner.window.get().1) as f32,
                )
                .child(AnyViewRef::new(rows, switch_rows(ui, t, &rows_key))),
        )
        .child(
            Text::new(ui.t("switcher.keys"))
                .size(text::caption())
                .reactive_attr(Attribute::Color, move || muted),
        );
    super::common::dialog_frame(ui, t, ui.t("switcher.title"), body, move || {
        dismiss_ui.close_switcher();
    })
}

/// The rooms the field finds, one row each: the name over the list it is in, and what is new
/// in it. The picked row, the one Enter opens, has the room list's selection.
pub(super) fn switch_rows(ui: &Ui, t: &Theme, key: &SwitchRowsKey) -> AnyView {
    let mut list = Column::new().align(Align::Stretch);
    if key.rows.is_empty() {
        let muted = t.text_muted;
        let words = if key.typed.trim().is_empty() {
            ui.t("switcher.none")
        } else {
            ui.f("switcher.no_match", &[("term", &key.typed.trim())])
        };
        return boxed(
            list.child(
                Text::new(words)
                    .size(text::body())
                    .reactive_attr(Attribute::Color, move || muted),
            ),
        );
    }
    for (at, row) in key.rows.iter().enumerate() {
        let picked = at == key.pick;
        let (go, id) = (ui.clone(), row.id.clone());
        let mut line = ListRow::new(row.name.clone())
            .width(dialog_body())
            .height(crate::theme::row_title())
            .padding(space::s())
            .leading_mark(
                gacast_core::space_initials(&row.name),
                crate::theme::avatar_tint(t, &row.seed),
                crate::theme::avatar_ink(t, &row.seed),
                size::row_mark(),
            )
            .leading_mark_text(text::caption())
            .title_size(text::body())
            .meta_size(text::caption())
            .subtitle(row.place.clone())
            .selected(picked);
        if picked {
            line = line.accent_bar(t.accent);
        }
        if row.unread > 0 {
            let (fill, ink) = crate::theme::strong_fill(t.accent);
            line = line
                .trailing(badge(row.unread))
                .trailing_pill_ink(fill, ink);
        }
        // Each row in a slot of one height, so the list is as tall as its slots say and the
        // dialog keeps its height while the field narrows the rows.
        list = list.child(
            Column::new()
                .align(Align::Stretch)
                .height(crate::theme::switch_row())
                .child(schnellui::widgets::ThemeProvider::new(
                    crate::theme::list_rows(*t),
                    line.on_click(move || go.switch_to(&id)),
                )),
        );
    }
    boxed(list)
}
