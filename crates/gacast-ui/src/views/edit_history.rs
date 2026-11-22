//! The edit history of a message: every version its sender sent, newest first, each with
//! the time it was sent and its words drawn the way the timeline draws them.

use gacast_core::{EditHistoryState, Message};
use schnellui::widgets::{
    Align, AnyView, Attribute, Column, Row, Scroll, Spacer, Text, Theme, View,
};

use super::common::button;
use crate::theme::{dialog_body, size, space, text};
use crate::ui::{EditHistoryKey, Ui};

/// Names the tests look for.
pub mod names {
    pub const TITLE: &str = "Edit history";
    pub const LOADING: &str = "Loading edit history…";
    pub const FAILED: &str = "Could not load edit history";
    pub const ORIGINAL: &str = "Original";
    pub const VERSIONS: &str = "Versions";
    pub const CLOSE: &str = "Close";
}

pub(super) fn dialog(ui: &Ui, t: &Theme, key: &EditHistoryKey) -> AnyView {
    let (close_ui, dismiss_ui) = (ui.clone(), ui.clone());
    let muted = t.text_muted;
    let content: AnyView = match &key.state {
        // Loading and a failure stand in the list's place at the list's height, so Close
        // does not jump when the versions come.
        EditHistoryState::Loading => list_place(
            // The status line every other loading state uses.
            super::common::loading_line(t, ui.t("edit_history.loading")),
        ),
        EditHistoryState::Failed(why) => list_place(super::common::error_with_cause(
            t,
            &ui.t("edit_history.failed"),
            &ui.why(why),
        )),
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
            // The list height whatever the versions take, then it scrolls: one short
            // version leaves air, but Close stays where it was while loading. The title's
            // rule is over it already: only the rule under it, as other dialog lists have.
            super::common::scroll_under_title(
                schnellui::widgets::Flex::new()
                    .min_height(size::dialog_list())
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
    super::common::dialog_frame(ui, t, ui.t("edit_history.title"), body, move || {
        dismiss_ui.close_edit_history()
    })
}

/// `content` in the place of the versions' list: as tall as the list and its rule under it,
/// with the content at the top.
fn list_place(content: AnyView) -> AnyView {
    super::common::scroll_under_title(
        Column::new()
            .height(size::dialog_list())
            .align(Align::Stretch)
            .child(super::common::top_air(content)),
    )
}
