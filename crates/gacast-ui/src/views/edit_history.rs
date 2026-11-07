//! The edit history of a message: every version its sender sent, newest first, each with
//! the time it was sent and its words drawn the way the timeline draws them.

use gacast_core::{EditHistoryState, Message};
use schnellui::widgets::{
    Align, AnyView, Attribute, Column, Dialog, Row, Scroll, Spacer, Text, Theme, View, WrapMode,
};

use super::common::{boxed, button, titled};
use crate::theme::{dialog_body, size, space, text};
use crate::ui::{EditHistoryKey, Ui};

/// Names the tests look for.
pub mod names {
    pub const TITLE: &str = "Edit history";
    pub const LOADING: &str = "Loading the versions…";
    pub const FAILED: &str = "The versions could not be loaded";
    pub const ORIGINAL: &str = "Original";
    pub const VERSIONS: &str = "Versions";
    pub const CLOSE: &str = "Close";
}

pub(super) fn dialog(ui: &Ui, t: &Theme, key: &EditHistoryKey) -> AnyView {
    let (close_ui, dismiss_ui) = (ui.clone(), ui.clone());
    let muted = t.text_muted;
    let content: AnyView = match &key.state {
        EditHistoryState::Loading => {
            // The status line every other loading state uses.
            super::common::loading_line(t, ui.t("edit_history.loading"))
        }
        EditHistoryState::Failed(why) => boxed(
            Column::new()
                .gap(space::xs())
                .child(super::common::error_line(t, &ui.t("edit_history.failed")))
                .child(
                    Text::new(ui.why(why))
                        .size(text::caption())
                        .wrap(WrapMode::Word)
                        .reactive_attr(Attribute::Color, move || muted),
                ),
        ),
        EditHistoryState::Loaded(versions) => {
            let mut list = Column::new()
                .align(Align::Stretch)
                .gap(space::m())
                .width(dialog_body());
            for (index, version) in versions.iter().enumerate() {
                let Some(item) = ui.edit_version_item(&key.item, index, version) else {
                    continue;
                };
                // A hairline between versions, so each reads as one entry.
                if index > 0 {
                    list = list.child(schnellui::widgets::Divider::new());
                }
                let mut line = Row::new().gap(space::s()).align(Align::Center).child(
                    Text::new(
                        ui.m(&Message::new("edit_history.byline")
                            .with("name", key.sender.clone())
                            .with("time", ui.date_time(version.timestamp_ms))),
                    )
                    .size(text::caption())
                    .reactive_attr(Attribute::Color, move || muted),
                );
                // The newest version is what the room shows now.
                if index == 0 && !version.original {
                    line = line.child(
                        // Which version this is, the line's news: bold in the text ink.
                        Text::new(ui.t("edit_history.current"))
                            .size(text::caption())
                            .bold(),
                    );
                }
                if version.original {
                    line = line.child(
                        // Which version this is, the line's news: bold in the text ink.
                        Text::new(ui.t("edit_history.original"))
                            .size(text::caption())
                            .bold(),
                    );
                }
                list = list.child(
                    Column::new()
                        .gap(space::xs())
                        .child(line)
                        .child(super::timeline::plain_body(ui, t, &item)),
                );
            }
            // As tall as the versions, up to the list height, then it scrolls. The title's
            // rule is over it already: only the rule under it, as other dialog lists have.
            super::common::scroll_under_title(
                schnellui::widgets::Flex::new()
                    .max_height(size::dialog_list())
                    .child(
                        Scroll::new()
                            .label(ui.t("edit_history.versions"))
                            .scrollbar(true)
                            .fit_width()
                            .min_width(dialog_body())
                            .child(
                                schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                                    top: space::s(),
                                    bottom: space::m(),
                                    ..schnellui::layout::EdgeInsets::default()
                                })
                                .child(list),
                            ),
                    ),
            )
        }
    };
    let body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        .child(content)
        .child(Row::new().width(dialog_body()).child(Spacer::new()).child(
            // The one way out: filled, as every dialog's only button is.
            button(ui.t("dialog.close")).on_click(move || close_ui.close_edit_history()),
        ));
    boxed(
        Dialog::new(ui.t("edit_history.title"))
            .undecorated()
            .backdrop(crate::theme::scrim(t))
            .modal()
            .non_fixed()
            .width(size::dialog())
            .padding(space::l())
            .child(titled(ui.t("edit_history.title"), body))
            .on_dismiss(move || dismiss_ui.close_edit_history()),
    )
}
