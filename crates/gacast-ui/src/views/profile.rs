//! The Account tab of Settings: who is signed in, the password, how their data is protected
//! and the download of it.

use gacast_core::{Account, Command, DataExport, PasswordStep, Protection, SignIn, SyncMode};
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Flex, Form, Image, PasswordInput, Row,
    Switch, Text, Theme, View as _, WrapMode,
};

use super::common::{
    boxed, error_dynamic, error_line, muted_wrapped, nothing, settings_card, status_line,
    with_label,
};
use super::trust;
use crate::theme::{GROW, size, space, text};
use crate::ui::{AnyViewRef, ExportKey, IdentityKey, PasswordKey, Ui, sync_mode_id, sync_note_id};
use schnellui_icons_md::{MdIcon, outlined};

/// Names the e2e tests click and read.
pub mod names {
    /// The page title of the Account tab.
    pub const TITLE: &str = "Account";
    pub const WHO: &str = "Who you are";
    pub const SESSION: &str = "This session";
    pub const SIGN_OUT: &str = "Sign out";
    pub const STORAGE: &str = "Storage";
    pub const SYNC: &str = "Sync";
    /// The switch of the Privacy card.
    pub const SEND_READ_RECEIPTS: &str = "Send read receipts";
    /// The Status card and its three choices.
    pub const STATUS: &str = "Status";
    pub const STATUS_ONLINE: &str = "Online";
    pub const STATUS_AWAY: &str = "Away";
    pub const STATUS_OFFLINE: &str = "Appear offline";

    /// The Name and picture card: the name field, its Save and the picture buttons.
    pub const IDENTITY: &str = "Name and picture";
    pub const NAME_FIELD: &str = "Your name";
    pub const SAVE_NAME: &str = "Save name";
    pub const UPLOAD_PICTURE: &str = "Upload picture";
    pub const REMOVE_PICTURE: &str = "Remove picture";
    pub const SAVING_NAME: &str = "Saving your name…";
    pub const SAVING_PICTURE: &str = "Saving your picture…";

    /// The Password card and its form.
    pub const PASSWORD: &str = "Password";
    pub const CURRENT_PASSWORD: &str = "Current password";
    pub const NEW_PASSWORD: &str = "New password";
    pub const CONFIRM_PASSWORD: &str = "Repeat new password";
    pub const CHANGE_PASSWORD: &str = "Change password";
    /// Opens the account page of the authorization server.
    pub const OPEN_ACCOUNT_PAGE: &str = "Open account page";
    /// Opens the page the browser should show once more.
    pub const OPEN_AGAIN: &str = "Open again";
    /// Stops waiting for the confirmation in the browser.
    pub const STOP_WAITING: &str = "Cancel";
    pub const PASSWORD_CHANGED: &str =
        "Your password has been changed. Your other sessions remain signed in.";

    /// The Your data card.
    pub const DATA: &str = "Your data";
    pub const DOWNLOAD: &str = "Download your data";
    /// The same button once a file is there.
    pub const DOWNLOAD_AGAIN: &str = "Download again";
    pub const CANCEL_DOWNLOAD: &str = "Cancel download";
    pub const DATA_WARNING: &str = "The file is not encrypted. It contains your messages in plain text, including messages from encrypted rooms, so keep it somewhere safe.";

    /// The line of a running download.
    pub fn progress(done: u32, total: u32) -> String {
        if total == 0 {
            "Collecting your account data".to_owned()
        } else {
            format!("Read {done} of {total} rooms")
        }
    }
}

/// The storage protection line. The backend name comes from the platform
/// crate as is, so a Secret Service store reads "Protected by Secret Service".
pub fn protection_text(protection: &Protection) -> String {
    match protection {
        Protection::SecretStore { backend } => format!("Protected by {backend}"),
        Protection::Passphrase => "Protected by the storage passphrase".to_owned(),
    }
}

/// The storage protection line in the language of the window.
fn protection_line(ui: &Ui, protection: &Protection) -> String {
    match protection {
        // The Linux store is the Secret Service, which people know as the system keyring.
        Protection::SecretStore { backend } if backend == "Secret Service" => {
            ui.t("account.protected_keyring")
        }
        Protection::SecretStore { backend } => {
            ui.f("account.protected_by", &[("backend", backend)])
        }
        Protection::Passphrase => {
            if ui.with_state(|s| s.storage.has_passphrase) {
                ui.t("account.protected_by_storage_passphrase")
            } else {
                ui.t("account.no_storage_passphrase")
            }
        }
    }
}

/// A fact of a summary: its name in a muted column, its value after it in the regular face.
/// The muted name and the column already tell name from value; bold values made every line
/// shout, and a card of them read as a row of headings.
pub(super) fn line(t: &Theme, name: String, value: String) -> AnyView {
    let color = t.text_muted;
    boxed(
        Row::new()
            .gap(space::m())
            // The names share one column, so the values start on one line down the card.
            .child(
                Column::new().width(size::FACT_NAME).child(
                    Text::new(name)
                        .size(text::body())
                        .reactive_attr(Attribute::Color, move || color),
                ),
            )
            .child(Text::new(value).size(text::body())),
    )
}

/// The unverified-session card, or nothing.
pub(super) fn card_view(ui: &Ui, t: &Theme, key: &crate::ui::CardKey) -> AnyView {
    if key.shown {
        trust::unverified_card(ui, t, key)
    } else {
        nothing()
    }
}

/// Who is signed in, and where.
pub(super) fn who_card(
    ui: &Ui,
    t: &Theme,
    account: &Account,
    sync_mode: Option<SyncMode>,
) -> AnyView {
    // The display name is not repeated here: the Name and picture card shows and edits it.
    let who = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(line(
            t,
            ui.t("account.user_id"),
            account.id.as_str().to_owned(),
        ))
        .child(line(
            t,
            ui.t("account.homeserver"),
            account.homeserver.clone(),
        ))
        .child(if sync_mode.is_none() {
            // Not settled yet: a spinner and the muted word, as every pending state has,
            // not the bold of a known value.
            let color = t.text_muted;
            boxed(
                Row::new()
                    .gap(space::m())
                    // The spinner is taller than the words: centred, the name and "Checking"
                    // keep one line.
                    .align(Align::Center)
                    .child(
                        Column::new().width(size::FACT_NAME).child(
                            Text::new(ui.t("account.sync"))
                                .size(text::body())
                                .reactive_attr(Attribute::Color, move || color),
                        ),
                    )
                    .child(super::common::loading_line(
                        t,
                        ui.t(sync_mode_id(sync_mode)),
                    )),
            )
        } else {
            line(t, ui.t("account.sync"), ui.t(sync_mode_id(sync_mode)))
        })
        // The mode is the server's, not a setting: the line says what it means for the user.
        .child(muted_wrapped(t, ui.t(sync_note_id(sync_mode))));
    settings_card(t, ui.t("account.who"), ui.t("account.who_about"), who)
}

/// How the account's data on this device is protected.
pub(super) fn storage_card(ui: &Ui, t: &Theme, account: &Account) -> AnyView {
    let storage = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(line(
            t,
            ui.t("account.storage_line"),
            protection_line(ui, &account.protection),
        ))
        .child(muted_wrapped(t, ui.t("account.storage_note")));
    // The passphrase itself is set and changed with the other things that guard this device,
    // under App lock: the link leads there from where people look for their disk's protection.
    let storage = if account.protection == Protection::Passphrase {
        let open_ui = ui.clone();
        storage.child(
            Row::new().child(
                crate::views::common::button(ui.t("account.storage_change"))
                    .appearance(ButtonAppearance::Link)
                    .side_pad(space::none())
                    .on_click(move || open_ui.open_settings(crate::ui::SettingsTab::Lock)),
            ),
        )
    } else {
        storage
    };
    settings_card(
        t,
        ui.t("account.storage"),
        ui.t("account.storage_about"),
        storage,
    )
}

/// Who sees what the user read: the "Send read receipts" switch. Off, the server still learns
/// what was read (a private receipt), so unread counts stay right, but other members do not.
pub(super) fn privacy_card(ui: &Ui, t: &Theme) -> AnyView {
    let on = ui.with_state(|s| s.send_read_receipts);
    let name = ui.t("settings.read_receipts");
    let toggle = ui.clone();
    let row = Row::new()
        .gap(space::m())
        .align(Align::Center)
        .child(AnyViewRef::new(
            ui.kept_ref(names::SEND_READ_RECEIPTS),
            super::common::with_label(
                Switch::new(on)
                    .on_toggle(move |v| toggle.dispatch(Command::SetSendReadReceipts(v))),
                name.clone(),
            ),
        ))
        .child(
            Column::new()
                .gap(space::xs())
                .align(Align::Start)
                .child(Text::new(name).size(text::body()).bold())
                .child(muted_wrapped(t, ui.t("settings.read_receipts_about"))),
        );
    settings_card(
        t,
        ui.t("settings.privacy"),
        ui.t("settings.privacy_about"),
        row,
    )
}

/// The user's presence: online, away or offline. The app also shows away by itself while
/// locked or idle.
pub(super) fn status_card(ui: &Ui, t: &Theme) -> AnyView {
    use gacast_core::PresenceKind;
    let chosen = ui.with_state(|s| s.own_presence);
    let choices = [
        PresenceKind::Online,
        PresenceKind::Unavailable,
        PresenceKind::Offline,
    ]
    .into_iter()
    .map(|kind| {
        // "Offline" read as "disconnect me": the choice only changes what others see.
        let label = if kind == PresenceKind::Offline {
            ui.t("account.status_offline")
        } else {
            ui.m(&kind.message())
        };
        let pick_ui = ui.clone();
        super::common::Choice {
            name: label.clone(),
            split: false,
            label,
            detail: None,
            swatch: None,
            on: chosen == kind,
            pick: Box::new(move || {
                pick_ui.dispatch(Command::SetPresence(kind));
                // The page's key does not carry the choice, so it is built again.
                pick_ui.inner.regions.settings_page.mark_stale();
            }),
        }
    })
    .collect();
    let body = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(super::common::radio_list_keyed(
            ui,
            t,
            names::STATUS,
            &ui.t("account.status"),
            true,
            choices,
        ))
        // The note fits the choice: the line about going away by itself said nothing about a
        // status the user set by hand.
        .child(muted_wrapped(
            t,
            ui.t(match chosen {
                PresenceKind::Unavailable => "account.status_note_away",
                PresenceKind::Offline => "account.status_note_offline",
                _ => "account.status_note",
            }),
        ));
    settings_card(
        t,
        ui.t("account.status"),
        ui.t("account.status_about"),
        body,
    )
}

/// Sign out of this session.
pub(super) fn session_card(ui: &Ui, t: &Theme) -> AnyView {
    let sign_out_ui = ui.clone();
    let session = Row::new().child(crate::views::common::danger(
        t,
        crate::views::common::button(ui.t("account.sign_out"))
            .on_click(move || sign_out_ui.dispatch(Command::SignOut)),
    ));
    settings_card(
        t,
        ui.t("account.session"),
        ui.t("account.session_about"),
        session,
    )
}

/// What the card says about who keeps the password, by how the account signed in.
fn password_about(ui: &Ui, sign_in: SignIn) -> String {
    ui.t(match sign_in {
        SignIn::Password => "password.about_password",
        SignIn::Sso => "password.about_sso",
        SignIn::OAuth => "password.about_oauth",
    })
}

/// The address of a page the browser shows, and two buttons for it: Open again, filled as the
/// card's next step, and Copy link, outlined as the fallback. Copy stands beside Open again,
/// where the next try is, and not across the card at the end of the line.
fn page_link(ui: &Ui, t: &Theme, url: &str) -> (AnyView, AnyView) {
    let (open_ui, link) = (ui.clone(), url.to_owned());
    let (copy_ui, copied, slot) = (ui.clone(), url.to_owned(), super::login::copy_slot());
    let mark = slot.clone();
    let buttons = Row::new()
        .gap(space::s())
        .child(
            crate::views::common::button(ui.t("password.open_again"))
                .on_click(move || (open_ui.inner.opener.borrow())(&link)),
        )
        .child(
            crate::views::common::button(ui.t("copy.link"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || {
                    mark.set(0);
                    copy_ui.copy_text(&copied);
                }),
        );
    let ink = t.text;
    (
        boxed(
            Column::new()
                .gap(space::xs())
                .align(Align::Stretch)
                // The link on one line that ends in an ellipsis: a session URL wrapped over
                // the card was a wall of characters nobody reads. Copy link takes all of it.
                .child(with_label(
                    Row::new()
                        .gap(space::s())
                        .align(Align::Center)
                        .child(
                            // The small glyph of a line of text: at the rail's size it stood
                            // over the address it marks.
                            MdIcon::outlined("link", outlined::ICON_LINK)
                                .size(size::glyph_small())
                                .color(t.text_muted),
                        )
                        .child(
                            Flex::new()
                                .grow(GROW)
                                .basis(space::none())
                                .min_width(space::none())
                                .child(
                                    Text::new(url.to_owned())
                                        .size(text::body())
                                        .ellipsis()
                                        .reactive_attr(Attribute::Color, move || ink),
                                ),
                        ),
                    ui.t("login.link"),
                ))
                .child(super::login::copy_note(ui, t, &slot, 0)),
        ),
        boxed(buttons),
    )
}

/// The Password card of Account. What it offers follows how the account signed in.
/// Tells the Change password button whether every field of the form has something in it.
/// `with_current` is false for an account whose form has no Current password field.
fn mark_password_ready(ui: &Ui, with_current: bool) {
    let ready = {
        let forms = ui.inner.forms.borrow();
        (!with_current || !forms.pw_current.is_empty())
            && !forms.pw_new.is_empty()
            && !forms.pw_confirm.is_empty()
    };
    let signal = ui.inner.sig.password_ready;
    if signal.get() != ready {
        signal.set(ready);
    }
}

pub(super) fn password_card(ui: &Ui, t: &Theme, key: &PasswordKey) -> AnyView {
    // The fields below start empty, so the stored text must too.
    ui.clear_password_form();
    let sig = ui.inner.sig;
    let (pending, pending_line, local, remote) = (
        sig.password_pending,
        sig.password_pending,
        sig.password_local,
        sig.password_error,
    );
    let said_ui = ui.clone();
    let errors = error_dynamic(t, move || match local.get() {
        Some(message) => said_ui.m(&message),
        None => remote.get(),
    });
    let body: AnyView = match (&key.step, key.sign_in) {
        // The homeserver waits for the identity provider's answer.
        (PasswordStep::Browser { url }, _) => {
            let cancel_ui = ui.clone();
            // While the card waits for the browser it has no filled button: opening the page
            // again is the fallback, as on the sign-in screen.
            let (address, again) = page_link(ui, t, url);
            boxed(
                Column::new()
                    .gap(space::s())
                    .align(Align::Stretch)
                    // A spinner says the card is waiting, not done.
                    .child(
                        Row::new()
                            .gap(space::s())
                            .align(Align::Center)
                            .child(
                                schnellui::widgets::LoadingSpinner::new()
                                    .size(size::glyph_small())
                                    .name(ui.t("login.busy")),
                            )
                            .child(
                                Flex::new()
                                    .grow(GROW)
                                    .basis(space::none())
                                    .child(status_line(t, &ui.t("password.browser"))),
                            ),
                    )
                    .child(address)
                    .child(
                        Row::new().gap(space::s()).child(again).child(
                            crate::views::common::button(ui.t("password.stop_waiting"))
                                .appearance(ButtonAppearance::Outline)
                                .on_click(move || {
                                    cancel_ui.dispatch(Command::CancelPasswordChange);
                                }),
                        ),
                    ),
            )
        }
        (step, SignIn::OAuth) => {
            let open_ui = ui.clone();
            let mut column = Column::new().gap(space::s()).align(Align::Stretch);
            let mut buttons = Row::new().gap(space::s()).child(
                crate::views::common::button(ui.t("password.open_account_page"))
                    .on_click(move || open_ui.dispatch(Command::ManagePassword))
                    .reactive_attr(Attribute::Disabled, move || pending.get()),
            );
            if let PasswordStep::Managed { url } = step {
                let (address, again) = page_link(ui, t, url);
                column = column
                    .child(status_line(t, &ui.t("password.managed")))
                    .child(address);
                buttons = buttons.child(again);
            }
            boxed(column.child(errors).child(buttons))
        }
        (step, sign_in) => {
            let changing = ui.t("password.changing");
            let missing = ui.t(if sign_in == SignIn::Password {
                "password.missing"
            } else {
                "password.missing_new"
            });
            // The fields start empty, so the button starts with nothing to send.
            let with_current = sign_in == SignIn::Password;
            mark_password_ready(ui, with_current);
            let ready = ui.inner.sig.password_ready;
            let (current_ui, new_ui, confirm_ui, submit_ui) =
                (ui.clone(), ui.clone(), ui.clone(), ui.clone());
            // A form, so Enter in a field submits as the button does.
            let mut form = Form::new()
                .label(ui.t("password.title"))
                .gap(space::s())
                .align(Align::Stretch)
                .on_submit(move || submit_ui.submit_password());
            if *step == PasswordStep::Changed {
                form = form.child(status_line(t, &ui.t("password.changed")));
            }
            if sign_in == SignIn::Password {
                form = form.child(
                    Row::new().child(crate::views::common::named_caption(
                        ui.t("password.current"),
                        PasswordInput::new(String::new())
                            .text_size(text::body())
                            .height(size::field())
                            .width(crate::theme::settings_field())
                            .on_input(move |v| {
                                current_ui.inner.forms.borrow_mut().pw_current = v.to_owned();
                                mark_password_ready(&current_ui, with_current);
                            }),
                    )),
                );
            }
            boxed(
                form.child(
                    Row::new().child(crate::views::common::named_caption(
                        ui.t("password.new"),
                        PasswordInput::new(String::new())
                            .text_size(text::body())
                            .height(size::field())
                            .width(crate::theme::settings_field())
                            .on_input(move |v| {
                                new_ui.inner.forms.borrow_mut().pw_new = v.to_owned();
                                mark_password_ready(&new_ui, with_current);
                            }),
                    )),
                )
                .child(
                    Row::new().child(crate::views::common::named_caption(
                        ui.t("password.confirm"),
                        PasswordInput::new(String::new())
                            .text_size(text::body())
                            .height(size::field())
                            .width(crate::theme::settings_field())
                            .on_input(move |v| {
                                confirm_ui.inner.forms.borrow_mut().pw_confirm = v.to_owned();
                                mark_password_ready(&confirm_ui, with_current);
                            }),
                    )),
                )
                // The button stands a gap further off the last field, as the passphrase cards'
                // buttons do.
                .child(
                    schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                        top: space::s(),
                        ..schnellui::layout::EdgeInsets::default()
                    })
                    .child(
                        Row::new().child(
                            crate::views::common::button(ui.t("password.change"))
                                .submit()
                                // Nothing to send until every field has something in it.
                                .reactive_attr(Attribute::Disabled, move || {
                                    pending.get() || !ready.get()
                                }),
                        ),
                    ),
                )
                // What the change is doing, or what the greyed button waits for, on a line
                // under it, as every greyed button of a settings form has it: beside the
                // button it was the one form that said it there. No line when there is
                // nothing to say, so the card does not end on a hole.
                .child(super::create::collapsing(
                    crate::views::common::muted_dynamic_wrapped(
                        t,
                        schnellui::widgets::TextAlign::Start,
                        move || {
                            if pending_line.get() {
                                changing.clone()
                            } else if !ready.get() {
                                missing.clone()
                            } else {
                                String::new()
                            }
                        },
                    ),
                    move || !pending_line.get() && ready.get(),
                ))
                .child(super::create::collapsing(errors, move || {
                    local.get().is_none() && remote.get().is_empty()
                })),
            )
        }
    };
    settings_card(
        t,
        ui.t("password.title"),
        password_about(ui, key.sign_in),
        body,
    )
}

/// The Your data card of Account: the download, its progress and where the file went.
pub(super) fn export_card(ui: &Ui, t: &Theme, key: &ExportKey) -> AnyView {
    let mut column = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        // The one thing to know before the download: the alert every warning about trust has.
        .child(super::trust::alert_note(
            t,
            ui.t("data.warning_title"),
            ui.t("data.warning"),
        ));
    match &key.state {
        DataExport::Running { done, total } => {
            let cancel_ui = ui.clone();
            column = column
                .child(status_line(
                    t,
                    &if *total == 0 {
                        ui.t("data.collecting")
                    } else {
                        ui.f("data.progress", &[("done", done), ("total", total)])
                    },
                ))
                .child(
                    Row::new().child(
                        crate::views::common::button(ui.t("data.cancel"))
                            .appearance(ButtonAppearance::Outline)
                            .on_click(move || cancel_ui.dispatch(Command::CancelExport)),
                    ),
                );
        }
        state => {
            let mut copy_path = None;
            if let DataExport::Done { path } = state {
                // The line that names it and the path stand close, as a label and its value:
                // the path in regular weight, as every address has it. Copy path is a button
                // with words under it, beside Download again: an unlabelled icon at the card's
                // far edge stood a long way from the path it copies.
                let slot = super::login::copy_slot();
                column = column.child(
                    Column::new()
                        .gap(space::xs())
                        .align(Align::Stretch)
                        // A success line with its green check, over the path it names.
                        .child(super::common::success_line(t, ui.t("data.done")))
                        .child(
                            Text::new(path.clone())
                                .size(text::body())
                                .wrap(WrapMode::Anywhere),
                        ),
                );
                let (copy_ui, copied) = (ui.clone(), path.clone());
                let slot_set = slot.clone();
                copy_path = Some((
                    crate::views::common::button(ui.t("copy.path"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || {
                            slot_set.set(0);
                            copy_ui.copy_text(&copied);
                        }),
                    super::login::copy_note(ui, t, &slot, 0),
                ));
            }
            if let Some(error) = &key.error {
                column = column.child(error_line(t, &ui.why(error)));
            }
            let start_ui = ui.clone();
            // With a file there, another download is the lesser thing to do: the button
            // says so and gives up its fill.
            let again = matches!(state, DataExport::Done { .. });
            let mut start = crate::views::common::button(ui.t(if again {
                "data.download_again"
            } else {
                "data.download"
            }))
            .on_click(move || start_ui.dispatch(Command::ExportData));
            if again {
                start = start.appearance(ButtonAppearance::Outline);
            }
            // Copy path first: with a file there, it is the likelier next step.
            let mut row = Row::new().gap(space::s());
            let mut note = None;
            if let Some((copy, said)) = copy_path {
                row = row.child(copy);
                note = Some(said);
            }
            column = column.child(row.child(start));
            if let Some(note) = note {
                column = column.child(note);
            }
        }
    }
    settings_card(t, ui.t("data.title"), ui.t("data.about"), column)
}

/// The Name and picture card of Account: the global display name and the avatar. Both go out
/// in the background; the card shows the change once the server took it.
pub(super) fn identity_card(ui: &Ui, t: &Theme, key: &IdentityKey) -> AnyView {
    // The field shows the confirmed name, unless the user typed something else. A name that
    // arrives later (a restore reads it from the server) fills a field nobody edited.
    let start = {
        let mut forms = ui.inner.forms.borrow_mut();
        let unedited = forms.profile_name.is_none()
            || forms.profile_name == forms.profile_name_from
            || forms.profile_name.as_deref() == Some(key.name.as_str());
        if unedited {
            forms.profile_name = Some(key.name.clone());
            forms.profile_name_from = Some(key.name.clone());
        }
        forms.profile_name.clone().unwrap_or_default()
    };
    let local = ui.inner.sig.profile_name_local;
    let said_ui = ui.clone();
    let remote = key.name_error.as_ref().map(|e| ui.m(e)).unwrap_or_default();
    let remote_shown = !remote.is_empty();
    let name_errors = error_dynamic(t, move || match local.get() {
        Some(message) => said_ui.m(&message),
        None => remote.clone(),
    });
    let face: AnyView = match &key.avatar {
        Some(thumb) => {
            // Cut at the size it is shown at, so a small thumbnail's edge does not step.
            let edge = size::PERSON_AVATAR;
            let (rgba, width, height) = crate::pictures::rounded(
                &thumb.rgba,
                (thumb.width, thumb.height),
                (edge, edge),
                edge * crate::server::PERSON_CORNER,
            );
            boxed(Image::from_rgba(width, height, rgba).size(edge, edge))
        }
        None => super::common::avatar(t, &key.seed, &key.label, size::PERSON_AVATAR),
    };
    let (pick_ui, remove_ui, input_ui, submit_ui) =
        (ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let busy = key.avatar_pending;
    // The card's one filled button is Save name; the picture's buttons are outlined.
    let mut buttons = Row::new().gap(space::s()).align(Align::Center).child(
        crate::views::common::button(ui.t("identity.upload"))
            .appearance(ButtonAppearance::Outline)
            .on_click(move || {
                pick_ui.dispatch(Command::PickAvatar {
                    title: pick_ui.t("identity.pick_title"),
                    filter: pick_ui.t("identity.pick_filter"),
                });
            })
            .reactive_attr(Attribute::Disabled, move || busy),
    );
    if key.has_avatar {
        buttons = buttons.child(
            crate::views::common::button(ui.t("identity.remove"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || remove_ui.dispatch(Command::RemoveAvatar))
                .reactive_attr(Attribute::Disabled, move || busy),
        );
    }
    // Saving stands beside the buttons, as Saving your name stands beside Save name.
    if key.avatar_pending {
        buttons =
            buttons
                .child(Column::new().width(space::xs()))
                .child(super::common::loading_line(
                    t,
                    ui.t("identity.saving_picture"),
                ));
    }
    let picture = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(buttons);
    // The picture's refusal stands under the picture, at the card's edge where the name's
    // refusal under its field starts: beside the picture, past the buttons' edge, the two
    // errors of one card started at two places.
    let picture_error = key
        .avatar_error
        .as_ref()
        .filter(|_| !key.avatar_pending)
        .map(|error| error_line(t, &ui.why(error)));
    let name_busy = key.name_pending;
    let name_invalid = key.name_error.is_some();
    // A refusal that saving again cannot change (the server has profile changes off) turns
    // Save name off: a second click could only fail the same way.
    let refused = key
        .name_error
        .as_ref()
        .is_some_and(crate::i18n::final_refusal);
    // Save name waits for a name other than the saved one.
    let changed = ui.inner.sig.profile_changed;
    let saved = key.name.clone();
    if changed.peek(|was| *was != (start != saved)) {
        changed.set(start != saved);
    }
    let saving = if name_busy {
        ui.t("identity.saving_name")
    } else {
        String::new()
    };
    let form = Form::new()
        .label(ui.t("identity.name"))
        .gap(space::s())
        .align(Align::Stretch)
        .on_submit(move || submit_ui.submit_display_name())
        // After a refusal that saving again cannot change, the field is off as Save name is:
        // a field that still took typing said the user could try again.
        .child(
            Row::new().child(crate::views::common::captioned(
                ui.t("identity.name"),
                crate::views::common::with_label(
                    schnellui::widgets::TextInput::new(start.clone())
                        .width(crate::theme::settings_field())
                        .text_size(text::body())
                        .height(size::field())
                        .on_input(move |v| {
                            input_ui.inner.forms.borrow_mut().profile_name = Some(v.to_owned());
                            input_ui.inner.sig.profile_name_local.set(None);
                            let differs = v.trim() != saved.trim();
                            if changed.peek(|was| *was != differs) {
                                changed.set(differs);
                            }
                        })
                        // The field stays editable, in its normal fill, and wears the red edge
                        // of a refused value: only Save name is off.
                        .invalid(name_invalid),
                    ui.t("identity.name"),
                ),
            )),
        )
        // The refusal stands under the field it is about, as the picture's under its buttons.
        .child(super::create::collapsing(name_errors, move || {
            local.get().is_none() && !remote_shown
        }));
    // Save name is off after such a refusal, so the card says why and who can change it: a
    // greyed button under a red line left the user with nothing to do.
    // It stands in from the error's mark, under the error's words, so the refusal and what
    // to do about it read as one block, as the picture's error reads as one.
    let form = if refused {
        form.child(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                left: size::glyph_small() + space::xs(),
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(super::common::muted_wrapped(
                t,
                ui.t("identity.refused_next"),
            )),
        )
    } else {
        form
    };
    let form = form.child(
        Row::new()
            .gap(space::m())
            .align(Align::Center)
            .child(
                crate::views::common::button(ui.t("identity.save"))
                    .submit()
                    .reactive_attr(Attribute::Disabled, move || {
                        name_busy || refused || !changed.get()
                    }),
            )
            .child(if name_busy {
                super::common::loading_line(t, saving)
            } else {
                boxed(Column::new())
            }),
    );
    let body = Column::new().gap(space::m()).align(Align::Stretch).child(
        // The buttons stand on the picture's middle.
        Row::new()
            .gap(space::m())
            .align(Align::Start)
            .child(face)
            .child(
                // It takes the rest of the line and wraps a long refusal in it, clear of
                // the picture: shrunk from its own width, it slid over the row's gap.
                Flex::new()
                    .grow(crate::theme::GROW)
                    .shrink(crate::theme::SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(
                        schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                            top: crate::theme::beside_avatar_drop(),
                            ..schnellui::layout::EdgeInsets::default()
                        })
                        .child(picture),
                    ),
            ),
    );
    let body = match picture_error {
        Some(error) => body.child(error),
        None => body,
    };
    let body = body.child(form);
    settings_card(t, ui.t("identity.title"), ui.t("identity.about"), body)
}
