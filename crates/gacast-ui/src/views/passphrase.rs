//! The storage passphrase prompt: create (with Skip), unlock, or retry after a wrong one. One
//! passphrase protects every account, so the dialog names no account, except for an account
//! from before that, which still has its own.

use gacast_core::Message;
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Form, Pad, Row, Text, Theme, View as _,
    WrapMode,
};

use super::common::{boxed, error_dynamic, heading, label_line, titled};
use crate::theme::{dialog_body, form_body, size, space, text};
use crate::ui::{PassphraseAnswer, PassphraseMode, RootKey, Ui};
use zeroize::Zeroizing;

/// Names the e2e tests click and type into.
pub mod names {
    pub const CREATE_TITLE: &str = "Storage passphrase";
    pub const UNLOCK_TITLE: &str = "Unlock your data";
    pub const PASSPHRASE: &str = "Passphrase";
    pub const CONFIRM: &str = "Confirm passphrase";
    pub const SET: &str = "Set passphrase";
    pub const UNLOCK: &str = "Unlock";
    pub const CANCEL: &str = "Cancel";
    /// The way out of the unlock dialog: the accounts stay locked for now.
    pub const NOT_NOW: &str = "Not now";
    pub const SKIP: &str = "Use no passphrase";
    pub const START_OVER: &str = "Start over";
}

/// The kept reference of the dialog's first field, which takes the keyboard when it opens.
pub(crate) const PASSPHRASE_FOCUS: &str = "passphrase/field";

pub(super) fn passphrase_dialog(ui: &Ui, t: &Theme) -> AnyView {
    let (account, mode) = match ui.inner.passphrase.borrow().as_ref() {
        Some(state) => (state.request.account.clone(), state.request.mode),
        None => return boxed(Column::new()),
    };
    let creating = mode == PassphraseMode::Create;
    // Over the empty sign-in page the prompt is the gate into the app, as the sign-in and lock
    // cards are, and looks like them: as narrow, the app's mark over the title and no rule
    // under it, the buttons stacked as wide as the fields. Over the app it stays a dialog.
    let veiled = ui.root_key() == RootKey::Veiled;
    let width = if veiled { form_body() } else { dialog_body() };
    let legacy = matches!(mode, PassphraseMode::Legacy | PassphraseMode::LegacyRetry);
    let start_over = matches!(
        mode,
        PassphraseMode::UnlockStartOver | PassphraseMode::RetryStartOver
    );
    let (title, intro, submit) = if creating {
        (
            ui.t("passphrase.create_title"),
            ui.t("passphrase.create_intro"),
            ui.t("passphrase.set"),
        )
    } else {
        (
            ui.t("passphrase.unlock_title"),
            ui.t(if legacy {
                "passphrase.legacy_intro"
            } else {
                "passphrase.unlock_intro"
            }),
            ui.t("passphrase.unlock"),
        )
    };
    // The fields start empty, so the stored text must too. Unlock or Set has nothing to send
    // until they have text; Enter in a field still says what is missing.
    {
        let mut forms = ui.inner.forms.borrow_mut();
        zeroize::Zeroize::zeroize(&mut forms.pass1);
        zeroize::Zeroize::zeroize(&mut forms.pass2);
    }
    let ready = ui.inner.sig.passphrase_ready;
    mark_ready(ui, creating);
    ui.inner.sig.key_strength.set(gacast_core::Strength::Empty);
    let error = ui.inner.sig.passphrase_error;
    let said_ui = ui.clone();
    let (one_ui, two_ui, submit_ui, cancel_ui, dismiss_ui, skip_ui, over_ui) = (
        ui.clone(),
        ui.clone(),
        ui.clone(),
        ui.clone(),
        ui.clone(),
        ui.clone(),
        ui.clone(),
    );
    let reveal = crate::views::common::show_toggle(ui, "passphrase", ui.t("keys.show"));
    // A form, so Enter in either field submits as the button does.
    let mut body = Form::new()
        .label(title.clone())
        .gap(space::m())
        .width(width)
        .on_submit(move || submit_passphrase(&submit_ui, creating));
    if let Some(account) = account.filter(|_| legacy) {
        body = body.child(label_line(ui.m(&account)));
    }
    body = body
        .child(Text::new(intro).size(text::body()).wrap(WrapMode::Word))
        .child(crate::views::common::captioned(
            ui.t("passphrase.passphrase"),
            ui.secret_field(
                "passphrase/one",
                "passphrase",
                ui.t("passphrase.passphrase"),
                move |shown| {
                    let one_ui = one_ui.clone();
                    let value = one_ui.inner.forms.borrow().pass1.clone();
                    crate::views::common::boxed(crate::ui::AnyViewRef::new(
                        one_ui.kept_ref(PASSPHRASE_FOCUS),
                        crate::views::common::secret_input!(shown, value, |input| input
                            .text_size(text::body())
                            .width(width)
                            .height(size::field())
                            .on_input(move |v| {
                                one_ui.inner.forms.borrow_mut().pass1 = v.to_owned();
                                if creating {
                                    one_ui.inner.sig.key_strength.set(
                                        gacast_core::passphrase_strength(v, size::MIN_PASSPHRASE),
                                    );
                                }
                                mark_ready(&one_ui, creating);
                            })
                            // A refused passphrase gives the field the error edge, as the sign-in's
                            // fields have it, also while the keyboard is in it.
                            .reactive_attr(Attribute::Invalid, move || error.get().is_some())),
                    ))
                },
            ),
        ));
    if creating {
        // What is asked of it (the least length) and how strong it is so far, as the export
        // dialog says it.
        body = body.child(super::key_export::strength_line(ui, t));
        body = body.child(crate::views::common::captioned(
            ui.t("passphrase.confirm"),
            ui.secret_field(
                "passphrase/two",
                "passphrase",
                ui.t("passphrase.confirm"),
                move |shown| {
                    let two_ui = two_ui.clone();
                    let value = two_ui.inner.forms.borrow().pass2.clone();
                    crate::views::common::secret_input!(shown, value, |input| input
                        .text_size(text::body())
                        .width(width)
                        .height(size::field())
                        .on_input(move |v| {
                            two_ui.inner.forms.borrow_mut().pass2 = v.to_owned();
                            mark_ready(&two_ui, creating);
                        }))
                },
            ),
        ));
    }
    body = body.child(reveal);
    if start_over {
        // Why Start over is offered: no account uses the passphrase any more. Nothing was
        // typed wrong, so it is a plain note in the muted text and not a red refusal: red over
        // an empty field read as an answer to a passphrase nobody had entered yet. A wrong
        // one has the refusal under the field and its red edge (see `passphrase_field`).
        body = body.child(super::common::muted_wrapped(
            t,
            ui.t("passphrase.start_over_note"),
        ));
    }
    // The third choice stands at the left of the footer, away from Cancel and the button that
    // submits. It takes something away (the protection, or what the old passphrase kept), so
    // it is an outlined button in the attention color and asks once more: the first click
    // says what it costs under the form, the second answers. Typing again takes it back.
    let asking = schnellui::signal::create_signal(false);
    let mut aside = None;
    let mut cost = None;
    if creating {
        cost = Some(ui.t("passphrase.skip_confirm"));
        let skip = crate::views::common::button(ui.t("passphrase.skip")).on_click(move || {
            let was = asking.get();
            asking.set(true);
            if was {
                skip_ui.answer_passphrase(PassphraseAnswer::Skip);
            }
        });
        // Full width under the card's other buttons, so the choice is as easy to read as
        // the one above it.
        let skip = if veiled { skip.width(width) } else { skip };
        // Neutral and outlined: the cost line says what it gives up, and the second click
        // answers. A red button read as the loud choice of the card.
        aside = Some(boxed(skip.appearance(ButtonAppearance::Outline)));
    }
    if start_over {
        // Nothing is lost: no account uses the old passphrase, and the next dialog asks for
        // the new one with a Cancel of its own. So no second click and no attention color.
        aside = Some(boxed(crate::views::common::link_action(
            crate::views::common::button(ui.t("passphrase.start_over"))
                .side_pad(space::none())
                .on_click(move || over_ui.answer_passphrase(PassphraseAnswer::StartOver)),
        )));
    }
    // No refusal, no line: an empty one left a gap above the buttons. The refusal and the
    // line about no passphrase share one block with the form's gap inside it, so the empty
    // refusal adds no second gap: the line stood twice as far under the last field as the
    // fields stand from each other.
    let mut tail = Column::new()
        .gap(space::none())
        .align(Align::Stretch)
        .width(width)
        .child(super::create::collapsing(
            boxed(
                Pad::insets(EdgeInsets {
                    bottom: space::m(),
                    ..EdgeInsets::default()
                })
                .child(error_dynamic(t, move || said_ui.said(error.get().as_ref()))),
            ),
            move || error.get().is_none(),
        ));
    if creating && !veiled {
        // What no passphrase leaves open, read before the link that chooses it. Muted and not
        // an amber box: as a box it read as a warning about the passphrase being typed.
        tail = tail.child(super::common::muted_wrapped(
            t,
            ui.t("passphrase.skip_hint"),
        ));
    }
    if let Some(cost) = cost {
        tail = tail.child(super::create::collapsing(
            boxed(
                Pad::insets(EdgeInsets {
                    top: space::s(),
                    bottom: space::s(),
                    ..EdgeInsets::default()
                })
                .child(error_dynamic(t, move || {
                    if asking.get() {
                        cost.clone()
                    } else {
                        String::new()
                    }
                })),
            ),
            move || !asking.get(),
        ));
    }
    let help = !creating && !start_over && !legacy;
    if help && !veiled {
        tail = tail.child(super::common::muted_wrapped(
            t,
            ui.t("passphrase.unlock_help"),
        ));
    }
    if veiled {
        // The one filled button first, Not now under it, and the quiet third choice as a
        // link at the card's foot, where the sign-in card has Change server.
        let mut stack = Column::new()
            .gap(space::m())
            .width(width)
            .align(Align::Stretch)
            .child(
                crate::views::common::button(submit)
                    .submit()
                    .width(width)
                    .reactive_attr(Attribute::Disabled, move || !ready.get()),
            );
        if !creating {
            stack = stack.child(
                crate::views::common::cancel_button(ui.t("passphrase.not_now"))
                    .width(width)
                    .on_click(move || cancel_ui.answer_passphrase(PassphraseAnswer::Cancel)),
            );
        }
        if help {
            stack = stack.child(super::common::muted_wrapped(
                t,
                ui.t("passphrase.unlock_help"),
            ));
        }
        if let Some(aside) = aside {
            stack = stack.child(if start_over {
                super::login::link_row(aside)
            } else {
                aside
            });
            // What choosing it leaves open stands right under the button that chooses it.
            if creating {
                stack = stack.child(super::common::muted_wrapped(
                    t,
                    ui.t("passphrase.skip_hint"),
                ));
            }
        }
        // In the block of the refusal, so no refusal leaves no second gap over the button. The
        // line about no passphrase keeps the form's gap to it.
        let top = if creating { space::m() } else { space::none() };
        body = body.child(
            tail.child(
                Pad::insets(EdgeInsets {
                    top,
                    ..EdgeInsets::default()
                })
                .child(stack),
            ),
        );
        let card = Column::new()
            .gap(space::m())
            .align(Align::Stretch)
            .child(Row::new().child(super::login::app_mark(t)))
            .child(heading(title.clone()))
            .child(body);
        return boxed(
            super::common::dialog_shell(ui, t, title)
                .width(size::form())
                .position(gate_position(ui))
                .backdrop(t.page)
                .persistent()
                .dismiss_on_escape(creating)
                .child(card)
                .on_dismiss(move || dismiss_ui.answer_passphrase(PassphraseAnswer::Cancel)),
        );
    }
    body = body.child(tail);
    let mut buttons = Vec::new();
    // Unlocking cannot be called off, only put off: the accounts stay locked and the window
    // goes on without them. "Cancel" did not say that. Creating offers two answers only: a
    // Cancel beside "Use no passphrase" looked like the same way out, and what it did (leave
    // the account unsaved) was not said anywhere. Escape still answers Cancel.
    if !creating {
        buttons.push(boxed(
            crate::views::common::cancel_button(ui.t("passphrase.not_now"))
                .on_click(move || cancel_ui.answer_passphrase(PassphraseAnswer::Cancel)),
        ));
    }
    buttons.push(boxed(
        crate::views::common::button(submit)
            .submit()
            .reactive_attr(Attribute::Disabled, move || !ready.get()),
    ));
    body = body.child(crate::views::common::dialog_footer(width, aside, buttons));
    // The sign-in page under the gate is empty (`RootKey::Veiled`): there the gate stands on
    // the page's own ground (above). Over the app the scrim dims it.
    boxed(
        super::common::dialog_shell(ui, t, title.clone())
            .backdrop(crate::theme::scrim(t))
            .persistent()
            // Without a Cancel button the Create dialog still has a way out: Escape.
            .dismiss_on_escape(creating)
            .child(titled(title, body))
            .on_dismiss(move || dismiss_ui.answer_passphrase(PassphraseAnswer::Cancel)),
    )
}

/// Where the gate card stands: its top edge where the sign-in card's is, so the cards of one
/// flow do not jump. Centred while the window's size is not known.
fn gate_position(ui: &Ui) -> schnellui::widgets::DialogPosition {
    let (width, height) = ui.inner.window.get();
    match crate::theme::gate_origin(width, height) {
        Some((x, y)) => schnellui::widgets::DialogPosition::At(schnellui::scene::Point { x, y }),
        None => schnellui::widgets::DialogPosition::Center,
    }
}

/// Tells Unlock or Set whether the fields it needs have text.
fn mark_ready(ui: &Ui, creating: bool) {
    let ready = {
        let forms = ui.inner.forms.borrow();
        !forms.pass1.is_empty() && (!creating || !forms.pass2.is_empty())
    };
    let signal = ui.inner.sig.passphrase_ready;
    if signal.get() != ready {
        signal.set(ready);
    }
}

fn submit_passphrase(ui: &Ui, creating: bool) {
    let (one, two) = {
        let forms = ui.inner.forms.borrow();
        (
            Zeroizing::new(forms.pass1.clone()),
            Zeroizing::new(forms.pass2.clone()),
        )
    };
    let sig = ui.inner.sig;
    if one.is_empty() {
        sig.passphrase_error
            .set(Some(Message::new("passphrase.need")));
    } else if creating && one.chars().count() < size::MIN_PASSPHRASE {
        sig.passphrase_error.set(Some(
            Message::new("passphrase.short").with("min", size::MIN_PASSPHRASE),
        ));
    } else if creating && one != two {
        sig.passphrase_error
            .set(Some(Message::new("passphrase.differ")));
    } else {
        sig.passphrase_error.set(None);
        ui.answer_passphrase(PassphraseAnswer::Passphrase(one));
    }
}
