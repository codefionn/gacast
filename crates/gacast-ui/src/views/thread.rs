//! Threads: the summary under a thread's root, the open thread in the dock with its own
//! composer, and the room's thread list.

use gacast_core::{Quoted, ThreadSummary, ThreadsPaging, TimelineItem};
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Flex, FocusWithin, ListRow, Pad, Panel,
    Row, Scroll, Stack, Text, TextArea, Theme, ThemeProvider, View, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, muted_wrapped};
use crate::theme::{size, space, text};
use crate::ui::{AnyViewRef, MentionField, THREAD_INPUT, ThreadDock, ThreadsDock, Ui};

/// "Name: words" for the latest reply of a thread.
fn latest_words(ui: &Ui, latest: &Quoted) -> String {
    let name = latest
        .sender_name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| latest.sender.as_str().to_owned());
    let words = super::message::body_words(ui, &latest.body);
    ui.f("thread.latest", &[("name", &name), ("words", &words)])
}

/// The line under a thread's root in the room: the reply count as a link that opens the
/// thread, and who said what last.
pub(super) fn summary(ui: &Ui, t: &Theme, item: &TimelineItem, thread: &ThreadSummary) -> AnyView {
    let count = ui.n("thread.replies", u64::from(thread.replies), &[]);
    let mut column = Column::new().align(Align::Start);
    if let Some(root) = item.event_id.clone() {
        let open_ui = ui.clone();
        column = column.child(
            super::common::inline_button(format!("{}, {count}", ui.t("thread.open")))
                .display(count)
                .tooltip(ui.t("thread.open"))
                .appearance(ButtonAppearance::Link)
                .text_size(text::caption())
                .on_click(move || open_ui.open_thread(&root)),
        );
    }
    if let Some(latest) = &thread.latest {
        let ink = t.text_muted;
        column = column.child(
            Text::new(latest_words(ui, latest))
                .size(text::caption())
                .wrap(WrapMode::Word)
                .reactive_attr(Attribute::Color, move || ink),
        );
    }
    boxed(column)
}

/// The open thread in the dock: its messages, then its own composer.
pub(super) fn thread_panel(ui: &Ui, t: &Theme, d: &ThreadDock) -> AnyView {
    let rows = ui.inner.regions.thread_rows.begin(ui.thread_rows_key());
    let scroll = Scroll::new()
        .label(ui.t("thread.panel"))
        .scrollbar(true)
        .fit_width()
        .follow_end(true)
        // As the room's timeline: an edge with more messages beyond it fades, so a reply
        // under the suggestions reads as scrolled away, not cut off.
        .edge_fade(t.surface, crate::theme::fade_height())
        .child(AnyViewRef::new(rows, thread_rows(ui, t, d)));
    let (input_ui, focus_ui) = (ui.clone(), ui.clone());
    let replaced = d.replaced;
    // A text area like the room's composer: it grows with the words up to a few rows and
    // then scrolls. Enter sends, Shift+Enter starts a new line.
    // The caret keeps off the placeholder's first letter, as in the room's composer.
    let input_name = ui.t("thread.input");
    let field = TextArea::new(ui.thread_draft())
        .placeholder(format!("{}{input_name}", crate::theme::PLACEHOLDER_AIR))
        .rows(size::COMPOSER_ROWS)
        .size(text::body())
        .wrap(WrapMode::Word)
        .on_input(move |typed| input_ui.set_thread_draft(typed))
        // A replaced room takes no messages, in a thread neither.
        .reactive_attr(Attribute::Disabled, move || replaced);
    let field = AnyViewRef::new(
        ui.kept_ref(THREAD_INPUT),
        super::common::with_label(field, input_name),
    );
    let field = super::common::boxed(field);
    // The `@` and `#` suggestions above the field, as above the room's composer.
    let mentions = AnyViewRef::new(
        ui.inner
            .regions
            .thread_mentions
            .begin(ui.mention_key_in(MentionField::Thread)),
        super::composer::mention_list(ui, MentionField::Thread),
    );
    let mut body = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        // The messages give up height to the suggestions, so the panel's head stays put.
        .child(
            Flex::new()
                .grow(crate::theme::GROW)
                .shrink(crate::theme::SHRINK)
                .basis(space::none())
                .min_height(space::none())
                .child(scroll),
        )
        .child(mentions);
    if replaced {
        body = body.child(super::common::status_line(t, &ui.t("tombstone.composer")));
    }
    let focus = ui.inner.sig.thread_focus;
    // Send is the room composer's square at the field's end, filled once there are words: a
    // worded button made the field two lines tall in a narrow panel, and the two composers
    // looked like two kinds of thing.
    // While the draft is empty the square is the microphone, as in the room's composer.
    let key = ui.thread_send_key(replaced);
    let send = AnyViewRef::new(
        ui.inner.regions.thread_send.begin(key),
        send_button(ui, t, key),
    );
    // Attach before the words, as in the room's composer; the thread's answer is the file.
    // A replaced room takes no file.
    // Beside the room the panel is narrow: Attach and Mark as spoiler wait in one "+" menu, as
    // the room composer's tools do in a narrow pane, so the words keep room for a sentence.
    let beside = d.place == crate::ui::DockPlace::Beside;
    let attach = if replaced {
        super::common::nothing()
    } else if beside {
        let (attach_ui, spoiler_ui) = (ui.clone(), ui.clone());
        let spoiler_words = if d.spoiler {
            ui.t("composer.spoiler_cancel")
        } else {
            ui.t("composer.spoiler")
        };
        let menu = schnellui::widgets::ContextMenu::new()
            .name(ui.t("composer.tools"))
            .item(
                schnellui::widgets::ContextMenuItem::new(ui.t("composer.attach"))
                    .on_select(move || attach_ui.attach_thread_file()),
            )
            .item(
                schnellui::widgets::ContextMenuItem::new(spoiler_words)
                    .on_select(move || spoiler_ui.toggle_thread_spoiler()),
            );
        super::composer::lifted(super::composer::tools_menu(
            t,
            ui.t("composer.tools"),
            menu,
            false,
        ))
    } else {
        let attach_ui = ui.clone();
        super::composer::tool(
            ui,
            t,
            ui.t("composer.attach"),
            MdIcon::outlined("attach_file", outlined::ICON_ATTACH_FILE),
            false,
            move || attach_ui.attach_thread_file(),
        )
    };
    // Mark as spoiler, as in the room's composer: the next reply or file goes hidden.
    let spoiler = if replaced || beside {
        super::common::nothing()
    } else {
        let spoiler_ui = ui.clone();
        super::composer::spoiler_toggle(ui, t, d.spoiler, false, move || {
            spoiler_ui.toggle_thread_spoiler();
        })
    };
    // Emoji, as in the room's composer: the picker opens over this field and its emoji goes
    // into the reply. Without it a thread took no emoji but typed ones.
    let emoji_ui = ui.clone();
    let emoji = super::composer::lifted(crate::views::common::icon_button_clear_on(
        t,
        ui.t("composer.emoji"),
        MdIcon::outlined("mood", outlined::ICON_MOOD),
        // Past the frame's line above the button.
        space::m(),
        d.emoji,
        move || emoji_ui.toggle_thread_emoji(),
    ));
    let text = Flex::new()
        .grow(crate::theme::GROW)
        .min_width(space::none())
        .max_height(size::composer_max())
        .child(
            Scroll::new()
                .fit_width()
                .follow_end(true)
                .child(ThemeProvider::new(
                    crate::theme::bare_field(*t),
                    FocusWithin::new(super::common::with_name(field, ui.t("thread.input")))
                        .on_change(move |inside| {
                            let focus = focus_ui.inner.sig.thread_focus;
                            if focus.peek(|v| *v) != inside {
                                focus.set(inside);
                            }
                        }),
                )),
        );
    // The frame of the room's composer: the outline at rest; with the keyboard in the text,
    // two hairlines in the focus color, as thick as the room composer's focus edge.
    let (rest, lit, ground) = (t.outline, t.focus_color(), t.surface);
    let ring = move || if focus.get() { lit } else { ground };
    let within = schnellui::signal::create_signal(false);
    let frame = Panel::new()
        .padding(size::HAIRLINE)
        .radius(size::CARD_RADIUS)
        .no_outline()
        .surface(rest)
        .child(
            Panel::new()
                .padding(size::HAIRLINE)
                .radius(size::CARD_RADIUS - size::HAIRLINE)
                .no_outline()
                .surface(ground)
                .child(
                    // The room composer's insets and lift, so the two fields are the same
                    // height and their words and Send stand at the same places. The keyboard
                    // on Emoji or Send lights the outer line, as it does there.
                    FocusWithin::new(
                        Panel::new()
                            .padding(space::xs())
                            .radius(size::CARD_RADIUS - size::HAIRLINE - size::HAIRLINE)
                            .no_outline()
                            .surface(ground)
                            // Send at the end of the last line, as in the room's composer.
                            .child(
                                Row::new()
                                    .gap(space::xs())
                                    .align(Align::End)
                                    .child(attach)
                                    .child(text)
                                    .child(spoiler)
                                    .child(emoji)
                                    .child(Column::new().width(space::xs()))
                                    .child(super::composer::lifted(send))
                                    .child(Column::new().width(space::xs())),
                            ),
                    )
                    .on_change(move |inside| {
                        if within.get() != inside {
                            within.set(inside);
                        }
                    }),
                )
                .reactive_attr(Attribute::Color, ring),
        )
        .reactive_attr(Attribute::Color, move || {
            if focus.get() || within.get() {
                lit
            } else {
                rest
            }
        });
    // A voice message being recorded takes the field's place, as in the room's composer. One
    // that could not start says so above the field, which stays there to type into.
    let frame: AnyView = match &d.recording {
        Some(rec) if matches!(rec.phase, gacast_core::RecordPhase::Failed(_)) => boxed(
            Column::new()
                .gap(space::s())
                .align(Align::Stretch)
                .child(super::recording::recording_bar(ui, t, rec))
                .child(frame),
        ),
        Some(rec) => super::recording::recording_bar(ui, t, rec),
        None => boxed(frame),
    };
    // Mark as spoiler is on: the room composer's bar says so above the field, and its close
    // button turns it off. In the narrow panel it is the one sign of it.
    let frame = if d.spoiler && !replaced {
        let off_ui = ui.clone();
        boxed(
            Column::new()
                .gap(space::xs())
                .align(Align::Stretch)
                .child(super::composer::mode_bar(
                    ui,
                    t,
                    MdIcon::outlined("visibility_off", outlined::ICON_VISIBILITY_OFF),
                    // The panel is too narrow for the room bar's sentence: the title alone.
                    ui.t("composer.spoiler_on"),
                    String::new(),
                    ui.t("composer.spoiler_cancel"),
                    None,
                    false,
                    move || off_ui.toggle_thread_spoiler(),
                ))
                .child(frame),
        )
    } else {
        frame
    };
    // The picker lies over the thread's messages, above the field's right end where its
    // Emoji button is, as over the room's composer. It takes no place in the panel.
    body =
        if d.emoji {
            let grid = AnyViewRef::new(
                ui.inner.regions.emoji_grid.begin(ui.emoji_grid_key()),
                super::composer::emoji_grid(ui),
            );
            let tall = size::emoji_grid_h(size::EMOJI_ROWS) + size::emoji_grid_h(size::EMOJI_ROWS);
            body.child(Column::new().align(Align::Stretch).child(frame).child(
                super::message::Layer {
                    up: tall + space::xs(),
                    height: Some(tall),
                    bottom: true,
                    left: false,
                    level: Some(crate::theme::POPOVER_LEVEL),
                    top_in_view: false,
                    child: super::composer::picker(ui, t, grid, space::none()),
                },
            ))
        } else {
            body.child(frame)
        };
    super::people::frame(
        t,
        d.place,
        ui.t("thread.panel"),
        // A thread opens from the room or from the thread list: the arrow goes to the list,
        // the X back to the room.
        super::people::head_with_back(
            super::people::title(
                ui,
                "thread.panel",
                "thread.panel_of",
                d.room_name.as_deref(),
            ),
            ui.t("thread.close"),
            ui.t("thread.back_to_list"),
            {
                let (list_ui, room) = (ui.clone(), d.room_id.clone());
                move || list_ui.dispatch(gacast_core::Command::OpenThreads { room: room.clone() })
            },
            ui,
        ),
        space::m(),
        Flex::new().grow(crate::theme::GROW).child(body),
    )
}

/// The Send of the thread composer: the room composer's square, filled once there are words,
/// and off in the disabled fill while the room takes no messages. While the draft is empty
/// it is the microphone, off when the last recording found none. `key` is
/// [`Ui::thread_send_key`].
pub(super) fn send_button(ui: &Ui, t: &Theme, key: (bool, bool, bool)) -> AnyView {
    let (replaced, empty, mic_off) = key;
    if !replaced && empty {
        let record_ui = ui.clone();
        return super::composer::microphone(ui, t, mic_off, move || {
            record_ui.start_thread_recording()
        });
    }
    let off = replaced || empty;
    let send_ui = ui.clone();
    let (fill, ink) = if off {
        (t.disabled, t.text_muted)
    } else {
        (t.accent, t.on_accent)
    };
    boxed(
        Stack::new()
            .size(size::ACTION, size::ACTION)
            .child(
                Panel::new()
                    .width(size::ACTION)
                    .height(size::ACTION)
                    .no_outline()
                    .radius(size::ROW_RADIUS)
                    .surface(fill),
            )
            .child(
                Pad::all(size::action_inset()).child(
                    MdIcon::outlined("send", outlined::ICON_SEND)
                        .size(size::glyph())
                        .color(ink),
                ),
            )
            .child(ThemeProvider::new(
                crate::theme::on_fill(*t),
                super::common::button(ui.t("thread.send"))
                    .icon_only()
                    .tooltip(ui.t("timeline.send"))
                    // Past the frame's line above the button, as in the room's composer.
                    .tooltip_gap(space::m())
                    .appearance(ButtonAppearance::Ghost)
                    .width(size::ACTION)
                    .height(size::ACTION)
                    .disabled(off)
                    .on_click(move || send_ui.send_thread_reply()),
            )),
    )
}

/// The messages of the open thread, the root first: avatar, name, what the message answers
/// and its body, with rich text and pills as in the room, then its trust marker and, for
/// an own message, whether it was sent.
pub(super) fn thread_rows(ui: &Ui, t: &Theme, d: &ThreadDock) -> AnyView {
    let items = ui.thread_items();
    // As wide as the panel less the scrollbar's gutter, as the timeline keeps its rows off its
    // scrollbar: the words beside each avatar wrap inside it.
    let mut rows = Column::new()
        .width((d.room as f32 - size::GUTTER).max(space::none()))
        .gap(space::m())
        .align(Align::Stretch);
    if items.is_empty() {
        return boxed(rows.child(super::common::loading_line(t, ui.t("thread.loading"))));
    }
    for (at, item) in items.iter().enumerate() {
        // The root and its replies part at a rule that counts them, as a day does in the room.
        if at == 1 {
            let count = ui.n("thread.replies", (items.len() - 1) as u64, &[]);
            rows = rows.child(super::timeline::ruled(
                super::timeline::subdued(t, count),
                None,
            ));
        }
        let name = super::timeline::sender(item);
        // A reply right after one of the same sender continues it, as in the room: no face and
        // no name, so two replies of one person read as one turn and not as two posts.
        // A reply that mentions the user starts a turn of its own, with face and name, so its
        // tinted block does not stand nameless under the one before.
        let continues = at > 1
            && !item.mentions_me
            && items.get(at - 1).is_some_and(|before| {
                before.sender == item.sender
                    && item.timestamp_ms.saturating_sub(before.timestamp_ms)
                        <= size::GROUP_WINDOW_MS
            });
        let ink = crate::theme::sender_ink(t, item.sender.as_str());
        let muted = t.text_muted;
        let mut name_line = Row::new()
            .gap(space::s())
            .align(Align::Center)
            .wrap()
            .child(
                Text::new(name.clone())
                    .size(text::caption())
                    .bold()
                    .reactive_attr(Attribute::Color, move || ink),
            )
            // The time after the name, as in the room.
            .child(
                Text::new(crate::format::clock(item.timestamp_ms))
                    .size(text::caption())
                    .reactive_attr(Attribute::Color, move || muted),
            );
        // Who the sender is stays visible here as in the room, by the room's rule: a
        // verified person has the icon alone, a changed identity its words.
        let mark = match ui.with_state(|s| crate::ui::identity_mark(s, &item.sender)) {
            crate::ui::IdentityMark::Verified => {
                Some(super::timeline::verified_icon(ui, t, &item.sender))
            }
            mark => super::people::mark_view(ui, t, mark),
        };
        if let Some(mark) = mark {
            name_line = name_line.child(mark);
        }
        let mut words = Column::new().gap(space::xs()).align(Align::Stretch);
        if !continues {
            words = words.child(name_line);
        }
        if let Some(reply) = &item.reply_to {
            words = words.child(super::message::quote(ui, t, reply));
        }
        words = words.child(super::timeline::body(ui, t, item, !continues));
        // A vote or an end of a poll in the thread is on its way or failed, as in the room.
        if let Some(line) = super::message::op_line(ui, t, item) {
            words = words.child(line);
        }
        if let Some(line) = super::timeline::trust_marker(ui, t, &item.trust) {
            words = words.child(line);
        }
        if item.own
            && let Some(line) = super::timeline::send_line(ui, t, item)
        {
            words = words.child(line);
        }
        let line = Row::new()
            .gap(space::s())
            .align(Align::Start)
            .child(if continues {
                // The face's place stays, so the words start where the turn's first ones did.
                boxed(Column::new().width(size::member_avatar()))
            } else {
                super::common::face(
                    t,
                    ui.avatar_pixels(item.sender_avatar.as_deref()).as_ref(),
                    item.sender.as_str(),
                    &name,
                    size::member_avatar(),
                )
            })
            .child(
                Flex::new()
                    .grow(crate::theme::GROW)
                    .shrink(crate::theme::SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(words),
            );
        // A message that mentions the user is tinted whole, as in the room.
        rows = rows.child(if item.mentions_me {
            let (tint, rule) = super::timeline::mention_ground(t);
            boxed(
                schnellui::widgets::Panel::new()
                    .padding(space::xs())
                    .radius(size::ROW_RADIUS)
                    .no_outline()
                    .surface(tint)
                    .rail(rule)
                    .rail_width(size::QUOTE_RULE)
                    // Past the rule, so the avatar keeps the room's air from it.
                    .child(
                        Pad::insets(EdgeInsets {
                            left: size::QUOTE_RULE,
                            ..EdgeInsets::default()
                        })
                        .child(line),
                    ),
            )
        } else {
            // The same insets with no ground, so every avatar of the thread stands at one x.
            boxed(
                Pad::insets(EdgeInsets {
                    left: space::xs() + size::QUOTE_RULE,
                    right: space::xs(),
                    top: space::xs(),
                    bottom: space::xs(),
                })
                .child(line),
            )
        });
    }
    boxed(rows)
}

/// The threads of the open room, newest activity first. A click opens one.
pub(super) fn thread_list(ui: &Ui, t: &Theme, d: &ThreadsDock) -> AnyView {
    let width = d.room as f32;
    let mut rows = Column::new().gap(space::xs()).align(Align::Stretch);
    match &d.rows {
        None => rows = rows.child(super::common::loading_line(t, ui.t("thread.list_loading"))),
        Some(list) if list.is_empty() => {
            rows = match d.paging {
                ThreadsPaging::Loading => rows.child(more_threads(ui, t, d.paging, true, width)),
                // No list to stand under: the failure, what to do and its Retry stand in the
                // middle of the panel, not at its top over an empty page.
                ThreadsPaging::Failed => return list_frame(ui, t, d, first_failed(ui, t, width)),
                _ => rows.child(muted_wrapped(t, ui.t("thread.none"))),
            };
        }
        Some(list) => {
            for (at, thread) in list.iter().enumerate() {
                // A hairline between threads, as between search hits, so each reads as one
                // thing to click.
                if at > 0 {
                    rows = rows.child(schnellui::widgets::Divider::new());
                }
                let root = Quoted {
                    sender: thread.sender.clone(),
                    sender_name: thread.sender_name.clone(),
                    body: thread.body.clone(),
                };
                let count = ui.n("thread.replies", u64::from(thread.replies), &[]);
                let subtitle = match &thread.latest {
                    Some(latest) => format!("{count} \u{b7} {}", latest_words(ui, latest)),
                    None => count,
                };
                let (row_ui, event) = (ui.clone(), thread.root.clone());
                // The root's sender in front, as a room row has its mark: threads tell apart
                // by who started them.
                let starter = thread
                    .sender_name
                    .clone()
                    .unwrap_or_else(|| thread.sender.as_str().to_owned());
                let seed = thread.sender.as_str();
                // The mark already says who started it: the title is the root's words alone,
                // so more of them fit. The name a reader hears keeps the sender.
                let heard = latest_words(ui, &root);
                let title = super::message::body_words(ui, &root.body);
                let row = ListRow::new(title)
                    .width(d.room as f32)
                    .height(crate::theme::row_title())
                    .padding(space::s())
                    .leading_mark(
                        gacast_core::space_initials(&starter),
                        crate::theme::avatar_tint(t, seed),
                        crate::theme::avatar_ink(t, seed),
                        size::row_mark(),
                    )
                    .leading_mark_text(text::body())
                    .title_size(text::body())
                    // In bold, as a room row's name: the root's words head the row and the
                    // line under them is detail.
                    .title_bold(true)
                    // The title tells threads apart: in a narrow panel it goes on to a
                    // second line before it is cut.
                    .title_wrap(true)
                    // The last reply's words stay on one line, cut at its end: wrapped, they
                    // left one or two words on a line of their own and the rows took uneven
                    // heights. The time stands at the title's end, so the line has the room
                    // for the count and the start of the reply.
                    .subtitle_wrap(false)
                    .meta_size(text::caption())
                    // When it last moved stands at the title's end, as a room row has its
                    // time, and the second line starts with how many replies there are: three
                    // runs of grey on one line, the time first, read as one dense blur.
                    .trailing(ui.preview_time(thread.activity_ms))
                    .subtitle(subtitle.clone())
                    .value(subtitle)
                    .on_click(move || row_ui.open_thread(&event));
                rows = rows.child(ThemeProvider::new(
                    crate::theme::rows(*t),
                    super::common::with_label(row, heard),
                ));
            }
            // Air between the last thread and the list's end, and one height for every state
            // of it (the button, the wait, the end, a failure), so nothing above moves when
            // the next page is asked for.
            rows = rows.child(
                Pad::insets(schnellui::layout::EdgeInsets {
                    top: space::s(),
                    ..schnellui::layout::EdgeInsets::default()
                })
                .child(
                    Column::new()
                        .min_height(size::field())
                        .align(Align::Stretch)
                        .justify(schnellui::widgets::Justify::Center)
                        .child(more_threads(ui, t, d.paging, false, width)),
                ),
            );
        }
    }
    let scroll = Scroll::new()
        .label(ui.t("thread.list"))
        .scrollbar(true)
        .child(rows);
    list_frame(ui, t, d, boxed(scroll))
}

/// The thread list's panel with its head over `body`.
fn list_frame(ui: &Ui, t: &Theme, d: &ThreadsDock, body: AnyView) -> AnyView {
    super::people::frame(
        t,
        d.place,
        ui.t("thread.list"),
        super::people::head(
            super::people::title(ui, "thread.list", "thread.list_of", d.room_name.as_deref()),
            ui.t("thread.close_list"),
            ui,
        ),
        space::m(),
        Flex::new().grow(crate::theme::GROW).child(body),
    )
}

/// The first page failed: the error, a sentence on what to do and Retry, in the middle of the
/// panel.
fn first_failed(ui: &Ui, t: &Theme, width: f32) -> AnyView {
    let (retry_ui, muted) = (ui.clone(), t.text_muted);
    boxed(
        Column::new()
            .fill()
            .gap(space::s())
            .align(Align::Center)
            .justify(schnellui::widgets::Justify::Center)
            .child(super::common::error_line(t, &ui.t("thread.first_failed")))
            .child(
                Text::new(ui.t("thread.first_failed_hint"))
                    .size(text::caption())
                    .align(schnellui::widgets::TextAlign::Center)
                    .wrap(schnellui::widgets::WrapMode::Word)
                    .reactive_attr(Attribute::Color, move || muted),
            )
            .child(Column::new().height(space::xs()))
            // The one shape of every paging and Retry button of the side panels: outlined and
            // as wide as the panel's rows. A small filled Retry here and wide outlined ones
            // elsewhere looked like two kinds of thing.
            .child(
                super::common::button(ui.t("thread.retry_more"))
                    .appearance(ButtonAppearance::Outline)
                    .width(width)
                    .on_click(move || retry_ui.load_more_threads()),
            ),
    )
}

/// The end of the thread list: a button for the next page, the page loading, the end, or a
/// failed page with a button to try it again. The list scrolls without telling where it
/// ends, so the next page waits for the button.
/// `first` says no page came in yet, so a failure is not about the "next" threads.
fn more_threads(ui: &Ui, t: &Theme, paging: ThreadsPaging, first: bool, width: f32) -> AnyView {
    // The next page and Try again after a failure are the same outlined button: a bare link
    // for one and a button for the other looked like two kinds of thing.
    let more = |label: &'static str, width: f32| {
        let ui2 = ui.clone();
        boxed(
            super::common::button(ui.t(label))
                .appearance(ButtonAppearance::Outline)
                .width(width)
                .on_click(move || ui2.load_more_threads()),
        )
    };
    match paging {
        // As wide as the rows above it, so the next page reads as the list's own end and not
        // as a small control stuck at its left.
        ThreadsPaging::More => more("thread.load_more", width),
        ThreadsPaging::Loading if first => {
            super::common::loading_line(t, ui.t("thread.list_loading"))
        }
        // The next page loading stands where its button stood, in the middle and in the
        // text's own ink: in the rows' grey under the rows it read as one more line of detail.
        ThreadsPaging::Loading => boxed(
            Row::new()
                .width(width)
                .justify(schnellui::widgets::Justify::Center)
                .child(super::common::loading_line(
                    &Theme {
                        text_muted: t.text,
                        ..*t
                    },
                    ui.t("thread.loading_more"),
                )),
        ),
        // In the middle under the rows, where the next page's wait and its button stand, so
        // the list's end is said in one place in every state.
        ThreadsPaging::End => boxed(
            Row::new()
                .width(width)
                .min_height(size::field())
                .align(Align::Center)
                .justify(schnellui::widgets::Justify::Center)
                .child({
                    let muted = t.text_muted;
                    Flex::new()
                        .grow(crate::theme::GROW)
                        .basis(space::none())
                        .min_width(space::none())
                        .child(
                            Text::new(ui.t("thread.list_end"))
                                .size(text::body())
                                .align(schnellui::widgets::TextAlign::Center)
                                .wrap(WrapMode::Word)
                                .reactive_attr(Attribute::Color, move || muted),
                        )
                }),
        ),
        // What failed in the middle, and under it Retry as wide as the rows, in the place and
        // the shape of the button that asked for the page: a small Retry at the end of the
        // line stood off centre under the full-width button it replaced.
        ThreadsPaging::Failed => boxed(
            Column::new()
                .width(width)
                .gap(space::s())
                .align(Align::Center)
                .child(super::common::error_line(
                    t,
                    &ui.t(if first {
                        "thread.first_failed"
                    } else {
                        "thread.more_failed"
                    }),
                ))
                .child(more("thread.retry_more", width)),
        ),
    }
}

/// The room header's button that opens the thread list.
pub(super) fn threads_button(ui: &Ui) -> AnyView {
    let ui = ui.clone();
    boxed(super::common::themed(move |t| {
        let open = ui.inner.sig.threads_open;
        super::common::icon_button_on(
            t,
            ui.t("thread.button"),
            MdIcon::outlined("forum", outlined::ICON_FORUM),
            None,
            open,
            move || ui.toggle_threads(),
        )
    }))
}
