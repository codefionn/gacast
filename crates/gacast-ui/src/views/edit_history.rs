//! The edit history of a message: every version its sender sent, newest first, each with
//! the time it was sent and its words drawn the way the timeline draws them.

use gacast_core::{EditHistoryState, Message, TimelineBody};
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, Column, Justify, Panel, RichBlock, RichDoc, RichSpan, RichText, Row,
    Scroll, Spacer, SpanStyle, Text, Theme, View,
};

use super::common::{boxed, button};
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
                // Which version this is, as a small badge after the time, so it does not run
                // into it. The newest is what the room shows now.
                if index == 0 && !version.original {
                    line = line.child(badge(t, ui.t("edit_history.current"), true));
                }
                if version.original {
                    line = line.child(badge(t, ui.t("edit_history.original"), false));
                }
                // An edit shows what it changed from the version before it: added words
                // underlined on a green tint, removed ones struck through on a red one. The first version,
                // and one whose words hide a spoiler, read as the timeline draws them.
                let before = versions.get(index + 1).filter(|_| !version.original);
                let words = before
                    .and_then(|before| changes(t, &before.body, &version.body))
                    .unwrap_or_else(|| super::timeline::plain_body(ui, t, &item));
                list = list.child(Column::new().gap(space::xs()).child(line).child(words));
            }
            // As tall as the versions, up to the list's height, then it scrolls: a fixed
            // height left a blank band under two short versions. The title's rule is over it
            // already: only the rule under it, as other dialog lists have.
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
    super::common::dialog_frame(ui, t, ui.t("edit_history.title"), body, move || {
        dismiss_ui.close_edit_history()
    })
}

/// `content` in the place of the versions' list: as tall as the list and its rule under it,
/// with the content in its middle, so a lone spinner or error does not hang over an empty
/// box.
fn list_place(content: AnyView) -> AnyView {
    super::common::scroll_under_title(
        Column::new()
            .height(size::dialog_list())
            .align(Align::Stretch)
            .justify(Justify::Center)
            .child(content),
    )
}

/// A small rounded badge with `words`: "Current" on the selection's tint, "Original" on the
/// muted surface.
fn badge(t: &Theme, words: String, current: bool) -> AnyView {
    let fill = if current {
        t.selection
    } else {
        t.surface_muted
    };
    let ink = t.text;
    boxed(
        Panel::new()
            .insets(EdgeInsets {
                left: space::xs(),
                right: space::xs(),
                top: space::none(),
                bottom: space::none(),
            })
            .radius(size::ROW_RADIUS)
            .no_outline()
            .surface(fill)
            .child(
                Text::new(words)
                    .size(text::caption())
                    .bold()
                    .reactive_attr(Attribute::Color, move || ink),
            ),
    )
}

/// The words of `now` with what changed from `before` marked, or `None` when either is no
/// written message or hides a spoiler, which the marks would give away.
fn changes(t: &Theme, before: &TimelineBody, now: &TimelineBody) -> Option<AnyView> {
    let (old, new) = (plain_words(before)?, plain_words(now)?);
    let added = crate::theme::edit_added(t);
    let (removed_fill, removed_ink) = crate::theme::edit_removed(t);
    let spans: Vec<RichSpan> = word_diff(&old, &new)
        .into_iter()
        .map(|(change, run)| {
            let style = match change {
                Change::Same => SpanStyle::PLAIN,
                Change::Added => SpanStyle {
                    underline: true,
                    background: Some(added),
                    color: Some(t.text),
                    ..SpanStyle::PLAIN
                },
                Change::Removed => SpanStyle {
                    strike: true,
                    background: Some(removed_fill),
                    color: Some(removed_ink),
                    ..SpanStyle::PLAIN
                },
            };
            RichSpan::new(run, style)
        })
        .collect();
    Some(boxed(
        RichText::new(RichDoc::new().block(RichBlock::Paragraph(spans))).size(text::body()),
    ))
}

/// The words of a written message, or `None` for anything else and for one with a spoiler.
fn plain_words(body: &TimelineBody) -> Option<String> {
    match body {
        TimelineBody::Text(words) => Some(words.clone()),
        TimelineBody::Rich(rich) => rich
            .blocks
            .iter()
            .all(|block| !block.spans().iter().any(|span| span.spoiler.is_some()))
            .then(|| rich.plain.clone()),
        _ => None,
    }
}

/// What happened to a run of words between two versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Same,
    Added,
    Removed,
}

use crate::theme::EDIT_DIFF_MOST as DIFF_MOST;

/// The runs of `old` and `new` in reading order, each kept, added or removed: the longest
/// common run of words stays, the rest changed. Spaces stay with the word before them.
fn word_diff(old: &str, new: &str) -> Vec<(Change, String)> {
    let (a, b) = (tokens(old), tokens(new));
    if a.len() > DIFF_MOST || b.len() > DIFF_MOST {
        return vec![
            (Change::Removed, old.to_owned()),
            (Change::Added, new.to_owned()),
        ];
    }
    // The longest common subsequence from the end, so the walk below goes forward.
    let mut lcs = vec![vec![u16::MIN; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut out: Vec<(Change, String)> = Vec::new();
    let mut push = |change: Change, word: &str| match out.last_mut() {
        Some((last, run)) if *last == change => run.push_str(word),
        _ => out.push((change, word.to_owned())),
    };
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            push(Change::Same, a[i]);
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || lcs[i + 1][j] >= lcs[i][j + 1]) {
            // What went comes before what took its place, as a reader expects it.
            push(Change::Removed, a[i]);
            i += 1;
        } else {
            push(Change::Added, b[j]);
            j += 1;
        }
    }
    out
}

/// `text` cut into words, each with the spaces after it.
fn tokens(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_space = false;
    for (at, c) in text.char_indices() {
        if c.is_whitespace() {
            in_space = true;
        } else if in_space {
            out.push(&text[start..at]);
            start = at;
            in_space = false;
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Change, word_diff};

    #[test]
    fn an_edit_marks_the_words_it_added_and_removed() {
        let diff = word_diff("Changelog is up.", "Changelog is up, with the fix.");
        assert_eq!(
            diff,
            vec![
                (Change::Same, "Changelog is ".to_owned()),
                (Change::Removed, "up.".to_owned()),
                (Change::Added, "up, with the fix.".to_owned()),
            ]
        );
        let diff = word_diff("a b c", "a c");
        assert_eq!(
            diff,
            vec![
                (Change::Same, "a ".to_owned()),
                (Change::Removed, "b ".to_owned()),
                (Change::Same, "c".to_owned()),
            ]
        );
    }
}
