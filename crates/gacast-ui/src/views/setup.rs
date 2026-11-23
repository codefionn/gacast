//! The first-run setup wizard: a column with the step indicator and title on top, the step's
//! content under it (it scrolls in a short window) and the buttons that move on right below.
//!
//! The Language and Appearance steps apply live, like their cards in Settings, and keep the
//! keyboard on the chosen radio when the window is rebuilt. The Sign in step embeds the sign-in
//! pages. The Done step lists what was chosen.

use gacast_core::{AuthState, Command, PendingOp, SetupStep};
use schnellui::a11y::Role;
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Flex, Justify, Pad, Panel, Radio,
    Responsive, ResponsiveQuery, Row, Scroll, Spacer, Stack, Text, Theme, View,
};
use strum::IntoEnumIterator;

use super::common::{
    Choice, boxed, card_grow, muted, muted_wrapped, radio_list_keyed, settings_card, with_label,
    with_role,
};
use super::editor::Scoped;
use super::login::Place;
use super::settings::{
    LANGUAGE_GROUP, LAYOUT_GROUP, language_choices, layout_choice_name, layout_name,
};
use crate::theme::{GROW, Layout, LayoutId, SHRINK, size, space, text};
use crate::ui::{AnyViewRef, LayoutChoice, RootKey, Ui};

/// The title of a step.
fn title(ui: &Ui, step: SetupStep) -> String {
    ui.t(&format!("setup.step.{}", step.code()))
}

/// The wizard: the step indicator, the step's title and content, and the buttons that move on.
pub(super) fn screen(ui: &Ui, t: &Theme, key: &RootKey) -> AnyView {
    let RootKey::Setup {
        step,
        again,
        account,
        auth,
    } = key
    else {
        return boxed(Column::new());
    };
    let step = *step;
    let body = match step {
        SetupStep::Language => language_step(ui, t),
        SetupStep::Appearance => appearance_step(ui, t),
        SetupStep::SignIn => sign_in_step(ui, t, account.as_deref(), auth.as_deref()),
        SetupStep::Done => done_step(ui, t, account.as_deref()),
    };
    // One dot per step after the words: filled up to the step that shows, which is a
    // longer pill, so the step you are on stands out from the ones done.
    let mut dots = Row::new().gap(space::xs()).align(Align::Center);
    for n in 0..SetupStep::COUNT {
        // The steps to come are rings in the muted text color: filled grey dots read as
        // heavy as the blue ones, and the outline's grey was barely 3:1.
        let current = n + 1 == step.number();
        let dot = Panel::new()
            .width(if current { space::l() } else { space::s() })
            .height(space::s())
            .radius(size::ROUND);
        // A ring is a grey dot with a dot of the page's color in it: a panel's outline is a
        // fill under its surface, so a clear surface showed a full grey dot.
        dots = dots.child(if n < step.number() {
            dot.no_outline().surface(t.accent)
        } else {
            dot.no_outline()
                .surface(t.text_muted)
                .padding(size::HAIRLINE)
                .child(
                    Panel::new()
                        .width(crate::theme::step_dot_hole())
                        .height(crate::theme::step_dot_hole())
                        .radius(size::ROUND)
                        .no_outline()
                        .surface(t.page),
                )
        });
    }
    let words = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        .child(
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(super::common::muted(
                    t,
                    ui.f(
                        "setup.indicator",
                        &[("n", &step.number()), ("total", &SetupStep::COUNT)],
                    ),
                ))
                .child(dots),
        )
        .child(
            // One line: schnellui draws a wrapping text in the regular face, and a step's
            // title is a word or two.
            Text::new(title(ui, step)).size(text::title()).bold(),
        );
    // The app's mark stands left of the step's words, so it costs the step no height.
    let head = Row::new()
        .gap(space::m())
        .align(Align::Center)
        .child(super::login::app_mark(t))
        .child(Flex::new().grow(GROW).basis(space::none()).child(words));
    // The body scrolls once the window is too short for it. It takes only the height it needs,
    // so the buttons sit right under it. Scroll keeps a strip free for its bar by itself.
    // It is as tall as the step, so the buttons stand right under it: pinned to the column's
    // foot they left a blank as tall as the step under a short one. A step taller than the
    // column shrinks and scrolls.
    let scroll = Flex::new().shrink(SHRINK).min_height(space::none()).child(
        Scroll::new()
            .label(ui.t("setup.page"))
            .scrollbar(true)
            // A cut card fades, as every scroll area's edge does, so it reads as more below.
            // As tall as a Settings page's: a card cut over the buttons thins out over more than
            // its frame, so it reads as going on under them.
            .edge_fade(t.page, crate::theme::settings_fade())
            .fit_width()
            // In a narrow window the step scrolls: a strip beside it keeps the cards clear
            // of the bar. A wide window shows the whole step, and its right edge is the
            // buttons'.
            .child(
                Row::new()
                    .align(Align::Start)
                    .child(Flex::new().grow(GROW).basis(space::none()).child(body))
                    .child(
                        Responsive::new(ResponsiveQuery::viewport().max_width(size::NARROW_MAX))
                            .child(Column::new().width(space::s())),
                    ),
            ),
    );
    // The step's head stands at one height on every step, as the sign-in and lock cards' tops
    // do, and the buttons follow the step. The steps hang from the top of a place as tall as
    // the tallest of them, centred down the window, so a tall window does not leave the
    // wizard under its top edge with half the window empty below. The room over the place
    // never gets smaller than the sign-in card's: a step too tall for the window shrinks its
    // scrolling body, not that room, so the head does not jump between steps.
    let room = || Flex::new().grow(GROW).basis(space::none());
    let column = Column::new()
        .fill()
        .align(Align::Stretch)
        .child(room().min_height(size::auth_top()))
        .child(
            Flex::new()
                .basis(crate::theme::setup_slot())
                .shrink(SHRINK)
                .min_height(space::none())
                .child(
                    Column::new()
                        .gap(space::m())
                        .align(Align::Stretch)
                        .child(head)
                        .child(scroll)
                        // The buttons stand a little further off the cards than the groups
                        // of a step stand from one another, so they read as the step's own.
                        .child(
                            Pad::insets(EdgeInsets {
                                top: space::s(),
                                ..EdgeInsets::default()
                            })
                            .child(buttons(
                                ui,
                                step,
                                *again,
                                account.is_some(),
                                auth.is_some(),
                            )),
                        )
                        .child(room()),
                ),
        )
        .child(room());
    // Every step has the same column: its width and its top edge stay put.
    let widest = size::content();
    // A column up to that width, centered. A narrower window gives it all of it.
    boxed(
        Row::new()
            .fill()
            .justify(Justify::Center)
            .align(Align::Stretch)
            .child(
                Flex::new()
                    .grow(GROW)
                    .basis(space::none())
                    .max_width(widest + space::xl() + space::xl())
                    .child(
                        // No room over the column: its own rooms put the head in its place.
                        Pad::insets(EdgeInsets {
                            top: space::none(),
                            right: space::xl(),
                            bottom: space::m(),
                            left: space::xl(),
                        })
                        .child(column),
                    ),
            ),
    )
}

/// Back, Next and what else the step offers.
///
/// `embedded` is a sign-in page inside the step. The page has its own Next, so the wizard's is
/// left out while it shows. With an account the page is an added account, and every button that
/// leaves the step first backs out of it, as the page's own Cancel does. While a password
/// sign-in or registration is on its way, every button waits for its answer.
fn buttons(ui: &Ui, step: SetupStep, again: bool, signed_in: bool, embedded: bool) -> AnyView {
    let adding = embedded && signed_in;
    let dispatch = |cmd: Command| {
        let ui = ui.clone();
        move || {
            if signing_in(&ui) {
                return;
            }
            if adding {
                leave_add_account(&ui);
            }
            ui.dispatch(cmd.clone());
        }
    };
    // Disabled while the sign-in is on its way. The signal tracks it, the state says which kind.
    let pending = ui.inner.sig.login_pending;
    let busy = || {
        let ui = ui.clone();
        move || pending.get() && signing_in(&ui)
    };
    let mut row = Row::new().gap(space::s()).align(Align::Center);
    if again {
        row = row.child(
            super::common::button(ui.t("setup.close"))
                .appearance(ButtonAppearance::Outline)
                .on_click(dispatch(Command::CloseSetup))
                .reactive_attr(Attribute::Disabled, busy()),
        );
    }
    row = row.child(Spacer::new());
    if step != SetupStep::Language {
        row = row.child(
            super::common::button(ui.t("setup.back"))
                .appearance(ButtonAppearance::Outline)
                .on_click(dispatch(Command::SetupBack))
                .reactive_attr(Attribute::Disabled, busy()),
        );
    }
    row = match step {
        SetupStep::SignIn => {
            if !signed_in {
                row = row.child(
                    // The skip path, a button at the footer's forward end as Next is on the
                    // other steps. The card's own Sign in is the filled one.
                    super::common::button(ui.t("setup.sign_in_later"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(dispatch(Command::SetupSignInLater))
                        .reactive_attr(Attribute::Disabled, busy()),
                );
            }
            if embedded {
                row
            } else {
                row.child(
                    super::common::button(ui.t("setup.next"))
                        .disabled(!signed_in)
                        .on_click(dispatch(Command::SetupNext)),
                )
            }
        }
        SetupStep::Done => row.child(
            super::common::button(ui.t("setup.finish")).on_click(dispatch(Command::FinishSetup)),
        ),
        _ => row.child(
            super::common::button(ui.t("setup.next")).on_click(dispatch(Command::SetupNext)),
        ),
    };
    boxed(row)
}

/// A password sign-in or registration is on its way. The wizard does not move while it is, so
/// its answer lands on the step that asked. A browser or device sign-in waits on the user, and
/// leaving cancels it, so it does not count.
pub(crate) fn signing_in(ui: &Ui) -> bool {
    ui.with_state(|s| {
        matches!(
            s.auth,
            AuthState::Choose { .. }
                | AuthState::Register {
                    step: gacast_core::SignupStep::Form,
                    ..
                }
        ) && (s.pending.contains(&PendingOp::Login) || s.pending.contains(&PendingOp::Register))
    })
}

/// A step's content: one muted line that says what the step does, then the step.
fn step_body(t: &Theme, about: String, body: AnyView) -> AnyView {
    boxed(
        Column::new()
            .gap(space::m())
            .align(Align::Stretch)
            .child(muted_wrapped(t, about))
            .child(body),
    )
}

/// Step 1: the same radio list as the Language card of Settings.
fn language_step(ui: &Ui, t: &Theme) -> AnyView {
    let chosen = ui.language();
    let choices = language_choices(ui)
        .into_iter()
        .map(|(language, name)| {
            let pick_ui = ui.clone();
            Choice {
                swatch: None,
                split: false,
                label: name.clone(),
                name,
                detail: None,
                on: language == chosen,
                pick: Box::new(move || pick_ui.choose_language(language)),
            }
        })
        .collect();
    let label = ui.t("setup.step.language");
    step_body(
        t,
        ui.t("setup.language.about"),
        card_grow(
            t,
            radio_list_keyed(ui, t, LANGUAGE_GROUP, &label, true, choices),
        ),
    )
}

/// Which part of the Appearance step a card sits in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    /// A set of colors: the system's, Light, Dark, High contrast, Night.
    Colors,
    /// A size of the light look: Compact, Large.
    Size,
    /// A layout the user made.
    Own,
}

/// One card of the Appearance step.
struct Card {
    name: String,
    layout: Layout,
    on: bool,
    group: Group,
    /// The Standard size: it has no layout of its own and shows the colors in use.
    standard: bool,
    pick: Box<dyn FnMut() + 'static>,
}

/// Step 2: a card per layout, each with a small preview built under that layout. The colors
/// come first, then the two sizes of the light look, then the user's own layouts. Each card
/// has a radio of its own (a Tab stop each). The radio lies over the name row of its card.
fn appearance_step(ui: &Ui, t: &Theme) -> AnyView {
    let chosen = ui.layout_choice();
    let mut cards: Vec<Card> = LayoutId::iter()
        .map(|id| {
            let pick_ui = ui.clone();
            Card {
                name: layout_name(ui, id),
                layout: Layout::of(id),
                on: chosen == LayoutChoice::Builtin(id),
                group: if super::settings::is_size(id) {
                    Group::Size
                } else {
                    Group::Colors
                },
                standard: false,
                pick: Box::new(move || pick_ui.choose_layout(id)),
            }
        })
        .collect();
    for custom in ui.custom_layouts() {
        let (pick_ui, id) = (ui.clone(), custom.id.clone());
        cards.push(Card {
            name: custom.name.clone(),
            layout: custom.layout,
            on: chosen == LayoutChoice::Custom(custom.id.clone()),
            group: Group::Own,
            standard: false,
            pick: Box::new(move || pick_ui.choose_custom(&id)),
        });
    }
    // Standard stands first among the sizes and is the chosen one with any layout but Compact
    // and Large, so one size card is always marked. Its preview has the colors in use: that is
    // what the window looks like at this size. Compact and Large have the light colors.
    let standard_ui = ui.clone();
    let standard_layout = match &chosen {
        LayoutChoice::Builtin(id) if !super::settings::is_size(*id) => Layout::of(*id),
        LayoutChoice::Custom(id) => ui
            .custom_layouts()
            .into_iter()
            .find(|custom| &custom.id == id)
            .map_or(Layout::of(LayoutId::Light), |custom| custom.layout),
        LayoutChoice::Builtin(_) => Layout::of(LayoutId::Light),
    };
    cards.push(Card {
        name: ui.t("appearance.size.standard"),
        layout: standard_layout,
        on: super::settings::standard_size(ui),
        group: Group::Size,
        standard: true,
        pick: Box::new(move || super::settings::choose_standard_size(&standard_ui)),
    });
    cards.sort_by_key(|card| !card.standard);
    let dark = ui.inner.platform_dark.get().unwrap_or(false);
    // A wider gap between the groups than inside one, so each caption belongs to the cards under it.
    let mut groups = Column::new().gap(space::xl()).align(Align::Stretch);
    for (group, caption) in [
        (Group::Colors, "appearance.group.colors"),
        (Group::Size, "appearance.group.size"),
        (Group::Own, "appearance.group.own"),
    ] {
        let (mine, rest): (Vec<Card>, Vec<Card>) =
            cards.into_iter().partition(|card| card.group == group);
        cards = rest;
        if mine.is_empty() {
            continue;
        }
        // Three cards share a row once the column has room for them, two in a narrow window.
        // Empty cells fill the last row, so its cards are as wide as the others and stand at
        // the left: a card is never stretched. Spacers that centered a short row broke the
        // grid where only two cards share a row.
        let over = mine.len() % size::SETUP_ROWS_OF;
        let fillers = if over == 0 {
            0
        } else {
            size::SETUP_ROWS_OF - over
        };
        let mut list = Row::new().wrap().gap(space::s()).align(Align::Stretch);
        for card in mine {
            let (mut pick, on) = (card.pick, card.on);
            let reference = ui.kept_ref(&format!("{LAYOUT_GROUP}/{}", card.name));
            // The card of the system's colors shows a short form, so the words clear the
            // card's edge. The radio keeps the full name.
            let shown = if card.group == Group::Colors && card.layout.id == LayoutId::System {
                system_short(ui)
            } else {
                card.name.clone()
            };
            let radio = Radio::new(on)
                .name(card.name.clone())
                .arrows_select(false)
                .row(size::radio_row())
                .on_select(move || {
                    // A click on the checked card changes nothing.
                    if !on {
                        pick();
                    }
                });
            list = list.child(
                Flex::new()
                    .grow(GROW)
                    .basis(size::SETUP_CARD)
                    .child(layout_card(
                        ui,
                        t,
                        &shown,
                        card.layout,
                        (dark, on, group == Group::Size),
                        AnyViewRef::new(reference, radio),
                    )),
            );
        }
        for _ in 0..fillers {
            list = list.child(
                Flex::new()
                    .grow(GROW)
                    .basis(size::SETUP_CARD)
                    .child(Column::new()),
            );
        }
        // The group's name as Settings has it over the same choices: body text, bold.
        let mut caption_row = Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(super::common::label_line(ui.t(caption)));
        if group == Group::Size {
            // The same sentence as under the sizes in Settings.
            caption_row = caption_row.child(muted(t, ui.t("appearance.size_note")));
        }
        groups = groups.child(
            Column::new()
                .gap(space::xs())
                .align(Align::Stretch)
                .child(caption_row)
                .child(list),
        );
    }
    let label = ui.t("setup.step.appearance");
    step_body(
        t,
        ui.t("setup.appearance.about"),
        boxed(with_role(with_label(groups, &label), Role::Group)),
    )
}

/// "System (Light)": what the card of the system's colors reads.
fn system_short(ui: &Ui) -> String {
    let shown = if ui.inner.platform_dark.get().unwrap_or(false) {
        LayoutId::Dark
    } else {
        LayoutId::Light
    };
    ui.f(
        "appearance.system_short",
        &[("layout", &layout_name(ui, shown))],
    )
}

/// The mark in the corner of the chosen card: a check on a disc of the accent, as unmistakable
/// as the thicker outline it backs up, and seen without telling two outline widths apart.
fn chosen_badge(t: &Theme) -> AnyView {
    let (fill, ink) = crate::theme::strong_fill(t.accent);
    let edge = size::glyph();
    boxed(
        Stack::new()
            .size(edge, edge)
            .child(
                Panel::new()
                    .width(edge)
                    .height(edge)
                    .radius(size::ROUND)
                    .no_outline()
                    .surface(fill),
            )
            .child(
                Pad::all(size::HAIRLINE + size::HAIRLINE).child(
                    schnellui_icons_md::MdIcon::outlined(
                        "check",
                        schnellui_icons_md::outlined::ICON_CHECK,
                    )
                    .size(crate::theme::chosen_check())
                    .color(ink),
                ),
            ),
    )
}

/// One card: the name (after the radio's mark) and a preview of the layout. The chosen card has
/// an outline in the accent color and a check in its corner. `(dark, on, size)`: whether the system is dark, whether the
/// card is the chosen one, and whether it shows a size and not a set of colors.
fn layout_card(
    ui: &Ui,
    t: &Theme,
    name: &str,
    layout: Layout,
    (dark, on, sized): (bool, bool, bool),
    radio: impl View + 'static,
) -> AnyView {
    let colors = layout.theme(dark);
    let strings = (
        ui.t("layout.preview.dialog_title"),
        ui.t("layout.preview.note"),
        ui.t("layout.preview.confirm"),
    );
    let make = Box::new(move || preview(&colors, &layout, strings, !sized));
    // The chosen card: a thicker outline in the accent color and a faint tint of it, the one
    // behind a message whose actions show. The outline says which card is chosen, the tint
    // only backs it up. The tint is laid over the surface here, so the fill is opaque: a
    // translucent one over the frame would take the frame's color.
    let (outline, frame, surface) = if on {
        (
            t.accent,
            size::BADGE_RING,
            crate::theme::laid_over(crate::theme::row_tint(t), t.surface),
        )
    } else {
        // The outline every field has: in the text's grey a grid of idle cards drew the eye
        // more than the chosen one.
        (t.outline, size::HAIRLINE, t.surface)
    };
    boxed(
        Panel::new()
            .padding(space::s())
            .radius(size::CARD_RADIUS)
            .surface(surface)
            .outline(outline)
            .frame(frame)
            .child(
                Column::new()
                    .fill()
                    .gap(space::xs())
                    .align(Align::Stretch)
                    .child(
                        Stack::new()
                            .fill()
                            .height(size::radio_row())
                            .child({
                                let row = Row::new()
                                    .fill()
                                    .height(size::radio_row())
                                    .align(Align::Center)
                                    .child(
                                        Pad::insets(EdgeInsets {
                                            left: size::RADIO + space::s(),
                                            ..EdgeInsets::default()
                                        })
                                        .child(
                                            Text::new(name.to_owned()).size(text::body()).bold(),
                                        ),
                                    );
                                if on {
                                    row.child(Spacer::new()).child(chosen_badge(t))
                                } else {
                                    row
                                }
                            })
                            .child(radio),
                    )
                    // In the middle of the room under the name: a smaller preview in a row of
                    // cards as tall as the tallest one has as much air above as below.
                    .child(
                        Flex::new().grow(GROW).basis(space::none()).child(
                            Column::new()
                                .fill()
                                .justify(Justify::Center)
                                .align(Align::Stretch)
                                .child(Scoped {
                                    layout,
                                    theme: colors,
                                    make,
                                }),
                        ),
                    ),
            ),
    )
}

/// The preview: a dialog with its button and, for a set of colors, the rail beside it, in the
/// colors, spacing and type of the layout it is built under. A size shows the dialog alone, so
/// what differs from card to card is how large its words and its button are. It holds nothing
/// a click or the keyboard reaches.
fn preview(
    colors: &Theme,
    layout: &Layout,
    strings: (String, String, String),
    with_rail: bool,
) -> AnyView {
    let (heading, note, confirm) = strings;
    let colors = *colors;
    let rail = layout.rail;
    // A small button, as the dialog is small: the cards of both groups then fit a window
    // 700 pixels high.
    // Wider at the sides than above and below, as a real button's label sits.
    let button = Panel::new()
        .padding(space::none())
        .radius(size::ROW_RADIUS)
        .no_outline()
        .surface(colors.accent)
        .child(
            Pad::insets(EdgeInsets {
                left: space::s(),
                right: space::s(),
                top: space::xs(),
                bottom: space::xs(),
            })
            .child(
                // Bold, as a filled button's label is: thin letters fade on a pale fill.
                Text::new(confirm)
                    .size(text::control())
                    .bold()
                    .reactive_attr(Attribute::Color, move || colors.on_accent),
            ),
        );
    // The dialog card holds its title and, under it, a muted word and its button.
    let dialog = Panel::new()
        .padding(space::s())
        .radius(size::ROW_RADIUS)
        .surface(colors.surface)
        .child(
            Column::new()
                .gap(space::xs())
                .align(Align::Stretch)
                .child(
                    Text::new(heading)
                        .size(text::body())
                        .bold()
                        .reactive_attr(Attribute::Color, move || colors.text),
                )
                .child(
                    Row::new()
                        .gap(space::s())
                        .align(Align::Center)
                        .child(
                            Flex::new().grow(GROW).basis(space::none()).child(
                                Text::new(note)
                                    .size(text::caption())
                                    .ellipsis()
                                    .reactive_attr(Attribute::Color, move || colors.text_muted),
                            ),
                        )
                        .child(button),
                ),
        );
    let body: AnyView = if with_rail {
        let mut discs = Column::new().gap(space::xs()).align(Align::Center);
        // Two discs: with three the rail set the card's height, and the Size group under the
        // colors did not fit a window 700 pixels high.
        // The first is the selected entry, in the accent fill the rail gives it, so the rail
        // shows its accent too and a strip whose discs sit close to it, as Night's, still
        // shows an entry.
        let selected = crate::theme::strong_fill(rail.accent).0;
        for index in 0..size::SETUP_PREVIEW_DISCS {
            discs = discs.child(
                Panel::new()
                    .width(size::RADIO)
                    .height(size::RADIO)
                    .radius(size::ROUND)
                    .no_outline()
                    .surface(if index == 0 { selected } else { rail.disc }),
            );
        }
        boxed(
            Row::new()
                .gap(space::s())
                .align(Align::Stretch)
                .child(
                    Panel::new()
                        .padding(space::xs())
                        .radius(size::ROW_RADIUS)
                        .surface(rail.strip)
                        .child(discs),
                )
                .child(Flex::new().grow(GROW).basis(space::none()).child(dialog)),
        )
    } else {
        boxed(dialog)
    };
    boxed(
        Panel::new()
            .padding(space::s())
            .radius(size::ROW_RADIUS)
            .surface(colors.page)
            .child(body),
    )
}

/// Backs out of the add-account page: stops a flow that runs, then shows the signed-in account
/// again. The page's own Cancel does the same.
pub(crate) fn leave_add_account(ui: &Ui) {
    ui.dispatch(Command::CancelLogin);
    if let Some(active) = ui.with_state(|s| s.active_account.clone()) {
        ui.dispatch(Command::SwitchAccount(active));
    }
}

/// Step 3: the sign-in page of the flow, or the account that is signed in.
fn sign_in_step(ui: &Ui, t: &Theme, account: Option<&str>, auth: Option<&RootKey>) -> AnyView {
    let about = ui.t("setup.sign_in.about");
    match (auth, account) {
        // The form stands on the page under the step's line, at its left edge.
        (Some(page), _) => step_body(t, about, super::sign_in_page(ui, page.clone(), Place::Step)),
        (None, Some(name)) => {
            let add_ui = ui.clone();
            step_body(
                t,
                about,
                settings_card(
                    t,
                    ui.f("setup.signed_in_as", &[("account", &name)]),
                    ui.t("setup.add_account_about"),
                    super::common::button(ui.t("setup.add_account"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || add_ui.dispatch(Command::AddAccount)),
                ),
            )
        }
        (None, None) => boxed(Column::new()),
    }
}

/// Step 4: what was chosen.
fn done_step(ui: &Ui, t: &Theme, account: Option<&str>) -> AnyView {
    let chosen = ui.language();
    let language = language_choices(ui)
        .into_iter()
        .find_map(|(language, name)| (language == chosen).then_some(name))
        .unwrap_or_default();
    // The colors and the size are two lines, as they are two groups of the Appearance step.
    // Compact and Large have the light colors.
    let choice = ui.layout_choice();
    let (layout, size_name) = match &choice {
        LayoutChoice::Builtin(id) if super::settings::is_size(*id) => {
            (layout_name(ui, LayoutId::Light), layout_name(ui, *id))
        }
        _ => (
            layout_choice_name(ui, &choice),
            ui.t("appearance.size.standard"),
        ),
    };
    // Names and values in two columns, as the Who you are card of the settings has them.
    let fact = |name: &str, value: String| super::profile::line(t, ui.t(name), value);
    let mut facts = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(fact("setup.done.language", language))
        .child(fact("setup.done.layout", layout))
        .child(fact("setup.done.size", size_name));
    facts = match account {
        Some(name) => facts.child(fact("setup.done.account", name.to_owned())),
        None => facts.child(muted_wrapped(t, ui.t("setup.not_signed_in"))),
    };
    step_body(t, ui.t("setup.done.about"), card_grow(t, facts))
}
