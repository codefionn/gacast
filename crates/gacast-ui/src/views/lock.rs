//! The app lock: the lock screen that replaces the window while the app is locked, and the
//! Lock card of the App lock tab.

use gacast_core::{Command, IDLE_CHOICES, Message};
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Divider, Form, Pad, Panel, Row, Stack,
    Switch, Text, View as _,
};

use super::calls;
use super::common::{
    Choice, boxed, error_dynamic, error_line, label_line, muted_wrapped, radio_list_keyed,
    settings_card, with_label,
};
use super::login;
use crate::theme::{form_body, size, space, text};
use crate::ui::{AnyViewRef, LockKey, RootKey, Ui};

/// Names the tests click and read.
pub mod names {
    pub const TITLE: &str = "gacast is locked";
    pub const UNLOCK: &str = "Unlock";
    pub const USE_PASSPHRASE: &str = "Use lock passphrase";
    /// The passphrase field of the lock screen.
    pub const PASSPHRASE: &str = "Lock passphrase";
    pub const UNLOCK_PASSPHRASE: &str = "Unlock with passphrase";
    pub const CHECKING: &str = "Checking\u{2026}";
    pub const IN_CALL: &str = "In a call";
    pub const MUTE: &str = super::calls::names::MUTE;
    pub const UNMUTE: &str = super::calls::names::UNMUTE;
    pub const HANG_UP: &str = "Hang up";

    /// The title of the card in App lock.
    pub const CARD: &str = "Lock";
    pub const SWITCH: &str = "Lock gacast";
    pub const IDLE: &str = "Lock after idle time";
    pub const LOCK_NOW: &str = "Lock now";
    pub const NEW_PASSPHRASE: &str = "New lock passphrase";
    pub const CONFIRM_PASSPHRASE: &str = "Confirm lock passphrase";
    pub const SET_PASSPHRASE: &str = "Set lock passphrase";
    pub const CHANGE_PASSPHRASE: &str = "Change lock passphrase";
    pub const REMOVE_PASSPHRASE: &str = "Remove lock passphrase";
    pub const NO_PASSPHRASE: &str = "No lock passphrase is set.";
    pub const HAS_PASSPHRASE: &str = "A lock passphrase is set.";
    /// What the switch says when nothing could unlock the app.
    pub const NEEDS_METHOD: &str =
        "Set a lock passphrase first, as no other unlock method is available.";
    /// The method line when the platform offers nothing.
    pub const NO_METHOD: &str =
        "No fingerprint reader or other platform check found: set a lock passphrase.";
    pub const PASSPHRASE_ONLY: &str = "Unlocks with the lock passphrase.";
    /// The lock screen's line over Unlock with a fingerprint reader.
    pub const SCREEN_FINGERPRINT: &str = "Press Unlock, then touch the fingerprint reader.";
    /// The link back from the passphrase field to the fingerprint.
    pub const USE_FINGERPRINT: &str = "Use fingerprint instead";

    /// The method line of the Lock card.
    #[must_use]
    pub fn method_line(method: Option<&str>, has_passphrase: bool) -> String {
        match (method, has_passphrase) {
            (Some("Fingerprint"), false) => "Unlocks with your fingerprint.".to_owned(),
            (Some("Fingerprint"), true) => {
                "Unlocks with your fingerprint or your lock passphrase.".to_owned()
            }
            (Some(name), false) => format!("Unlocks with {name}."),
            (Some(name), true) => format!("Unlocks with {name} or your lock passphrase."),
            (None, true) => PASSPHRASE_ONLY.to_owned(),
            (None, false) => NO_METHOD.to_owned(),
        }
    }

    /// The label of an idle choice.
    #[must_use]
    pub fn idle_label(minutes: u32) -> String {
        crate::i18n::render_in(
            crate::i18n::Language::En,
            None,
            &gacast_core::idle_message(minutes),
        )
    }
}

/// The kept references the lock screen hands the keyboard to.
pub(crate) const FOCUS_UNLOCK: &str = "lock/unlock";
pub(crate) const FOCUS_PASSPHRASE: &str = "lock/passphrase";
const FOCUS_MUTE: &str = "lock/mute";

/// The link that switches back from the passphrase field to the platform's check.
fn method_action(ui: &Ui, method: &Message) -> String {
    if method.id() == "lock.method.fingerprint" {
        ui.t("lock.use_fingerprint")
    } else {
        ui.f("lock.use_method", &[("name", &ui.m(method))])
    }
}

/// The method line of the Lock card and the lock screen.
fn method_line(ui: &Ui, method: Option<&Message>, has_passphrase: bool) -> String {
    match (method, has_passphrase) {
        // A fingerprint is a common noun: in the middle of the line it has a small letter in
        // English. The other methods are product names. With a lock passphrase as well, the
        // line names it as the other way in, so it does not read as a second step.
        (Some(name), false) if name.id() == "lock.method.fingerprint" => {
            ui.t("lock.unlock_fingerprint")
        }
        (Some(name), true) if name.id() == "lock.method.fingerprint" => {
            ui.t("lock.unlock_fingerprint_or_passphrase")
        }
        (Some(name), false) => ui.f("lock.unlock_with", &[("name", &ui.m(name))]),
        (Some(name), true) => ui.f("lock.unlock_with_or_passphrase", &[("name", &ui.m(name))]),
        (None, true) => ui.t("lock.passphrase_only"),
        (None, false) => ui.t("lock.no_method"),
    }
}

/// The lock screen's line over Unlock: what to do to unlock with the platform's check.
fn prompt_line(ui: &Ui, method: &Message) -> String {
    if method.id() == "lock.method.fingerprint" {
        ui.t("lock.screen_fingerprint")
    } else {
        ui.f("lock.screen_with", &[("name", &ui.m(method))])
    }
}

/// The lock screen. It holds the app name, the method, the unlock controls and, in a call, the
/// call controls. Nothing of the account shows here, so nothing of it reaches the a11y tree.
pub(super) fn screen(ui: &Ui, t: &schnellui::widgets::Theme, key: &RootKey) -> AnyView {
    let RootKey::Lock {
        method,
        passphrase,
        has_passphrase,
        checking,
        error,
    } = key
    else {
        return boxed(Column::new());
    };
    // The title names the app, so the mark over it carries no name.
    let mut body = Column::new()
        .gap(space::m())
        .width(form_body())
        .align(Align::Stretch)
        .child(Row::new().child(lock_mark(t)))
        .child(Text::new(ui.t("lock.title")).size(text::title()).bold());
    // The platform's check. With the passphrase field open it moves under the form as a quiet
    // line, so the form's button is the one filled action.
    let mut other_way = None;
    // What the check said stands between the prompt or the field and the button that tries
    // again, so the eye meets it on the way to the button.
    let said = |mut body: Column| {
        if *checking {
            body = body.child(super::common::loading_line(t, ui.t("lock.checking")));
        }
        if let Some(error) = error {
            body = body.child(error_line(t, &ui.why(error)));
        }
        body
    };
    if let Some(method) = method {
        let unlock_ui = ui.clone();
        if *passphrase {
            // A link at the card's left edge, under the form's button.
            other_way = Some(login::link_row(AnyViewRef::new(
                ui.kept_ref(FOCUS_UNLOCK),
                // It names the way back as an action, like "Use lock passphrase", and its
                // accessible name is the words it shows.
                crate::views::common::link_action({
                    crate::views::common::button(method_action(ui, method))
                        .disabled(*checking)
                        .on_click(move || unlock_ui.dispatch(Command::Unlock))
                        .side_pad(space::none())
                }),
            )));
        } else {
            let unlock = crate::views::common::button(ui.t("lock.unlock"))
                .disabled(*checking)
                .on_click(move || unlock_ui.dispatch(Command::Unlock));
            // What the check said takes the prompt's line, so Unlock stays where the pointer
            // left it after a failed try.
            body = if *checking || error.is_some() {
                said(body)
            } else {
                // What to do, not what the check is: "Unlocks with your fingerprint" read as
                // a state. The Lock card in Settings keeps that line, where it describes.
                body.child(muted_wrapped(t, prompt_line(ui, method)))
            }
            .child(AnyViewRef::new(
                ui.kept_ref(FOCUS_UNLOCK),
                unlock.width(form_body()),
            ));
        }
    }
    // With no platform check the line under the field says how the app unlocks.
    if method.is_none() && *has_passphrase && !*passphrase {
        body = body.child(muted_wrapped(t, ui.t("lock.passphrase_only")));
    }
    if *passphrase {
        let button_ui = ui.clone();
        let reveal = crate::views::common::show_toggle(ui, "lock", ui.t("keys.show"));
        let field_ui = ui.clone();
        body = body
            .child(login::captioned(
                ui.t("lock.passphrase"),
                ui.secret_field(
                    "lock/passphrase",
                    "lock",
                    ui.t("lock.passphrase"),
                    move |shown| {
                        let (input_ui, submit_ui) = (field_ui.clone(), field_ui.clone());
                        let value = field_ui.inner.forms.borrow().lock_pass.clone();
                        crate::views::common::boxed(AnyViewRef::new(
                            field_ui.kept_ref(FOCUS_PASSPHRASE),
                            with_label(
                                crate::views::common::secret_input!(shown, value, |input| input
                                    .text_size(text::body())
                                    .width(form_body())
                                    .height(size::field())
                                    .on_input(move |v| {
                                        input_ui.inner.forms.borrow_mut().lock_pass = v.to_owned();
                                    })
                                    .on_submit(move || submit_ui.submit_unlock_passphrase())),
                                field_ui.t("lock.passphrase"),
                            ),
                        ))
                    },
                ),
            ))
            .child(reveal);
        // The line for what the check says holds a hint until the check says something, as
        // the platform check's line does, so the button under it does not move down when a
        // passphrase is refused, and no empty gap stands between the field and the button.
        body = if *checking || error.is_some() {
            said(body)
        } else {
            body.child(muted_wrapped(
                t,
                ui.t(if method.is_some() {
                    "lock.passphrase_about"
                } else {
                    "lock.passphrase_only"
                }),
            ))
        };
        body = body.child(
            crate::views::common::button(ui.t("lock.unlock_passphrase"))
                .width(form_body())
                .disabled(*checking)
                .on_click(move || button_ui.submit_unlock_passphrase()),
        );
        if let Some(other_way) = other_way {
            body = body.child(other_way);
        }
    } else if *has_passphrase {
        if method.is_none() {
            body = said(body);
        }
        let open_ui = ui.clone();
        body = body.child(
            // The other way in is an outlined button under the filled one, as wide: it is the
            // only way in when the fingerprint fails, and a small link was easy to miss.
            crate::views::common::button(ui.t("lock.use_passphrase"))
                .appearance(schnellui::widgets::ButtonAppearance::Outline)
                .width(form_body())
                .on_click(move || open_ui.set_lock_pass_open(true)),
        );
    } else if method.is_none() {
        body = said(body);
    }
    let call = ui.lock_call_key();
    let call_ref = ui.inner.regions.lock_call.begin(call);
    body = body.child(AnyViewRef::new(call_ref, call_controls(ui, call)));
    // In the middle of the window, across and down, hung from the top of a place as tall as
    // the card with the call controls: the title stays put when the passphrase field opens,
    // an error comes or a call starts, and only the card's bottom moves.
    login::screen_in(
        t,
        (crate::theme::lock_slot(), crate::theme::lock_slot()),
        body,
    )
}

/// The mark over the lock screen's title: a closed lock on the app mark's rounded square, so
/// the screen says "locked" before its words are read. Only drawn: the title names the state.
fn lock_mark(t: &schnellui::widgets::Theme) -> AnyView {
    let (fill, ink) = crate::theme::strong_fill(t.accent);
    boxed(
        Stack::new()
            .size(size::ACTION, size::ACTION)
            .child(
                Panel::new()
                    .width(size::ACTION)
                    .height(size::ACTION)
                    .radius(size::CARD_RADIUS)
                    .no_outline()
                    .surface(fill),
            )
            .child(
                Pad::all(size::action_inset()).child(
                    schnellui_icons_md::MdIcon::outlined(
                        "lock",
                        schnellui_icons_md::outlined::ICON_LOCK,
                    )
                    .size(size::glyph())
                    .color(ink),
                ),
            ),
    )
}

/// The In a call controls, or nothing outside a call. Mute keeps the keyboard when the row is
/// replaced by a mute change.
pub(super) fn call_controls(ui: &Ui, call: Option<bool>) -> AnyView {
    let Some(muted) = call else {
        // No room and no gap, so the card's padding is even on all sides.
        return crate::views::common::nothing();
    };
    let (mute_ui, leave_ui) = (ui.clone(), ui.clone());
    // The call is a part of its own at the card's foot: a wider gap and a rule part it from
    // the unlock buttons, so Hang up never reads as one more way in.
    boxed(
        Column::new()
            .gap(space::m())
            .align(Align::Stretch)
            .child(Column::new().height(space::xs()))
            .child(Divider::new())
            // A muted microphone shows in the attention color, as the call bar shows it, so
            // the state reads before the button that changes it.
            .child({
                let (heading, said) = (ui.t("lock.in_call"), ui.t("call.muted"));
                crate::views::common::themed(move |t| {
                    // Both in the body size: the state is what the user came back to, not a
                    // caption.
                    let mut row = Row::new()
                        .gap(space::m())
                        .align(Align::Center)
                        .child(Text::new(heading.clone()).size(text::body()).bold());
                    if muted {
                        // The crossed microphone in the attention color says it; the word
                        // is in the text color, as a state and not an error.
                        row = row.child(
                            Row::new()
                                .gap(space::xs())
                                .align(Align::Center)
                                .child(
                                    schnellui_icons_md::MdIcon::outlined(
                                        "mic_off",
                                        schnellui_icons_md::outlined::ICON_MIC_OFF,
                                    )
                                    .size(size::glyph_small())
                                    .color(t.attention),
                                )
                                .child(Text::new(said.clone()).size(text::body())),
                        );
                    }
                    boxed(row)
                })
            })
            // The two call buttons share the card's width under the state they change, each
            // half of it, as Unlock and the passphrase button above fill theirs: two small
            // buttons at the left under two full-width ones looked left over.
            .child(
                Row::new()
                    .gap(space::l())
                    .child(AnyViewRef::new(
                        ui.kept_ref(FOCUS_MUTE),
                        // Half the card is narrow for the call bar's long German words, so it
                        // shows the short ones; the name stays the call bar's.
                        crate::views::common::button(ui.t(if muted {
                            "call.unmute"
                        } else {
                            "call.mute"
                        }))
                        .display(ui.t(if muted {
                            "lock.unmute_short"
                        } else {
                            "lock.mute_short"
                        }))
                        // Outlined either way: Unlock is the screen's one filled button.
                        .appearance(ButtonAppearance::Outline)
                        .width(crate::theme::lock_call_button())
                        .on_click(move || mute_ui.dispatch(Command::SetMuted(!muted))),
                    ))
                    // Hang up ends something: the filled red of Leave in the call bar sets it
                    // apart from Mute, a gap wider than the buttons' own apart from it.
                    .child({
                        let hang_up = crate::views::common::button(ui.t("lock.hang_up"))
                            .width(crate::theme::lock_call_button())
                            .on_click(move || leave_ui.dispatch(Command::LeaveCall));
                        crate::views::common::themed(move |t| {
                            crate::views::common::boxed(crate::views::common::danger_confirm(
                                t, hang_up,
                            ))
                        })
                    }),
            ),
    )
}

/// Tells the Lock card's button whether both passphrase fields have text.
fn mark_lock_ready(ui: &Ui) {
    let ready = {
        let forms = ui.inner.forms.borrow();
        !forms.lock_new.is_empty() && !forms.lock_confirm.is_empty()
    };
    let signal = ui.inner.sig.lock_ready;
    if signal.get() != ready {
        signal.set(ready);
    }
}

/// The Lock card of App lock.
pub(super) fn card(ui: &Ui, t: &schnellui::widgets::Theme, key: &LockKey) -> AnyView {
    // The fields below start empty, so the stored text must too: a rebuild
    // (idle pick, switch, refused switch) must not leave hidden text behind.
    {
        let mut forms = ui.inner.forms.borrow_mut();
        zeroize::Zeroize::zeroize(&mut forms.lock_new);
        zeroize::Zeroize::zeroize(&mut forms.lock_confirm);
    }
    // The button has nothing to send until both fields have text. Enter in a field still
    // asks the form, which says what is missing.
    let ready = ui.inner.sig.lock_ready;
    mark_lock_ready(ui);
    let reveal_card = crate::views::common::show_toggle(ui, "lock-card", ui.t("keys.show"));
    let (switch_ui, now_ui, set_ui, remove_ui) = (ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let (enabled, idle, has_passphrase) = (key.enabled, key.idle_minutes, key.has_passphrase);
    let can_unlock = key.method.is_some() || has_passphrase;
    let switch = Row::new()
        .gap(space::m())
        .align(Align::Center)
        .child(AnyViewRef::new(
            ui.kept_ref("lock/switch"),
            with_label(
                Switch::new(enabled).on_toggle(move |on| {
                    if on && !can_unlock {
                        switch_ui.refuse_lock(Message::new("lock.needs_method"));
                    } else {
                        switch_ui.dispatch(Command::SetLock {
                            enabled: on,
                            idle_minutes: idle,
                        });
                    }
                }),
                ui.t("lock.switch"),
            ),
        ))
        // What unlocks the app stands under the switch's name as its second line, the way
        // each switch of the Audio page has its line: alone between the switch and the list
        // it read as a control.
        .child(
            Column::new()
                .gap(space::xs())
                .align(Align::Start)
                .child(Text::new(ui.t("lock.switch")).size(text::body()).bold())
                .child(muted_wrapped(
                    t,
                    method_line(ui, key.method.as_ref(), has_passphrase),
                )),
        );
    let choices = IDLE_CHOICES
        .iter()
        .map(|&minutes| {
            let pick_ui = ui.clone();
            let label = ui.idle_label(minutes);
            Choice {
                swatch: None,
                split: false,
                name: label.clone(),
                label,
                detail: None,
                on: minutes == idle,
                pick: Box::new(move || {
                    pick_ui.dispatch(Command::SetLock {
                        enabled,
                        idle_minutes: minutes,
                    });
                }),
            }
        })
        .collect();
    let (new_ui, confirm_ui) = (ui.clone(), ui.clone());
    let local = ui.inner.sig.lock_local;
    let said_ui = ui.clone();
    let remove_blocked = enabled && key.method.is_none();
    let mut buttons = Row::new().gap(space::s()).child(
        crate::views::common::button(ui.t(if has_passphrase {
            "lock.change_passphrase"
        } else {
            "lock.set_passphrase"
        }))
        // Filled: the button that commits a form is, on every page.
        .submit()
        .reactive_attr(Attribute::Disabled, move || !ready.get()),
    );
    if has_passphrase {
        buttons = buttons.child(crate::views::common::danger(
            t,
            crate::views::common::button(ui.t("lock.remove_passphrase"))
                .disabled(remove_blocked)
                .on_click(move || remove_ui.remove_lock_passphrase()),
        ));
    }
    // A form, so Enter in a field sets or changes the passphrase as the button does.
    let mut passphrase = Form::new()
        .label(ui.t("lock.passphrase"))
        .gap(space::s())
        .align(Align::Stretch)
        .on_submit(move || set_ui.submit_lock_passphrase())
        // A part heading a size over the field captions, as the Storage card's parts have.
        .child(super::storage::part_title(ui.t("lock.passphrase")))
        // What this passphrase is for, so it is not taken for the storage passphrase of the
        // card below.
        .child(muted_wrapped(t, ui.t("lock.passphrase_about")))
        // A set passphrase is a state, said as the Storage card says its own: a closed lock
        // in the positive color and the words beside it. The shield is kept for trust.
        .child(if has_passphrase {
            super::storage::status(
                schnellui_icons_md::MdIcon::outlined(
                    "lock",
                    schnellui_icons_md::outlined::ICON_LOCK,
                ),
                ui.t("lock.has_passphrase"),
                t.positive,
            )
        } else {
            super::storage::status(
                schnellui_icons_md::MdIcon::outlined(
                    "lock_open",
                    schnellui_icons_md::outlined::ICON_LOCK_OPEN,
                ),
                ui.t("lock.no_passphrase"),
                t.text_muted,
            )
        });
    // The storage passphrase asks for the current one, since its key is wrapped with it. This
    // one only opens the lock screen of an app that is open now: the line says why the form
    // has no field for it, so it does not read as the weaker of the two.
    if has_passphrase {
        passphrase = passphrase.child(muted_wrapped(t, ui.t("lock.change_unlocked")));
    }
    passphrase = passphrase
        .child(Row::new().child(crate::views::common::captioned(
            ui.t("lock.new_passphrase"),
            ui.secret_field(
                "lock/new",
                "lock-card",
                ui.t("lock.new_passphrase"),
                move |shown| {
                    let new_ui = new_ui.clone();
                    let value = new_ui.inner.forms.borrow().lock_new.clone();
                    crate::views::common::secret_input!(shown, value, |input| input
                        .text_size(text::body())
                        .height(size::field())
                        .width(crate::theme::settings_field())
                        .on_input(move |v| {
                            new_ui.inner.forms.borrow_mut().lock_new = v.to_owned();
                            mark_lock_ready(&new_ui);
                        }))
                },
            ),
        )))
        .child(Row::new().child(crate::views::common::captioned(
            ui.t("lock.confirm_passphrase"),
            ui.secret_field(
                "lock/confirm",
                "lock-card",
                ui.t("lock.confirm_passphrase"),
                move |shown| {
                    let confirm_ui = confirm_ui.clone();
                    let value = confirm_ui.inner.forms.borrow().lock_confirm.clone();
                    crate::views::common::secret_input!(shown, value, |input| input
                        .text_size(text::body())
                        .height(size::field())
                        .width(crate::theme::settings_field())
                        .on_input(move |v| {
                            confirm_ui.inner.forms.borrow_mut().lock_confirm = v.to_owned();
                            mark_lock_ready(&confirm_ui);
                        }))
                },
            ),
        )))
        .child(reveal_card)
        // No refusal, no line: an empty one reads as a hole between the fields and the
        // button.
        .child(super::create::collapsing(
            error_dynamic(t, move || said_ui.said(local.get().as_ref())),
            move || local.get().is_none(),
        ));
    if remove_blocked {
        passphrase = passphrase.child(muted_wrapped(t, ui.t("lock.passphrase_stays")));
    }
    passphrase = passphrase.child(buttons);
    let body = Column::new()
        .gap(space::m())
        .align(Align::Stretch)
        .child(switch)
        // The heading stands as close over its radios as every other group's does.
        .child(
            Column::new()
                .gap(space::s())
                .align(Align::Stretch)
                .child(label_line(ui.t("lock.idle")))
                .child(radio_list_keyed(
                    ui,
                    t,
                    names::IDLE,
                    &ui.t("lock.idle"),
                    true,
                    choices,
                )),
        )
        .child(
            Row::new().child(
                crate::views::common::button(ui.t("lock.lock_now"))
                    .appearance(ButtonAppearance::Outline)
                    .disabled(!enabled)
                    .on_click(move || now_ui.dispatch(Command::Lock)),
            ),
        )
        .child(Divider::new())
        .child(passphrase);
    settings_card(t, ui.t("lock.card"), ui.t("lock.card_about"), body)
}
