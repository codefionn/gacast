//! The edit history of a message: every version its sender sent, newest first, each with
//! the time it was sent and its words drawn the way the timeline draws them.

use gacast_core::{EditHistoryState, TimelineBody};
use schnellui::widgets::{
    Align, AnyView, Attribute, Column, Justify, RichBlock, RichDoc, RichSpan, RichText, Row,
    Scroll, Spacer, SpanStyle, Text, Theme, View,
};

use super::common::{boxed, button};
use crate::theme::{dialog_body, space, text};
use crate::ui::{EditHistoryKey, Ui};

/// Names the tests look for.
pub mod names {
    pub const TITLE: &str = "Edit history";
    pub const LOADING: &str = "Loading edit history…";
    pub const FAILED: &str = "Could not load edit history";
    pub const ORIGINAL: &str = "Original";
    pub const VERSIONS: &str = "Versions";
    pub const CLOSE: &str = "Close";
    pub const RETRY: &str = "Try again";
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
        EditHistoryState::Failed(why) => list_place(failure(ui, t, why)),
        EditHistoryState::Loaded(versions) => {
            // Which marks the versions use, so the key under the list names only those.
            let (mut added, mut removed) = (false, false);
            // A wide gap on both sides of the rule between two versions, so each reads as
            // one entry and the rule does not crowd the words over it.
            let mut list = Column::new()
                .align(Align::Stretch)
                .gap(space::l())
                .width(dialog_body());
            for (index, version) in versions.iter().enumerate() {
                let Some(item) = ui.edit_version_item(&key.item, index, version) else {
                    continue;
                };
                // A hairline between versions, so each reads as one entry.
                if index > 0 {
                    list = list.child(schnellui::widgets::Divider::new());
                }
                // When the version was sent. Every version of a message is its sender's, so
                // the name over each said the same thing again and again.
                let mut line = Row::new().gap(space::s()).align(Align::Center).child(
                    Text::new(ui.date_time(version.timestamp_ms))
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
                let diff = before.and_then(|before| changes(t, &before.body, &version.body));
                let words = match diff {
                    Some((view, more, less)) => {
                        added |= more;
                        removed |= less;
                        view
                    }
                    None => super::timeline::plain_body(ui, t, &item, false),
                };
                list = list.child(Column::new().gap(space::xs()).child(line).child(words));
            }
            // The list takes what the key under it leaves of the place, then it scrolls. The
            // title's rule is over it already: only the rule under it, as other dialog lists
            // have.
            let list_view = schnellui::widgets::Flex::new()
                .grow(crate::theme::GROW)
                .shrink(crate::theme::SHRINK)
                .basis(space::none())
                .min_height(space::none())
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
                );
            let legend = match (added, removed) {
                (false, false) => None,
                (true, false) => Some("edit_history.legend_added"),
                (false, true) => Some("edit_history.legend_removed"),
                (true, true) => Some("edit_history.legend"),
            };
            // As tall as the place in every state, so the dialog keeps its height from the
            // wait to the versions. A short history leaves air under its last version.
            let mut place = Column::new()
                .height(crate::theme::edit_history_wait())
                .align(Align::Stretch)
                .child(list_view)
                .child(schnellui::widgets::Divider::new());
            if let Some(legend) = legend {
                // What the marks mean, once, under the list: a green wash with no key read as
                // a highlight of unknown purpose.
                place = place.child(
                    schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                        top: space::s(),
                        ..schnellui::layout::EdgeInsets::default()
                    })
                    .child(super::common::muted_wrapped(t, ui.t(legend))),
                );
            }
            boxed(place)
        }
    };
    // A failure the server may not repeat offers Try again before Close. A message the
    // server does not know, or one the user may not read, gets the same answer again.
    let retry = matches!(&key.state, EditHistoryState::Failed(why)
        if !matches!(why.id(), "err.unknown_message" | "err.forbidden"));
    let mut footer = Row::new()
        .width(dialog_body())
        .gap(space::s())
        .child(Spacer::new());
    if retry {
        let (retry_ui, item) = (ui.clone(), key.item.clone());
        footer = footer
            .child(
                super::common::cancel_button(ui.t("dialog.close"))
                    .on_click(move || close_ui.close_edit_history()),
            )
            .child(
                button(ui.t("edit_history.retry"))
                    .on_click(move || retry_ui.open_edit_history(&item)),
            );
    } else {
        footer = footer.child(
            // The one way out: filled, as every dialog's only button is.
            button(ui.t("dialog.close")).on_click(move || close_ui.close_edit_history()),
        );
    }
    let body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        .child(content)
        .child(footer);
    super::common::dialog_frame(ui, t, ui.t("edit_history.title"), body, move || {
        dismiss_ui.close_edit_history()
    })
}

/// `content` in the place of the versions' list, with the content in its middle. The place is
/// as tall as the loaded list's, so the dialog does not change height between the states.
fn list_place(content: AnyView) -> AnyView {
    // In the middle both ways: at the left edge of the box the line read as the first entry
    // of a list that failed to draw the rest.
    // Equal air over and under the content, and the list's rule at the bottom, all inside
    // the place's height.
    let air = || {
        schnellui::widgets::Flex::new()
            .grow(crate::theme::GROW)
            .basis(space::none())
            .child(Column::new())
    };
    boxed(
        Column::new()
            .height(crate::theme::edit_history_wait())
            .align(Align::Stretch)
            .child(air())
            .child(Row::new().justify(Justify::Center).child(content))
            .child(air())
            .child(schnellui::widgets::Divider::new()),
    )
}

/// What failed over why, each line centred in the list's place. The shared block indents
/// the reason under the headline's words, and in the middle of the box that read as a
/// left-aligned block that had slid right.
fn failure(ui: &Ui, t: &Theme, why: &gacast_core::Message) -> AnyView {
    let ink = t.text;
    boxed(
        Column::new()
            .gap(space::xs())
            .align(Align::Center)
            .width(dialog_body())
            .child(super::common::error_line(t, &ui.t("edit_history.failed")))
            .child(
                Text::new(super::common::full_stop(&ui.why(why)))
                    .size(text::body())
                    .align(schnellui::widgets::TextAlign::Center)
                    .wrap(schnellui::widgets::WrapMode::Word)
                    .reactive_attr(Attribute::Color, move || ink),
            ),
    )
}

/// A badge with `words`: "Current" in the accent's tint, "Original" in the muted one. The
/// round pill every state mark of the app is (Joined, Space, the member marks): the square
/// tag with a hair of padding looked smaller than the time beside it.
fn badge(t: &Theme, words: String, current: bool) -> AnyView {
    let hue = if current { t.accent } else { t.text_muted };
    super::explore::pill(t, hue, words)
}

/// The words of `now` with what changed from `before` marked, and whether words were added
/// and removed, or `None` when either is no written message or hides a spoiler, which the
/// marks would give away.
fn changes(t: &Theme, before: &TimelineBody, now: &TimelineBody) -> Option<(AnyView, bool, bool)> {
    let (old, new) = (plain_words(before)?, plain_words(now)?);
    let added = crate::theme::edit_added(t);
    let (removed_fill, removed_ink) = crate::theme::edit_removed(t);
    let diff = word_diff(&old, &new);
    let added_any = diff.iter().any(|(change, _)| *change == Change::Added);
    let removed_any = diff.iter().any(|(change, _)| *change == Change::Removed);
    let spans: Vec<RichSpan> = diff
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
                    background: Some(removed_fill),
                    color: Some(removed_ink),
                    ..SpanStyle::PLAIN
                },
            };
            // A removed run carries its own stroke: the toolkit's line is thinner than a pixel
            // at the body's size and did not show.
            let run = if change == Change::Removed {
                crate::theme::struck(&run)
            } else {
                run
            };
            RichSpan::new(run, style)
        })
        .collect();
    Some((
        boxed(RichText::new(RichDoc::new().block(RichBlock::Paragraph(spans))).size(text::body())),
        added_any,
        removed_any,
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
            lcs[i][j] = if same(a[i], b[j]) {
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
        if i < a.len() && j < b.len() && same(a[i], b[j]) {
            // The new version's spacing: it is the one shown.
            push(Change::Same, b[j]);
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
    trim_edges(out)
}

/// `runs` with the spaces at the ends of every change, and the punctuation at the ends of an
/// added run, handed to the unchanged runs beside it, so a mark starts and ends on a word:
/// ", with the fix" marked from its comma read as a slip of the highlighter. A removed
/// run keeps its punctuation, which the new version does not have.
fn trim_edges(runs: Vec<(Change, String)>) -> Vec<(Change, String)> {
    let mut out: Vec<(Change, String)> = Vec::new();
    let mut push = |change: Change, words: &str| {
        if words.is_empty() {
            return;
        }
        match out.last_mut() {
            Some((last, run)) if *last == change => run.push_str(words),
            _ => out.push((change, words.to_owned())),
        }
    };
    for (change, run) in runs {
        if change == Change::Same {
            push(change, &run);
            continue;
        }
        let edge = |c: char| c.is_whitespace() || (change == Change::Added && !c.is_alphanumeric());
        let core = run.trim_matches(edge);
        if core.is_empty() {
            push(change, &run);
            continue;
        }
        let lead = run.len() - run.trim_start_matches(edge).len();
        let tail = lead + core.len();
        push(Change::Same, &run[..lead]);
        push(change, core);
        push(Change::Same, &run[tail..]);
    }
    out
}

/// Two tokens are the same word whatever the spaces after them: "fix" before a full stop
/// and "fix " before more words did not change.
fn same(a: &str, b: &str) -> bool {
    a.trim_end() == b.trim_end()
}

/// `text` cut into words, each with the spaces after it. Punctuation at either end of a word
/// is a token of its own, so "fix." edited to "fix for the loop." marks only the words that
/// came, not "fix." struck and all of it added again. Inside a word ("isn't") it stays.
fn tokens(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_space = false;
    for (at, c) in text.char_indices() {
        if c.is_whitespace() {
            in_space = true;
        } else if in_space {
            split_word(&text[start..at], &mut out);
            start = at;
            in_space = false;
        }
    }
    if start < text.len() {
        split_word(&text[start..], &mut out);
    }
    out
}

/// One word with the spaces after it, cut into the punctuation before it, the word, and the
/// punctuation after it with the spaces. A word of punctuation alone stays one token.
fn split_word<'a>(word: &'a str, out: &mut Vec<&'a str>) {
    let Some(first) = word.find(char::is_alphanumeric) else {
        out.push(word);
        return;
    };
    // The end of the word's letters: past it only marks and spaces.
    let last = word
        .char_indices()
        .filter(|(_, c)| c.is_alphanumeric())
        .map(|(at, c)| at + c.len_utf8())
        .next_back()
        .unwrap_or(word.len());
    // Spaces alone after the letters stay with them: a word is the same word before a space
    // as before a full stop.
    let last = if word[last..].trim().is_empty() {
        word.len()
    } else {
        last
    };
    for part in [&word[..first], &word[first..last], &word[last..]] {
        if !part.is_empty() {
            out.push(part);
        }
    }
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
                (Change::Same, "Changelog is up, ".to_owned()),
                (Change::Added, "with the fix".to_owned()),
                (Change::Same, ".".to_owned()),
            ]
        );
        let diff = word_diff("with the fix.", "with the fix for the sync loop.");
        assert_eq!(
            diff,
            vec![
                (Change::Same, "with the fix ".to_owned()),
                (Change::Added, "for the sync loop".to_owned()),
                (Change::Same, ".".to_owned()),
            ]
        );
        let diff = word_diff("a b c", "a c");
        assert_eq!(
            diff,
            vec![
                (Change::Same, "a ".to_owned()),
                (Change::Removed, "b".to_owned()),
                (Change::Same, " c".to_owned()),
            ]
        );
    }
}
