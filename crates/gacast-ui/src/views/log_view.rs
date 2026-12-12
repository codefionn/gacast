//! The log viewer of Settings > General: the lines the app logged in a span, narrowed to a
//! level and to words, newest at the bottom, and Copy for what it shows. The lines stay on
//! this device unless the user pastes them somewhere.

use gacast_core::{LogEntry, LogLevel};
use schnellui::widgets::{
    Align, AnyView, Attribute, Column, Dropdown, DropdownOption, Flex, Justify, RichDoc, RichSpan,
    RichText, Row, Scroll, SpanStyle, Text, TextInput, Theme, View as _,
};

use super::common::{boxed, button, error_line, muted, status_line};
use crate::theme::{size, space, text};
use crate::ui::{
    AnyViewRef, LOG_LEVELS, LOG_ROWS_MOST, LOG_SPANS, LogMenu, LogNote, LogRowsKey, LogViewKey,
    LogViewState, Ui, log_level_name, log_span_name,
};

/// Names the tests look for.
pub mod names {
    pub const TITLE: &str = "Logs";
    pub const SHOW: &str = "Show logs";
    pub const SPAN: &str = "How far back";
    pub const LEVEL: &str = "Lines to show";
    pub const FILTER: &str = "Filter by words or module";
    pub const LINES: &str = "Log lines";
    pub const COPY: &str = "Copy shown lines";
    pub const RELOAD: &str = "Reload";
    pub const LOADING: &str = "Reading the log…";
    pub const NO_MATCH: &str = "No line matches.";
    pub const CLEAR: &str = "Clear filter";
}

/// The kept references of the two menus, so a rebuilt dialog keeps the keyboard on them.
const SPAN_KEY: &str = "logs/span";
const LEVEL_KEY: &str = "logs/level";

pub(super) fn dialog(ui: &Ui, t: &Theme, key: &LogViewKey) -> AnyView {
    let window = ui.inner.window.get();
    let width = crate::theme::log_dialog(window);
    let body_width = crate::theme::viewer_body(width);
    let list_height = crate::theme::log_list(window.1);
    let (input_ui, close_ui, dismiss_ui, copy_ui, reload_ui) =
        (ui.clone(), ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let loaded = matches!(key.state, LogViewState::Loaded { .. });
    let controls = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .width(body_width)
        .child(span_menu(ui, key))
        .child(level_menu(ui, key))
        .child(
            Flex::new()
                .grow(crate::theme::GROW)
                .shrink(crate::theme::SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(
                    TextInput::new(ui.log_filter())
                        .hint(ui.t("logs.filter"))
                        .text_size(text::body())
                        .height(size::field())
                        .on_input(move |typed| input_ui.set_log_filter(typed)),
                ),
        );
    // Loading and a failure stand where the lines go, as tall as they are, so the buttons do
    // not move when the lines come.
    let place: AnyView = match &key.state {
        LogViewState::Loading => in_place(
            list_height,
            super::common::loading_line(t, ui.t("logs.loading")),
        ),
        LogViewState::Failed(why) => in_place(list_height, error_line(t, &ui.why(why))),
        LogViewState::Loaded { .. } => {
            let rows_key = ui.log_rows_key();
            let rows = ui.inner.regions.log_rows.begin(rows_key.clone());
            boxed(AnyViewRef::new(rows, log_rows(ui, t, &rows_key)))
        }
    };
    let note: AnyView = match &key.note {
        LogNote::Copied => status_line(t, &ui.t("settings.logs.copied")),
        LogNote::Failed(why) => error_line(t, &ui.why(why)),
        _ => super::common::nothing(),
    };
    let footer = super::common::dialog_footer(
        body_width,
        Some(boxed(
            super::common::link_action(button(ui.t("logs.reload")))
                .on_click(move || reload_ui.reload_logs(None)),
        )),
        vec![
            note,
            boxed(
                super::common::cancel_button(ui.t("dialog.close"))
                    .on_click(move || close_ui.close_log_viewer()),
            ),
            boxed(
                button(ui.t("logs.copy"))
                    .disabled(!loaded)
                    .on_click(move || copy_ui.copy_log_lines()),
            ),
        ],
    );
    let body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(body_width)
        .child(super::common::body_wrapped(ui.t("logs.about")))
        .child(controls)
        .child(place)
        .child(footer);
    let title = ui.t("logs.title");
    boxed(
        super::common::dialog_shell_wide(ui, t, title.clone(), width)
            .max_width(width)
            .child(super::common::titled(title, body))
            .on_dismiss(move || dismiss_ui.close_log_viewer()),
    )
}

/// The menu of how far back the lines go. A pick reads the log again.
fn span_menu(ui: &Ui, key: &LogViewKey) -> AnyView {
    let open = key.menu == Some(LogMenu::Span);
    let toggle_ui = ui.clone();
    let mut menu = Dropdown::new(ui.t("settings.logs.span"))
        .open(open)
        .text_size(text::body())
        .min_height(size::field())
        .on_toggle(move || toggle_ui.toggle_log_menu(LogMenu::Span));
    for minutes in LOG_SPANS {
        let pick_ui = ui.clone();
        let on = minutes == key.minutes;
        menu = menu.option(
            DropdownOption::new(ui.t(log_span_name(minutes)))
                .selected(on)
                .on_select(move || {
                    if on {
                        pick_ui.toggle_log_menu(LogMenu::Span);
                    } else {
                        pick_ui.reload_logs(Some(minutes));
                    }
                }),
        );
    }
    boxed(crate::ui::DropdownRef(menu, ui.kept_ref(SPAN_KEY)))
}

/// The menu of the least a line must matter to show.
fn level_menu(ui: &Ui, key: &LogViewKey) -> AnyView {
    let open = key.menu == Some(LogMenu::Level);
    let toggle_ui = ui.clone();
    let mut menu = Dropdown::new(ui.t("logs.level"))
        .open(open)
        .text_size(text::body())
        .min_height(size::field())
        .on_toggle(move || toggle_ui.toggle_log_menu(LogMenu::Level));
    for level in LOG_LEVELS {
        let pick_ui = ui.clone();
        menu = menu.option(
            DropdownOption::new(ui.t(log_level_name(level)))
                .selected(level == key.level)
                .on_select(move || pick_ui.set_log_level(level)),
        );
    }
    boxed(crate::ui::DropdownRef(menu, ui.kept_ref(LEVEL_KEY)))
}

/// `content` in the middle of a place `height` tall.
fn in_place(height: f32, content: AnyView) -> AnyView {
    boxed(
        Column::new()
            .height(height)
            .align(Align::Center)
            .justify(Justify::Center)
            .child(content),
    )
}

/// The lines the filter leaves, newest at the bottom, with a line over them that says how
/// many there are. A filter that leaves none says so and offers to clear it.
pub(super) fn log_rows(ui: &Ui, t: &Theme, key: &LogRowsKey) -> AnyView {
    let height = crate::theme::log_list(ui.inner.window.get().1);
    let (shown, total) = ui.log_matches();
    let cut = ui.log_cut();
    if shown.is_empty() {
        let ink = t.text_muted;
        let mut column = Column::new()
            .gap(space::s())
            .align(Align::Center)
            .child(
                Text::new(ui.t("logs.no_match"))
                    .size(text::body())
                    .role(schnellui::a11y::Role::Status),
            )
            .child(
                Text::new(ui.t("logs.no_match_hint"))
                    .size(text::caption())
                    .reactive_attr(Attribute::Color, move || ink),
            );
        if !key.needle.is_empty() {
            let clear_ui = ui.clone();
            column = column.child(super::common::link_action(
                button(ui.t("logs.clear_filter")).on_click(move || clear_ui.clear_log_filter()),
            ));
        }
        // In the frame the lines have, under a blank line where the count stands, so the
        // buttons stay where they are while the filter finds nothing.
        return boxed(
            Column::new()
                .gap(space::s())
                .align(Align::Stretch)
                .child(muted(t, String::new()))
                .child(super::common::scroll_frame(in_place(height, boxed(column)))),
        );
    }
    let count = if shown.len() > LOG_ROWS_MOST {
        ui.f(
            "logs.count_newest",
            &[("shown", &LOG_ROWS_MOST), ("count", &shown.len())],
        )
    } else {
        ui.n("logs.count", shown.len() as u64, &[("total", &total)])
    };
    let count = if cut {
        format!("{count} {}", ui.t("logs.cut"))
    } else {
        count
    };
    let newest = &shown[shown.len().saturating_sub(LOG_ROWS_MOST)..];
    let mut doc = RichDoc::new();
    for entry in newest {
        doc = doc.paragraph(line_spans(t, entry));
    }
    boxed(
        Column::new()
            .gap(space::s())
            .align(Align::Stretch)
            .child(muted(t, count))
            .child(super::common::scroll_frame(
                Flex::new().min_height(height).max_height(height).child(
                    // It opens at the newest line, at the bottom, and stays there while the
                    // filter changes, unless the user scrolled up.
                    Scroll::new()
                        .label(ui.t("logs.lines"))
                        .scrollbar(true)
                        .follow_end(true)
                        .fit_width()
                        .child(super::common::scroll_pad(
                            RichText::new(doc).size(text::caption()),
                        )),
                ),
            )),
    )
}

/// One line of the log: its time and module muted, its level in the color of how much it
/// matters, then its words. The time and the level are in the mono face, so the lines start
/// their words in one column.
fn line_spans(t: &Theme, entry: &LogEntry) -> Vec<RichSpan> {
    let level_ink = match entry.level {
        LogLevel::Error => t.attention,
        LogLevel::Warn => crate::theme::caution(t),
        _ => t.text_muted,
    };
    vec![
        RichSpan::new(entry.stamp.clone(), SpanStyle::token(t.text_muted)),
        RichSpan::new(" ", SpanStyle::PLAIN),
        RichSpan::new(
            format!("{:>5}", entry.level.as_str()),
            SpanStyle::token(level_ink),
        ),
        RichSpan::new(
            format!(" {}: ", entry.target),
            SpanStyle {
                color: Some(t.text_muted),
                ..SpanStyle::PLAIN
            },
        ),
        RichSpan::new(entry.text.clone(), SpanStyle::PLAIN),
    ]
}
