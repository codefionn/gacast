//! The Storage card of the App lock tab: the app-wide storage passphrase. It shows only when
//! the app keeps account keys itself, which is when no secret store is in use.

use schnellui::widgets::{Align, AnyView, Attribute, Form, Row, Text, View as _};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, error_dynamic, error_line, muted_wrapped, nothing, settings_card};
use crate::theme::{size, space, text};
use crate::ui::{StorageKey, Ui};

/// Names the tests click and type into.
pub mod names {
    pub const CARD: &str = "Storage passphrase";
    pub const CURRENT: &str = "Current storage passphrase";
    pub const NEW: &str = "New storage passphrase";
    pub const CONFIRM: &str = "Confirm new storage passphrase";
    pub const SET: &str = "Set storage passphrase";
    pub const CHANGE: &str = "Change storage passphrase";
    pub const REMOVE: &str = "Remove storage passphrase";
}

/// Tells the Storage card's button whether every passphrase field it shows has text.
fn mark_storage_ready(ui: &Ui, has: bool) {
    let ready = {
        let forms = ui.inner.forms.borrow();
        (!has || !forms.storage_current.is_empty())
            && !forms.storage_new.is_empty()
            && !forms.storage_confirm.is_empty()
    };
    let signal = ui.inner.sig.storage_ready;
    if signal.get() != ready {
        signal.set(ready);
    }
}

/// The passphrase's state: its mark in `color` and the words in body text.
pub(super) fn status(glyph: MdIcon, words: String, color: schnellui::scene::Color) -> AnyView {
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(glyph.size(size::glyph_small()).color(color))
            .child(Text::new(words).size(text::body())),
    )
}

/// The heading of a part of a passphrase card, under a rule: a size over the bold captions
/// of the fields, so "Remove the passphrase" does not read as the label of one more field,
/// and a size under the card's title: in the lead size the two headings read as one level.
pub(super) fn part_title(content: String) -> AnyView {
    boxed(Text::new(content).size(text::body()).bold())
}

/// The way to drop the passphrase, apart from Change under a rule: it takes the protection
/// away, so it says what that costs before the button. The first click asks again under the
/// button; the second removes it. It uses the current passphrase typed above, so it stays
/// greyed while that field is empty, as Change does: a click then could only end in a refusal.
fn remove_part(
    ui: &Ui,
    t: &schnellui::widgets::Theme,
    body: Form,
    remove_ui: Ui,
    by_remove: schnellui::signal::Signal<bool>,
    has_current: schnellui::signal::Signal<bool>,
) -> Form {
    let (local, said_ui) = (ui.inner.sig.storage_local, ui.clone());
    body.child(super::common::part_rule())
        .child(part_title(ui.t("storage.remove_title")))
        .child(muted_wrapped(t, ui.t("storage.remove_about")))
        // The red outline of `danger`, around a button whose greying follows the field.
        .child(
            Row::new().child(schnellui::widgets::ThemeProvider::new(
                crate::theme::danger_outline(t),
                crate::views::common::button(ui.t("storage.remove"))
                    .appearance(schnellui::widgets::ButtonAppearance::Outline)
                    .on_click(move || {
                        if has_current.get() {
                            by_remove.set(true);
                            remove_ui.remove_storage_passphrase();
                        }
                    })
                    .reactive_attr(Attribute::Disabled, move || !has_current.get()),
            )),
        )
        .child(super::create::collapsing(
            error_dynamic(t, move || {
                if by_remove.get() {
                    said_ui.said(local.get().as_ref())
                } else {
                    String::new()
                }
            }),
            move || local.get().is_none() || !by_remove.get(),
        ))
}

pub(super) fn card(ui: &Ui, t: &schnellui::widgets::Theme, key: &StorageKey) -> AnyView {
    if !key.used {
        return nothing();
    }
    // The fields start empty, so the stored text must too.
    {
        let mut forms = ui.inner.forms.borrow_mut();
        zeroize::Zeroize::zeroize(&mut forms.storage_current);
        zeroize::Zeroize::zeroize(&mut forms.storage_new);
        zeroize::Zeroize::zeroize(&mut forms.storage_confirm);
    }
    ui.inner.storage_confirm_remove.set(false);
    let has = key.has_passphrase;
    let reveal = crate::views::common::show_toggle(ui, "storage", ui.t("keys.show"));
    // The button has nothing to send until every field has text. Enter in a field still asks
    // the form, which says what is missing.
    let ready = ui.inner.sig.storage_ready;
    mark_storage_ready(ui, has);
    let (current_ui, new_ui, confirm_ui, remove_ui) =
        (ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let local = ui.inner.sig.storage_local;
    let said_ui = ui.clone();
    // Which button spoke last. Remove's question and refusals stand under Remove, in its own
    // part of the card, and the form's under Change.
    let by_remove = schnellui::signal::create_signal(false);
    // Whether the current passphrase field has text: Remove needs only that one.
    let has_current = schnellui::signal::create_signal(false);
    // A form, so Enter in a field sets or changes the passphrase as the button does.
    let enter_ui = ui.clone();
    let mut body = Form::new()
        .label(ui.t("storage.card"))
        .gap(space::s())
        .align(Align::Stretch)
        .on_submit(move || {
            by_remove.set(false);
            enter_ui.submit_storage_passphrase();
        })
        // The state is a status line with its mark, not a bold line that reads as the label
        // of a field under it. With no passphrase the warning's box says it, titled with the
        // state, across the card like the text above it. Red, not the amber of advice: anyone
        // who can read the computer's files can read the messages.
        .child(if has {
            // The state and what it means share a line where the card is wide enough, so the
            // card stays short enough to show whole in a 700 pixel window.
            boxed(
                Row::new()
                    .gap(space::s())
                    .align(Align::Start)
                    .child(status(
                        MdIcon::outlined("lock", outlined::ICON_LOCK),
                        ui.t("storage.protected"),
                        t.positive,
                    ))
                    .child(
                        schnellui::widgets::Flex::new()
                            .grow(crate::theme::GROW)
                            .shrink(crate::theme::SHRINK)
                            .basis(space::none())
                            .min_width(space::none())
                            .child(muted_wrapped(t, ui.t("storage.protected_about"))),
                    ),
            )
        } else {
            crate::views::trust::alert_warning(
                t,
                ui.t("storage.unprotected"),
                ui.t("storage.unprotected_about"),
            )
        });
    if has {
        body = body.child(Row::new().child(crate::views::common::captioned(
            ui.t("storage.current"),
            ui.secret_field(
                "storage/current",
                "storage",
                ui.t("storage.current"),
                move |shown| {
                    let current_ui = current_ui.clone();
                    let hint = current_ui.t("storage.current_hint");
                    let value = current_ui.inner.forms.borrow().storage_current.clone();
                    crate::views::common::secret_input!(shown, value, |input| input
                        // Change and Remove both ask for it: the empty field says so, so it
                        // does not read as the first field of Change alone. In the field, not
                        // on a line under it: the card fits the window's height whole.
                        .hint(hint.clone())
                        .text_size(text::body())
                        .height(size::field())
                        .width(crate::theme::settings_field())
                        .on_input(move |v| {
                            // A changed field takes back the first click of Remove, and the
                            // line that asked to confirm it.
                            if current_ui.inner.storage_confirm_remove.replace(false) {
                                current_ui.inner.sig.storage_local.set(None);
                            }
                            current_ui.inner.forms.borrow_mut().storage_current = v.to_owned();
                            if has_current.get() == v.is_empty() {
                                has_current.set(!v.is_empty());
                            }
                            mark_storage_ready(&current_ui, has);
                        }))
                },
            ),
        )));
        // The current passphrase stands over both parts that use it, Change and Remove, each
        // under its own heading: under one heading with the new fields it read as Change's
        // alone, and Remove's "enter it above" pointed into another form.
        // No rule over it: the heading parts it from the field, and a rule is kept for
        // Remove, the part that takes the protection away.
        body = body.child(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                top: space::s(),
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(part_title(ui.t("storage.change_title"))),
        );
    }
    body = body
        .child(Row::new().child(crate::views::common::captioned(
            ui.t("storage.new"),
            ui.secret_field(
                "storage/new",
                "storage",
                ui.t("storage.new"),
                move |shown| {
                    let new_ui = new_ui.clone();
                    let value = new_ui.inner.forms.borrow().storage_new.clone();
                    crate::views::common::secret_input!(shown, value, |input| input
                        .text_size(text::body())
                        .height(size::field())
                        .width(crate::theme::settings_field())
                        .on_input(move |v| {
                            new_ui.inner.forms.borrow_mut().storage_new = v.to_owned();
                            mark_storage_ready(&new_ui, has);
                        }))
                },
            ),
        )))
        .child(Row::new().child(crate::views::common::captioned(
            ui.t("storage.confirm"),
            ui.secret_field(
                "storage/confirm",
                "storage",
                ui.t("storage.confirm"),
                move |shown| {
                    let confirm_ui = confirm_ui.clone();
                    let value = confirm_ui.inner.forms.borrow().storage_confirm.clone();
                    crate::views::common::secret_input!(shown, value, |input| input
                        .text_size(text::body())
                        .height(size::field())
                        .width(crate::theme::settings_field())
                        .on_input(move |v| {
                            confirm_ui.inner.forms.borrow_mut().storage_confirm = v.to_owned();
                            mark_storage_ready(&confirm_ui, has);
                        }))
                },
            ),
        )));
    // The show box stands under the fields it shows.
    body = body.child(reveal);
    if let Some(why) = &key.error {
        body = body.child(error_line(t, &ui.why(why)));
    }
    // No refusal, no line: an empty one reads as a hole between the fields and the button.
    body = body.child(super::create::collapsing(
        error_dynamic(t, move || {
            if by_remove.get() {
                String::new()
            } else {
                said_ui.said(local.get().as_ref())
            }
        }),
        move || local.get().is_none() || by_remove.get(),
    ));
    // Filled: the button that commits a form is, on every page. Set and Change once had two
    // weights and read as two kinds of action.
    let submit =
        crate::views::common::button(ui.t(if has { "storage.change" } else { "storage.set" }))
            .submit()
            .reactive_attr(Attribute::Disabled, move || !ready.get());
    body = body.child(Row::new().child(submit));
    // A greyed button alone does not say why it waits: the line under it names what is
    // missing until every field has text. It goes under the buttons, so they do not move
    // when it goes.
    let missing = ui.t(if has {
        "storage.missing_change"
    } else {
        "storage.missing_set"
    });
    body = body.child(super::create::collapsing(
        crate::views::common::muted_dynamic_wrapped(
            t,
            schnellui::widgets::TextAlign::Start,
            move || {
                if ready.get() {
                    String::new()
                } else {
                    missing.clone()
                }
            },
        ),
        move || ready.get(),
    ));
    if has {
        body = remove_part(ui, t, body, remove_ui, by_remove, has_current);
    }
    boxed(settings_card(
        t,
        ui.t("storage.card"),
        ui.t("storage.card_about"),
        body,
    ))
}
