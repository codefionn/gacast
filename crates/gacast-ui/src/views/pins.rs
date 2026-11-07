//! The pinned bar at the top of the open room: the newest pin, how many there are, and on
//! request every pin. A click on a pin scrolls the timeline to it, loading older messages
//! first when it is not loaded.

use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Row, Text, Theme, View,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, button, error_line, icon_button, with_label};
use crate::theme::{size, space, text};
use crate::ui::{PinsKey, Ui};

/// Names the tests look for.
pub mod names {
    pub const BAR: &str = "Pinned messages";
    pub const SHOW_ALL: &str = "Show all pinned messages";
    pub const SHOW_LESS: &str = "Show only the newest pin";
    pub const LOADING: &str = "Finding the pinned message in older messages…";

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
}

pub(super) fn bar(ui: &Ui, t: &Theme, key: &PinsKey) -> AnyView {
    if key.pins.is_empty() && key.error.is_none() && !key.loading {
        return boxed(Column::new());
    }
    let muted = t.text_muted;
    let mut column = Column::new().gap(space::xs()).align(Align::Stretch);
    if !key.pins.is_empty() {
        let title = ui.n("pins.count", key.pins.len() as u64, &[]);
        let shown = if key.expanded { key.pins.len() } else { 1 };
        // The count starts where the words of the ghost buttons under it do.
        let mut lines = Column::new().align(Align::Stretch).child(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                left: crate::theme::size::button_pad(),
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(
                Text::new(title)
                    .size(text::caption())
                    .reactive_attr(Attribute::Color, move || muted),
            ),
        );
        let not_loaded = ui.t("pins.not_loaded");
        for (event, line) in key.pins.iter().take(shown) {
            let (jump_ui, event) = (ui.clone(), event.clone());
            let pin = button(ui.f("pins.jump", &[("text", line)]))
                .display(line.clone())
                .appearance(ButtonAppearance::Ghost)
                .on_click(move || jump_ui.jump_to(&event));
            // A pin whose message has not come yet says so in the link ink: in the body
            // colour it read as the message's own words, and muted it read as dead text.
            // A click opens the message, which loads it.
            lines = if *line == not_loaded {
                let mut link = *t;
                link.text = t.accent;
                lines.child(schnellui::widgets::ThemeProvider::new(link, pin))
            } else {
                lines.child(pin)
            };
        }
        // The pin and the toggle stand at the top, beside the count, and do not float in the
        // middle of an opened list.
        let mut head = Row::new()
            .gap(space::s())
            .align(Align::Start)
            .child(
                MdIcon::outlined("push_pin", outlined::ICON_PUSH_PIN)
                    .size(size::glyph())
                    .color(t.accent),
            )
            // The pins take the row's width, so each one's hover and focus is the whole row
            // and not a box around its words.
            .child(
                schnellui::widgets::Flex::new()
                    .grow(crate::theme::GROW)
                    .shrink(crate::theme::SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(lines),
            );
        if key.pins.len() > 1 {
            let toggle_ui = ui.clone();
            let (name, glyph) = if key.expanded {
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
            head = head.child(icon_button(t, name, glyph, move || {
                toggle_ui.toggle_pins_expanded();
            }));
        }
        column = column.child(head);
    }
    // The wait and the failure lines start where the pin's words do, past the pin, so they
    // read as the pin's and not as the strip's own state.
    let inset = if key.pins.is_empty() {
        space::none()
    } else {
        size::glyph() + space::s() + crate::theme::size::button_pad()
    };
    if key.loading {
        column = column.child(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                left: inset,
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(super::common::loading_line(t, ui.t("pins.loading"))),
        );
    }
    // What failed in red, then why in muted words, as every failure line has it.
    if let Some(why) = &key.error {
        column = column.child(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                left: inset,
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(
                Column::new()
                    .align(Align::Stretch)
                    // Dismiss at the end of the red line, as a failed reaction has it.
                    .child({
                        let (dismiss_ui, why) = (ui.clone(), why.clone());
                        Row::new()
                            .gap(space::s())
                            .align(Align::Center)
                            .child(
                                schnellui::widgets::Flex::new()
                                    .shrink(crate::theme::SHRINK)
                                    .min_width(space::none())
                                    .child(error_line(
                                        t,
                                        &ui.t(if key.jump_failed {
                                            "pins.jump_failed"
                                        } else {
                                            "pins.change_failed"
                                        }),
                                    )),
                            )
                            .child(
                                super::common::inline_button(ui.t("message.dismiss"))
                                    .appearance(ButtonAppearance::Link)
                                    .text_size(text::caption())
                                    .on_click(move || dismiss_ui.dismiss_pin_error(why.clone())),
                            )
                    })
                    .child(super::common::muted_wrapped(t, ui.why(why))),
            ),
        );
    }
    // The strip stands on the card's ground, so its lines do not read as the first messages
    // of the timeline under it.
    boxed(with_label(
        Column::new()
            .align(Align::Stretch)
            .gap(space::none())
            .child(
                schnellui::widgets::Panel::new()
                    .no_outline()
                    .radius(size::CARD_RADIUS)
                    .surface(crate::theme::pinned_ground(t))
                    .padding(space::xs())
                    .child(column),
            )
            // Air under the card instead of a rule: the card's own ground ends the strip.
            .child(Column::new().height(space::xs())),
        ui.t("pins.bar"),
    ))
}
