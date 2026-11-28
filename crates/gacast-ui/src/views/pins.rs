//! The pinned bar at the top of the open room: the newest pin, how many there are, and on
//! request every pin. A click on a pin scrolls the timeline to it, loading older messages
//! first when it is not loaded.

use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Divider, Flex, Justify, LoadingSpinner,
    Pad, Panel, Row, Scroll, Stack, Text, Theme, View, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{avatar, boxed, button, error_line, with_label};
use crate::theme::{GROW, KEEP, SHRINK, size, space, text};
use crate::ui::{AnyViewRef, PinRow, PinsKey, Ui};

/// Names the tests look for.
pub mod names {
    pub const BAR: &str = "Pinned messages";
    pub const SHOW_ALL: &str = "Show all pinned messages";
    pub const SHOW_LESS: &str = "Show latest pin only";
    pub const LOADING: &str = "Looking for pinned message in history…";
    pub const NOT_LOADED: &str = "Message not loaded yet";
    pub const LOAD: &str = "Load";
    pub const RETRY: &str = "Try again";
    pub const UNPINNED: &str = "Unpinned for everyone in the room.";
    pub const UNDO: &str = "Undo";

    /// The title of the bar with `count` pins.
    pub fn count(count: usize) -> String {
        if count == 1 {
            "1 pinned message".to_owned()
        } else {
            format!("{count} pinned messages")
        }
    }

    /// The button of one pin whose line reads `text`.
    pub fn jump(text: &str) -> String {
        format!("Show the pinned message: {text}")
    }

    /// The button that takes the pin off the message whose line reads `text`.
    pub fn unpin(text: &str) -> String {
        format!("Unpin: {text}")
    }
}

/// The keyboard stays on the toggle when a click on it builds the bar again.
const TOGGLE: &str = "pins/toggle";

pub(super) fn bar(ui: &Ui, t: &Theme, key: &PinsKey) -> AnyView {
    if key.pins.is_empty() && key.error.is_none() && !key.loading && !key.undo {
        return boxed(Column::new());
    }
    let muted = t.text_muted;
    // What the card's padding and its edge leave of the column.
    let inner = crate::theme::card_inner(key.width as f32, space::xs());
    let mut column = Column::new().align(Align::Stretch);
    // A failed jump stands under the pin it went to, and the wait for one is a spinner in
    // that pin's row: lines under the whole strip did not say which pin they were about.
    let mut failure = key.error.as_ref().map(|why| failure_line(ui, t, key, why));
    let failed_pin = key.retry.as_ref().filter(|_| key.jump_failed);
    let mut wait_shown = false;
    if let Some(newest) = key.pins.first() {
        let count = Text::new(ui.n("pins.count", key.pins.len() as u64, &[]))
            .size(text::caption())
            .bold()
            .reactive_attr(Attribute::Color, move || muted);
        // The pin stands in a box as tall as a row, so it is level with the words beside it.
        let mark = Column::new()
            .size(size::ACTION, size::ACTION)
            .align(Align::Center)
            .justify(Justify::Center)
            .child(
                MdIcon::outlined("push_pin", outlined::ICON_PUSH_PIN)
                    .size(size::glyph_small())
                    .color(t.accent),
            );
        if key.expanded {
            // Opened: the count heads the list, and every pin has a row of its own with its
            // Unpin at the end.
            column = column.child(
                Row::new()
                    .align(Align::Center)
                    .child(mark)
                    .child(Flex::new().grow(GROW).basis(space::none()).child(count))
                    .child(toggle(ui, t, true)),
            );
            let mut rows = Column::new().align(Align::Stretch);
            for pin in &key.pins {
                let busy = key.jumping.as_ref() == Some(&pin.target);
                wait_shown |= busy;
                rows = rows.child(Divider::new()).child(pin_row(
                    ui,
                    t,
                    pin,
                    inner,
                    None,
                    key.can_pin,
                    busy,
                ));
                // The failure starts where the pin's words do, past its badge, so it reads
                // as that pin's and not as the row above's.
                if failed_pin == Some(&pin.target)
                    && let Some(line) = failure.take()
                {
                    rows = rows.child(below(crate::theme::pin_words_inset(), line));
                }
            }
            // Many pins scroll inside the strip, which takes at most a part of the window's
            // height: the open list pushed the timeline far down.
            column = column.child(
                Flex::new()
                    .max_height(crate::theme::pins_list_most(key.window_h as f32))
                    .child(
                        Scroll::new()
                            .label(ui.t("pins.bar"))
                            .scrollbar(true)
                            .fit_width()
                            .child(rows),
                    ),
            );
        } else {
            // Shut: one line. The newest pin takes the width, the count and the toggle stand
            // at its end, and Unpin waits in the opened list.
            // The count lies in the pin's row, so the row's hover and focus span the bar up
            // to the toggle.
            // The toggle stands at the end with one pin too: Unpin there took the chevron's
            // place, so the same corner opened the list in one room and took a pin off for
            // everyone in another.
            let room = inner - size::ACTION - size::ACTION;
            let busy = key.jumping.as_ref() == Some(&newest.target);
            wait_shown |= busy;
            let line = Row::new()
                .align(Align::Center)
                .child(mark)
                .child(pin_row(
                    ui,
                    t,
                    newest,
                    room,
                    Some(boxed(count)),
                    false,
                    busy,
                ))
                .child(toggle(ui, t, false));
            column = column.child(line);
        }
    }
    // The wait and the failure lines start where the pin's words do, past the pin, so they
    // read as the pin's and not as the strip's own state.
    let inset = if key.pins.is_empty() || key.expanded {
        space::s()
    } else {
        size::ACTION + space::s()
    };
    if key.loading && !wait_shown {
        column = column.child(below(
            inset,
            super::common::loading_line(t, ui.t("pins.loading")),
        ));
    }
    // A rule over a failure of the whole strip, so it does not read as one more pin row.
    if let Some(line) = failure {
        column = column.child(Divider::new()).child(below(inset, line));
    }
    // The pin taken off a moment ago, with Undo: the unpin changed the room for everyone, and
    // a slip of the pointer on the row's end took a pin nobody meant to take.
    if key.undo {
        if !key.pins.is_empty() {
            column = column.child(Divider::new());
        }
        column = column.child(below(inset, undo_line(ui, t)));
    }
    // The strip stands on the card's ground, so its lines do not read as the first messages
    // of the timeline under it.
    boxed(with_label(
        Column::new()
            .align(Align::Stretch)
            .gap(space::none())
            .child(
                Panel::new()
                    .radius(size::CARD_RADIUS)
                    .surface(crate::theme::pinned_ground(t))
                    .padding(space::xs())
                    .child(column),
            )
            // Air under the card instead of a rule: the card's own ground ends the strip, and
            // the first message under it stands clear of its edge.
            .child(Column::new().height(space::s())),
        ui.t("pins.bar"),
    ))
}

/// `child` under a row of the strip, from `left` in.
fn below(left: f32, child: AnyView) -> AnyView {
    boxed(
        Pad::insets(EdgeInsets {
            left,
            right: space::xs(),
            top: space::xs(),
            bottom: space::xs(),
        })
        .child(child),
    )
}

/// What failed, in red, with a jump's Try again and Dismiss, which hides the line, at the right
/// of that line, and why under it. Why starts where the headline's words do, past the error
/// mark and its gap, so the two lines read as one message: under the mark it stood out of line.
/// Dismiss is a word, not an X: an X there stood right under the pin's Unpin, and the two
/// crossed glyphs looked alike. Both are small outlined buttons with a gap between them.
fn failure_line(ui: &Ui, t: &Theme, key: &PinsKey, why: &gacast_core::Message) -> AnyView {
    let (dismiss_ui, dismissed) = (ui.clone(), why.clone());
    let ink = t.text;
    let mut head = Row::new().gap(space::s()).align(Align::Center).child(
        Flex::new()
            .grow(GROW)
            .shrink(SHRINK)
            .basis(space::none())
            .min_width(space::none())
            .child(error_line(
                t,
                &ui.t(if key.jump_failed {
                    "pins.jump_failed"
                } else {
                    "pins.change_failed"
                }),
            )),
    );
    // A jump can be tried again from here. A failed pin or unpin is tried again where it
    // was asked for.
    if let Some(event) = key.retry.clone() {
        let retry_ui = ui.clone();
        head = head.child(
            button(ui.t("pins.retry"))
                .appearance(ButtonAppearance::Outline)
                .height(size::SMALL)
                .on_click(move || retry_ui.jump_to(&event)),
        );
    }
    // The same small outlined button as Try again: a bare word beside an outlined button
    // looked unfinished, and alone it did not read as a button at all.
    let head = head
        .child(
            button(ui.t("message.dismiss"))
                .appearance(ButtonAppearance::Outline)
                .height(size::SMALL)
                .on_click(move || dismiss_ui.dismiss_pin_error(dismissed.clone())),
        )
        // Clear of the strip's right edge, where Unpin and the toggle stand.
        .child(Column::new().width(space::s()));
    // Why has the line's whole width under the headline: beside a long German error it
    // wrapped to three lines and the bar pushed a message out of the list.
    boxed(
        Column::new()
            .gap(space::xs())
            .align(Align::Stretch)
            .child(head)
            .child(
                Pad::insets(EdgeInsets {
                    left: size::glyph_small() + space::xs(),
                    right: space::s(),
                    ..EdgeInsets::default()
                })
                .child(
                    Text::new(super::common::full_stop(&ui.why(why)))
                        .size(text::body())
                        .wrap(WrapMode::Word)
                        .reactive_attr(Attribute::Color, move || ink),
                ),
            ),
    )
}

/// Says the pin is off for everyone, with Undo at the right of the line, the small outlined
/// button of the failure line.
fn undo_line(ui: &Ui, t: &Theme) -> AnyView {
    let (undo_ui, ink) = (ui.clone(), t.text);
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
                        Text::new(ui.t("pins.unpinned"))
                            .size(text::body())
                            .wrap(WrapMode::Word)
                            .reactive_attr(Attribute::Color, move || ink),
                    ),
            )
            .child(
                button(ui.t("pins.undo"))
                    .appearance(ButtonAppearance::Outline)
                    .height(size::SMALL)
                    .on_click(move || undo_ui.undo_unpin()),
            )
            // Clear of the strip's right edge, as the failure line's buttons are.
            .child(Column::new().width(space::s())),
    )
}

/// Opens the bar to every pin, or shuts it to the newest.
fn toggle(ui: &Ui, t: &Theme, expanded: bool) -> AnyView {
    let toggle_ui = ui.clone();
    let (name, glyph) = if expanded {
        (
            ui.t("pins.show_less"),
            MdIcon::outlined("expand_less", outlined::ICON_EXPAND_LESS),
        )
    } else {
        (
            ui.t("pins.show_all"),
            MdIcon::outlined("expand_more", outlined::ICON_EXPAND_MORE),
        )
    };
    super::common::icon_button_kept(t, name, glyph, ui.kept_ref(TOGGLE), move || {
        toggle_ui.toggle_pins_expanded();
    })
}

/// One pin: the sender's badge and name, what the message says and when it was sent. The whole
/// row is the button that shows the message, so its hover and its focus ring span the bar.
/// With `unpin`, the button that takes the pin off stands at its end.
fn pin_row(
    ui: &Ui,
    t: &Theme,
    pin: &PinRow,
    width: f32,
    count: Option<AnyView>,
    unpin: bool,
    busy: bool,
) -> AnyView {
    let muted = t.text_muted;
    // The row's button is as wide as the row less its Unpin. A button does not stretch, so
    // the width comes from the column's.
    let width = (if unpin { width - size::ACTION } else { width }).max(size::ACTION);
    // In a narrow column the count beside the pin leaves the words little room: the time
    // waits for the opened list.
    let timed = count.is_none() || width > size::chat_side();
    // A pin that is not loaded has Load, a button of its own beside the row's: as words in
    // the link ink inside the row it did not look like something to press. It does what a
    // click on the row does.
    let load = !busy && pin.sender.is_none() && !(pin.time.is_some() && timed);
    let load_label = ui.t("pins.load");
    let load_width = crate::theme::swapping_button(load_label.chars().count());
    let width = if load {
        (width - load_width - space::s()).max(size::ACTION)
    } else {
        width
    };
    let mut words = Row::new().gap(space::s()).align(Align::Center);
    words = match &pin.sender {
        Some(sender) => {
            let ink = crate::theme::sender_ink(t, &pin.seed);
            words
                .child(avatar(t, &pin.seed, sender, size::mention_mark()))
                .child(
                    Text::new(sender.clone())
                        .size(text::body())
                        .bold()
                        .reactive_attr(Attribute::Color, move || ink),
                )
        }
        // A message that has not come yet has nobody's badge: the download arrow says it
        // has to be fetched, which a clock did not (it read as history, not as a wait).
        None => words.child(
            Column::new()
                .size(size::mention_mark(), size::mention_mark())
                .align(Align::Center)
                .justify(Justify::Center)
                .child(
                    MdIcon::outlined("download", outlined::ICON_DOWNLOAD)
                        .size(size::glyph_small())
                        .color(muted),
                ),
        ),
    };
    let said = Text::new(pin.said.clone()).size(text::body()).ellipsis();
    words = words.child(
        Flex::new()
            .grow(GROW)
            .shrink(SHRINK)
            .basis(space::none())
            .min_width(space::none())
            .child(if pin.sender.is_some() {
                boxed(said)
            } else {
                boxed(said.reactive_attr(Attribute::Color, move || muted))
            }),
    );
    if busy {
        // The jump to this pin waits on older messages: the spinner stands where Load was.
        words = words.child(
            LoadingSpinner::new()
                .size(size::glyph_small())
                .name(ui.t("pins.loading")),
        );
    } else if let Some(time) = pin.time.as_ref().filter(|_| timed) {
        words = words.child(
            Text::new(time.clone())
                .size(text::caption())
                .reactive_attr(Attribute::Color, move || muted),
        );
    }
    if let Some(count) = count {
        words = words.child(
            Pad::insets(EdgeInsets {
                left: space::s(),
                ..EdgeInsets::default()
            })
            .child(count),
        );
    }
    let (jump_ui, target) = (ui.clone(), pin.target.clone());
    let kept = format!("pins/{}", pin.event.as_str());
    let jump = Stack::new()
        .size(width, size::ACTION)
        .child(
            Row::new()
                .size(width, size::ACTION)
                .align(Align::Center)
                .child(
                    Flex::new()
                        .grow(GROW)
                        .shrink(SHRINK)
                        .basis(space::none())
                        .min_width(space::none())
                        .child(
                            Pad::insets(EdgeInsets {
                                left: space::s(),
                                right: space::s(),
                                ..EdgeInsets::default()
                            })
                            .child(words),
                        ),
                ),
        )
        .child(AnyViewRef::new(
            ui.kept_ref(&kept),
            button(ui.f("pins.jump", &[("text", &pin.line)]))
                .icon_only()
                .appearance(ButtonAppearance::Ghost)
                .width(width)
                .height(size::ACTION)
                .on_click(move || jump_ui.jump_to(&target)),
        ));
    let mut row = Row::new().align(Align::Center).child(jump);
    if load {
        let (load_ui, target) = (ui.clone(), pin.target.clone());
        row = row.child(
            Flex::new().shrink(KEEP).child(
                Pad::insets(EdgeInsets {
                    left: space::s(),
                    ..EdgeInsets::default()
                })
                .child(
                    button(load_label)
                        .appearance(ButtonAppearance::Outline)
                        .height(size::SMALL)
                        .width(load_width)
                        .on_click(move || load_ui.jump_to(&target)),
                ),
            ),
        );
    }
    // Unpin stands at the end of every row that may lose its pin, in the muted ink, so it
    // does not outweigh the pins. Its glyph has the size of every icon button's, as small it
    // read as faint, and the whole square is the target. Shown only while the pointer or the keyboard was on
    // its row, it stood on one row and not on the others, which read as a glitch.
    if unpin {
        let (unpin_ui, event) = (ui.clone(), pin.event.clone());
        // The name says which pin, for a screen reader. The tooltip stands beside the row,
        // which already says it.
        row = row.child(
            Flex::new().shrink(KEEP).child(
                Stack::new()
                    .size(size::ACTION, size::ACTION)
                    .child(
                        Row::new()
                            .size(size::ACTION, size::ACTION)
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .child(
                                MdIcon::outlined("keep_off", outlined::ICON_KEEP_OFF)
                                    .size(size::glyph())
                                    .color(t.text_muted),
                            ),
                    )
                    .child(
                        button(ui.f("pins.unpin", &[("text", &pin.line)]))
                            .icon_only()
                            .tooltip(ui.t("message.unpin"))
                            .appearance(ButtonAppearance::Ghost)
                            .width(size::ACTION)
                            .height(size::ACTION)
                            .on_click(move || unpin_ui.unpin(&event)),
                    ),
            ),
        );
    }
    boxed(row)
}
