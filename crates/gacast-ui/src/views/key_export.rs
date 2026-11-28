//! Room keys in Settings > Security: the card with Export and Import, and their dialog. Export
//! asks for a passphrase twice, with a strength hint, and a file from the save dialog. Import
//! asks for a file from the open dialog and its passphrase. The adapter does the work in the
//! background; the dialog shows that it runs, the result and why it failed.

use gacast_core::{Command, KeyDirection, KeyStep, KeyTransfer, Message, Strength};
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Checkbox, Column, Form, PasswordInput, Row,
    Spacer, TextInput, Theme, View as _,
};
use zeroize::Zeroizing;

use super::common::{
    body_wrapped, boxed, button, error_dynamic, error_line, label_line, muted_wrapped,
    named_caption, nothing, settings_card,
};
use crate::theme::{dialog_body, size, space, text};
use crate::ui::Ui;

/// Names the tests click and type into.
pub mod names {
    pub const CARD: &str = "Room keys";
    pub const EXPORT: &str = "Export room keys";
    pub const IMPORT: &str = "Import room keys";
    pub const EXPORT_TITLE: &str = "Export room keys";
    pub const IMPORT_TITLE: &str = "Import room keys";
    pub const CHOOSE: &str = "Choose file…";
    /// The same button in the export, which picks where the file goes.
    pub const CHOOSE_SAVE: &str = "Choose where to save…";
    pub const PASSPHRASE: &str = "Passphrase";
    pub const CONFIRM: &str = "Confirm passphrase";
    pub const SUBMIT_EXPORT: &str = "Export";
    pub const SUBMIT_IMPORT: &str = "Import";
    pub const CLOSE: &str = "Cancel";
    /// The same button while the keys go: closing leaves the export or import running.
    pub const CLOSE_RUNNING: &str = "Close";
    pub const DONE: &str = "Done";
    pub const EXPORTING: &str = "Exporting room keys…";
    pub const IMPORTING: &str = "Importing room keys…";
    pub const WRONG_PASSPHRASE: &str =
        "Incorrect passphrase. Enter the passphrase used when exporting this file.";
    pub const BAD_FILE: &str = "This file is not a room key export. Choose a file saved with Export room keys, in gacast or another Matrix app.";

    pub fn imported(imported: u64, total: u64) -> String {
        format!("Imported {imported} new room keys (out of {total} in the file).")
    }

    pub fn exported(path: &str) -> String {
        format!("Room keys saved to {path}")
    }
}

/// What the user typed into the dialog. Kept in the UI until the dialog closes, and zeroized
/// then.
#[derive(Debug, Default)]
pub(crate) struct KeyForm {
    pub passphrase: Zeroizing<String>,
    pub confirm: Zeroizing<String>,
    /// The passphrase fields show their text, so the user can check what they typed before
    /// a key file goes out under it.
    pub shown: bool,
}

/// Which field of the dialog the user typed into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyField {
    Passphrase,
    Confirm,
}

/// The room key dialog that shows: core's state of it and why the last run failed. The form
/// text and the strength hint are not part of it, so typing does not rebuild the dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyDialogKey {
    pub direction: KeyDirection,
    pub transfer: KeyTransfer,
    pub error: Option<Message>,
    /// Show passphrase is ticked: the fields are built again as plain text fields.
    pub shown: bool,
}

impl Ui {
    /// Opens the room key dialog for `direction`, with empty fields.
    pub fn open_key_dialog(&self, direction: KeyDirection) {
        self.clear_key_form();
        self.dispatch(Command::OpenKeyDialog(direction));
    }

    /// Closes the room key dialog. A running transfer goes on.
    pub fn close_key_dialog(&self) {
        self.clear_key_form();
        self.dispatch(Command::CloseKeyDialog);
    }

    fn clear_key_form(&self) {
        *self.inner.key_form.borrow_mut() = KeyForm::default();
        self.inner.sig.dialog_local.set(None);
        self.inner.sig.key_strength.set(Strength::Empty);
        self.inner.sig.key_filled.set(false);
    }

    /// Keeps what the user typed into `field`. A refusal of the last try goes away.
    pub fn set_key_field(&self, field: KeyField, typed: &str) {
        let differ;
        {
            let mut form = self.inner.key_form.borrow_mut();
            let slot = match field {
                KeyField::Passphrase => &mut form.passphrase,
                KeyField::Confirm => &mut form.confirm,
            };
            zeroize::Zeroize::zeroize(&mut **slot);
            slot.push_str(typed);
            let export = self.with_state(|s| s.keys.dialog) == Some(KeyDirection::Export);
            // Export waits for the two passphrases to match: a button that only answers
            // "they do not match" is one click too many.
            let filled =
                !form.passphrase.is_empty() && (!export || *form.confirm == *form.passphrase);
            if self.inner.sig.key_filled.peek(|was| *was != filled) {
                self.inner.sig.key_filled.set(filled);
            }
            // Said while typing, once the second one can no longer become the first: the
            // button is off, so the line says why.
            differ = export
                && !form.confirm.is_empty()
                && !form.passphrase.starts_with(form.confirm.as_str());
        }
        if field == KeyField::Passphrase {
            self.inner
                .sig
                .key_strength
                .set(gacast_core::passphrase_strength(
                    typed,
                    size::MIN_PASSPHRASE,
                ));
        }
        let local = self.inner.sig.dialog_local;
        let said = differ.then(|| Message::new("passphrase.differ"));
        if local.peek(|now| *now != said) {
            local.set(said);
        }
    }

    /// Shows or hides the text of the passphrase fields.
    pub fn show_key_passphrase(&self, shown: bool) {
        self.inner.key_form.borrow_mut().shown = shown;
    }

    /// Opens the save dialog (export) or the open dialog (import) for the key file.
    pub fn pick_key_file(&self) {
        let Some(direction) = self.with_state(|s| s.keys.dialog) else {
            return;
        };
        self.dispatch(Command::PickKeyFile {
            direction,
            title: self.t(match direction {
                KeyDirection::Export => "keys.export_title",
                KeyDirection::Import => "keys.import_title",
            }),
            filter: self.t("keys.filter"),
            name: "gacast-room-keys.txt".to_owned(),
        });
    }

    /// Checks the dialog and starts the export or import. A refusal shows in the dialog and
    /// nothing goes.
    pub fn submit_key_dialog(&self) {
        let Some((direction, path, running)) = self.with_state(|s| {
            s.keys
                .dialog
                .map(|d| (d, s.keys.path.clone(), s.keys.running()))
        }) else {
            return;
        };
        if running {
            return;
        }
        let (one, two) = {
            let form = self.inner.key_form.borrow();
            (form.passphrase.clone(), form.confirm.clone())
        };
        let local = self.inner.sig.dialog_local;
        let export = direction == KeyDirection::Export;
        let refusal = if path.is_none() {
            Some(Message::new("keys.need_file"))
        } else if one.is_empty() {
            Some(Message::new("passphrase.need"))
        } else if export && one.chars().count() < size::MIN_PASSPHRASE {
            Some(Message::new("passphrase.short").with("min", size::MIN_PASSPHRASE))
        } else if export && one != two {
            Some(Message::new("passphrase.differ"))
        } else {
            None
        };
        if let Some(why) = refusal {
            local.set(Some(why));
            return;
        }
        let path = path.unwrap_or_default();
        local.set(None);
        // The fields keep their dots while the keys go, so the form does not look reset
        // under the running line. Closing the dialog zeroizes them.
        self.dispatch(if export {
            Command::ExportRoomKeys {
                path,
                passphrase: one,
            }
        } else {
            Command::ImportRoomKeys {
                path,
                passphrase: one,
            }
        });
    }

    /// The room key dialog that shows.
    pub(crate) fn key_dialog_key(&self) -> Option<KeyDialogKey> {
        let shown = self.inner.key_form.borrow().shown;
        self.with_state(|s| {
            let direction = s.keys.dialog?;
            Some(KeyDialogKey {
                direction,
                transfer: s.keys.clone(),
                error: s.errors.get(&direction.op()).cloned(),
                shown,
            })
        })
    }
}

/// The Room keys card of the Security tab. Nothing without an account.
pub(super) fn card(ui: &Ui, t: &Theme) -> AnyView {
    if ui.with_state(|s| s.active_account.is_none()) {
        return nothing();
    }
    let (export_ui, import_ui) = (ui.clone(), ui.clone());
    let buttons = Row::new()
        .gap(space::s())
        .child(
            button(ui.t("keys.export"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || export_ui.open_key_dialog(KeyDirection::Export)),
        )
        .child(
            button(ui.t("keys.import"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || import_ui.open_key_dialog(KeyDirection::Import)),
        );
    settings_card(t, ui.t("keys.card"), ui.t("keys.card_about"), buttons)
}

/// A passphrase field under the caption that names it. Enter submits, as the button does.
fn field(ui: &Ui, field: KeyField, name: String, running: bool, shown: bool) -> AnyView {
    let input_ui = ui.clone();
    let local = ui.inner.sig.dialog_local;
    // A file that did not open with the passphrase marks the passphrase field too.
    let refused = field == KeyField::Passphrase
        && ui.with_state(|s| {
            s.errors
                .get(&gacast_core::PendingOp::ImportRoomKeys)
                .is_some_and(|m| m.id() == "keys.wrong_passphrase")
        });
    let typed = {
        let form = ui.inner.key_form.borrow();
        match field {
            KeyField::Passphrase => form.passphrase.to_string(),
            KeyField::Confirm => form.confirm.to_string(),
        }
    };
    let invalid = move || {
        refused
            || local.get().is_some_and(|m| match field {
                KeyField::Passphrase => {
                    matches!(m.id(), "passphrase.need" | "passphrase.short")
                }
                KeyField::Confirm => m.id() == "passphrase.differ",
            })
    };
    // Shown, the same field as plain text: what was typed stays, the dots go.
    let input: AnyView = if shown {
        boxed(
            TextInput::new(typed)
                .text_size(text::body())
                .height(size::field())
                .width(dialog_body())
                .on_input(move |v| input_ui.set_key_field(field, v))
                .reactive_attr(Attribute::Disabled, move || running)
                .reactive_attr(Attribute::Invalid, invalid),
        )
    } else {
        boxed(
            PasswordInput::new(typed)
                .text_size(text::body())
                .height(size::field())
                .width(dialog_body())
                .on_input(move |v| input_ui.set_key_field(field, v))
                .reactive_attr(Attribute::Disabled, move || running)
                // The field a refusal is about wears the error outline.
                .reactive_attr(Attribute::Invalid, invalid),
        )
    };
    named_caption(name, input)
}

/// Show passphrase: a box under the passphrase fields that shows what they hold, so a typo
/// is caught before the file is written or read with it.
fn show_box(ui: &Ui, shown: bool) -> AnyView {
    let (toggle_ui, label) = (ui.clone(), ui.t("keys.show"));
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(
                Checkbox::new(shown)
                    .name(label.clone())
                    .on_toggle(move |on| toggle_ui.show_key_passphrase(on)),
            )
            .child(schnellui::widgets::Text::new(label).size(text::body())),
    )
}

/// What the finished dialog did, in bold beside the check mark: it is the dialog's answer, and
/// in body weight under the file's path it read as one more line of help.
fn done_line(t: &Theme, words: String) -> AnyView {
    let (mark, ink) = (t.positive, t.text);
    boxed(
        Row::new()
            .gap(space::xs())
            .align(Align::Start)
            .min_height(size::status_line())
            .child(
                schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                    top: size::error_mark_drop(),
                    ..schnellui::layout::EdgeInsets::default()
                })
                .child(
                    schnellui_icons_md::MdIcon::outlined(
                        "check_circle",
                        schnellui_icons_md::outlined::ICON_CHECK_CIRCLE,
                    )
                    .size(size::glyph_small())
                    .color(mark),
                ),
            )
            .child(
                schnellui::widgets::Flex::new()
                    .shrink(crate::theme::SHRINK)
                    .min_width(space::none())
                    .child(
                        schnellui::widgets::Text::new(words)
                            .size(text::body())
                            .bold()
                            .wrap(schnellui::widgets::WrapMode::Word)
                            .role(schnellui::a11y::Role::Status)
                            .reactive_attr(Attribute::Color, move || ink),
                    ),
            ),
    )
}

/// The line under a passphrase field that says what is asked of it and how strong it is so far.
/// A strong passphrase says so in the positive colour, as a set lock passphrase does; the other
/// hints stay muted help. Shared by the export dialog and the storage passphrase prompt.
pub(super) fn strength_line(ui: &Ui, t: &schnellui::widgets::Theme) -> AnyView {
    let (strength, hint_ui) = (ui.inner.sig.key_strength, ui.clone());
    let (muted, good) = (t.text_muted, t.positive);
    boxed(
        schnellui::widgets::Text::dynamic(move || strength_words(&hint_ui, strength.get()))
            .size(crate::theme::text::body())
            .role(schnellui::a11y::Role::Status)
            .reactive_attr(Attribute::Color, move || {
                if strength.get() == Strength::Strong {
                    good
                } else {
                    muted
                }
            }),
    )
}

/// The words of a strength hint.
fn strength_words(ui: &Ui, strength: Strength) -> String {
    match strength {
        Strength::Empty => ui.f(
            "keys.strength_empty",
            &[("min", &size::MIN_PASSPHRASE.to_string())],
        ),
        Strength::TooShort => ui.f(
            "keys.strength_short",
            &[("min", &size::MIN_PASSPHRASE.to_string())],
        ),
        Strength::Weak => ui.t("keys.strength_weak"),
        Strength::Fair => ui.t("keys.strength_fair"),
        Strength::Strong => ui.t("keys.strength_strong"),
    }
}

/// The export or import dialog.
pub(super) fn dialog(ui: &Ui, t: &Theme, key: &KeyDialogKey) -> AnyView {
    let export = key.direction == KeyDirection::Export;
    let running = key.transfer.running();
    let title = ui.t(if export {
        "keys.export_title"
    } else {
        "keys.import_title"
    });
    let (close_ui, dismiss_ui, choose_ui, submit_ui, enter_ui) =
        (ui.clone(), ui.clone(), ui.clone(), ui.clone(), ui.clone());
    // A form, so Enter in a field submits as the button does.
    let mut body = Form::new()
        .label(title.clone())
        .gap(space::m())
        .align(Align::Stretch)
        .width(dialog_body())
        .on_submit(move || enter_ui.submit_key_dialog());
    // Once the keys are out or in, the dialog says so and offers Done alone: the form has
    // done its job, and a second Export or Import would only ask the passphrase again.
    let finished = match &key.transfer.step {
        KeyStep::Exported { path } => {
            Some(ui.f("keys.exported", &[("path", &path.display().to_string())]))
        }
        KeyStep::Imported { imported, total } => Some(ui.f(
            "keys.imported",
            &[
                ("imported", &imported.to_string()),
                ("total", &total.to_string()),
            ],
        )),
        _ => None,
    };
    // The instructions go once the keys are out or in: "Choose a file and enter its
    // passphrase" over a finished import asked for a step that was done.
    if let Some(words) = finished {
        // An import names the file it read; an export's line already names the file.
        let body = match (&key.transfer.step, &key.transfer.path) {
            // The caption sits on its path, as in the form.
            (KeyStep::Imported { .. }, Some(path)) => body.child(
                Column::new()
                    .gap(space::xs())
                    .align(Align::Start)
                    .child(label_line(ui.t("keys.file")))
                    .child(muted_wrapped(t, path.display().to_string())),
            ),
            _ => body,
        };
        let body = body.child(done_line(t, words));
        // The keys left out get a reason: the file counts every key in it.
        let body = match &key.transfer.step {
            KeyStep::Imported { imported, total } if imported < total => body.child(muted_wrapped(
                t,
                ui.f(
                    "keys.imported_skipped",
                    &[("skipped", &(total - imported).to_string())],
                ),
            )),
            _ => body,
        };
        let body = body.child(
            Row::new()
                .gap(space::s())
                .width(dialog_body())
                .child(Spacer::new())
                .child(button(ui.t("keys.done")).on_click(move || close_ui.close_key_dialog())),
        );
        return super::common::dialog_frame(ui, t, title, body, move || {
            dismiss_ui.close_key_dialog()
        });
    }
    body = body.child(body_wrapped(ui.t(if export {
        "keys.export_about"
    } else {
        "keys.import_about"
    })));
    let file = key.transfer.path.as_ref().map_or_else(
        || ui.t("keys.no_file"),
        |p| {
            // A chosen file is said to be the one the keys go to, so a path never reads
            // as a default nobody picked.
            let path = p.display().to_string();
            if export {
                ui.f("keys.saves_to", &[("path", &path)])
            } else {
                path
            }
        },
    );
    // A file that is no key export is a fault of the file: the line stands right under the
    // path it is about, not under the passphrase, and the button that picks another follows.
    let bad_file = key.error.as_ref().filter(|why| why.id() == "keys.bad_file");
    // The file it picked stands right under the button, across the dialog, and breaks
    // anywhere: a path has no spaces to wrap at, and beside the button a long one ran into
    // the dialog's edge.
    let choose = Row::new().child(
        button(ui.t(if export {
            "keys.choose_save"
        } else {
            "keys.choose"
        }))
        .appearance(ButtonAppearance::Outline)
        .disabled(running)
        .on_click(move || choose_ui.pick_key_file()),
    );
    let muted = t.text_muted;
    let mut file_column = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        .child(label_line(ui.t("keys.file")))
        .child(choose)
        .child(
            schnellui::widgets::Text::new(file)
                .size(crate::theme::text::body())
                .wrap(schnellui::widgets::WrapMode::Anywhere)
                .reactive_attr(Attribute::Color, move || muted),
        );
    if let Some(why) = bad_file {
        file_column = file_column.child(error_line(t, &ui.why(why)));
    }
    body = body.child(file_column);
    // The passphrase stays open after a file that is no key export: only the file is wrong,
    // and a greyed field read as one more thing to fix. Import waits for another file.
    body = body.child(field(
        ui,
        KeyField::Passphrase,
        ui.t("keys.passphrase"),
        running,
        key.shown,
    ));
    if export {
        body = body.child(strength_line(ui, t)).child(field(
            ui,
            KeyField::Confirm,
            ui.t("keys.confirm"),
            running,
            key.shown,
        ));
    }
    // No refusal, no line: an empty one reads as a hole between the fields and the buttons.
    // The form's line and the refusal of the last try are one block right under the fields,
    // before Show passphrase: under the box, the red outline of a field and the line that
    // says why stood apart with an unrelated control between them.
    let (local, said_ui) = (ui.inner.sig.dialog_local, ui.clone());
    let mut said = Column::new()
        .gap(space::none())
        .align(Align::Stretch)
        // The line's height is kept while the form is open, so the buttons do not jump when
        // a refusal comes. While the keys go nothing can be refused and the dialog stays as
        // short as it can, so Close stays inside a short or large-layout window.
        .child(if running {
            super::create::collapsing(
                error_dynamic(t, move || said_ui.said(local.get().as_ref())),
                move || local.get().is_none(),
            )
        } else {
            boxed(
                Column::new()
                    .min_height(size::status_line())
                    .align(Align::Stretch)
                    .child(error_dynamic(t, move || said_ui.said(local.get().as_ref()))),
            )
        });
    if let Some(why) = key.error.as_ref().filter(|_| bad_file.is_none()) {
        said = said.child(super::common::error_with_cause(
            t,
            &ui.t(if export {
                "keys.export_failed_title"
            } else {
                "keys.import_failed_title"
            }),
            &ui.why(why),
        ));
    }
    body = body.child(said);
    // While the keys go the fields are fixed: nothing left to check, and the box's line pushed
    // Close out of a short window.
    if !running {
        body = body.child(show_box(ui, key.shown));
    }
    // The primary waits for a file and the passphrase, as every form's does. Enter in a
    // field still says what is missing.
    // A file that is no key export can only fail again: the primary waits for another one.
    let (filled, has_file) = (
        ui.inner.sig.key_filled,
        key.transfer.path.is_some() && bad_file.is_none(),
    );
    // While the keys go, the way out is Close: it shuts the dialog and the export or import
    // still finishes. Cancel there promised to stop it.
    let close = button(ui.t(if running {
        "dialog.close"
    } else {
        "keys.close"
    }))
    .appearance(ButtonAppearance::Outline)
    .on_click(move || close_ui.close_key_dialog());
    let running_words = match &key.transfer.step {
        KeyStep::Running(KeyDirection::Export) => Some("keys.exporting"),
        KeyStep::Running(KeyDirection::Import) => Some("keys.importing"),
        KeyStep::Exported { .. } | KeyStep::Imported { .. } | KeyStep::Idle => None,
    };
    let body = if let Some(words) = running_words {
        // Close stands beside the running line, and the line under it says that closing
        // leaves the keys going, so Close does not read as a Cancel that might lose them.
        // There is nothing to start while they go: a greyed Export beside Close only said so
        // again, and its row pushed Close out of a short window.
        body.child(
            Row::new()
                .gap(space::m())
                .width(dialog_body())
                .align(Align::End)
                .child(
                    schnellui::widgets::Flex::new()
                        .grow(crate::theme::GROW)
                        .shrink(crate::theme::SHRINK)
                        .basis(space::none())
                        .min_width(space::none())
                        .child(
                            Column::new()
                                .gap(space::s())
                                .align(Align::Stretch)
                                .child(super::common::loading_line(t, ui.t(words)))
                                .child(muted_wrapped(t, ui.t("keys.close_running"))),
                        ),
                )
                .child(close),
        )
    } else {
        body.child(
            Row::new()
                .gap(space::s())
                .width(dialog_body())
                .child(Spacer::new())
                .child(close)
                .child(
                    button(ui.t(if export {
                        "keys.submit_export"
                    } else {
                        "keys.submit_import"
                    }))
                    .on_click(move || submit_ui.submit_key_dialog())
                    .reactive_attr(Attribute::Disabled, move || !has_file || !filled.get()),
                ),
        )
    };
    super::common::dialog_frame(ui, t, title, body, move || dismiss_ui.close_key_dialog())
}
