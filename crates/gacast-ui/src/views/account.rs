//! The Deactivate account card and dialog, and the Email and phone card of Account.
//!
//! A password account confirms the deactivation with its password. An OAuth account is owned
//! by its authorization server, so both cards send the user to its account page instead.

use gacast_core::{DeactivateStep, EmailStep, Medium, SignIn, ThreePid};
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Flex, PasswordInput, Row, Spacer, Switch,
    Text, TextInput, Theme, View as _, WrapMode,
};

use super::common::{
    body_wrapped, boxed, button, danger, error_line, muted_wrapped, settings_card, titled,
    with_label,
};
use crate::theme::{dialog_body, size, space, text};
use crate::ui::{DeactivateKey, ThreePidKey, Ui};

/// Names the tests click and read.
pub mod names {
    /// The card, its button and the dialog's title.
    pub const DEACTIVATE: &str = "Deactivate account";
    pub const ERASE: &str = "Erase my messages";
    pub const PASSWORD: &str = "Password";
    pub const CONFIRM: &str = "Deactivate";
    /// The dialog's button. It reads "Open account page".
    pub const OPEN_PAGE: &str = "Open the deactivation page";
    /// The card's button. It reads "Open account page".
    pub const THREEPID_PAGE: &str = "Change emails on the account page";
    /// The Email and phone card.
    pub const THREEPIDS: &str = "Email and phone";
    pub const NONE: &str = "No email address or phone number is linked to this account.";
    pub const EMAIL_FIELD: &str = "Email address";
    pub const SEND_LINK: &str = "Add email";
    pub const CLICKED: &str = "Confirm email";
    pub const EMAIL_PASSWORD: &str = "Your password";

    /// The Remove button of a listed address.
    pub fn remove(address: &str) -> String {
        format!("Remove {address}")
    }
}

/// The Deactivate account card: what it means, and the button that asks.
pub(super) fn deactivate_card(ui: &Ui, t: &Theme) -> AnyView {
    let open_ui = ui.clone();
    let row = Row::new().child(danger(
        t,
        button(ui.t("deactivate.title")).on_click(move || open_ui.open_deactivate()),
    ));
    settings_card(t, ui.t("deactivate.title"), ui.t("deactivate.about"), row)
}

/// `line` as wide as the dialog's body, so its words wrap there: the body column gives its
/// children their own width, and a spinner line ran past the dialog's edge.
fn within_body(line: AnyView) -> AnyView {
    boxed(
        Column::new()
            .width(dialog_body())
            .align(Align::Stretch)
            .child(line),
    )
}

/// The question before the account goes. Its body follows how the account signed in.
pub(super) fn deactivate_dialog(ui: &Ui, t: &Theme, key: &DeactivateKey) -> AnyView {
    let (cancel_ui, dismiss_ui) = (ui.clone(), ui.clone());
    let title = ui.t("deactivate.title");
    let mut body = Column::new()
        .gap(space::m())
        .width(dialog_body())
        // Losing the account for good takes something away: the red warning, as wide as
        // the fields and the buttons under it.
        .child(super::trust::alert_at(
            t,
            dialog_body(),
            ui.t("deactivate.warning_title"),
            ui.f("deactivate.warning", &[("user", &key.user)]),
        ));
    let confirm: AnyView = match key.sign_in {
        SignIn::OAuth => {
            body = body.child(body_wrapped(ui.t("deactivate.oauth")));
            let opened = matches!(&key.step, DeactivateStep::Managed { .. });
            if let DeactivateStep::Managed { url } = &key.step {
                // The address as the browser sign-in shows it: a link icon, the whole
                // address, and a copy button at the line's end.
                let slot = super::login::copy_slot();
                let copy = super::login::copy_icon(ui, t, "copy.link", url, &slot, 0);
                // A spinner with the line: gacast waits for the page and signs out once the
                // account is gone, so the step is still running, not done.
                body = body
                    .child(within_body(super::common::loading_line(
                        t,
                        ui.t("deactivate.managed"),
                    )))
                    .child(
                        Column::new()
                            .gap(space::xs())
                            .width(dialog_body())
                            .align(Align::Stretch)
                            // On one line, ending in an ellipsis: wrapped in the middle of its
                            // query it read as two lines of text. The copy button gives the
                            // whole address.
                            .child(with_label(
                                super::login::address_line_one(t, url, copy),
                                ui.t("login.link"),
                            ))
                            .child(super::login::copy_note(ui, t, &slot, 0)),
                    );
            }
            let open_ui = ui.clone();
            // It leads to the end of the account: the red outline every such action has.
            // Once the page is open, the button only opens it again and is the dialog's next
            // step, filled beside the outlined Close: two outlines left no way forward in
            // sight. The step that ends the account is on that page.
            let go = button(ui.t("deactivate.open_page_name"))
                .display(ui.t(if opened {
                    "deactivate.open_again"
                } else {
                    "deactivate.open_page"
                }))
                .disabled(key.pending)
                .on_click(move || open_ui.dispatch(gacast_core::Command::ManageDeactivate));
            if opened {
                boxed(go)
            } else {
                boxed(super::common::danger(t, go))
            }
        }
        SignIn::Sso => {
            body = body.child(muted_wrapped(t, ui.t("deactivate.sso")));
            boxed(Spacer::new())
        }
        SignIn::Password => {
            let (erase_ui, input_ui, submit_ui) = (ui.clone(), ui.clone(), ui.clone());
            let erase_name = ui.t("deactivate.erase");
            body = body
                .child(
                    Row::new()
                        .width(dialog_body())
                        .gap(space::m())
                        // On the title's line, as every settings switch is, not in the middle
                        // of the three lines.
                        .align(Align::Start)
                        .child(with_label(
                            Switch::new(ui.erase()).on_toggle(move |v| erase_ui.set_erase(v)),
                            erase_name.clone(),
                        ))
                        .child(
                            Flex::new()
                                .grow(crate::theme::GROW)
                                .shrink(crate::theme::SHRINK)
                                .basis(space::none())
                                .min_width(space::none())
                                .child(
                                    Column::new()
                                        .gap(space::xs())
                                        .align(Align::Start)
                                        .child(Text::new(erase_name).size(text::body()).bold())
                                        .child(muted_wrapped(t, ui.t("deactivate.erase_about"))),
                                ),
                        ),
                )
                .child(super::common::named_caption(
                    ui.t("deactivate.password"),
                    PasswordInput::new(ui.deactivate_password())
                        .text_size(text::body())
                        .width(dialog_body())
                        .height(size::field())
                        .on_input(move |v| input_ui.set_deactivate_password(v)),
                ));
            // The last step of something that cannot be undone is the filled red of every
            // such step, and it waits for the password the server asks for.
            ui.note_deactivate_filled();
            let (pending, filled) = (key.pending, ui.inner.sig.deactivate_filled);
            // A greyed Deactivate alone did not say what it waits for: the line under the
            // field does, until the field has text, as every greyed button of a form says.
            let waits = ui.t("deactivate.need_password");
            body = body.child(super::create::collapsing(
                within_body(super::common::muted_dynamic_wrapped(
                    t,
                    schnellui::widgets::TextAlign::Start,
                    move || {
                        if filled.get() {
                            String::new()
                        } else {
                            waits.clone()
                        }
                    },
                )),
                move || filled.get(),
            ));
            boxed(super::common::danger_confirm(
                t,
                button(ui.t("deactivate.confirm"))
                    .on_click(move || submit_ui.submit_deactivate())
                    .reactive_attr(Attribute::Disabled, move || pending || !filled.get()),
            ))
        }
    };
    if key.pending {
        body = body.child(within_body(super::common::loading_line(
            t,
            ui.t("deactivate.running"),
        )));
    }
    if let Some(why) = &key.error {
        body = body.child(error_line(t, &ui.why(why)));
    }
    let body = body.child(
        Row::new()
            .width(dialog_body())
            .gap(space::s())
            .child(Spacer::new())
            .child(
                // With a sign-in provider the end of the account is on its page, so nothing
                // here is left to cancel: the way out closes the dialog.
                button(ui.t(if key.sign_in == SignIn::Password {
                    "dialog.cancel"
                } else {
                    "dialog.close"
                }))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || cancel_ui.close_deactivate()),
            )
            .child(confirm),
    );
    boxed(
        crate::views::common::dialog_shell(ui, t, title.clone())
            .persistent()
            .child(titled(title, body))
            .on_dismiss(move || dismiss_ui.close_deactivate()),
    )
}

/// The Email and phone card: the linked addresses, each removable, and the add-email steps.
pub(super) fn threepid_card(ui: &Ui, t: &Theme, key: &ThreePidKey) -> AnyView {
    let mut column = Column::new().gap(space::s()).align(Align::Stretch);
    if key.sign_in == SignIn::OAuth {
        column = column.child(muted_wrapped(t, ui.t("threepid.oauth")));
        if let Some(url) = &key.managed {
            column = column.child(
                Text::new(url.clone())
                    .size(text::body())
                    .wrap(WrapMode::Anywhere),
            );
        }
        if let Some(why) = &key.load_error {
            column = column.child(error_line(t, &ui.why(why)));
        }
        let open_ui = ui.clone();
        column = column.child(
            Row::new().child(
                button(ui.t("threepid.open_page_name"))
                    .display(ui.t("threepid.open_page"))
                    .disabled(key.loading)
                    .on_click(move || open_ui.dispatch(gacast_core::Command::ManageThreePids)),
            ),
        );
        return settings_card(t, ui.t("threepid.title"), ui.t("threepid.about"), column);
    }
    column = list(ui, t, key, column);
    // Adding confirms with the account password: an SSO account has none to give.
    if key.sign_in == SignIn::Sso {
        column = column.child(muted_wrapped(t, ui.t("threepid.sso")));
    } else {
        column = add_email(ui, t, key, column);
    }
    settings_card(t, ui.t("threepid.title"), ui.t("threepid.about"), column)
}

fn list(ui: &Ui, t: &Theme, key: &ThreePidKey, mut column: Column) -> Column {
    match &key.list {
        None if key.loading => {
            column = column.child(super::common::loading_line(t, ui.t("threepid.loading")))
        }
        None => {
            if let Some(why) = &key.load_error {
                column = column.child(error_line(t, &ui.why(why)));
            }
            let retry_ui = ui.clone();
            column = column.child(
                Row::new().child(
                    button(ui.t("threepid.retry"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || retry_ui.dispatch(gacast_core::Command::LoadThreePids)),
                ),
            );
        }
        // While a link waits to be confirmed, "nothing is linked" over "your server sent a
        // link" read as two answers that disagree: the pending address says it alone.
        Some(list) if list.is_empty() && matches!(key.email, EmailStep::Idle) => {
            column = column.child(muted_wrapped(t, ui.t("threepid.none")));
        }
        Some(list) if list.is_empty() => {}
        Some(list) => {
            for (at, id) in list.iter().enumerate() {
                // A hairline between addresses, so each reads as its own row with its Remove.
                if at > 0 {
                    column = column.child(schnellui::widgets::Divider::new());
                }
                let kind = ui.t(match id.medium {
                    Medium::Email => "threepid.email",
                    Medium::Phone => "threepid.phone",
                });
                let (remove_ui, target) = (ui.clone(), id.clone());
                // Matrix keeps a phone number without its plus; it is shown the way it is
                // dialled, in international form.
                let shown = match id.medium {
                    Medium::Phone if !id.address.starts_with('+') => format!("+{}", id.address),
                    _ => id.address.clone(),
                };
                column = column.child(
                    Row::new()
                        .gap(space::m())
                        .align(Align::Center)
                        .child(
                            Flex::new()
                                .grow(crate::theme::GROW)
                                .shrink(crate::theme::SHRINK)
                                .basis(space::none())
                                .min_width(space::none())
                                // The kind is a muted line under the address: at the far end of
                                // the address's line it stood beside Remove, a card's width
                                // from what it names.
                                .child(
                                    Column::new()
                                        .gap(space::none())
                                        .align(Align::Stretch)
                                        .child(
                                            Text::new(shown)
                                                .size(text::body())
                                                .bold()
                                                .wrap(WrapMode::Anywhere),
                                        )
                                        .child(super::common::muted(t, kind)),
                                ),
                        )
                        .child(remove_buttons(ui, t, key, id, remove_ui, target)),
                );
            }
        }
    }
    if let Some(why) = &key.remove_error {
        column = column.child(error_line(t, &ui.why(why)));
    }
    column
}

/// The row's Remove button, or the confirmation it asks for once clicked.
fn remove_buttons(
    ui: &Ui,
    t: &Theme,
    key: &ThreePidKey,
    id: &ThreePid,
    remove_ui: Ui,
    target: ThreePid,
) -> AnyView {
    if key.confirm_remove.as_ref() == Some(id) {
        let (yes_ui, no_ui) = (remove_ui.clone(), remove_ui);
        return boxed(
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(Text::new(ui.t("threepid.confirm_remove")).size(text::body()))
                .child(super::common::danger(
                    t,
                    button(ui.f("threepid.confirm_remove_name", &[("address", &id.address)]))
                        .display(ui.t("threepid.remove_short"))
                        .disabled(key.removing)
                        .on_click(move || yes_ui.confirm_remove_threepid()),
                ))
                .child(
                    button(ui.t("dialog.cancel"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || no_ui.cancel_remove_threepid()),
                ),
        );
    }
    // The red outline every action that takes something away has, as Sign out of a session
    // is in the same settings. The confirmation it opens has the same red button.
    boxed(super::common::danger(
        t,
        button(ui.f("threepid.remove", &[("address", &id.address)]))
            .display(ui.t("threepid.remove_short"))
            .disabled(key.removing)
            .on_click(move || remove_ui.ask_remove_threepid(target.clone())),
    ))
}

/// Add email: the address and Add email, which sends the link, then Confirm email with the
/// password. The button says what it is for: "Send link" did not say the address is added.
fn add_email(ui: &Ui, t: &Theme, key: &ThreePidKey, mut column: Column) -> Column {
    // A rule sets the form apart from the addresses above it. The field's caption says what
    // to add: a heading over it said the same thing twice.
    column = column.child(schnellui::widgets::Divider::new());
    // An expired link is the state of the whole form, not a fault of the address typed: it is
    // one line over the field, which stays as it was, and the button under it sends a new link.
    let expired = key
        .add_error
        .as_ref()
        .is_some_and(|why| why.is("err.email_not_requested"));
    if let (EmailStep::Idle, true, Some(why)) = (&key.email, expired, &key.add_error) {
        column = column.child(error_line(t, &ui.why(why)));
    }
    match &key.email {
        EmailStep::Idle => {
            let (input_ui, send_ui) = (ui.clone(), ui.clone());
            let (adding, filled) = (key.adding, ui.inner.sig.email_filled);
            column = column.child(super::common::named_caption(
                ui.t("threepid.email_field"),
                TextInput::new(ui.email_text())
                    // Every refusal marks the field it stands under with the same red edge and
                    // line as the sign-in form's, an expired link too: one pattern on every form.
                    .invalid(key.add_error.is_some() && !expired)
                    .text_size(text::body())
                    .height(size::field())
                    .width(crate::theme::settings_field())
                    .on_input(move |typed| input_ui.set_email_text(typed)),
            ));
            if key.adding {
                column = column.child(super::common::loading_line(t, ui.t("threepid.sending")));
            }
            // The refusal stands right under the field, above the button just clicked, so
            // it shows where the user looks and not below the page's fold.
            if let Some(why) = key.add_error.as_ref().filter(|_| !expired) {
                column = column.child(error_line(t, &ui.why(why)));
            }
            // After an expired link the button says what it does now: send a new one.
            column = column.child(
                Row::new().child(
                    button(ui.t("threepid.send_link"))
                        .display(ui.t(if expired {
                            "threepid.send_again"
                        } else {
                            "threepid.send_link"
                        }))
                        .on_click(move || send_ui.submit_email())
                        .reactive_attr(Attribute::Disabled, move || adding || !filled.get().0),
                ),
            );
            // A greyed Add email alone did not say what it waits for: the line under it
            // does, until the field has text, as under Confirm email.
            let waits = ui.t("threepid.need_email");
            column = column.child(super::create::collapsing(
                super::common::muted_dynamic_wrapped(
                    t,
                    schnellui::widgets::TextAlign::Start,
                    move || {
                        if filled.get().0 {
                            String::new()
                        } else {
                            waits.clone()
                        }
                    },
                ),
                move || filled.get().0,
            ));
        }
        EmailStep::Sent { email } | EmailStep::Adding { email } => {
            let (input_ui, done_ui, cancel_ui) = (ui.clone(), ui.clone(), ui.clone());
            let (adding, filled) = (key.adding, ui.inner.sig.email_filled);
            column = column
                .child(body_wrapped(ui.f("threepid.sent", &[("email", email)])))
                .child(super::common::named_caption(
                    ui.t("threepid.password"),
                    PasswordInput::new(ui.email_password())
                        .invalid(key.add_error.is_some())
                        .text_size(text::body())
                        .height(size::field())
                        .width(crate::theme::settings_field())
                        .on_input(move |v| input_ui.set_email_password(v)),
                ));
            if key.adding {
                column = column.child(super::common::loading_line(t, ui.t("threepid.adding")));
            }
            if let Some(why) = &key.add_error {
                column = column.child(error_line(t, &ui.why(why)));
            }
            column = column.child(
                Row::new()
                    .gap(space::s())
                    .child(
                        // It waits for the password the server asks for.
                        button(ui.t("threepid.clicked"))
                            .on_click(move || done_ui.submit_email_clicked())
                            .reactive_attr(Attribute::Disabled, move || adding || !filled.get().1),
                    )
                    .child(
                        button(ui.t("dialog.cancel"))
                            .appearance(ButtonAppearance::Outline)
                            .on_click(move || cancel_ui.cancel_email()),
                    ),
            );
            // A greyed Confirm email alone did not say what it waits for: the line under it
            // does, until the password field has text.
            let waits = ui.t("threepid.need_password");
            column = column.child(super::create::collapsing(
                super::common::muted_dynamic_wrapped(
                    t,
                    schnellui::widgets::TextAlign::Start,
                    move || {
                        if filled.get().1 {
                            String::new()
                        } else {
                            waits.clone()
                        }
                    },
                ),
                move || filled.get().1,
            ));
        }
    }
    column
}
