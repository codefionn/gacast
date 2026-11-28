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
                )
                .child(if poll.ended {
                    // That the poll is closed heads it, next to the question, so it is read
                    // before the answers and not found in the grey of the foot.
                    ended_pill(ui, t)
                } else {
                    super::common::nothing()
                }),
        );
    for answer in &poll.answers {
        let winner = winners.contains(&answer.id.as_str());
        column = column.child(answer_row(ui, t, item, poll, answer, can_vote, winner));
    }
    let mut foot = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .wrap()
        .child(caption(
            t,
            ui.n("poll.votes", u64::from(poll.total_votes), &[]),
        ));
    if !poll.ended && poll.kind == PollKind::Undisclosed {
        // With the results hidden, the user's vote shows only as a picked line: the foot says
        // in words that it counted.
        let voted = poll.answers.iter().any(|a| a.own);
        foot = foot.child(caption(
            t,
            ui.t(if voted {
                "poll.hidden_voted"
            } else {
                "poll.hidden"
            }),
        ));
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

/// One answer of a poll, one line in every state: the user's check, the words, the winner's
/// trophy and word and, where the results show, the votes at the line's end, with the share
/// as a thin bar along the line's foot. While the poll is open the whole line is the vote button. The
/// line looks the same open and closed, so ending a poll does not move its answers: the
/// centred buttons with a bar and a caption under each were three lines an answer and
/// jumped to a list once the poll ended.
fn answer_row(
    ui: &Ui,
    t: &Theme,
    item: &TimelineItem,
    poll: &Poll,
    answer: &gacast_core::PollAnswer,
    can_vote: bool,
    winner: bool,
) -> AnyView {
    let width = crate::theme::poll_card();
    let counts = poll.shows_counts();
    let percent = poll.percent(answer);
    // The share's bar: the accent while the poll is open and on the winner, the muted ink on
    // the answers that lost, on a lighter track (`share_track`) the fill stands out from.
    let lead = !poll.ended || winner;
    let share = if lead { t.accent } else { t.text_muted };
    // The user's vote has the accent edge of a picked option; an answer to click has the
    // field's edge, a closed one a hairline.
    let edge = if answer.own {
        t.accent
    } else if can_vote {
        t.outline
    } else {
        t.separator
    };
    // The user's vote has a thin tint of the accent, with the results shown or hidden, so a
    // vote looks the same in every poll: bold words and the check alone were easy to miss
    // among three lines, and the selection's deeper fill hid the share's track under it.
    // With the results the line is a little taller, so the share's bar under the words
    // stands clear of them.
    let tall = if counts {
        size::field() + space::s()
    } else {
        size::field()
    };
    // The lines have a mark's column at their start while a vote can be cast or the user
    // has one: the check on the user's answer and an empty ring on the others, as a radio
    // list has. A blank column on the answers without the check looked like a stray indent.
    // A closed poll the user did not vote in has no column, and its words start at the edge.
    let marked = can_vote || poll.answers.iter().any(|a| a.own);
    let mut stack = Stack::new().width(width).min_height(tall).child(
        Panel::new()
            .padding(space::none())
            .radius(size::ROW_RADIUS)
            .outline(edge)
            .surface(if answer.own {
                crate::theme::mark_tint(t, t.accent, t.surface).0
            } else {
                t.surface
            }),
    );
    if counts {
        // A bar under the words, from where they start to the line's end: a wash as tall as
        // the line had its edge run through the words ("Thursday ev|ening").
        let (filled, rest) = crate::theme::share_split(percent);
        let mut bar = Row::new()
            .height(crate::theme::poll_share_bar())
            .align(Align::Stretch);
        let piece = |grow: f32, color| {
            Flex::new().grow(grow).basis(space::none()).child(
                Panel::new()
                    .padding(space::none())
                    .no_outline()
                    .radius(crate::theme::poll_share_bar())
                    .surface(color),
            )
        };
        if filled > space::none() {
            bar = bar.child(piece(filled, share));
        }
        if rest > space::none() {
            bar = bar.child(piece(rest, crate::theme::share_track(t)));
        }
        stack = stack.child(
            Column::new()
                .fill()
                .align(Align::Stretch)
                .justify(schnellui::widgets::Justify::End)
                .child(
                    schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                        // Under the words, wherever they start.
                        left: if marked {
                            crate::theme::poll_share_inset()
                        } else {
                            space::s()
                        },
                        right: space::s(),
                        bottom: space::xs(),
                        top: space::none(),
                    })
                    .child(bar),
                ),
        );
    }
    let mut line = Row::new().gap(space::s()).align(Align::Center);
    if answer.own {
        line = line.child(
            MdIcon::outlined("check_circle", outlined::ICON_CHECK_CIRCLE)
                .size(size::glyph_small())
                .color(t.accent),
        );
    } else if marked {
        // In the outline's grey, which holds 3:1 on the line's ground, as a radio's ring.
        line = line.child(
            MdIcon::outlined(
                "radio_button_unchecked",
                outlined::ICON_RADIO_BUTTON_UNCHECKED,
            )
            .size(size::glyph_small())
            .color(t.outline),
        );
    }
    // The winner in bold, so it stands out before the eye finds the trophy, and the user's
    // own vote, so it is more than the small check and the accent edge.
    let words = Text::new(answer.text.clone())
        .size(text::body())
        .wrap(WrapMode::Word);
    line = line.child(
        Flex::new()
            .grow(GROW)
            .shrink(SHRINK)
            .basis(space::none())
            .min_width(space::none())
            .child(if (winner && poll.ended) || answer.own {
                words.bold()
            } else {
                words
            }),
    );
    // The trophy with its word, so it does not read as a second mark of the user's own vote
    // beside the check.
    if winner {
        let accent = t.accent;
        line = line.child(
            Row::new()
                .gap(space::xs())
                .align(Align::Center)
                .child(
                    MdIcon::outlined("emoji_events", outlined::ICON_EMOJI_EVENTS)
                        .size(size::glyph_small())
                        .color(accent),
                )
                .child(
                    Text::new(ui.t("poll.winner_tag"))
                        .size(text::caption())
                        .bold()
                        .reactive_attr(Attribute::Color, move || accent),
                ),
        );
    }
    let mut heard = vec![answer.text.clone()];
    if answer.own {
        heard.push(ui.t("poll.own_vote"));
    }
    if winner {
        heard.push(ui.t("poll.winner"));
    }
    if counts {
        let votes = ui.n("poll.votes", u64::from(answer.votes), &[]);
        let result = ui.f(
            "poll.answer_result",
            &[("votes", &votes), ("percent", &percent)],
        );
        heard.push(result.clone());
        line = line.child(caption_line(t, result));
    }
    // The words in the middle of the line's height.
    stack = stack.child(
        Column::new()
            .align(Align::Stretch)
            .justify(schnellui::widgets::Justify::Center)
            .child(
                schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                    left: space::s(),
                    right: space::s(),
                    top: space::xs(),
                    bottom: space::xs(),
                })
                .child(line),
            ),
    );
    // The answer's words name its button, and the vote and the counts are its value, so a
    // screen reader hears the answer first and then where it stands.
    let state = heard[1..].join(&ui.t("poll.note_joiner"));
    let heard = heard.join(&ui.t("poll.note_joiner"));
    if can_vote {
        let (vote_ui, id, answer_id) = (ui.clone(), item.id.clone(), answer.id.clone());
        let vote = button(answer.text.clone())
            .display(String::new())
            .appearance(ButtonAppearance::Ghost)
            .selected(answer.own)
            .width(width)
            .height(tall)
            .tooltip(ui.f("poll.vote_for", &[("answer", &answer.text)]))
            .on_click(move || vote_ui.vote_poll(&id, &answer_id));
        stack = stack.child(super::common::with_value(vote, state));
        return boxed(stack);
    }
    boxed(super::common::with_label(stack, heard))
}

/// "Ended" in a quiet pill beside the question of a closed poll. A screen reader hears
/// "Poll ended".
fn ended_pill(ui: &Ui, t: &Theme) -> AnyView {
    // In the text's ink: the muted grey on the pill's grey fell under 4:1.
    let ink = t.text;
    boxed(super::common::with_label(
        Panel::new()
            .insets(schnellui::layout::EdgeInsets {
                left: space::s(),
                right: space::s(),
                top: space::none(),
                bottom: space::none(),
            })
            .radius(size::ROUND)
            .no_outline()
            .surface(t.separator)
            .child(
                Text::new(ui.t("poll.ended_tag"))
                    .size(text::caption())
                    .bold()
                    .reactive_attr(Attribute::Color, move || ink),
            ),
        ui.t("poll.ended"),
    ))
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
        // Why this user has End poll, beside it: the others in the room do not see it, and a
        // red button with no word on that read as something everyone could press.
        let why = ui.t(if item.own {
            "poll.end_note_own"
        } else {
            "poll.end_note_mod"
        });
        return boxed(
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .wrap()
                .child(super::common::danger(
                    t,
                    small(ui.t("poll.end")).on_click(move || ask_ui.ask_end_poll(&id, true)),
                ))
                // On one line beside the button where it fits, under it where it does not.
                .child(caption_line(t, why)),
        );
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
            // Keep open first and End poll last, as Cancel and the red Delete stand in the
            // question before a message is deleted: the way out comes before the step that
            // cannot be undone.
            .child(
                small(ui.t("poll.keep_open"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || keep_ui.ask_end_poll(&keep_id, false)),
            )
            .child(super::common::danger_confirm(
                t,
                small(ui.t("poll.end")).on_click(move || end_ui.end_poll(&id)),
            )),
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
    width: f32,
    on_input: impl FnMut(&str) + 'static,
) -> AnyView {
    boxed(super::common::with_label(
        schnellui::widgets::TextInput::new(value)
            .hint(hint)
            .invalid(refused)
            .width(width)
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
/// The name over a group of the form after the first, with more air above it than under it,
/// so the groups part: at one distance above and below, "Answers" read as much the last
/// line of the question as the head of the answers.
fn section_label(words: String) -> AnyView {
    boxed(
        schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
            top: space::s(),
            ..schnellui::layout::EdgeInsets::default()
        })
        .child(label_line(words)),
    )
}

/// The bin beside an answer, in the muted ink, and red while the pointer is on it: in the
/// text's full ink three bins were the strongest marks of the form and pulled the eye from
/// the fields. At the fewest answers a poll may have it is off, in the outline's grey: an
/// empty column there left a gap at the fields' end that nothing explained.
fn remove_button(t: &Theme, name: String, on: bool, on_click: impl FnMut() + 'static) -> AnyView {
    let hot = schnellui::signal::create_signal(false);
    let (rest, danger) = (if on { t.text_muted } else { t.outline }, t.attention);
    boxed(
        schnellui::widgets::HoverWithin::new(
            Stack::new()
                .size(size::ACTION, size::ACTION)
                .child(
                    schnellui::widgets::Pad::all(size::action_inset()).child(
                        MdIcon::outlined("delete", outlined::ICON_DELETE)
                            .size(size::glyph())
                            .color(rest)
                            .reactive_attr(Attribute::Color, move || {
                                if hot.get() && on { danger } else { rest }
                            }),
                    ),
                )
                .child(
                    button(name.clone())
                        .icon_only()
                        .tooltip(name)
                        .appearance(ButtonAppearance::Ghost)
                        .width(size::ACTION)
                        .height(size::ACTION)
                        .disabled(!on)
                        .on_click(on_click),
                ),
        )
        .on_change(move |inside| hot.set(inside)),
    )
}

pub(super) fn dialog(ui: &Ui, t: &Theme, key: &PollKey) -> AnyView {
    let (question, answers) = {
        let forms = ui.inner.forms.borrow();
        (forms.poll_question.clone(), forms.poll_answers.clone())
    };
    let busy = key.state == PollDialogState::Sending;
    let all = problems(ui, key);
    let question_ui = ui.clone();
    // As wide as the dialog less its scrollbar's strip: at the narrower form's width the
    // fields and their bins left a dead column at the right.
    let mut form = Column::new()
        .gap(space::m())
        .width(crate::theme::poll_form_w())
        .align(Align::Stretch)
        .child(label_line(ui.t("poll.question")))
        // As wide as the answers, so every field of the form ends at one edge; the bins
        // stand right of that edge.
        .child(Row::new().child(poll_field(
            ui.t("poll.question"),
            ui.t("poll.question_hint"),
            &question,
            refused(&all, PollField::Question),
            crate::theme::poll_field_w(),
            move |v| question_ui.inner.forms.borrow_mut().poll_question = v.to_owned(),
        )));
    if let Some(line) = problem(ui, t, &all, PollField::Question) {
        form = form.child(line);
    }
    let removable = answers.len() > gacast_core::MIN_POLL_ANSWERS;
    form = form.child(section_label(ui.t("poll.answers")));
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
                    crate::theme::poll_field_w(),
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
        // At two answers the bins stay, off, so the fields do not narrow when the third
        // answer comes and the column at their end reads as the bins'.
        row = row.child(remove_button(
            t,
            ui.f("poll.remove_answer", &[("n", &n)]),
            removable,
            move || {
                if removable {
                    remove_ui.remove_poll_answer(index);
                }
            },
        ));
        form = form.child(row);
        if let Some(line) = problem(ui, t, &all, PollField::Answer(index)) {
            form = form.child(line);
        }
    }
    if let Some(line) = problem(ui, t, &all, PollField::Answers) {
        form = form.child(line);
    }
    // How many answers a poll may have, beside the button that adds one: nothing said there
    // was a most until the button went away.
    let most = caption(
        t,
        ui.f(
            "poll.most_answers",
            &[("n", &gacast_core::MAX_POLL_ANSWERS)],
        ),
    );
    if answers.len() < gacast_core::MAX_POLL_ANSWERS {
        let add_ui = ui.clone();
        form = form.child(
            Row::new()
                .gap(space::m())
                .align(Align::Center)
                .child(
                    button(ui.t("poll.add_answer"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || add_ui.add_poll_answer()),
                )
                .child(most),
        );
    } else {
        form = form.child(most);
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
        .child(section_label(results.clone()))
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
                        // Fades at the edges where more of the form lies, and air under its last
                        // row: a refused form cut "Add an answer" at the edge with nothing to
                        // say the list scrolls but a thin bar.
                        .child(super::common::scroll_edges(
                            t.surface,
                            Scroll::new()
                                .label(ui.t("poll.title"))
                                .scrollbar(true)
                                .fit_width()
                                .child(
                                    schnellui::widgets::Pad::insets(
                                        schnellui::layout::EdgeInsets {
                                            bottom: space::s(),
                                            ..schnellui::layout::EdgeInsets::default()
                                        },
                                    )
                                    .child(super::common::top_air(form)),
                                ),
                        )),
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
