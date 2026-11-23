//! Polls (MSC3381): a poll in the timeline with its answers, the user's vote and the results
//! where they show, and the dialog that creates one.

use gacast_core::{Poll, PollDialogState, PollField, PollKind, TimelineItem};
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Flex, Panel, Row, Scroll, Stack, Text,
    Theme, View as _, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    Choice, boxed, button, cancel_button, dialog_footer, error_line, label_line, radio_list_keyed,
    titled,
};
use crate::theme::{GROW, SHRINK, dialog_body, dialog_form, size, space, text};
use crate::ui::{PollKey, Ui};

/// Names the tests look for.
pub mod names {
    pub const TITLE: &str = "Create a poll";
    pub const OPEN: &str = "Create a poll";
    pub const QUESTION: &str = "Question";
    pub const ADD_ANSWER: &str = "Add an answer";
    pub const CREATE: &str = "Create poll";
    pub const CANCEL: &str = "Cancel";
    pub const DISCLOSED: &str = "Show results while the poll is open";
    pub const UNDISCLOSED: &str = "Show results only when the poll ends";
    pub const ERR_QUESTION: &str = "Enter a question.";
    pub const ERR_ANSWER: &str = "Enter an answer or remove this option.";
    pub const OWN_VOTE: &str = "Your vote";
    pub const WINNER: &str = "Winning answer";
    pub const ENDED: &str = "Poll ended";
    pub const END: &str = "End poll";
    /// The button of End poll's question that leaves the poll open.
    pub const KEEP_OPEN: &str = "Keep open";
    pub const HIDDEN: &str = "Results will be shown when the poll ends";

    /// The field of the answer in row `n`, counted from 1.
    pub fn answer(n: usize) -> String {
        format!("Answer {n}")
    }

    /// The button that removes the answer in row `n`.
    pub fn remove(n: usize) -> String {
        format!("Remove answer {n}")
    }

    /// The vote button of `answer`.
    pub fn vote_for(answer: &str) -> String {
        format!("Vote for {answer}")
    }

    /// The number of votes under a poll.
    pub fn votes(count: u32) -> String {
        if count == 1 {
            "1 vote".to_owned()
        } else {
            format!("{count} votes")
        }
    }

    /// What an answer of a poll whose results show says about its votes.
    pub fn result(votes: u32, percent: u32) -> String {
        format!("{}, {percent}%", self::votes(votes))
    }
}

/// A poll in the timeline: the question, one row per answer and a line about the votes. An
/// open poll takes a click on an answer as a vote; the creator, or a user who may redact,
/// can end it.
pub(super) fn poll(ui: &Ui, t: &Theme, item: &TimelineItem, poll: &Poll) -> AnyView {
    let can_vote = !poll.ended && item.is_remote();
    let winners = poll.winners();
    let mut column = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .width(crate::theme::poll_card())
        .child(
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(
                    MdIcon::outlined("ballot", outlined::ICON_BALLOT)
                        .size(size::glyph())
                        .color(t.text),
                )
                .child(
                    Flex::new()
                        .grow(GROW)
                        .shrink(SHRINK)
                        .basis(space::none())
                        .min_width(space::none())
                        .child(
                            Text::new(poll.question.clone())
                                .size(text::body())
                                .bold()
                                .wrap(WrapMode::Word),
                        ),
                ),
        );
    for answer in &poll.answers {
        let winner = winners.contains(&answer.id.as_str());
        // The answer's line: the vote button, as wide as the card so the targets line up
        // with their bars, or once the poll is closed, the user's check and the words with
        // the winner's mark right after them.
        let line: AnyView = if can_vote {
            let (vote_ui, id, answer_id) = (ui.clone(), item.id.clone(), answer.id.clone());
            // The user's vote is a picked option, not a command: an accent outline and a check
            // on the selection's fill, as a chosen card has, with words in the ink that reads
            // on that fill (the pale accent did not in a dark window). The filled accent
            // stays for commands.
            let picked = Theme {
                text: crate::theme::on_selection(t),
                outline: t.accent,
                surface: t.selection,
                ..*t
            };
            let vote = button(answer.text.clone())
                .display(if answer.own {
                    format!("\u{2713} {}", answer.text)
                } else {
                    answer.text.clone()
                })
                .appearance(ButtonAppearance::Outline)
                .selected(answer.own)
                .width(crate::theme::poll_card())
                .tooltip(ui.f("poll.vote_for", &[("answer", &answer.text)]))
                .on_click(move || vote_ui.vote_poll(&id, &answer_id));
            if answer.own {
                boxed(schnellui::widgets::ThemeProvider::new(picked, vote))
            } else {
                boxed(vote)
            }
        } else {
            // The other answers keep the check's room, with no empty circle that would read
            // as a choice still to make.
            let mut row = Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(if answer.own {
                    boxed(
                        MdIcon::outlined("check_circle", outlined::ICON_CHECK_CIRCLE)
                            .size(size::glyph_small())
                            .color(t.accent),
                    )
                } else {
                    boxed(Column::new().width(size::glyph_small()))
                });
            // The winner in bold, so it stands out before the eye finds the trophy.
            let words = Text::new(answer.text.clone())
                .size(text::body())
                .wrap(WrapMode::Word);
            row = row.child(Flex::new().shrink(SHRINK).min_width(space::none()).child(
                if winner && poll.ended {
                    words.bold()
                } else {
                    words
                },
            ));
            if winner {
                row = row
                    .child(
                        MdIcon::outlined("emoji_events", outlined::ICON_EMOJI_EVENTS)
                            .size(size::glyph_small())
                            .color(t.accent),
                    )
                    .child(caption_line(t, ui.t("poll.winner")));
            }
            boxed(row)
        };
        // Under it, the share as a bar with the user's vote and the count at its end, so
        // the counts compare at a glance and the marks do not crowd the answer.
        let mut notes = Vec::new();
        if answer.own {
            notes.push(ui.t("poll.own_vote"));
        }
        if poll.shows_counts() {
            let votes = ui.n("poll.votes", u64::from(answer.votes), &[]);
            notes.push(ui.f(
                "poll.answer_result",
                &[("votes", &votes), ("percent", &poll.percent(answer))],
            ));
        }
        let mut block = Column::new()
            .gap(space::xs())
            .align(Align::Stretch)
            .child(line);
        // The bar spans the answer's button, so button, bar and note share the card's right
        // edge, and the note stands under the bar's end.
        if poll.shows_counts() {
            // Once the poll ended, only the winner's bar keeps the accent.
            let lead = !poll.ended || winner;
            block = block.child(share_bar(t, poll.percent(answer), lead));
        }
        if !notes.is_empty() {
            let words = caption_line(t, notes.join(&ui.t("poll.note_joiner")));
            block = block.child(
                Row::new()
                    .child(schnellui::widgets::Spacer::new())
                    .child(words),
            );
        }
        column = column.child(block);
    }
    let mut foot = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .wrap()
        .child(caption(
            t,
            ui.n("poll.votes", u64::from(poll.total_votes), &[]),
        ));
    if poll.ended {
        foot = foot.child(caption(t, ui.t("poll.ended")));
    } else if poll.kind == PollKind::Undisclosed {
        foot = foot.child(caption(t, ui.t("poll.hidden")));
    }
    let may_end = ui
        .open_room()
        .is_some_and(|room| ui.with_state(|s| s.can_end_poll(&room, item)));
    column = column.child(foot);
    if may_end {
        column = column.child(end_controls(ui, t, item));
    }
    boxed(
        Row::new().child(
            Flex::new().shrink(SHRINK).min_width(space::none()).child(
                Panel::new()
                    .padding(space::s())
                    .radius(size::ROW_RADIUS)
                    .outline(t.separator)
                    .surface(t.surface_muted)
                    .child(column),
            ),
        ),
    )
}

/// End poll, and the question it asks before the poll ends: ending cannot be undone, so the
/// first click asks, and End poll beside Keep open ends it. A small outlined button in the
/// attention red, under the votes: a red link in the foot line was a target a stray click
/// found, and it ended the poll at once.
fn end_controls(ui: &Ui, t: &Theme, item: &TimelineItem) -> AnyView {
    let small = |label: String| {
        super::common::button(label)
            .text_size(text::caption())
            .height(size::SMALL)
    };
    let id = item.id.clone();
    if !ui.poll_end_asked(&id) {
        let ask_ui = ui.clone();
        return boxed(Row::new().child(super::common::danger(
            t,
            small(ui.t("poll.end")).on_click(move || ask_ui.ask_end_poll(&id, true)),
        )));
    }
    let (end_ui, keep_ui, keep_id, muted) = (ui.clone(), ui.clone(), id.clone(), t.text_muted);
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .wrap()
            .child(
                Text::new(ui.t("poll.end_ask"))
                    .size(text::caption())
                    .wrap(schnellui::widgets::WrapMode::Word)
                    .reactive_attr(Attribute::Color, move || muted),
            )
            .child(super::common::danger_confirm(
                t,
                small(ui.t("poll.end")).on_click(move || end_ui.end_poll(&id)),
            ))
            .child(
                small(ui.t("poll.keep_open"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || keep_ui.ask_end_poll(&keep_id, false)),
            ),
    )
}

/// A caption on one line, for the end of an answer's row.
fn caption_line(t: &Theme, words: String) -> AnyView {
    let muted = t.text_muted;
    boxed(
        Text::new(words)
            .size(text::caption())
            .reactive_attr(Attribute::Color, move || muted),
    )
}

/// A thin bar as long as `percent` of its track, in the accent while the poll is open: the
/// bars compare by length alone. Once it ended, a bar that did not win (`lead` false) is in
/// the outline's neutral grey, so the winner's stands out: in the muted text's near black it
/// read as a second highlight.
fn share_bar(t: &Theme, percent: u32, lead: bool) -> AnyView {
    let height = size::METER_HEIGHT;
    let (filled, rest) = crate::theme::share_split(percent);
    let fill_color = if lead { t.accent } else { t.outline };
    let mut fill = Row::new().align(Align::Stretch);
    if filled > space::none() {
        fill = fill.child(
            Flex::new().grow(filled).basis(space::none()).child(
                Panel::new()
                    .height(height)
                    .no_outline()
                    .radius(size::ROUND)
                    .surface(fill_color),
            ),
        );
    }
    if rest > space::none() {
        fill = fill.child(
            Flex::new()
                .grow(rest)
                .basis(space::none())
                .child(Column::new()),
        );
    }
    boxed(
        Stack::new()
            .height(height)
            .child(
                Panel::new()
                    .height(height)
                    .no_outline()
                    .radius(size::ROUND)
                    .surface(t.separator),
            )
            .child(fill),
    )
}

fn caption(t: &Theme, words: String) -> AnyView {
    let muted = t.text_muted;
    boxed(
        Text::new(words)
            .size(text::caption())
            .wrap(WrapMode::Word)
            .reactive_attr(Attribute::Color, move || muted),
    )
}

/// Every problem of the form once core refused it: the one core named, and the others the
/// form has, so one click marks all there is to fix.
fn problems(ui: &Ui, key: &PollKey) -> Vec<gacast_core::PollProblem> {
    let PollDialogState::Editing {
        problem: Some(first),
    } = &key.state
    else {
        return Vec::new();
    };
    let draft = ui.poll_draft();
    let mut all = draft.problems();
    if !all.iter().any(|p| p.field == first.field) {
        all.insert(0, first.clone());
    }
    // At the fewest answers a poll may have, an answer cannot be removed: the line asks only
    // for the words.
    if draft.answers.len() <= gacast_core::MIN_POLL_ANSWERS {
        for p in &mut all {
            if matches!(p.field, PollField::Answer(_)) {
                p.message = "poll.err.answer_write".into();
            }
        }
    }
    all
}

/// The problem with `field`, under it. Nothing when there is none.
fn problem(
    ui: &Ui,
    t: &Theme,
    all: &[gacast_core::PollProblem],
    field: PollField,
) -> Option<AnyView> {
    all.iter()
        .find(|p| p.field == field)
        .map(|p| error_line(t, &ui.why(&p.message)))
}

/// A field of the poll form named `label`, with `hint` in it while it is empty: an empty
/// answer box, outlined in red after a refused Create, did not say what goes in it.
fn poll_field(
    label: String,
    hint: String,
    value: &str,
    refused: bool,
    on_input: impl FnMut(&str) + 'static,
) -> AnyView {
    boxed(super::common::with_label(
        schnellui::widgets::TextInput::new(value)
            .hint(hint)
            .invalid(refused)
            .width(dialog_form())
            .text_size(text::body())
            .height(size::field())
            .on_input(on_input),
        label,
    ))
}

/// Whether `field` holds something refused.
fn refused(all: &[gacast_core::PollProblem], field: PollField) -> bool {
    all.iter().any(|p| p.field == field)
}

/// The create-poll dialog: the question, two to twenty answers, and whether the results show
/// while the poll is open.
pub(super) fn dialog(ui: &Ui, t: &Theme, key: &PollKey) -> AnyView {
    let (question, answers) = {
        let forms = ui.inner.forms.borrow();
        (forms.poll_question.clone(), forms.poll_answers.clone())
    };
    let busy = key.state == PollDialogState::Sending;
    let all = problems(ui, key);
    let question_ui = ui.clone();
    let mut form = Column::new()
        .gap(space::m())
        .width(dialog_form())
        .align(Align::Stretch)
        .child(label_line(ui.t("poll.question")))
        // In a row with the answers' remove column, so all the fields end at one edge.
        .child(
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(
                    Flex::new()
                        .grow(GROW)
                        .shrink(SHRINK)
                        .basis(space::none())
                        .min_width(space::none())
                        .child(poll_field(
                            ui.t("poll.question"),
                            ui.t("poll.question_hint"),
                            &question,
                            refused(&all, PollField::Question),
                            move |v| {
                                question_ui.inner.forms.borrow_mut().poll_question = v.to_owned()
                            },
                        )),
                )
                .child(Column::new().width(size::ACTION)),
        );
    if let Some(line) = problem(ui, t, &all, PollField::Question) {
        form = form.child(line);
    }
    let removable = answers.len() > gacast_core::MIN_POLL_ANSWERS;
    form = form.child(label_line(ui.t("poll.answers")));
    for (index, answer) in answers.iter().enumerate() {
        let n = index + 1;
        let (input_ui, remove_ui) = (ui.clone(), ui.clone());
        let label = ui.f("poll.answer", &[("n", &n)]);
        let mut row = Row::new().gap(space::s()).align(Align::Center).child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(poll_field(
                    label.clone(),
                    label,
                    answer,
                    refused(&all, PollField::Answer(index)),
                    move |v| {
                        if let Some(a) = input_ui
                            .inner
                            .forms
                            .borrow_mut()
                            .poll_answers
                            .get_mut(index)
                        {
                            *a = v.to_owned();
                        }
                    },
                )),
        );
        if removable {
            row = row.child(super::common::icon_button_clear(
                t,
                ui.f("poll.remove_answer", &[("n", &n)]),
                MdIcon::outlined("delete", outlined::ICON_DELETE),
                space::s(),
                move || remove_ui.remove_poll_answer(index),
            ));
        } else {
            // The remove button's place stays empty, so the fields do not narrow when the
            // third answer comes.
            row = row.child(Column::new().width(size::ACTION));
        }
        form = form.child(row);
        if let Some(line) = problem(ui, t, &all, PollField::Answer(index)) {
            form = form.child(line);
        }
    }
    if let Some(line) = problem(ui, t, &all, PollField::Answers) {
        form = form.child(line);
    }
    if answers.len() < gacast_core::MAX_POLL_ANSWERS {
        let add_ui = ui.clone();
        form = form.child(
            Row::new().child(
                button(ui.t("poll.add_answer"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || add_ui.add_poll_answer()),
            ),
        );
    }
    let kind_choice = |kind: PollKind, id: &str| {
        let pick_ui = ui.clone();
        let words = ui.t(id);
        Choice {
            swatch: None,
            split: false,
            label: words.clone(),
            name: words,
            detail: None,
            on: key.kind == kind,
            pick: Box::new(move || pick_ui.set_poll_kind(kind)),
        }
    };
    let results = ui.t("poll.results");
    // The results choice stands under the scrolling question and answers, not in them: a
    // refused form grows by its error lines, and the choice was then cut at the rule.
    let choice = Column::new()
        .gap(space::m())
        .width(dialog_form())
        .align(Align::Stretch)
        .child(label_line(results.clone()))
        .child(radio_list_keyed(
            ui,
            t,
            "poll-kind",
            &results,
            true,
            vec![
                kind_choice(PollKind::Disclosed, "poll.kind.disclosed"),
                kind_choice(PollKind::Undisclosed, "poll.kind.undisclosed"),
            ],
        ));
    let mut body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        .child(super::common::scroll_under_title(
            // As tall as the form, up to the height that shows the question and three
            // answers at once: no empty band under a short form. The results choice
            // follows at a fixed place.
            Column::new()
                .width(dialog_body())
                .gap(space::m())
                .align(Align::Stretch)
                .child(
                    Flex::new()
                        .max_height(crate::theme::poll_answers_tall())
                        .child(
                            Scroll::new()
                                .label(ui.t("poll.title"))
                                .scrollbar(true)
                                .fit_width()
                                .child(super::common::top_air(form)),
                        ),
                )
                // Air under the last choice too, so it does not sit on the rule.
                .child(
                    schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                        bottom: space::m(),
                        ..schnellui::layout::EdgeInsets::default()
                    })
                    .child(choice),
                ),
        ));
    match &key.state {
        PollDialogState::Sending => {
            body = body.child(super::common::loading_line(t, ui.t("poll.sending")));
        }
        PollDialogState::Failed(why) => {
            body = body.child(error_line(
                t,
                &ui.f(
                    "message.reasoned",
                    &[("what", &ui.t("poll.failed")), ("why", &ui.why(why))],
                ),
            ));
        }
        PollDialogState::Editing { .. } => {}
    }
    let (create_ui, close_ui, dismiss_ui) = (ui.clone(), ui.clone(), ui.clone());
    body = body.child(dialog_footer(
        dialog_body(),
        None,
        vec![
            boxed(
                cancel_button(ui.t("dialog.cancel")).on_click(move || close_ui.close_poll_dialog()),
            ),
            boxed(
                button(ui.t("poll.create"))
                    .on_click(move || create_ui.submit_poll())
                    .reactive_attr(Attribute::Disabled, move || busy),
            ),
        ],
    ));
    boxed(
        crate::views::common::dialog_shell(ui, t, ui.t("poll.title"))
            .child(titled(ui.t("poll.title"), body))
            .on_dismiss(move || dismiss_ui.close_poll_dialog()),
    )
}
