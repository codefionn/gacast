//! The search in the open room: the field in the dock, the note of an encrypted room, the hits
//! with the matching words marked, and the header button that opens it.

use gacast_core::{SearchHit, search_excerpt};
use schnellui::widgets::{
    Align, AnyView, Attribute, Column, Flex, ListRow, Pad, Panel, RichBlock, RichDoc, RichSpan,
    RichText, Row, Scroll, SpanStyle, Text, TextInput, Theme, ThemeProvider, View as _,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, muted_wrapped, status_line, with_name};
use crate::theme::{GROW, SHRINK, size, space, text};
use crate::ui::{SearchDock, Ui};

/// Names the tests type into and click.
pub mod names {
    /// The header button that opens the search.
    pub const BUTTON: &str = "Search messages";
    /// The search field.
    pub const INPUT: &str = "Search this room";
    /// The button that sends the search.
    pub const GO: &str = "Search";
    /// The button that loads the next page of hits.
    pub const MORE: &str = "Load older results";
    /// The button that closes the panel.
    pub const CLOSE: &str = "Close search";
}

/// The kept reference of the search field, which takes the keyboard when the panel opens.
pub(crate) const SEARCH_INPUT: &str = "search-input";

/// The search panel of the open room.
pub(super) fn search_panel(ui: &Ui, t: &Theme, d: &SearchDock) -> AnyView {
    let mut body = Column::new()
        .fill()
        .gap(space::s())
        .align(Align::Stretch)
        .child(field(ui, d));
    let search = d.search.as_ref();
    if search.is_some_and(|s| s.local) {
        body = body.child(muted_wrapped(t, ui.t("search.local")));
    }
    let term = search.map(|s| s.term.clone()).unwrap_or_default();
    let loaded = search.is_some_and(|s| s.loaded);
    let hits: &[SearchHit] = search.map_or(&[], |s| s.hits.as_slice());
    // One line says where the search is: nothing searched yet, searching, nothing found, or
    // how many messages.
    // In an encrypted room the note above already says what the search does: the hint under
    // it only repeated the field and its button.
    let local = search.is_some_and(|s| s.local);
    let status = if d.error.is_some() || (term.is_empty() && local) {
        None
    } else if term.is_empty() {
        Some(ui.t("search.hint"))
    } else if !loaded {
        Some(ui.f("search.searching", &[("term", &term)]))
    } else if hits.is_empty() {
        Some(ui.f("search.none_for", &[("term", &term)]))
    } else {
        // With more pages on the server the count says it is of the first results, so it
        // does not read as the total over a "Load older results" button.
        let more = search.is_some_and(|s| s.next_batch.is_some());
        Some(ui.n(
            if more {
                "search.count_first"
            } else {
                "search.count"
            },
            hits.len() as u64,
            &[],
        ))
    };
    if let Some(status) = status {
        // While the server searches, the line has the spinner every loading line has. A search
        // that found nothing says so in the middle of the panel, with what to try next.
        body = body.child(if !term.is_empty() && !loaded {
            super::common::loading_line(t, status)
        } else if !term.is_empty() && hits.is_empty() {
            // At the left under the field, where the count, the wait and a failure stand:
            // a centred line read as a different kind of thing.
            // A muted glass before the words, so the block reads as the search's state and
            // not as words left over in an empty panel. Air above it, so it stands apart from
            // the field as a state of the panel and not as a hint under the field.
            boxed(
                Pad::insets(schnellui::layout::EdgeInsets {
                    top: space::m(),
                    ..schnellui::layout::EdgeInsets::default()
                })
                .child(
                    Row::new()
                        .gap(space::s())
                        .align(Align::Start)
                        .child(
                            MdIcon::outlined("search_off", outlined::ICON_SEARCH_OFF)
                                .size(size::glyph())
                                .color(t.text_muted),
                        )
                        .child(
                            Flex::new()
                                .grow(GROW)
                                .shrink(SHRINK)
                                .basis(space::none())
                                .min_width(space::none())
                                .child(
                                    Column::new()
                                        .gap(space::xs())
                                        .align(Align::Start)
                                        .child(
                                            Text::new(status)
                                                .size(text::body())
                                                .wrap(schnellui::widgets::WrapMode::Word)
                                                .role(schnellui::a11y::Role::Status),
                                        )
                                        .child({
                                            let ink = t.text_muted;
                                            Text::new(ui.t("search.none_hint"))
                                                .size(text::caption())
                                                .reactive_attr(Attribute::Color, move || ink)
                                        }),
                                ),
                        ),
                ),
            )
        } else {
            status_line(t, &status)
        });
    }
    // What failed first, then why, as every failure line says it.
    if let Some(error) = &d.error {
        let retry_ui = ui.clone();
        // A refusal says what the server refused.
        let forbidden = error.id() == "err.forbidden";
        let why = if forbidden {
            ui.t("search.forbidden")
        } else {
            ui.why(error)
        };
        // The reason starts at the panel's edge, where Retry under it starts: indented under
        // the headline's words it stood off the button's edge.
        let ink = t.text;
        body = body.child(
            Column::new()
                .gap(space::xs())
                .align(Align::Stretch)
                .child(super::common::error_line(t, &ui.t("search.failed")))
                .child(
                    Text::new(super::common::full_stop(&why))
                        .size(text::body())
                        .wrap(schnellui::widgets::WrapMode::Word)
                        .reactive_attr(Attribute::Color, move || ink),
                ),
        );
        // Retry for a search that may go through another time, in the shape every paging and
        // Retry button of the side panels has: outlined, as wide as the panel. Not for a
        // refusal: the same search gets the same answer, and a button that cannot help only
        // invites a second try. Search above stays on for another word.
        if !forbidden {
            body = body.child(
                super::common::button(ui.t("search.retry"))
                    .appearance(schnellui::widgets::ButtonAppearance::Outline)
                    .width(d.room as f32)
                    .on_click(move || retry_ui.search_room()),
            );
        }
    }
    // The wait for a jump and its failure stand in the card of the hit that was clicked,
    // so with several hits it is plain which one they are about.
    let mut rows = Column::new().gap(space::s()).align(Align::Stretch);
    for (at, found) in hits.iter().enumerate() {
        // A hairline between hits, so each message reads as one result to click.
        if at > 0 {
            rows = rows.child(schnellui::widgets::Divider::new());
        }
        rows = rows.child(hit_row(ui, t, d, found, &term));
    }
    if search.is_some_and(|s| s.next_batch.is_some()) {
        let more_ui = ui.clone();
        let pending = d.pending;
        rows = rows.child(
            // The next page is an outlined button, as the thread list's is, with air above
            // it so it does not read as part of the last card.
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                top: space::s(),
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(
                super::common::button(ui.t("search.more"))
                    .appearance(schnellui::widgets::ButtonAppearance::Outline)
                    .width(d.room as f32)
                    .on_click(move || more_ui.search_room_more())
                    .reactive_attr(Attribute::Disabled, move || pending),
            ),
        );
    }
    // As wide as the panel, so a long line in a card wraps instead of widening every card.
    let scroll = Scroll::new()
        .label(ui.t("search.panel"))
        .scrollbar(true)
        .fit_width()
        // A little more air under the count than between the field and the count, so the
        // count reads as about the list and the first card does not sit on it.
        .child(
            Pad::insets(schnellui::layout::EdgeInsets {
                top: space::s(),
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(rows),
        );
    body = body.child(Flex::new().grow(GROW).child(scroll));
    super::people::frame(
        t,
        d.place,
        ui.t("search.panel"),
        super::people::head(
            super::people::title(
                ui,
                "search.panel",
                "search.panel_of",
                d.room_name.as_deref(),
            ),
            ui.t("search.close"),
            ui,
        ),
        // The field stands as far under the rule as the member list's filter does.
        space::s(),
        body,
    )
}

/// The field and Search. Enter in the field searches too. Search stays on after a failure,
/// so the user can change the words and try again.
fn field(ui: &Ui, d: &SearchDock) -> AnyView {
    let (input_ui, enter_ui, go_ui) = (ui.clone(), ui.clone(), ui.clone());
    let (pending, typed) = (d.pending, ui.inner.sig.search_typed);
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    // No magnifier in the field: Search beside it does the work, and a glass
                    // inside read as a second button that did nothing.
                    .child(crate::ui::AnyViewRef::new(
                        ui.kept_ref(SEARCH_INPUT),
                        with_name(
                            TextInput::new(ui.room_search_draft())
                                .hint(ui.t("search.input"))
                                .text_size(text::body())
                                .height(size::field())
                                .on_input(move |typed| {
                                    input_ui.set_room_search_draft(typed);
                                })
                                .on_submit(move || enter_ui.search_room()),
                            ui.t("search.input"),
                        ),
                    )),
            )
            .child(
                // Search waits for words, as every form's primary does.
                super::common::button(ui.t("search.go"))
                    .on_click(move || go_ui.search_room())
                    .reactive_attr(Attribute::Disabled, move || pending || !typed.get()),
            ),
    )
}

/// One hit: who and when as a row that jumps to the message, and the words around the match
/// with the matching ones marked.
fn hit_row(ui: &Ui, t: &Theme, d: &SearchDock, found: &SearchHit, term: &str) -> AnyView {
    let name = found
        .sender_name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| found.sender.as_str().to_owned());
    let runs = search_excerpt(&found.body, term);
    let plain: String = runs.iter().map(|(run, _)| run.as_str()).collect();
    let (row_ui, card_ui, event) = (ui.clone(), ui.clone(), found.jump_target().clone());
    let clicked = d.jump_event.as_ref() == Some(&event);
    // Who and when in one accessible name, so two hits of one sender are told apart.
    let title = ui.f(
        "search.hit",
        &[("name", &name), ("time", &ui.date_time(found.timestamp_ms))],
    );
    // While the message loads the row is the picked one, with its time and a spinner after
    // it, and no line more, so the rows under it stay put.
    let busy = clicked && d.jumping;
    // The hit that was clicked, while the timeline goes there and once it shows it. The whole
    // card has the fill: the row alone tinted read as half a selection.
    let failed = clicked && !d.jumping && d.jump_error.is_some();
    // A hit whose jump failed has the thin red ground and red rule of a failed message
    // instead of the selection's fill: blue inside a red ring read as picked and wrong at
    // once. The rule at its edge still says which hit the user clicked.
    let picked = clicked && !failed;
    // The sender's badge, the sender in bold and the time muted at the row's end, as a
    // message's own line has them: a row of words alone did not read as a message to go to.
    let mut row = ListRow::new(name.clone())
        .width(d.room as f32)
        .height(crate::theme::row_title())
        .padding(space::s())
        .leading_mark(
            gacast_core::space_initials(&name),
            crate::theme::avatar_tint(t, found.sender.as_str()),
            crate::theme::avatar_ink(t, found.sender.as_str()),
            size::mention_mark(),
        )
        .leading_mark_text(text::caption())
        .title_size(text::body())
        .title_bold(true)
        .meta_size(text::caption())
        .trailing(ui.date_time(found.timestamp_ms))
        // Under the pointer the card says what a click does: a card of words alone did not
        // read as something to click.
        .tooltip(ui.t("search.jump"))
        .selected(picked)
        .value(plain)
        .on_click({
            let event = event.clone();
            move || row_ui.jump_to(&event)
        });
    if let Some(thumb) = ui.person_pixels(&found.sender) {
        let (rgba, width, height) = crate::ui::avatars::round_face(&thumb, size::mention_mark());
        row = row.leading_mark_picture(width, height, rgba);
    }
    // A match is marked as a find in a page is: bold on a marker's amber, which stands out on
    // the panel and on the picked card's selection fill alike. The selection's own blue
    // vanished into the picked card.
    let (fill, ink) = (
        crate::theme::search_mark(t),
        crate::theme::search_mark_ink(t),
    );
    let spans: Vec<RichSpan> = runs
        .into_iter()
        .map(|(run, matched)| {
            let style = if matched {
                SpanStyle {
                    bold: true,
                    color: Some(ink),
                    background: Some(fill),
                    ..SpanStyle::PLAIN
                }
            } else {
                SpanStyle::PLAIN
            };
            RichSpan::new(run, style)
        })
        .collect();
    let excerpt =
        RichText::new(RichDoc::new().block(RichBlock::Paragraph(spans))).size(text::body());
    // While the message loads, the wait stands under the words in the card, in words and
    // with a spinner: a bare spinner in the row's corner was easy to miss.
    let status: Option<AnyView> = if busy {
        // On the picked card's selection fill the muted words were faint: the wait has the
        // card's own ink.
        Some(boxed(ThemeProvider::new(
            Theme {
                text_muted: t.text,
                ..*t
            },
            super::common::loading_line(t, ui.t("search.jumping")),
        )))
    } else if !clicked || d.jumping {
        None
    } else {
        // Try again after the reason: the jump may find the message on a second try, and
        // the line alone left the card with nowhere to go. An outlined button of the panel's
        // own height, as Search and Retry above have it, not a small one to aim at.
        // The reason is in the attention red, as every failure's is, on the card's thin red
        // ground.
        d.jump_error.as_ref().map(|error| {
            let (again_ui, again) = (ui.clone(), event.clone());
            let ink = t.attention;
            // A message not in the whole history is not there on a second try either: no
            // button. One further back than a jump reads is found by the next, which goes on
            // from the pages loaded: "Load older history" says what it does.
            let action = match error.id() {
                "err.message_not_found" => super::common::nothing(),
                id => {
                    let words = if id == "err.message_too_far" {
                        ui.t("search.load_older")
                    } else {
                        ui.t("search.retry")
                    };
                    boxed(
                        super::common::button(words)
                            .appearance(schnellui::widgets::ButtonAppearance::Outline)
                            .on_click(move || again_ui.jump_to(&again)),
                    )
                }
            };
            boxed(
                Row::new()
                    .gap(space::s())
                    .align(Align::Center)
                    .child(
                        Flex::new()
                            .grow(GROW)
                            .shrink(SHRINK)
                            .basis(space::none())
                            .min_width(space::none())
                            .child(
                                Row::new()
                                    .gap(space::xs())
                                    .align(Align::Start)
                                    .child(
                                        Pad::insets(schnellui::layout::EdgeInsets {
                                            top: size::error_mark_drop(),
                                            ..schnellui::layout::EdgeInsets::default()
                                        })
                                        .child(
                                            MdIcon::outlined("error", outlined::ICON_ERROR)
                                                .size(size::glyph_small())
                                                .color(t.attention),
                                        ),
                                    )
                                    .child(
                                        Flex::new()
                                            .grow(GROW)
                                            .shrink(SHRINK)
                                            .basis(space::none())
                                            .min_width(space::none())
                                            .child(
                                                Text::new(super::common::full_stop(&ui.why(error)))
                                                    .size(text::body())
                                                    .wrap(schnellui::widgets::WrapMode::Word)
                                                    .role(schnellui::a11y::Role::Status)
                                                    .reactive_attr(Attribute::Color, move || ink),
                                            ),
                                    ),
                            ),
                    )
                    .child(action),
            )
        })
    };
    let card = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        .child(ThemeProvider::new(
            {
                // On the picked card's selection fill the muted time fell to 4:1: there it
                // has the card's own ink, as the wait under it has.
                let mut look = crate::theme::card_rows(*t);
                if picked {
                    look.text_muted = look.text;
                }
                look
            },
            super::common::with_label(row, title.clone()),
        ))
        // The words start where the row's title does.
        .child(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                left: space::s(),
                right: space::s(),
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(
                // A chevron at the words' end says a click goes to the message.
                Row::new()
                    .gap(space::s())
                    .align(Align::Center)
                    .child(
                        Flex::new()
                            .grow(GROW)
                            .shrink(SHRINK)
                            .basis(space::none())
                            .min_width(space::none())
                            .child(excerpt),
                    )
                    .child(
                        MdIcon::outlined("chevron_right", outlined::ICON_CHEVRON_RIGHT)
                            .size(size::glyph_small())
                            .color(t.text_muted),
                    ),
            ),
        );
    let card = match status {
        Some(line) => card.child(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                left: space::s(),
                right: space::s(),
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(line),
        ),
        None => card,
    };
    // The whole card is one thing to click: its row is the keyboard's stop and the words
    // under it take the pointer's click too. Under the pointer or the keyboard the card has
    // the wash of a row, and the picked card the selection's fill, from its row down to its
    // last line, with a little air under the words so they do not touch the fill's edge.
    let (hovered, focused) = (
        schnellui::signal::create_signal(false),
        schnellui::signal::create_signal(false),
    );
    let (selection, wash) = (
        t.selection,
        schnellui::widgets::wash_over(crate::theme::row_tint(t), t.surface),
    );
    // A hit whose jump failed has a rule in the attention red down its left edge, on the thin
    // red ground of a failed message, so it stays plain which hit the failure is about.
    let failed_ground = crate::theme::composer_notice(t);
    let ground = move || {
        if failed {
            failed_ground
        } else if picked {
            selection
        } else if hovered.get() || focused.get() {
            wash
        } else {
            crate::theme::CLEAR
        }
    };
    let panel = Panel::new()
        .padding(space::none())
        .radius(size::ROW_RADIUS)
        .no_outline()
        .surface(ground())
        .child(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                bottom: space::s(),
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(card),
        );
    // The failed card keeps its ground under the pointer, and the repaint that follows the
    // pointer draws no rule: it has none.
    let panel: AnyView = if failed {
        boxed(panel.rail(t.attention).rail_width(size::QUOTE_RULE))
    } else {
        boxed(panel.reactive_attr(Attribute::Color, ground))
    };
    boxed(
        schnellui::widgets::DragSource::new(title)
            .on_click(move || card_ui.jump_to(&event))
            .child(
                schnellui::widgets::FocusWithin::new(
                    schnellui::widgets::HoverWithin::new(panel)
                        .on_change(move |inside| hovered.set(inside)),
                )
                .on_change(move |inside| focused.set(inside)),
            ),
    )
}

/// The room header's button that opens the search.
pub(super) fn search_button(ui: &Ui) -> AnyView {
    let ui = ui.clone();
    boxed(super::common::themed(move |t| {
        let open = ui.inner.sig.search_open;
        super::common::icon_button_on(
            t,
            ui.t("search.button"),
            MdIcon::outlined("search", outlined::ICON_SEARCH),
            None,
            open,
            move || ui.toggle_room_search(),
        )
    }))
}
