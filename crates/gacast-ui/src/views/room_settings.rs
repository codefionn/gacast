//! The room settings dialog: name, topic, picture, who may join, who reads the history, the
//! addresses, encryption and the room directory. A control the user's power level does not
//! allow is disabled. Each change goes out on its own and its section shows that it is saving,
//! or why it failed.

use gacast_core::{
    HistoryVisibility, JoinRule, RoomSettings, RoomSettingsPanel, SettingChange, SettingsField,
};
use schnellui::a11y::Role;
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Dropdown, DropdownOption, Flex, Pad,
    Radio, Row, Scroll, Stack, Switch, Text, TextInput, Theme, View as _, WrapMode,
};

use super::common::{
    boxed, button, cancel_button, dialog_footer, error_line, label_line, muted, muted_wrapped,
    warning_wrapped, with_label, with_role,
};
use crate::theme::{GROW, SHRINK, dialog_body, dialog_form, size, space, text};
use crate::ui::{AnyViewRef, DropdownRef, RoomSettingsKey, Ui};

/// Names the tests look for.
pub mod names {
    pub const OPEN: &str = "Room settings";
    pub const TITLE: &str = "Room settings";
    pub const NAME: &str = "Room name";
    pub const SAVE_NAME: &str = "Save name";
    pub const TOPIC: &str = "Topic";
    pub const SAVE_TOPIC: &str = "Save topic";
    pub const UPLOAD_AVATAR: &str = "Upload picture";
    pub const REMOVE_AVATAR: &str = "Remove picture";
    pub const JOIN_RULE: &str = "Who can join";
    pub const INVITE: &str = "Private";
    pub const SPACE_MEMBERS: &str = "Space members";
    pub const KNOCK: &str = "Ask to join";
    pub const PUBLIC: &str = "Public";
    pub const SPACE: &str = "Space whose members can join";
    pub const HISTORY: &str = "Who can read the history";
    pub const SHARED: &str = "Members (full history)";
    pub const INVITED: &str = "Members (since invited)";
    pub const JOINED: &str = "Members (since joined)";
    pub const WORLD: &str = "Anyone (including non-members)";
    pub const NEW_ALIAS: &str = "New address";
    pub const ADD_ALIAS: &str = "Add";
    pub const ENCRYPT: &str = "Turn on encryption";
    pub const ENCRYPTED: &str = "Encryption is on. It cannot be turned off.";
    pub const ENCRYPT_TITLE: &str = "Turn on encryption?";
    pub const ENCRYPT_CONFIRM: &str = "Turn on";
    pub const PUBLISH: &str = "Publish to the room directory";
    pub const SAVING: &str = "Saving";
    pub const NO_RIGHTS: &str = "Only moderators and admins can change this room's settings.";
    pub const DONE: &str = "Done";
    /// The entry of a space's menu, and the title of the dialog it opens.
    pub const SPACE_OPEN: &str = "Space settings";
    pub const SPACE_NAME: &str = "Space name";

    /// The button that makes `alias` the main address.
    pub fn make_main(alias: &str) -> String {
        format!("Make {alias} the main address")
    }

    /// The button that removes `alias`.
    pub fn remove(alias: &str) -> String {
        format!("Remove {alias}")
    }
}

/// The words of the dialog, which differ where it is about a space.
fn words(ui: &Ui, panel: &RoomSettingsPanel, room: &'static str, space: &'static str) -> String {
    ui.t(if panel.space { space } else { room })
}

pub(super) fn dialog(ui: &Ui, t: &Theme, key: &RoomSettingsKey) -> AnyView {
    let (close_ui, dismiss_ui) = (ui.clone(), ui.clone());
    let panel = &key.panel;
    let title = words(
        ui,
        panel,
        "room_settings.title",
        "room_settings.title_space",
    );
    let mut form = Column::new()
        .gap(space::l())
        .width(dialog_form())
        .align(Align::Stretch);
    match &panel.settings {
        // The loading line stands in the middle of the dialog at its full height, so the
        // dialog does not jump from a strip to a page when the settings come.
        None => {
            form = form.child(
                Column::new()
                    .height(crate::theme::loading_body(crate::theme::dialog_window(
                        ui.inner.window.get().1,
                    )))
                    .align(Align::Center)
                    .justify(schnellui::widgets::Justify::Center)
                    .child(super::common::loading_line(
                        t,
                        ui.t("room_settings.loading"),
                    )),
            );
        }
        Some(settings) => {
            if settings.power == gacast_core::SettingsPower::default() {
                form = form.child(read_only_note(
                    t,
                    words(
                        ui,
                        panel,
                        "room_settings.no_rights",
                        "room_settings.no_rights_space",
                    ),
                ));
            }
            form = form
                .child(name_section(ui, t, panel, settings))
                .child(topic_section(ui, t, panel, settings))
                .child(avatar_section(ui, t, panel, settings))
                .child(join_section(ui, t, key, settings));
            // A space has no messages: nothing to read back, to encrypt or to be told of.
            if !panel.space {
                form = form.child(history_section(ui, t, panel, settings));
            }
            form = form
                .child(alias_section(ui, t, panel, settings))
                .child(directory_section(ui, t, panel, settings));
            if !panel.space {
                form = form
                    .child(encryption_section(ui, t, panel, settings))
                    // The user's own notifications are not the room's: they come last, behind
                    // a rule, apart from what changes the room for everybody.
                    .child(schnellui::widgets::Divider::new())
                    .child(notify_section(ui, key));
            }
        }
    }
    let loading = panel.settings.is_none();
    let height =
        crate::theme::room_form_height(crate::theme::dialog_window(ui.inner.window.get().1));
    let scroll = super::common::scroll_edges(
        t.surface,
        Scroll::new()
            .label(title.clone())
            .scrollbar(true)
            .fit_width()
            .child(
                Pad::insets(EdgeInsets {
                    top: space::m(),
                    bottom: space::m(),
                    ..EdgeInsets::default()
                })
                .child(form),
            ),
    );
    let body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        // As tall as the form, up to what the window allows.
        .child(super::common::scroll_under_title(
            Column::new()
                .width(dialog_body())
                .align(Align::Stretch)
                .child(Flex::new().max_height(height).child(scroll)),
        ))
        .child(dialog_footer(
            dialog_body(),
            // A name or topic typed and not saved yet: Done saves it, so the line says so
            // beside Done. Escape drops it.
            (!loading).then(|| {
                let (changed, unsaved) = (
                    ui.inner.sig.room_drafts_changed,
                    ui.t("room_settings.unsaved"),
                );
                super::common::muted_dynamic(t, move || {
                    let (name, topic) = changed.get();
                    if name || topic {
                        unsaved.clone()
                    } else {
                        String::new()
                    }
                })
            }),
            // Before the settings are there, Cancel is the way out; Done once they are.
            vec![if loading {
                boxed(
                    super::common::cancel_button(ui.t("dialog.cancel"))
                        .on_click(move || close_ui.close_room_settings()),
                )
            } else {
                boxed(
                    button(ui.t("room_settings.done"))
                        .on_click(move || close_ui.close_room_settings()),
                )
            }],
        ));
    super::common::dialog_frame(ui, t, title, body, move || {
        dismiss_ui.dismiss_room_settings()
    })
}

/// The warning over the settings before encryption goes on: what changes and that it stays.
pub(super) fn encryption_dialog(ui: &Ui, t: &Theme) -> AnyView {
    let (yes_ui, no_ui, dismiss_ui) = (ui.clone(), ui.clone(), ui.clone());
    let body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        .child(warning_wrapped(t, ui.t("room_settings.encrypt_warning")))
        .child(dialog_footer(
            dialog_body(),
            None,
            vec![
                boxed(
                    cancel_button(ui.t("dialog.cancel"))
                        .on_click(move || no_ui.ask_room_encryption(false)),
                ),
                boxed(
                    button(ui.t("room_settings.encrypt_confirm")).on_click(move || {
                        yes_ui.change_room_setting(SettingChange::EnableEncryption)
                    }),
                ),
            ],
        ));
    super::common::dialog_frame(
        ui,
        t,
        ui.t("room_settings.encrypt_title"),
        body,
        move || dismiss_ui.ask_room_encryption(false),
    )
}

/// A section: its name, its controls, and the saving or error line of its field.
fn section(
    ui: &Ui,
    t: &Theme,
    panel: &RoomSettingsPanel,
    field: SettingsField,
    label: String,
    body: AnyView,
) -> AnyView {
    let mut column = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        .child(label_line(label))
        .child(body);
    if panel.saving.contains(&field) {
        column = column.child(super::common::loading_line(t, ui.t("room_settings.saving")));
    }
    if let Some(error) = panel.errors.get(&field) {
        // The server's "not allowed" names no cause. Here the cause is known: the user's
        // power level in the room is below what the change needs.
        let said = if forbidden(error) {
            words(
                ui,
                panel,
                "room_settings.forbidden",
                "room_settings.forbidden_space",
            )
        } else {
            ui.why(error)
        };
        column = column.child(error_line(t, &said));
        // A refused name or topic stays in its field with its Save, so it can be sent again.
        // Undo puts the room's value back, so the field does not keep words the room does
        // not have.
        let typed = {
            let drafts = ui.inner.room_settings_drafts.borrow();
            match field {
                SettingsField::Name => drafts.name.is_some(),
                SettingsField::Topic => drafts.topic.is_some(),
                _ => false,
            }
        };
        if typed {
            let (undo_ui, name) = (ui.clone(), field == SettingsField::Name);
            column = column.child(super::login::link_row(super::common::link_action(
                button(ui.t("room_settings.undo"))
                    .side_pad(space::none())
                    .on_click(move || undo_ui.undo_room_draft(name)),
            )));
        }
    }
    boxed(column)
}

/// Whether the server refused because the user may not do it: the plain refusal, or the
/// server's M_FORBIDDEN in whatever message carries it.
pub(super) fn forbidden(message: &gacast_core::Message) -> bool {
    matches!(message.id(), "err.forbidden" | "err.code.M_FORBIDDEN")
        || message.args().iter().any(|(_, arg)| match arg {
            gacast_core::Arg::Text(raw) => raw.contains("M_FORBIDDEN"),
            gacast_core::Arg::Message(inner) => forbidden(inner),
            gacast_core::Arg::Count(_) => false,
        })
}

/// The line over a dialog the user may only read: a lock and why nothing can be changed. It
/// stands on the muted ground, so it reads as the state of the whole dialog and not as one
/// more hint under a field.
fn read_only_note(t: &Theme, words: String) -> AnyView {
    let (muted, ink) = (t.text_muted, t.text);
    boxed(
        super::common::inset_panel(t)
            .radius(size::ROW_RADIUS)
            .padding(space::s())
            .child(
                Row::new()
                    .gap(space::s())
                    .align(Align::Start)
                    .child(
                        schnellui_icons_md::MdIcon::outlined(
                            "lock",
                            schnellui_icons_md::outlined::ICON_LOCK,
                        )
                        .size(size::glyph_small())
                        .color(muted),
                    )
                    .child(
                        Flex::new()
                            .grow(GROW)
                            .shrink(SHRINK)
                            .basis(space::none())
                            .min_width(space::none())
                            .child(
                                Text::new(words)
                                    .size(text::body())
                                    .wrap(WrapMode::Word)
                                    .reactive_attr(Attribute::Color, move || ink),
                            ),
                    ),
            ),
    )
}

/// `view` disabled unless `on`.
fn enabled_if(view: impl schnellui::widgets::View, on: bool) -> AnyView {
    boxed(view.reactive_attr(Attribute::Disabled, move || !on))
}

/// A text field that keeps the keyboard when the dialog is built again, with a Save button.
#[allow(clippy::too_many_arguments)] // one control: its key, words, value, state and two actions
fn text_row(
    ui: &Ui,
    kept: &str,
    label: String,
    value: &str,
    save_label: String,
    on: bool,
    allowed: bool,
    changed: impl Fn() -> bool + 'static,
    input: impl FnMut(&str) + 'static,
    save: impl Fn(&Ui) + 'static,
) -> AnyView {
    // Someone who may not change it reads it: plain words, no grey field and no Save that
    // would never wake up.
    if !allowed {
        let shown = if value.is_empty() {
            ui.t("room_settings.unset")
        } else {
            value.to_owned()
        };
        return boxed(with_label(super::common::body_wrapped(shown), label));
    }
    let save_ui = ui.clone();
    // Save shows once the field differs from what is saved: a Save that was always there
    // and mostly off looked broken. Until then the field has the whole line.
    let changed = std::rc::Rc::new(changed);
    let (dirty_field, dirty_gap, dirty_width, dirty_height, dirty_off) = (
        changed.clone(),
        changed.clone(),
        changed.clone(),
        changed.clone(),
        changed.clone(),
    );
    let field = with_label(
        TextInput::new(value)
            .width(crate::theme::dialog_form_field_with_button())
            .text_size(text::body())
            .height(size::field())
            .on_input(input)
            .reactive_attr(Attribute::Disabled, move || !on)
            .reactive_attr(Attribute::Width, move || {
                if on && dirty_field() {
                    crate::theme::dialog_form_field_with_button()
                } else {
                    crate::theme::dialog_form()
                }
            }),
        label,
    );
    boxed(
        Row::new()
            .align(Align::Center)
            .child(AnyViewRef::new(ui.kept_ref(kept), field))
            // Outlined: it sends the field now, and Done sends it too. Filled, it stood beside
            // the filled Done as a second thing that had to be clicked.
            .child(boxed(
                button(save_label)
                    .appearance(ButtonAppearance::Outline)
                    .width(crate::theme::dialog_form_save())
                    // Its bold label fits the width every Save of the form has.
                    .side_pad(space::s())
                    .on_click(move || {
                        if on {
                            save(&save_ui);
                        }
                    })
                    .reactive_attr(Attribute::Disabled, move || !on || !dirty_off())
                    // With no size it paints nothing: a width of nothing alone left a
                    // sliver of its fill at the line's end.
                    .reactive_attr(Attribute::Width, move || {
                        if on && dirty_width() {
                            crate::theme::dialog_form_save()
                        } else {
                            space::none()
                        }
                    })
                    .reactive_attr(Attribute::Height, move || {
                        if on && dirty_height() {
                            size::field()
                        } else {
                            space::none()
                        }
                    }),
            ))
            .reactive_attr(Attribute::Gap, move || {
                if on && dirty_gap() {
                    space::s()
                } else {
                    space::none()
                }
            }),
    )
}

fn name_section(ui: &Ui, t: &Theme, panel: &RoomSettingsPanel, s: &RoomSettings) -> AnyView {
    let on = panel.can_change(SettingsField::Name);
    let value = ui
        .inner
        .room_settings_drafts
        .borrow()
        .name
        .clone()
        .unwrap_or_else(|| s.name.clone());
    let (input_ui, saved, changed) = (ui.clone(), s.name.clone(), ui.inner.sig.room_drafts_changed);
    let row = text_row(
        ui,
        "room-settings/name",
        words(ui, panel, "room_settings.name", "room_settings.name_space"),
        &value,
        ui.t("room_settings.save_name"),
        on,
        panel.allowed(SettingsField::Name),
        move || changed.get().0,
        move |v| {
            input_ui.edit_room_settings(|d| d.name = Some(v.to_owned()));
            input_ui.mark_room_draft(|c| c.0 = v != saved);
        },
        Ui::save_room_name,
    );
    section(
        ui,
        t,
        panel,
        SettingsField::Name,
        words(ui, panel, "room_settings.name", "room_settings.name_space"),
        row,
    )
}

fn topic_section(ui: &Ui, t: &Theme, panel: &RoomSettingsPanel, s: &RoomSettings) -> AnyView {
    let on = panel.can_change(SettingsField::Topic);
    let value = ui
        .inner
        .room_settings_drafts
        .borrow()
        .topic
        .clone()
        .unwrap_or_else(|| s.topic.clone());
    let (input_ui, saved, changed) = (
        ui.clone(),
        s.topic.clone(),
        ui.inner.sig.room_drafts_changed,
    );
    let row = text_row(
        ui,
        "room-settings/topic",
        ui.t("room_settings.topic"),
        &value,
        ui.t("room_settings.save_topic"),
        on,
        panel.allowed(SettingsField::Topic),
        move || changed.get().1,
        move |v| {
            input_ui.edit_room_settings(|d| d.topic = Some(v.to_owned()));
            input_ui.mark_room_draft(|c| c.1 = v != saved);
        },
        Ui::save_room_topic,
    );
    section(
        ui,
        t,
        panel,
        SettingsField::Topic,
        ui.t("room_settings.topic"),
        row,
    )
}

fn avatar_section(ui: &Ui, t: &Theme, panel: &RoomSettingsPanel, s: &RoomSettings) -> AnyView {
    let on = panel.can_change(SettingsField::Avatar);
    let (pick_ui, remove_ui) = (ui.clone(), ui.clone());
    // The picture itself, as the room list shows it, not words that say there is one. Until
    // its pixels are in, the initials on the room's color stand in.
    // A space's picture is the one its rail entry has, which is loaded already.
    let face = s.avatar.as_ref().map(|mxc| {
        let pixels = ui
            .with_state(|st| {
                st.spaces
                    .iter()
                    .find(|space| space.id == panel.room)
                    .and_then(|space| space.avatar.as_ref())
                    .and_then(|picture| picture.thumbnail.clone())
            })
            .or_else(|| ui.avatar_pixels(Some(mxc)));
        super::common::face(
            t,
            pixels.as_ref(),
            panel.room.as_str(),
            &s.name,
            size::message_avatar(),
        )
    });
    let none = words(
        ui,
        panel,
        "room_settings.avatar_none",
        "room_settings.avatar_none_space",
    );
    let row = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .child(enabled_if(
            button(ui.t("room_settings.upload_avatar"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || {
                    if on {
                        pick_ui.pick_room_avatar();
                    }
                }),
            on,
        ))
        .child(enabled_if(
            button(ui.t("room_settings.remove_avatar"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || {
                    if on {
                        remove_ui.change_room_setting(SettingChange::Avatar(None));
                    }
                }),
            on && s.avatar.is_some(),
        ));
    // Only a user who may change the picture gets the buttons, beside the picture.
    let mut body = Row::new().gap(space::m()).align(Align::Center);
    body = match face {
        Some(face) => body.child(face),
        None => body.child(muted(t, none)),
    };
    let body: AnyView = if on {
        if s.avatar.is_some() {
            boxed(body.child(row))
        } else {
            // No picture: the words over the buttons, as a picture would stand beside them.
            boxed(
                Column::new()
                    .gap(space::xs())
                    .align(Align::Start)
                    .child(body)
                    .child(row),
            )
        }
    } else {
        boxed(body)
    };
    section(
        ui,
        t,
        panel,
        SettingsField::Avatar,
        ui.t("room_settings.avatar"),
        body,
    )
}

/// One radio of a list.
struct Pick {
    label: String,
    /// Muted words after the label that say what the choice means, as New room has them.
    hint: Option<String>,
    on: bool,
    pick: Box<dyn Fn() + 'static>,
}

/// A radio list, or the chosen one's words unless `enabled`. The layout is the one of
/// `common::radio_list_keyed`: the marks in one column over the labels, one group.
fn radios(ui: &Ui, group: &str, label: String, enabled: bool, picks: Vec<Pick>) -> AnyView {
    // A user who may not change it reads the choice as words, as the name and topic are:
    // a group of dead radios looked like a form that does not work.
    if !enabled {
        let chosen = picks
            .iter()
            .find(|p| p.on)
            .map_or_else(|| ui.t("room_settings.unset"), |p| p.label.clone());
        return boxed(with_label(
            super::common::body_wrapped(chosen.clone()),
            format!("{label}: {chosen}"),
        ));
    }
    let rows = picks.len();
    let mut marks = Column::new().align(Align::Stretch);
    let mut labels = Column::new().align(Align::Start);
    for p in picks {
        let (pick, on) = (p.pick, p.on);
        let radio = Radio::new(on)
            .name(p.label.clone())
            .arrows_select(false)
            .row(size::radio_row())
            .on_select(move || {
                if !on {
                    pick();
                }
            });
        marks = marks.child(AnyViewRef::new(
            ui.kept_ref(&format!("{group}/{}", p.label)),
            radio,
        ));
        let mut line = Row::new()
            .height(size::radio_row())
            .gap(space::s())
            .align(Align::Center)
            .child(Text::new(p.label).size(text::body()));
        if let Some(hint) = p.hint {
            line = line.child(super::common::themed(move |t| muted(t, hint.clone())));
        }
        labels = labels.child(line);
    }
    let labels = Pad::insets(EdgeInsets {
        left: size::RADIO + space::s(),
        ..EdgeInsets::default()
    })
    .child(labels);
    // Inset as every other radio list is, so the dots of New room, Roles and these line
    // up: the room the row's wash takes before the dot at both ends.
    boxed(with_role(
        with_label(
            Row::new()
                .child(Column::new().width(space::s()))
                .child(
                    schnellui::widgets::Flex::new()
                        .grow(crate::theme::GROW)
                        .basis(space::none())
                        .child(
                            Stack::new()
                                .fill()
                                .height(size::radio_row() * rows as f32)
                                .child(labels)
                                .child(marks),
                        ),
                )
                .child(Column::new().width(space::s())),
            label,
        ),
        Role::Group,
    ))
}

fn join_section(ui: &Ui, t: &Theme, key: &RoomSettingsKey, s: &RoomSettings) -> AnyView {
    let panel = &key.panel;
    let on = panel.can_change(SettingsField::JoinRule);
    let pick = |rule: JoinRule| -> Box<dyn Fn()> {
        let ui = ui.clone();
        Box::new(move || ui.change_room_setting(SettingChange::JoinRule(rule.clone())))
    };
    let restricted_now = matches!(s.join_rule, JoinRule::Restricted(_));
    let space_name = key
        .space
        .as_ref()
        .and_then(|p| key.spaces.iter().find(|(id, _)| id == p))
        .map(|(_, name)| name.clone());
    let mut picks = vec![Pick {
        label: ui.t("room_settings.join_invite"),
        hint: Some(ui.t("create.room.access_private_about")),
        on: s.join_rule == JoinRule::Invite,
        pick: pick(JoinRule::Invite),
    }];
    let offer_space = key.restricted && !key.spaces.is_empty();
    if offer_space || restricted_now {
        // Read only, the rule names its space in the same words, so no second caption with
        // its own size stands under it.
        let label = match (&space_name, panel.allowed(SettingsField::JoinRule)) {
            (Some(space), false) => ui.f("room_settings.join_space_named", &[("space", space)]),
            _ => ui.t("room_settings.join_space"),
        };
        picks.push(Pick {
            label,
            hint: Some(ui.t("create.room.access_space_about")),
            on: restricted_now,
            pick: pick(JoinRule::Restricted(key.space.clone())),
        });
    }
    if key.knock || s.join_rule == JoinRule::Knock {
        picks.push(Pick {
            label: ui.t("room_settings.join_knock"),
            hint: Some(ui.t("create.room.access_knock_about")),
            on: s.join_rule == JoinRule::Knock,
            pick: pick(JoinRule::Knock),
        });
    }
    picks.push(Pick {
        label: ui.t("room_settings.join_public"),
        hint: Some(ui.t("create.room.access_public_about")),
        on: s.join_rule == JoinRule::Public,
        pick: pick(JoinRule::Public),
    });
    let mut column = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(radios(
            ui,
            "room-settings-join",
            ui.t("room_settings.join"),
            on,
            picks,
        ));
    // The space only counts while Space members is the rule: under another rule the
    // dropdown asked a question that changed nothing, so it shows with that rule alone.
    // Someone who may not change the rule reads the space in the rule's own line.
    if offer_space && restricted_now && panel.allowed(SettingsField::JoinRule) {
        // What the dropdown picks, in its caption, and when it counts, under it: "Space"
        // alone did not say what the choice was for.
        column = column
            .child(super::common::captioned(
                ui.t("room_settings.space"),
                space_dropdown(ui, key, on && key.restricted),
            ))
            .child(muted_wrapped(t, ui.t("room_settings.space_about")));
    }
    if s.join_rule == JoinRule::Other {
        column = column.child(muted_wrapped(t, ui.t("room_settings.join_other")));
    }
    section(
        ui,
        t,
        panel,
        SettingsField::JoinRule,
        ui.t("room_settings.join"),
        boxed(column),
    )
}

/// The space the restricted rule names. A pick while the rule is restricted changes the rule.
fn space_dropdown(ui: &Ui, key: &RoomSettingsKey, on: bool) -> AnyView {
    let toggle_ui = ui.clone();
    let current = key
        .space
        .as_ref()
        .and_then(|p| key.spaces.iter().find(|(id, _)| id == p))
        .map_or_else(String::new, |(_, name)| name.clone());
    let restricted = matches!(
        key.panel.settings.as_ref().map(|s| &s.join_rule),
        Some(JoinRule::Restricted(_))
    );
    let mut dropdown = Dropdown::new(ui.t("room_settings.space"))
        .open(key.spaces_open && on)
        .text_size(text::body())
        .min_height(size::field())
        .min_width(dialog_form())
        .placeholder(current)
        .on_toggle(move || {
            if on {
                toggle_ui.edit_room_settings(|d| d.spaces_open = !d.spaces_open);
            }
        });
    for (id, name) in &key.spaces {
        let (pick_ui, pick) = (ui.clone(), id.clone());
        dropdown = dropdown.option(
            DropdownOption::new(name.clone())
                .selected(key.space.as_ref() == Some(id))
                .on_select(move || {
                    pick_ui.edit_room_settings(|d| {
                        d.space = Some(pick.clone());
                        d.spaces_open = false;
                    });
                    if restricted {
                        pick_ui.change_room_setting(SettingChange::JoinRule(JoinRule::Restricted(
                            Some(pick.clone()),
                        )));
                    }
                }),
        );
    }
    enabled_if(
        DropdownRef(dropdown, ui.kept_ref("room-settings/space")),
        on,
    )
}

/// The room's notification mode. Anyone may change their own, so it is never disabled.
fn notify_section(ui: &Ui, key: &RoomSettingsKey) -> AnyView {
    use gacast_core::NotificationMode::{AllMessages, MentionsAndKeywords, Mute};
    let room = key.panel.room.clone();
    let picks = [
        (None, "rooms.notify.default"),
        (Some(AllMessages), "rooms.notify.all"),
        (Some(MentionsAndKeywords), "rooms.notify.mentions"),
        (Some(Mute), "rooms.notify.mute"),
    ]
    .into_iter()
    .map(|(mode, id)| {
        let (pick_ui, room) = (ui.clone(), room.clone());
        Pick {
            label: ui.t(id),
            hint: None,
            on: key.notify_mode == mode,
            pick: Box::new(move || {
                pick_ui.dispatch(gacast_core::Command::SetRoomNotificationMode {
                    room: room.clone(),
                    mode,
                });
            }),
        }
    })
    .collect();
    let label = ui.t("room_settings.notifications");
    let list = radios(ui, "room-settings-notify", label.clone(), true, picks);
    boxed(
        Column::new()
            .gap(space::xs())
            .align(Align::Stretch)
            .child(label_line(label))
            .child(list),
    )
}

fn history_section(ui: &Ui, t: &Theme, panel: &RoomSettingsPanel, s: &RoomSettings) -> AnyView {
    let on = panel.can_change(SettingsField::History);
    let picks = [
        (HistoryVisibility::Shared, "room_settings.history_shared"),
        (HistoryVisibility::Invited, "room_settings.history_invited"),
        (HistoryVisibility::Joined, "room_settings.history_joined"),
        (
            HistoryVisibility::WorldReadable,
            "room_settings.history_world",
        ),
    ]
    .into_iter()
    .map(|(h, id)| {
        let pick_ui = ui.clone();
        Pick {
            label: ui.t(id),
            hint: None,
            on: s.history == h,
            pick: Box::new(move || pick_ui.change_room_setting(SettingChange::History(h))),
        }
    })
    .collect();
    let list = radios(
        ui,
        "room-settings-history",
        ui.t("room_settings.history"),
        on,
        picks,
    );
    section(
        ui,
        t,
        panel,
        SettingsField::History,
        ui.t("room_settings.history"),
        list,
    )
}

fn alias_section(ui: &Ui, t: &Theme, panel: &RoomSettingsPanel, s: &RoomSettings) -> AnyView {
    let on = panel.can_change(SettingsField::Aliases);
    let mut column = Column::new().gap(space::xs()).align(Align::Stretch);
    let all = s.aliases();
    if all.is_empty() {
        column = column.child(muted(
            t,
            words(
                ui,
                panel,
                "room_settings.no_aliases",
                "room_settings.no_aliases_space",
            ),
        ));
    }
    for alias in all {
        let main = s.canonical_alias.as_deref() == Some(alias.as_str());
        let (main_ui, remove_ui, a, b) = (ui.clone(), ui.clone(), alias.clone(), alias.clone());
        let mut row = Row::new().gap(space::s()).align(Align::Center).child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(
                    Text::new(alias.clone())
                        .size(text::body())
                        .wrap(WrapMode::Word),
                ),
        );
        // A member who may not change the addresses reads them, with no buttons. The main
        // one has a pill, a state and not an action: as muted words beside Remove, the two
        // could not be told apart.
        if main {
            row = row.child(super::explore::pill(
                t,
                t.accent,
                ui.t("room_settings.main_alias"),
            ));
        } else if on {
            // The row names the address: the button says what it does, and its accessible
            // name says to which address.
            row = row.child(with_label(
                // Links, so they read as things to click beside the pill and the address.
                enabled_if(
                    super::common::link_action(button(ui.t("room_settings.make_main_short")))
                        .side_pad(space::none())
                        .on_click(move || {
                            if on {
                                main_ui.change_room_setting(SettingChange::SetCanonical(Some(
                                    a.clone(),
                                )));
                            }
                        }),
                    on,
                ),
                ui.f("room_settings.make_main", &[("alias", &alias)]),
            ));
        }
        if !on {
            column = column.child(row);
            continue;
        }
        row = row.child(with_label(
            enabled_if(
                super::common::link_action(button(ui.t("room_settings.remove_short")))
                    .side_pad(space::none())
                    .on_click(move || {
                        if on {
                            remove_ui.change_room_setting(SettingChange::RemoveAlias(b.clone()));
                        }
                    }),
                on,
            ),
            ui.f("room_settings.remove_alias", &[("alias", &alias)]),
        ));
        column = column.child(row);
    }
    if !on {
        return section(
            ui,
            t,
            panel,
            SettingsField::Aliases,
            ui.t("room_settings.aliases"),
            boxed(column),
        );
    }
    let draft = ui.inner.room_settings_drafts.borrow().alias.clone();
    let input_ui = ui.clone();
    column = column
        .child(text_row(
            ui,
            "room-settings/alias",
            ui.t("room_settings.new_alias"),
            &draft,
            ui.t("room_settings.add_alias"),
            on,
            true,
            || true,
            move |v| input_ui.edit_room_settings(|d| v.clone_into(&mut d.alias)),
            Ui::add_room_alias,
        ))
        .child(muted_wrapped(
            t,
            ui.f("room_settings.alias_format", &[("server", &s.server)]),
        ));
    section(
        ui,
        t,
        panel,
        SettingsField::Aliases,
        ui.t("room_settings.aliases"),
        boxed(column),
    )
}

fn directory_section(ui: &Ui, t: &Theme, panel: &RoomSettingsPanel, s: &RoomSettings) -> AnyView {
    let on = panel.can_change(SettingsField::Directory);
    // A member who may not change it reads where the room is listed, as the other settings
    // read: a switch that does not move looked like a live one.
    if !on {
        let words = ui.t(if s.published.unwrap_or(false) {
            "room_settings.published"
        } else {
            "room_settings.not_published"
        });
        return section(
            ui,
            t,
            panel,
            SettingsField::Directory,
            ui.t("room_settings.publish"),
            boxed(with_label(
                super::common::body_wrapped(words.clone()),
                format!("{}: {words}", ui.t("room_settings.publish")),
            )),
        );
    }
    let toggle_ui = ui.clone();
    let switch = with_label(
        Switch::new(s.published.unwrap_or(false))
            .on_toggle(move |v| {
                if on {
                    toggle_ui.change_room_setting(SettingChange::Published(v));
                }
            })
            .reactive_attr(Attribute::Disabled, move || !on),
        ui.t("room_settings.publish"),
    );
    let row = Row::new()
        .gap(space::m())
        .align(Align::Center)
        .child(AnyViewRef::new(
            ui.kept_ref("room-settings/publish"),
            switch,
        ))
        .child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(muted_wrapped(
                    t,
                    words(
                        ui,
                        panel,
                        "room_settings.publish_about",
                        "room_settings.publish_about_space",
                    ),
                )),
        );
    section(
        ui,
        t,
        panel,
        SettingsField::Directory,
        ui.t("room_settings.publish"),
        boxed(row),
    )
}

fn encryption_section(ui: &Ui, t: &Theme, panel: &RoomSettingsPanel, s: &RoomSettings) -> AnyView {
    let body = if s.encrypted {
        muted_wrapped(t, ui.t("room_settings.encrypted"))
    } else {
        let on = panel.can_change(SettingsField::Encryption);
        let ask_ui = ui.clone();
        boxed(
            Column::new()
                .gap(space::xs())
                .align(Align::Start)
                .child(muted_wrapped(t, ui.t("room_settings.not_encrypted")))
                .child(enabled_if(
                    button(ui.t("room_settings.encrypt"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || {
                            if on {
                                ask_ui.ask_room_encryption(true);
                            }
                        }),
                    on,
                )),
        )
    };
    section(
        ui,
        t,
        panel,
        SettingsField::Encryption,
        ui.t("room_settings.encryption"),
        body,
    )
}
