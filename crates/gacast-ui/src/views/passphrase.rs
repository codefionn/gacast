//! The storage passphrase prompt: create (with Skip), unlock, or retry after a wrong one. One
//! passphrase protects every account, so the dialog names no account, except for an account
//! from before that, which still has its own.

use gacast_core::Message;
use schnellui::widgets::{
    AnyView, Attribute, Column, Form, PasswordInput, Text, Theme, View as _, WrapMode,
};

use super::common::{boxed, error_dynamic, label_line, titled};
use crate::theme::{dialog_body, size, space, text};
use crate::ui::{PassphraseAnswer, PassphraseMode, Ui};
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
    // A form, so Enter in either field submits as the button does.
    let mut body = Form::new()
        .label(title.clone())
        .gap(space::m())
        .width(dialog_body())
        .on_submit(move || submit_passphrase(&submit_ui, creating));
    if let Some(account) = account.filter(|_| legacy) {
        body = body.child(label_line(ui.m(&account)));
    }
    body = body
        .child(Text::new(intro).size(text::body()).wrap(WrapMode::Word))
        .child(crate::views::common::named_caption(
            ui.t("passphrase.passphrase"),
            crate::ui::AnyViewRef::new(
                ui.kept_ref(PASSPHRASE_FOCUS),
                PasswordInput::new(String::new())
                    .text_size(text::body())
                    .width(dialog_body())
                    .height(size::field())
                    .on_input(move |v| {
                        one_ui.inner.forms.borrow_mut().pass1 = v.to_owned();
                        mark_ready(&one_ui, creating);
                    }),
            ),
        ));
    if creating {
        body = body
            .child(crate::views::common::named_caption(
                ui.t("passphrase.confirm"),
                PasswordInput::new(String::new())
                    .text_size(text::body())
                    .width(dialog_body())
                    .height(size::field())
                    .on_input(move |v| {
                        two_ui.inner.forms.borrow_mut().pass2 = v.to_owned();
                        mark_ready(&two_ui, creating);
                    }),
            ))
            // A caution about what no passphrase leaves open: amber, as every warning where
            // nothing is lost yet. Red stays on Start over, which deletes.
            // A bold title line, as the other amber boxes have.
            .child(super::trust::alert_note_at(
                t,
                dialog_body(),
                ui.t("passphrase.skip_title"),
                ui.t("passphrase.skip_note"),
            ));
    }
    if start_over {
        // A warning, not one more line of the form: what it says decides what to do next.
        body = body.child(super::trust::alert_at(
            t,
            dialog_body(),
            ui.t("passphrase.start_over_title"),
            ui.t("passphrase.start_over_note"),
        ));
    }
    // The third choice stands at the left of the footer, away from Cancel and the button that
    // submits. Its words say what it does: Cancel leaves the question open, this answers it.
    // Both are text links: a third button outlined beside Cancel and the filled one stood at
    // their level and was easy to hit for one of them.
    let mut aside = None;
    if creating {
        // The amber box right over it says what goes without a passphrase.
        aside = Some(boxed(crate::views::common::link_action(
            crate::views::common::button(ui.t("passphrase.skip"))
                .side_pad(space::none())
                .on_click(move || skip_ui.answer_passphrase(PassphraseAnswer::Skip)),
        )));
    }
    if start_over {
        // Nothing is lost: no account uses the old passphrase, and the next dialog asks for
        // the new one with a Cancel of its own. So not in the attention color either.
        aside = Some(boxed(crate::views::common::link_action(
            crate::views::common::button(ui.t("passphrase.start_over"))
                .side_pad(space::none())
                .on_click(move || over_ui.answer_passphrase(PassphraseAnswer::StartOver)),
        )));
    }
    body = body
        // No refusal, no line: an empty one left a gap above the buttons.
        .child(super::create::collapsing(
            error_dynamic(t, move || said_ui.said(error.get().as_ref())),
            move || error.get().is_none(),
        ))
        .child(crate::views::common::dialog_footer(
            dialog_body(),
            aside,
            vec![
                // Unlocking cannot be called off, only put off: the accounts stay locked and
                // the window goes on without them. "Cancel" did not say that.
                boxed(
                    crate::views::common::cancel_button(ui.t(if creating {
                        "dialog.cancel"
                    } else {
                        "passphrase.not_now"
                    }))
                    .on_click(move || cancel_ui.answer_passphrase(PassphraseAnswer::Cancel)),
                ),
                boxed(
                    crate::views::common::button(submit)
                        .submit()
                        .reactive_attr(Attribute::Disabled, move || !ready.get()),
                ),
            ],
        ));
    boxed(
        super::common::dialog_shell(ui, t, title.clone())
            .persistent()
            .child(titled(title, body))
            .on_dismiss(move || dismiss_ui.answer_passphrase(PassphraseAnswer::Cancel)),
    )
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
