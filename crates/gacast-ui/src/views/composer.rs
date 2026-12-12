//! The composer under the timeline: one rounded field with Attach, the text, Emoji, and one
//! action at its end, the microphone while it is empty and Send once it has words,
//! the bar that says what a send will do in reply and edit mode, and the emoji picker.

use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Flex, FocusWithin, Justify, Panel, Row,
    Scroll, Stack, Text, TextArea, TextInput, Theme, ThemeProvider, View as _, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, muted, status_line, themed};
use crate::emoji::{Emoji, GROUPS};
use crate::theme::{GROW, SHRINK, size, space, text};
use crate::ui::{AnyViewRef, COMPOSER_INPUT, ComposerMode, EMOJI_SEARCH, MentionField, Ui};

/// Names the tests click and type into.
pub mod names {
    pub use crate::views::timeline::names::*;
    pub const ATTACH: &str = "Attach a file";
    pub const EMOJI: &str = "Emoji";
    pub const SAVE: &str = "Save";
    pub const EDITING: &str = "Editing message";
    pub const CANCEL_REPLY: &str = "Cancel reply";
    pub const CANCEL_EDIT: &str = "Cancel edit";
    pub const PICKER: &str = "Emoji picker";
    pub const SEARCH: &str = "Search emoji";
    pub const NO_MATCH: &str = "No matching emoji";
    pub const RECENT: &str = "Recently used";
    pub const MENTIONS: &str = "Mention suggestions";
    pub const SPOILER: &str = "Mark as spoiler";
    pub const SPOILER_ON: &str = "Marked as spoiler";
    pub const SPOILER_CANCEL: &str = "Don't mark as spoiler";

    /// A row of the mention list.
    #[must_use]
    pub fn mention_row(label: &str, detail: &str) -> String {
        if detail.is_empty() {
            format!("{label}, notify everyone in the room")
        } else {
            format!("{label} ({detail})")
        }
    }

    /// A message that mentions the user, which stands out in the timeline.
    pub const MENTIONS_YOU: &str = "Mentions you";

    /// The bar above the field in reply mode.
    #[must_use]
    pub fn replying(name: &str) -> String {
        format!("Replying to {name}")
    }
}

/// The composer. Its region is replaced to empty it after a send, and when its mode changes.
pub(crate) fn composer(ui: &Ui) -> AnyView {
    let key = ui.composer_key();
    // The grid has its own region, so typing in the search rebuilds the grid alone. Its
    // build starts here, with the composer's, and not when the theme is read.
    let grid = key.emoji.then(|| {
        let reference = ui.inner.regions.emoji_grid.begin(ui.emoji_grid_key());
        AnyViewRef::new(reference, emoji_grid(ui))
    });
    // The Send button too: it follows the draft from empty to not without the field.
    let send = AnyViewRef::new(ui.inner.regions.send.begin(ui.send_key()), send_button(ui));
    let mentions = AnyViewRef::new(
        ui.inner
            .regions
            .mentions
            .begin(ui.mention_key_in(MentionField::Room)),
        mention_list(ui, MentionField::Room),
    );
    let draft = ui.inner.forms.borrow().composer.clone();
    let ui = ui.clone();
    boxed(themed(move |t| {
        let mut column = Column::new()
            .align(Align::Stretch)
            .gap(space::xs())
            // Air between the rule and the field. Who is typing stands above the rule, in a
            // strip of the timeline's own (`typing_line`).
            .child(Column::new())
            .child(Column::new());
        // A replaced room takes no messages: the composer's place says so, and nothing in
        // it looks like it could be typed into.
        if key.block == ui.t("tombstone.composer") {
            return boxed(column.child(closed_bar(t, &key.block)));
        }
        if !key.block.is_empty() {
            column = column.child(status_line(t, &key.block));
        }
        if let Some(why) = &key.voice_error {
            column = column.child(notice(t, crate::views::common::error_line(t, &ui.why(why))));
        }
        match &key.mode {
            ComposerMode::Plain => {}
            ComposerMode::Reply { name, excerpt } => {
                let cancel_ui = ui.clone();
                column = column.child(mode_bar(
                    &ui,
                    t,
                    MdIcon::outlined("reply", outlined::ICON_REPLY),
                    ui.f("composer.replying", &[("name", name)]),
                    excerpt.clone(),
                    ui.t("composer.cancel_reply"),
                    None,
                    true,
                    move || {
                        cancel_ui.cancel_composing();
                    },
                ));
            }
            ComposerMode::Edit => {
                column = column.child(mode_bar(
                    &ui,
                    t,
                    MdIcon::outlined("edit", outlined::ICON_EDIT),
                    ui.t("composer.editing"),
                    String::new(),
                    ui.t("composer.cancel_edit"),
                    // The Save check at the field's end was the only sign of how an edit
                    // ends: the bar says that Enter saves it.
                    Some(ui.t("composer.edit_hint")),
                    true,
                    {
                        let cancel_ui = ui.clone();
                        move || {
                            cancel_ui.cancel_composing();
                        }
                    },
                ));
            }
        }
        // Mark as spoiler is on: a bar like the reply's says what the next send does, and its
        // close button turns it off. An edit keeps what the message was, so it shows none.
        if key.spoiler && !matches!(key.mode, ComposerMode::Edit) {
            let off_ui = ui.clone();
            column = column.child(mode_bar(
                &ui,
                t,
                MdIcon::outlined("visibility_off", outlined::ICON_VISIBILITY_OFF),
                ui.t("composer.spoiler_bar"),
                ui.t("composer.spoiler_about"),
                ui.t("composer.spoiler_cancel"),
                None,
                false,
                move || off_ui.toggle_spoiler(),
            ));
        }
        // A recording takes the field's place.
        let field: AnyView = match &key.recording {
            // A recording that could not start says so above the field, which stays there to
            // type into; Dismiss at the line's end drops it.
            Some(rec) if matches!(rec.phase, gacast_core::RecordPhase::Failed(_)) => {
                let gacast_core::RecordPhase::Failed(why) = &rec.phase else {
                    unreachable!()
                };
                let words = crate::views::recording::failed_words(&ui, why);
                let no_mic = why.id() == "err.no_microphone";
                let (dismiss_ui, settings_ui) = (ui.clone(), ui.clone());
                // A gap as wide as the field's frame between the notice and the field, so
                // the notice does not sit on the frame.
                boxed(
                    Column::new()
                        .gap(space::s())
                        .align(Align::Stretch)
                        .child(notice(
                            t,
                            // The words, then Dismiss right after them on the same line, as
                            // the quick links of other status lines sit after their words.
                            Row::new()
                                .gap(space::s())
                                .align(Align::Center)
                                .child(
                                    Flex::new()
                                        .shrink(crate::theme::SHRINK)
                                        .min_width(space::none())
                                        .child(crate::views::common::error_line(t, &words)),
                                )
                                // As tall as a small button, so it is a target to hit and
                                // not a word to aim at.
                                // In the words' own size, not the caption's.
                                // No microphone: the way to pick another input comes first.
                                .child(if no_mic {
                                    boxed(
                                        crate::views::common::inline_button(
                                            ui.t("composer.audio_settings"),
                                        )
                                        .appearance(schnellui::widgets::ButtonAppearance::Link)
                                        .height(size::SMALL)
                                        .on_click(
                                            move || {
                                                settings_ui.cancel_recording();
                                                settings_ui
                                                    .open_settings(crate::ui::SettingsTab::Audio);
                                            },
                                        ),
                                    )
                                } else {
                                    crate::views::common::nothing()
                                })
                                .child(
                                    crate::views::common::inline_button(ui.t("message.dismiss"))
                                        .appearance(schnellui::widgets::ButtonAppearance::Link)
                                        .height(size::SMALL)
                                        .on_click(move || dismiss_ui.cancel_recording()),
                                )
                                .child(schnellui::widgets::Spacer::new()),
                        ))
                        .child(field_row(&ui, t, draft, send)),
                )
            }
            Some(rec) => crate::views::recording::recording_bar(&ui, t, rec),
            None => field_row(&ui, t, draft, send),
        };
        // The `@` and `#` suggestions lie over the end of the timeline, from the composer's
        // left end, as the emoji picker lies over it from its right end: in the column they
        // pushed the timeline up a row's height while the word was typed. The layer is as
        // tall as the longest list and holds it at its bottom, a small gap above the field.
        let tall = crate::theme::mention_layer();
        let field = boxed(Column::new().align(Align::Stretch).child(field).child(
            crate::views::message::Layer {
                up: tall + space::xs(),
                height: Some(tall),
                bottom: true,
                left: true,
                level: Some(crate::theme::POPOVER_LEVEL),
                top_in_view: false,
                child: boxed(mentions),
            },
        ));
        if let Some(grid) = grid {
            // The picker lies over the end of the timeline, above the composer's right
            // end where the Emoji button is. It takes no place, so the timeline keeps its
            // height. The layer is taller than the picker ever gets and holds it at its
            // bottom, a small gap above the field: from the column's top it floated a
            // finger's width over the field and hid more of the timeline.
            let tall = size::emoji_grid_h(size::EMOJI_ROWS) + size::emoji_grid_h(size::EMOJI_ROWS);
            column = column.child(Column::new().align(Align::Stretch).child(field).child(
                crate::views::message::Layer {
                    up: tall + space::xs(),
                    height: Some(tall),
                    bottom: true,
                    left: false,
                    // Over the actions of the row under the pointer, which lie at
                    // the timeline's floating level.
                    level: Some(crate::theme::POPOVER_LEVEL),
                    top_in_view: false,
                    // Its right edge stands a little inside the composer's, off the
                    // timeline's scrollbar, which runs in a strip right of both.
                    child: picker(&ui, t, grid, crate::theme::picker_inset()),
                },
            ));
        } else {
            column = column.child(field);
        }
        boxed(column)
    }))
}

/// A notice about the composer, such as a microphone that did not open, on a thin red tint
/// with air around its words: bare red words in the gap above the field looked wedged in.
fn notice(t: &Theme, child: impl schnellui::widgets::View) -> AnyView {
    boxed(
        Panel::new()
            .insets(schnellui::layout::EdgeInsets {
                left: space::s(),
                right: space::s(),
                top: space::xs(),
                bottom: space::xs(),
            })
            .radius(size::ROW_RADIUS)
            .outline(crate::theme::chip_edge(t, crate::theme::composer_notice(t)))
            .surface(crate::theme::composer_notice(t))
            .child(child),
    )
}

/// The member or room suggestions for the word after `@` or `#`, above the field of `field`:
/// the room composer's or the thread composer's. Takes no room while nothing matches.
pub(crate) fn mention_list(ui: &Ui, field: MentionField) -> AnyView {
    let Some((shown, at, loading)) = ui.mention_key_in(field) else {
        return super::common::nothing();
    };
    let ui = ui.clone();
    let width = ui.mention_width(field);
    // Nobody matches the word: one quiet row says so, at a row's height.
    let rooms = ui
        .inner
        .mention_query
        .borrow()
        .as_ref()
        .is_some_and(|(r, _)| *r);
    boxed(themed(move |t| {
        let mut rows = Column::new().gap(space::none()).align(Align::Stretch);
        // The room's members are still on their way and the people who wrote in the loaded
        // messages match nobody: the list says it is looking, not that nobody matches.
        if shown.is_empty() && loading && !rooms {
            rows = rows.child(
                Row::new()
                    .width(width)
                    .height(crate::theme::menu_row())
                    .align(Align::Center)
                    .child(Column::new().width(space::s()))
                    .child(super::common::loading_line(
                        t,
                        ui.t("composer.mention_loading"),
                    )),
            );
        } else if shown.is_empty() {
            let ink = t.text_muted;
            rows = rows.child(
                Row::new()
                    .width(width)
                    .height(crate::theme::menu_row())
                    .align(Align::Center)
                    .child(Column::new().width(space::s()))
                    .child(
                        Text::new(ui.t(if rooms {
                            "composer.mention_no_rooms"
                        } else {
                            "composer.mention_no_people"
                        }))
                        .size(text::body())
                        .role(schnellui::a11y::Role::Status)
                        .reactive_attr(Attribute::Color, move || ink),
                    )
                    // How to be rid of it, at the row's end: the list stays while the word
                    // after the @ is typed, and nothing said that Escape closes it.
                    .child(schnellui::widgets::Spacer::new())
                    .child(
                        Text::new(ui.t("composer.mention_close_hint"))
                            .size(text::caption())
                            .reactive_attr(Attribute::Color, move || ink),
                    )
                    .child(Column::new().width(space::s())),
            );
        }
        for (index, pick) in shown.iter().enumerate() {
            let name = if pick.detail.is_empty() {
                ui.f("composer.mention_everyone", &[("label", &pick.label)])
            } else {
                ui.f(
                    "composer.mention_row",
                    &[("label", &pick.label), ("detail", &pick.detail)],
                )
            };
            let click_ui = ui.clone();
            // A person or room row as every picker has it: the picture's letters, the name,
            // and the id muted at the end. The arrow keys' pick has the selection fill.
            let seed = pick.seed.as_str();
            // A room reads as people do: its name first and its address muted at the end.
            let room = matches!(pick.target, gacast_core::MentionTarget::Room(_));
            let title = if room {
                pick.detail.clone()
            } else {
                pick.label.clone()
            };
            // @room is not a person: a plain "@" on a disc in the accent, as the @room pill in
            // a message is, and what it does where a person's id would be. On a neutral grey
            // disc it looked like a row that was off.
            let everyone = pick.detail.is_empty();
            let (initial, tint, ink, detail) = if everyone {
                (
                    "@".to_owned(),
                    t.accent,
                    t.on_accent,
                    ui.t("composer.mention_everyone_detail"),
                )
            } else {
                (
                    gacast_core::space_initials(title.trim_start_matches(['@', '#'])),
                    crate::theme::avatar_tint(t, seed),
                    crate::theme::avatar_ink(t, seed),
                    if room {
                        pick.label.clone()
                    } else {
                        pick.detail.clone()
                    },
                )
            };
            let row = schnellui::widgets::ListRow::new(title)
                .width(width)
                .height(crate::theme::menu_row())
                .padding(space::s())
                .leading_mark(initial, tint, ink, size::mention_mark())
                .leading_mark_text(text::caption())
                .title_size(text::body())
                .meta_size(text::caption())
                .trailing(detail)
                .selected(index == at)
                .on_click(move || click_ui.pick_mention(index));
            // The arrow keys' row also has the room list's bar at its left edge: the
            // selection's fill alone was faint on the list's white.
            let row = if index == at {
                row.accent_bar(t.accent)
            } else {
                row
            };
            rows = rows.child(ThemeProvider::new(
                crate::theme::rows(*t),
                super::common::with_label(row, name),
            ));
        }
        let list = super::common::with_label(
            super::common::with_role(
                Panel::new()
                    .padding(space::xs())
                    .radius(size::CARD_RADIUS)
                    .outline(t.outline)
                    .surface(t.surface)
                    .shadow()
                    .child(rows),
                schnellui::a11y::Role::List,
            ),
            ui.t("composer.mentions"),
        );
        // The room's composer lays it over the end of the timeline; the thread panel's
        // messages give up height to it.
        boxed(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                bottom: space::xs(),
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(Row::new().align(Align::End).child(list)),
        )
    }))
}

/// Who is typing, in a strip of its own between the last message and the rule above the
/// composer, so the words never lie on the last message or the rule. They start where the
/// words of the messages start. While nobody types the strip takes no room: kept empty it held
/// forty pixels of nothing under the last message, which read as the list cut short. The
/// list follows its end, so the last message stays in view when the strip comes and goes.
pub(crate) fn typing_line(ui: &Ui) -> AnyView {
    let words = ui.typing_key();
    boxed(themed(move |t| {
        if words.is_empty() {
            return boxed(Column::new());
        }
        let mut row = Row::new()
            .height(size::typing_line())
            .gap(space::xs())
            .align(Align::Center);
        {
            let (ink, dots) = (t.text_muted, t.accent);
            row = row
                // Three dots, as every chat marks somebody writing.
                .child(
                    MdIcon::outlined("more_horiz", outlined::ICON_MORE_HORIZ)
                        .size(size::glyph_small())
                        .color(dots),
                )
                .child(
                    Text::new(words.clone())
                        .size(text::caption())
                        .ellipsis()
                        .role(schnellui::a11y::Role::Status)
                        .reactive_attr(Attribute::Color, move || ink),
                );
        }
        // Air above and under the words, so they stand clear of the last message and of
        // the rule, and do not look squeezed into what was left.
        boxed(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                left: crate::theme::typing_indent(),
                top: crate::theme::typing_pad(),
                bottom: crate::theme::typing_under(),
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(row),
        )
    }))
}

/// The one action at the field's end, always in the same square: the microphone while the
/// draft is empty, Send once it has words, Save while a message is edited. Nothing greyed
/// stands beside it, and the emoji button before it never moves.
pub(crate) fn send_button(ui: &Ui) -> AnyView {
    let (ready, editing, mic_off, blocked) = ui.send_key();
    let ui = ui.clone();
    boxed(themed(move |t| {
        // An empty draft has nothing to send: the microphone records a voice message instead.
        // A room that takes no messages takes no recording either, and an edit is words only.
        if !ready && !editing && !blocked {
            let record_ui = ui.clone();
            return microphone(&ui, t, mic_off, move || record_ui.start_recording());
        }
        let (name, glyph) = if editing {
            (
                ui.t("composer.save"),
                MdIcon::outlined("check", outlined::ICON_CHECK),
            )
        } else {
            (
                ui.t("timeline.send"),
                MdIcon::outlined("send", outlined::ICON_SEND),
            )
        };
        let send_ui = ui.clone();
        // Off it has the fill of every filled button that is off, and its glyph the muted
        // text's color: it reads as off on purpose and still reads.
        let (fill, ink) = if ready {
            (t.accent, t.on_accent)
        } else {
            (t.disabled, t.text_muted)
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
                    schnellui::widgets::Pad::all(size::action_inset())
                        .child(glyph.size(size::glyph()).color(ink)),
                )
                .child(ThemeProvider::new(
                    crate::theme::on_fill(*t),
                    crate::views::common::button(name.clone())
                        .icon_only()
                        .tooltip(name)
                        // Past the frame's line above the button.
                        .tooltip_gap(space::m())
                        .appearance(ButtonAppearance::Ghost)
                        .width(size::ACTION)
                        .height(size::ACTION)
                        .disabled(!ready)
                        .on_click(move || send_ui.send_composer()),
                )),
        )
    }))
}

/// The microphone in Send's place. `off` after a recording found no microphone: the button is
/// off and says why under the pointer, until the notice above the field is dismissed.
/// `start` begins the recording: in the room's composer or in the thread's.
pub(super) fn microphone(ui: &Ui, t: &Theme, off: bool, start: impl FnMut() + 'static) -> AnyView {
    if !off {
        return crate::views::common::icon_button_clear(
            t,
            ui.t("composer.record"),
            MdIcon::outlined("mic", outlined::ICON_MIC),
            space::m(),
            start,
        );
    }
    boxed(
        Stack::new()
            .size(size::ACTION, size::ACTION)
            .child(
                schnellui::widgets::Pad::all(size::action_inset()).child(
                    // In the muted ink, not the pale one of a control that is off: at that
                    // contrast the struck microphone did not read at all, and it is the mark
                    // that says why there is no recording.
                    MdIcon::outlined("mic_off", outlined::ICON_MIC_OFF)
                        .size(size::glyph())
                        .color(t.text_muted),
                ),
            )
            .child(
                crate::views::common::button(ui.t("composer.record"))
                    .icon_only()
                    .appearance(ButtonAppearance::Ghost)
                    .width(size::ACTION)
                    .height(size::ACTION)
                    .tooltip(ui.t("composer.no_microphone_tip"))
                    .tooltip_gap(space::m())
                    .disabled(true),
            ),
    )
}

/// What a send will do, above the field: an icon, the words, the first words of the answered
/// message, the keys that end it (`hint`) and an X that goes back to plain typing. The X's
/// tooltip names Escape: a reply's bar also spelt out "Esc to cancel" beside the X, two
/// cancels side by side, and it took the room of the answered message's words.
/// `esc`: Escape does what the X does, and the X's tooltip says so. Not for the spoiler bar,
/// which Escape leaves alone.
#[allow(clippy::too_many_arguments)]
pub(super) fn mode_bar(
    ui: &Ui,
    t: &Theme,
    glyph: MdIcon,
    title: String,
    excerpt: String,
    cancel: String,
    hint: Option<String>,
    esc: bool,
    on_cancel: impl FnMut() + 'static,
) -> AnyView {
    // The answered words in the text's ink: muted on the bar's grey they were faint.
    let (ink, quiet) = (t.accent, t.text);
    let mut words = Row::new().gap(space::s()).align(Align::Center).child(
        Text::new(title)
            .size(text::caption())
            .bold()
            .reactive_attr(Attribute::Color, move || ink),
    );
    if !excerpt.is_empty() {
        // One line: a long message ends in an ellipsis and the bar keeps its height.
        words = words.child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(
                    Text::new(excerpt)
                        .size(text::caption())
                        .ellipsis()
                        .reactive_attr(Attribute::Color, move || quiet),
                ),
        );
    }
    let mut row = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .child(glyph.size(size::glyph_small()).color(ink))
        .child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(words),
        );
    if let Some(hint) = hint {
        // In the text's ink, not the muted one: on the bar's grey the muted words were faint.
        let plain = t.text;
        row = row.child(
            Text::new(hint)
                .size(text::caption())
                .reactive_attr(Attribute::Color, move || plain),
        );
    }
    let tip = if esc {
        ui.f("composer.cancel_tip", &[("action", &cancel)])
    } else {
        cancel.clone()
    };
    let row = row.child(
        Stack::new()
            .size(size::ACTION, size::ACTION)
            .child(
                schnellui::widgets::Pad::all(size::action_inset()).child(
                    MdIcon::outlined("close", outlined::ICON_CLOSE)
                        .size(size::glyph())
                        .color(t.text),
                ),
            )
            .child(
                crate::views::common::button(cancel)
                    .icon_only()
                    .tooltip(tip)
                    .appearance(ButtonAppearance::Ghost)
                    .width(size::ACTION)
                    .height(size::ACTION)
                    .on_click(on_cancel),
            ),
    );
    boxed(
        Panel::new()
            .insets(schnellui::layout::EdgeInsets {
                left: space::m(),
                right: space::xs(),
                top: space::none(),
                bottom: space::none(),
            })
            .radius(size::ROW_RADIUS)
            // A hairline round the bar, on the accent tint the answered or edited message has in
            // the timeline: in the field's grey it read as part of the field under it. Laid
            // over the page here, not see-through: the panel draws its fill over its outline.
            .outline(t.separator)
            .surface(crate::theme::laid_over(
                crate::theme::target_tint(t),
                t.page,
            ))
            // An accent rule down its left edge, as the answered or edited message has in the
            // timeline: the two are marked alike, and the bar no longer read as a grey strip
            // of the field's own under it.
            .rail(t.accent)
            .rail_width(size::QUOTE_RULE)
            .child(row),
    )
}

/// A button of the composer, lifted off the field's bottom so it sits on the middle of the
/// first line of text. With more lines it stays at the bottom, by the last one.
pub(super) fn lifted(button: impl schnellui::widgets::View) -> AnyView {
    boxed(
        schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
            bottom: size::composer_lift(),
            ..Default::default()
        })
        .child(button),
    )
}

/// The composer's place in a room that takes no messages: the reason on the muted ground,
/// as tall as the field it stands for.
fn closed_bar(t: &Theme, words: &str) -> AnyView {
    let ink = t.text_muted;
    boxed(
        Panel::new()
            .padding(space::m())
            .radius(size::CARD_RADIUS)
            .outline(crate::theme::chip_edge(t, t.surface_muted))
            .surface(t.surface_muted)
            .child(
                Row::new()
                    .gap(space::s())
                    .align(Align::Center)
                    .height(size::ACTION)
                    .child(
                        MdIcon::outlined("block", outlined::ICON_BLOCK)
                            .size(size::glyph_small())
                            .color(ink),
                    )
                    .child(
                        Text::new(words.to_owned())
                            .size(text::body())
                            .reactive_attr(Attribute::Color, move || ink),
                    ),
            ),
    )
}

/// Attach, Location and Poll, each a button; in a narrow pane one "+" menu that holds them.
/// While a message is `editing` they are off: an edit changes the words and takes no file,
/// place or poll. They keep their place, so the words do not jump sideways when an edit
/// starts or ends: with the buttons gone the text moved by their width and the caret with it.
pub(super) fn tools(ui: &Ui, t: &Theme, (tight, editing, narrow): (bool, bool, bool)) -> AnyView {
    let (attach_ui, poll_ui, location_ui) = (ui.clone(), ui.clone(), ui.clone());
    if tight {
        // A narrow pane keeps the text wide: the three tools wait in one menu.
        let menu = schnellui::widgets::ContextMenu::new()
            .name(ui.t("composer.tools"))
            .item(
                schnellui::widgets::ContextMenuItem::new(ui.t("composer.attach"))
                    .on_select(move || attach_ui.attach_file()),
            )
            .item(
                schnellui::widgets::ContextMenuItem::new(ui.t("composer.location"))
                    .on_select(move || location_ui.open_location()),
            )
            .item(
                schnellui::widgets::ContextMenuItem::new(ui.t("composer.poll"))
                    .on_select(move || poll_ui.open_poll_dialog()),
            );
        // In the narrowest pane the emoji button joins them.
        let menu = if narrow {
            let emoji_ui = ui.clone();
            menu.item(
                schnellui::widgets::ContextMenuItem::new(ui.t("composer.emoji"))
                    .on_select(move || emoji_ui.toggle_emoji()),
            )
        } else {
            menu
        };
        lifted(tools_menu(t, ui.t("composer.tools"), menu, editing))
    } else {
        boxed(
            Row::new()
                .gap(space::xs())
                .align(Align::End)
                .child(tool(
                    ui,
                    t,
                    ui.t("composer.attach"),
                    MdIcon::outlined("attach_file", outlined::ICON_ATTACH_FILE),
                    editing,
                    move || attach_ui.attach_file(),
                ))
                .child(tool(
                    ui,
                    t,
                    ui.t("composer.location"),
                    MdIcon::outlined("add_location", outlined::ICON_ADD_LOCATION),
                    editing,
                    move || location_ui.open_location(),
                ))
                .child(tool(
                    ui,
                    t,
                    ui.t("composer.poll"),
                    MdIcon::outlined("ballot", outlined::ICON_BALLOT),
                    editing,
                    move || poll_ui.open_poll_dialog(),
                )),
        )
    }
}

/// One of the composer's tools. `off` while a message is edited: the glyph in the muted ink
/// on a button that takes no click, and the tooltip says why.
pub(super) fn tool(
    ui: &Ui,
    t: &Theme,
    name: String,
    glyph: MdIcon,
    off: bool,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    if !off {
        return lifted(crate::views::common::icon_button_clear(
            t,
            name,
            glyph,
            // Past the frame's line above the button.
            space::m(),
            on_click,
        ));
    }
    lifted(
        Stack::new()
            .size(size::ACTION, size::ACTION)
            .child(
                schnellui::widgets::Pad::all(size::action_inset())
                    .child(glyph.size(size::glyph()).color(t.text_muted)),
            )
            .child(
                crate::views::common::button(name)
                    .icon_only()
                    .tooltip(ui.t("composer.tools_editing"))
                    .tooltip_gap(space::m())
                    .appearance(ButtonAppearance::Ghost)
                    .width(size::ACTION)
                    .height(size::ACTION)
                    .disabled(true),
            ),
    )
}

/// Mark as spoiler: lit while the next message, picture or video goes as a spoiler, and its
/// name says which. Off while a message is `editing`, as the tools are: an edit keeps what
/// the message was.
pub(super) fn spoiler_toggle(
    ui: &Ui,
    t: &Theme,
    on: bool,
    editing: bool,
    toggle: impl FnMut() + 'static,
) -> AnyView {
    let glyph = MdIcon::outlined("visibility_off", outlined::ICON_VISIBILITY_OFF);
    if editing {
        return tool(ui, t, ui.t("composer.spoiler"), glyph, true, toggle);
    }
    let name = if on {
        ui.t("composer.spoiler_on")
    } else {
        ui.t("composer.spoiler")
    };
    lifted(crate::views::common::icon_button_clear_on(
        t,
        name,
        glyph,
        // Past the frame's line above the button.
        space::m(),
        on,
        toggle,
    ))
}

/// A "+" button in the composer that opens `menu`: Attach, Location and Poll in a narrow pane.
/// `off` while a message is edited, as the tools in it are.
pub(super) fn tools_menu(
    t: &Theme,
    name: String,
    menu: schnellui::widgets::ContextMenu,
    off: bool,
) -> AnyView {
    // The words of the app's controls, not the toolkit's larger default, on full rows.
    let menu = menu
        .text_size(crate::theme::text::control())
        .row_height(crate::theme::menu_row());
    let ink = if off { t.text_muted } else { t.text };
    boxed(
        Stack::new()
            .size(size::ACTION, size::ACTION)
            .child(
                schnellui::widgets::Pad::all(size::action_inset()).child(
                    MdIcon::outlined("add_circle", outlined::ICON_ADD_CIRCLE)
                        .size(size::glyph())
                        .color(ink),
                ),
            )
            .child(
                crate::views::common::button(name.clone())
                    .icon_only()
                    .tooltip(name)
                    .tooltip_gap(space::m())
                    .appearance(schnellui::widgets::ButtonAppearance::Ghost)
                    .width(size::ACTION)
                    .height(size::ACTION)
                    .disabled(off)
                    .menu(menu),
            ),
    )
}

/// The field: Attach, Location, Poll, the text, Emoji and Send inside one outlined, rounded
/// box. While a message is edited, Attach, Location and Poll are off: an edit changes the
/// words and takes no file, place or poll.
fn field_row(ui: &Ui, t: &Theme, draft: String, send: AnyViewRef) -> AnyView {
    let (input_ui, emoji_ui) = (ui.clone(), ui.clone());
    let sig = ui.inner.sig;
    let (block_area, empty) = (sig.composer_block, sig.composer_empty);
    // A hair space before the placeholder's words keeps the caret off their first letter; the
    // field's name stays the bare words.
    let input_name = ui.t("timeline.input");
    let area = TextArea::new(draft)
        .placeholder(format!("{}{input_name}", crate::theme::PLACEHOLDER_AIR))
        .rows(size::COMPOSER_ROWS)
        .size(text::body())
        .wrap(WrapMode::Anywhere)
        .on_input(move |v| {
            input_ui.inner.forms.borrow_mut().composer = v.to_owned();
            input_ui.composer_typed(v);
            input_ui.note_mention_trigger(MentionField::Room, v);
            let blank = v.trim().is_empty();
            if empty.get() != blank {
                empty.set(blank);
            }
        })
        .reactive_attr(Attribute::Disabled, move || !block_area.get().is_empty());
    // The frame is three boxes, one in the other: a line, a second line inside it and the
    // field's ground. At rest the first is the outline and the second is ground too. With the
    // keyboard in the field both take the focus color, so the frame is the one focus mark of
    // the composer and nothing moves when it shows.
    let focus = sig.composer_focus;
    let (rest, lit, ground) = (t.outline, t.focus_color(), t.surface);
    let focus_ui = ui.clone();
    let field = Panel::new()
        // The attach button stands clear of the frame's left end.
        .padding(space::xs())
        .radius(size::CARD_RADIUS - size::HAIRLINE - size::HAIRLINE)
        .no_outline()
        .surface(t.surface)
        .child(
            Row::new()
                .gap(space::xs())
                .align(Align::End)
                .child(Column::new().width(space::xs()))
                .child({
                    let key = ui.composer_tools_key();
                    let reference = ui.inner.regions.composer_tools.begin(key);
                    AnyViewRef::new(reference, tools(ui, t, key))
                })
                .child(
                    // The text gives way to a narrower pane, such as one beside a docked
                    // panel, and scrolls once it is taller than a few rows.
                    Flex::new()
                        .grow(GROW)
                        .min_width(space::none())
                        .max_height(size::composer_max())
                        .child(
                            Scroll::new().fit_width().follow_end(true).child(
                                // The box around the row is the field's outline.
                                ThemeProvider::new(
                                    crate::theme::bare_field(*t),
                                    // Only the text lights the frame: a button beside it draws
                                    // its own ring, and two marks at once read as two foci.
                                    FocusWithin::new(AnyViewRef::new(
                                        ui.kept_ref(COMPOSER_INPUT),
                                        super::common::with_label(area, input_name.clone()),
                                    ))
                                    .on_change(
                                        move |inside| {
                                            let focus = focus_ui.inner.sig.composer_focus;
                                            if focus.get() != inside {
                                                focus.set(inside);
                                            }
                                            let thread = focus_ui.inner.sig.thread_focus;
                                            if inside && thread.peek(|v| *v) {
                                                thread.set(false);
                                            }
                                        },
                                    ),
                                ),
                            ),
                        ),
                )
                // While the picker is open the button keeps the fill of a header button whose
                // panel is open, so it shows what closes the picker. In the narrowest pane it
                // waits in the "+" menu.
                .child(
                    // (tight, editing, narrow): tight and narrow, and not editing.
                    if matches!(ui.composer_tools_key(), (true, false, true)) {
                        crate::views::common::nothing()
                    } else {
                        lifted(crate::views::common::icon_button_clear_on(
                            t,
                            ui.t("composer.emoji"),
                            MdIcon::outlined("mood", outlined::ICON_MOOD),
                            // Past the frame's line above the button.
                            space::m(),
                            ui.emoji_open(),
                            move || emoji_ui.toggle_emoji(),
                        ))
                    },
                )
                // Mark as spoiler, beside Emoji: it stays in sight in every width, since it
                // changes what Send does.
                .child({
                    let spoiler_ui = ui.clone();
                    spoiler_toggle(
                        ui,
                        t,
                        ui.composer_spoiler(),
                        ui.composer_tools_key().1,
                        move || spoiler_ui.toggle_spoiler(),
                    )
                })
                // More room before Send than between the other buttons, so the emoji
                // button's focus ring does not touch Send.
                .child(Column::new().width(space::xs()))
                .child(lifted(send))
                // As far from the frame's right end as Attach is from its left end.
                .child(Column::new().width(space::xs())),
        );
    // With the keyboard on a button of the field (Attach, Emoji, Send) the outer line alone
    // takes the focus color: the composer still reads as the place the keyboard is in, and
    // the button's own ring says which of its parts. With the frame at rest the field's
    // buttons looked like they had left it.
    let within = schnellui::signal::create_signal(false);
    let field = FocusWithin::new(field).on_change(move |inside| {
        if within.get() != inside {
            within.set(inside);
        }
    });
    let inner = Panel::new()
        .padding(size::HAIRLINE)
        .radius(size::CARD_RADIUS - size::HAIRLINE)
        .no_outline()
        .surface(ground)
        .child(field)
        .reactive_attr(
            Attribute::Color,
            move || {
                if focus.get() { lit } else { ground }
            },
        );
    let frame = Panel::new()
        .padding(size::HAIRLINE)
        .radius(size::CARD_RADIUS)
        .no_outline()
        .surface(rest)
        .child(inner)
        .reactive_attr(Attribute::Color, move || {
            if focus.get() || within.get() {
                lit
            } else {
                rest
            }
        });
    boxed(frame)
}

/// A cell of the picker: the emoji in a square. The emoji is the cell's name, so a screen
/// reader says what it is. `lit` gives it the selection's fill: the cell the arrow keys are
/// on, or the tab of the group that shows.
fn cell(
    t: &Theme,
    name: String,
    glyph: &'static str,
    lit: bool,
    tip: Option<String>,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    let surface = if lit { t.selection } else { t.surface };
    let mut press = crate::views::common::button(name)
        .icon_only()
        .appearance(ButtonAppearance::Ghost)
        .width(size::EMOJI_PICK)
        .height(size::EMOJI_PICK)
        .on_click(on_click);
    if let Some(tip) = tip {
        press = press.tooltip(tip);
    }
    boxed(
        Stack::new()
            .size(size::EMOJI_PICK, size::EMOJI_PICK)
            .child(
                Panel::new()
                    .padding(space::none())
                    .width(size::EMOJI_PICK)
                    .height(size::EMOJI_PICK)
                    .radius(size::ROW_RADIUS)
                    .no_outline()
                    .surface(surface)
                    .child(
                        Row::new()
                            .fill()
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .child(Text::new(glyph).size(size::EMOJI_FACE)),
                    ),
            )
            .child(press),
    )
}

/// The search of the picker: one line as wide as the grid, with a hint in place of a label
/// and a search icon inside the field at its far end. The icon lies over the field and is
/// nothing to click on.
fn search_field(ui: &Ui, t: &Theme) -> AnyView {
    let search_ui = ui.clone();
    let query = ui.inner.emoji_query.borrow().clone();
    let input = TextInput::new(query)
        .hint(ui.t("picker.search"))
        .text_size(text::body())
        .height(size::field())
        .width(size::emoji_grid_w())
        .on_input(move |v| search_ui.set_emoji_query(v));
    boxed(
        Stack::new()
            .size(size::emoji_grid_w(), size::field())
            .child(AnyViewRef::new(ui.kept_ref(EMOJI_SEARCH), input))
            .child(
                Row::new()
                    .fill()
                    .align(Align::Center)
                    .justify(Justify::End)
                    .child(
                        MdIcon::outlined("search", outlined::ICON_SEARCH)
                            .size(size::glyph_small())
                            .color(t.text_muted),
                    )
                    .child(Column::new().width(space::m())),
            ),
    )
}

/// The emoji picker above the field: the search, and under it the grid with its tabs. `inset`
/// is how far its right edge stands in from the field's.
pub(super) fn picker(ui: &Ui, t: &Theme, grid: AnyViewRef, inset: f32) -> AnyView {
    boxed(
        // Its foot is a small gap over the field (the layer's), so it reads as the Emoji
        // button's popover. Over the room's composer its right edge stands in from the
        // composer's, so its own scrollbar is not a second thumb right beside the timeline's,
        // which runs in the strip past both.
        schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
            right: inset,
            ..schnellui::layout::EdgeInsets::default()
        })
        .child(super::common::with_label(
            super::common::with_role(
                Panel::new()
                    .padding(space::s())
                    .radius(size::CARD_RADIUS)
                    .outline(t.outline)
                    .surface(t.surface)
                    .shadow()
                    .child({
                        let mut column = Column::new().gap(space::m()).align(Align::Start);
                        // Opened from a message's reactions, it says that the emoji goes
                        // there and not into the draft.
                        if ui.emoji_reacts_to().is_some() {
                            column = column.child(muted(t, ui.t("picker.reacting")));
                        }
                        column.child(search_field(ui, t)).child(grid)
                    }),
                schnellui::a11y::Role::Group,
            ),
            ui.t("picker.title"),
        )),
    )
}

/// The icon of a group's tab. A group the app has no icon for gets the smiley. Plain shapes
/// that differ in outline (a person, a paw, a fork and knife, a ball, a car, a bulb, a #):
/// the detailed emoji_* icons ran together at tab size.
fn group_icon(id: &str) -> MdIcon {
    match id {
        "people" => MdIcon::outlined("person", outlined::ICON_PERSON),
        "nature" => MdIcon::outlined("pets", outlined::ICON_PETS),
        "food" => MdIcon::outlined("restaurant", outlined::ICON_RESTAURANT),
        "activities" => MdIcon::outlined("sports_soccer", outlined::ICON_SPORTS_SOCCER),
        "travel" => MdIcon::outlined("directions_car", outlined::ICON_DIRECTIONS_CAR),
        "objects" => MdIcon::outlined("lightbulb", outlined::ICON_LIGHTBULB),
        "symbols" => MdIcon::outlined("tag", outlined::ICON_TAG),
        "flags" => MdIcon::outlined("flag", outlined::ICON_FLAG),
        _ => MdIcon::outlined("mood", outlined::ICON_MOOD),
    }
}

/// The tabs of the picker: one line icon for each group, named by the group, on a rule that
/// runs under all of them. The tab of the group that shows has the selection's fill under
/// its icon, the icon in the ink of an open header button, and a bar in the accent on the
/// rule: the accent icon and the bar alone were a thin mark beside seven icons of one color.
/// The other icons are drawn in one color, so the row reads as tabs and not as a first row of
/// emoji.
fn tabs(ui: &Ui, t: &Theme, shown: usize) -> AnyView {
    let mut row = Row::new();
    for (at, group) in GROUPS.iter().enumerate() {
        let name = ui.t(&format!("picker.group.{}", group.id));
        let tab_ui = ui.clone();
        let picked = at == shown;
        let (ink, bar, fill) = if picked {
            (crate::theme::open_ink(t), t.accent, t.selection)
        } else {
            (t.text_muted, crate::theme::CLEAR, crate::theme::CLEAR)
        };
        row = row.child(
            Column::new()
                .width(size::EMOJI_PICK)
                .align(Align::Stretch)
                .child(
                    Stack::new()
                        .size(size::EMOJI_PICK, size::EMOJI_PICK)
                        .child(
                            Row::new()
                                .fill()
                                .align(Align::Center)
                                .justify(Justify::Center)
                                .child(
                                    Panel::new()
                                        .padding(space::none())
                                        .width(crate::theme::picker_tab_fill())
                                        .height(crate::theme::picker_tab_fill())
                                        .radius(size::ROW_RADIUS)
                                        .no_outline()
                                        .surface(fill),
                                ),
                        )
                        .child(
                            Row::new()
                                .fill()
                                .align(Align::Center)
                                .justify(Justify::Center)
                                .child(group_icon(group.id).size(size::glyph()).color(ink)),
                        )
                        .child(
                            crate::views::common::button(name.clone())
                                .icon_only()
                                .tooltip(name)
                                .appearance(ButtonAppearance::Ghost)
                                .width(size::EMOJI_PICK)
                                .height(size::EMOJI_PICK)
                                .on_click(move || tab_ui.show_emoji_group(at)),
                        ),
                )
                .child(
                    Panel::new()
                        .padding(space::none())
                        .radius(space::none())
                        .height(crate::theme::picker_tab_bar())
                        .no_outline()
                        .surface(bar),
                ),
        );
    }
    boxed(
        Column::new()
            .width(size::emoji_grid_w())
            .align(Align::Stretch)
            .child(row)
            .child(schnellui::widgets::Divider::new()),
    )
}

/// What the picker shows under the search: the tabs, the emoji used last and the group that
/// is picked, or the matches of the search. Only the cells scroll.
pub(crate) fn emoji_grid(ui: &Ui) -> AnyView {
    let ui = ui.clone();
    boxed(themed(move |t| {
        let (query, cursor, shown, _) = ui.emoji_grid_key();
        let searching = !query.trim().is_empty();
        let shows = ui.emoji_shown();
        let mut column = Column::new().gap(space::xs()).align(Align::Start);
        if !searching {
            column = column.child(tabs(&ui, t, shown));
            let recent = ui.emoji_recent();
            if !recent.is_empty() {
                let mut row = Row::new();
                for one in recent {
                    let pick_ui = ui.clone();
                    row = row.child(cell(
                        t,
                        one.glyph.to_owned(),
                        one.glyph,
                        false,
                        emoji_tip(&one),
                        move || pick_ui.pick_emoji(one.glyph),
                    ));
                }
                // The sections are headed in the text's ink and bold, as the Forward dialog's
                // groups are: in the muted grey "Recently used" read as a hint, not a heading.
                column = column
                    .child(super::common::label_line(ui.t("picker.recent")))
                    .child(super::common::with_label(
                        super::common::with_role(row, schnellui::a11y::Role::Group),
                        ui.t("picker.recent"),
                    ));
            }
            if let Some(group) = GROUPS.get(shown) {
                column = column.child(super::common::label_line(
                    ui.t(&format!("picker.group.{}", group.id)),
                ));
            }
        }
        if shows.is_empty() {
            return boxed(column.child(muted(t, ui.t("picker.none"))));
        }
        let rows = shows.len().div_ceil(size::EMOJI_COLUMNS);
        let scroll_ui = ui.clone();
        boxed(
            column.child(
                Scroll::new()
                    .label(ui.t("picker.title"))
                    .scrollbar(true)
                    // The grid is a whole number of rows high, so no row is cut at its
                    // edges and none fades: a fade washed out the last whole row. The
                    // scrollbar says there is more.
                    .size(size::emoji_grid_w(), size::emoji_grid_h(rows))
                    // The arrow keys move the view with the cell they are on. A new key
                    // makes the view start where they left it instead of where it was.
                    .restoration_key(ui.emoji_scroll_key())
                    .initial_offset(ui.inner.emoji_scroll.get())
                    .on_scroll(move |offset| scroll_ui.inner.emoji_scroll.set(offset))
                    .child(cells(&ui, t, &shows, cursor)),
            ),
        )
    }))
}

/// What a cell says under the pointer: the first of the words the search finds the emoji by,
/// which is its name.
fn emoji_tip(emoji: &Emoji) -> Option<String> {
    let word = emoji.words.split_whitespace().next()?;
    let mut letters = word.chars();
    let first = letters.next()?;
    Some(first.to_uppercase().chain(letters).collect())
}

/// Rows of emoji cells. `cursor` is the place of the cell the arrow keys are on.
fn cells(ui: &Ui, t: &Theme, emoji: &[Emoji], cursor: Option<usize>) -> AnyView {
    let mut column = Column::new().align(Align::Start);
    for (row, chunk) in emoji.chunks(size::EMOJI_COLUMNS).enumerate() {
        let mut line = Row::new();
        for (at, one) in chunk.iter().enumerate() {
            let place = row * size::EMOJI_COLUMNS + at;
            let pick_ui = ui.clone();
            let glyph = one.glyph;
            line = line.child(cell(
                t,
                glyph.to_owned(),
                glyph,
                cursor == Some(place),
                emoji_tip(one),
                move || pick_ui.pick_emoji(glyph),
            ));
        }
        column = column.child(line);
    }
    boxed(column)
}
