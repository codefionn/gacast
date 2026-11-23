//! The power levels editor: a member's role and the levels the room's actions need, checked by
//! core before one `m.room.power_levels` change goes out.

use gacast_core::{PowerDialogState, PowerField, PowerWarning, REQUIREMENTS, Role};
use schnellui::widgets::{AnyView, Attribute, Column, Scroll, Theme, View as _};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    Choice, body_wrapped, boxed, button, cancel_button, captioned, dialog_footer, error_line,
    field_input, label_line, muted_wrapped, radio_list_keyed, with_label,
};
use crate::theme::{dialog_body, dialog_form, size, space};
use crate::ui::{PowerKey, Ui};

/// Names the tests look for.
pub mod names {
    pub const TITLE: &str = "Roles and permissions";
    pub const OPEN: &str = "Change role";
    pub const CREATOR: &str = "Creator";
    pub const ADMIN: &str = "Admin (100)";
    pub const MODERATOR: &str = "Moderator (50)";
    pub const DEFAULT: &str = "Default (0)";
    pub const CUSTOM: &str = "Custom level";
    pub const LEVEL: &str = "Level";
    pub const MESSAGES: &str = "Send messages";
    pub const INVITE: &str = "Invite people";
    pub const KICK: &str = "Remove people";
    pub const BAN: &str = "Ban people";
    pub const REDACT: &str = "Delete others' messages";
    pub const SETTINGS: &str = "Change settings";
    pub const NOTIFY_ROOM: &str = "Notify the whole room with @room";
    pub const SAVE: &str = "Save";
    pub const CANCEL: &str = "Cancel";
    pub const CONFIRM: &str = "Save anyway";
    pub const BACK: &str = "Go back";
    pub const READ_ONLY: &str =
        "You don't have permission to change roles or permissions in this room.";
    pub const WARN_LOWER_SELF: &str = "You are lowering your own level.";
    pub const WARN_LAST_ADMIN: &str = "This leaves the room without an admin.";
    /// The note under the list when some rows are above the user's own level.
    pub const LOCKED_NOTE: &str = "Rows with a lock need a higher level than yours to change.";
    /// The button that shows the room's requirements under a member's role.
    pub const SHOW_RULES: &str = "Show room permissions";

    pub fn open_named(name: &str) -> String {
        format!("Change the role of {name}")
    }
}

fn field_id(field: PowerField) -> &'static str {
    match field {
        PowerField::Member => "power.custom_level",
        PowerField::Messages => "power.field.messages",
        PowerField::Invite => "power.field.invite",
        PowerField::Kick => "power.field.kick",
        PowerField::Ban => "power.field.ban",
        PowerField::Redact => "power.field.redact",
        PowerField::Settings => "power.field.settings",
        PowerField::NotifyRoom => "power.field.notify_room",
    }
}

fn role_id(role: Role) -> &'static str {
    match role {
        Role::Creator => "power.role.creator",
        Role::Admin => "power.role.admin",
        Role::Moderator => "power.role.moderator",
        Role::Default => "power.role.default",
        Role::Custom(_) => "power.role.custom",
    }
}

/// The problem core found with `field`, under it.
fn problem(ui: &Ui, t: &Theme, key: &PowerKey, field: PowerField) -> Option<AnyView> {
    match &key.dialog.state {
        PowerDialogState::Editing { problem: Some(p) } if p.field == field => {
            Some(error_line(t, &ui.why(&p.message)))
        }
        _ => None,
    }
}

/// The user may change nothing in the dialog: their level is too low for every part of it.
fn read_only(ui: &Ui) -> bool {
    ui.with_state(|s| {
        s.power_levels
            .as_ref()
            .and_then(|d| d.loaded.as_ref())
            .is_some_and(|l| !l.editable)
    })
}

/// Who a requirement of `level` lets in, in the words of the roles.
fn who(ui: &Ui, typed: &str) -> String {
    use gacast_core::{ADMIN_LEVEL, DEFAULT_LEVEL, MODERATOR_LEVEL};
    match typed.trim().parse::<i64>() {
        Ok(ADMIN_LEVEL) => ui.t("power.who.admin"),
        Ok(MODERATOR_LEVEL) => ui.t("power.who.moderator"),
        Ok(DEFAULT_LEVEL) => ui.t("power.who.default"),
        Ok(level) => ui.f("power.who.custom", &[("level", &level.to_string())]),
        Err(_) => String::new(),
    }
}

/// A requirement the user cannot change: its words, and its number as text where a field would
/// be. `locked` marks a row the user's own level does not reach with a lock before the number.
fn fixed_row(ui: &Ui, t: &Theme, field: PowerField, label: String, locked: bool) -> AnyView {
    let value = ui.power_field(field);
    let heard = ui.f(
        "power.read_value",
        &[("who", &who(ui, &value)), ("level", &value.trim())],
    );
    // The same words as an editable row, and a row as tall as one with its field, so
    // both dialogs have one grid.
    let words = Column::new()
        .gap(space::none())
        .align(schnellui::widgets::Align::Stretch)
        .child(body_wrapped(label.clone()))
        .child(super::common::muted(t, who(ui, &value)));
    let row = schnellui::widgets::Row::new()
        .gap(space::s())
        .min_height(size::field())
        .align(schnellui::widgets::Align::Center)
        .child(
            schnellui::widgets::Flex::new()
                .grow(crate::theme::GROW)
                .shrink(crate::theme::SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(words),
        )
        .child(
            // In the column of the fields, where a field's number starts: under the Level
            // heading, which starts at the column's edge too. At the column's right end the
            // numbers stood far from their heading and the table read as broken.
            Column::new()
                .width(crate::theme::level_field())
                .min_width(crate::theme::level_field())
                .align(schnellui::widgets::Align::Start)
                .child(
                    schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                        left: space::s(),
                        ..schnellui::layout::EdgeInsets::default()
                    })
                    .child(
                        schnellui::widgets::Text::new(value.trim().to_owned())
                            .size(crate::theme::text::body()),
                    ),
                ),
        );
    // A row the user's level does not reach is a field that cannot be typed into: the box of
    // the fields above and below it, on the muted ground, with the lock inside before the
    // number. A bare number left the column of fields ragged.
    let row = if locked {
        schnellui::widgets::Row::new()
            .gap(space::s())
            .min_height(size::field())
            .align(schnellui::widgets::Align::Center)
            .child(
                schnellui::widgets::Flex::new()
                    .grow(crate::theme::GROW)
                    .shrink(crate::theme::SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(
                        Column::new()
                            .gap(space::none())
                            .align(schnellui::widgets::Align::Stretch)
                            .child(body_wrapped(label.clone()))
                            .child(super::common::muted(t, who(ui, &value))),
                    ),
            )
            .child(
                schnellui::widgets::Panel::new()
                    .width(crate::theme::level_field())
                    .height(size::field())
                    .padding(space::none())
                    .radius(size::ROW_RADIUS)
                    .surface(t.surface_muted)
                    .outline(t.outline)
                    .child(
                        schnellui::widgets::Row::new()
                            .fill()
                            .gap(space::xs())
                            .align(schnellui::widgets::Align::Center)
                            .child(Column::new().width(space::xs()))
                            .child(
                                MdIcon::outlined("lock", outlined::ICON_LOCK)
                                    .size(size::glyph_small())
                                    .color(t.text_muted),
                            )
                            .child(
                                schnellui::widgets::Text::new(value.trim().to_owned())
                                    .size(crate::theme::text::body())
                                    .reactive_attr(Attribute::Color, {
                                        let muted = t.text_muted;
                                        move || muted
                                    }),
                            ),
                    ),
            )
    } else {
        row
    };
    boxed(with_label(row, heard))
}

/// A number field for `field`, disabled when the user may not change it. A requirement says
/// beside its number who that lets in, so the numbers read as roles; a field the user's
/// level does not reach says why it is off.
fn number(ui: &Ui, t: &Theme, field: PowerField, enabled: bool, why_off: bool) -> AnyView {
    let label = ui.t(field_id(field));
    // Someone who may change nothing here reads the same rows with the number as text
    // where the field would be: no fields that would never wake up, and one look for the
    // dialog either way. A requirement above the user's own level is such a row too, with
    // a lock: a greyed field said the same less plainly, and one note under the list says
    // why instead of a line under each locked row.
    if (read_only(ui) || why_off) && field != PowerField::Member {
        return fixed_row(ui, t, field, label, why_off);
    }
    let input_ui = ui.clone();
    let width = if field == PowerField::Member {
        dialog_form()
    } else {
        crate::theme::level_field()
    };
    let input = field_input(label.clone(), width, &ui.power_field(field), move |v| {
        input_ui.set_power_field(field, v);
    })
    .reactive_attr(Attribute::Disabled, move || !enabled);
    if field == PowerField::Member {
        return captioned(label, input);
    }
    // One row per requirement: what it is and who it lets in at the left, the short number
    // field at the right, so most of the list fits without scrolling.
    let (typed, who_ui) = (ui.inner.sig.power_typed, ui.clone());
    let words = Column::new()
        .gap(space::none())
        .align(schnellui::widgets::Align::Stretch)
        .child(body_wrapped(label))
        .child(super::common::muted_dynamic(t, move || {
            typed.get();
            who(&who_ui, &who_ui.power_field(field))
        }));
    let row = schnellui::widgets::Row::new()
        .gap(space::s())
        .align(schnellui::widgets::Align::Center)
        .child(
            schnellui::widgets::Flex::new()
                .grow(crate::theme::GROW)
                .shrink(crate::theme::SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(words),
        )
        .child(input);
    boxed(row)
}

/// The note of a dialog the user may only read: the info mark, why nothing can be changed,
/// and the user's own level in muted words under it.
fn read_only_note(ui: &Ui, t: &Theme, own: String) -> AnyView {
    boxed(
        crate::views::common::inset_panel(t)
            .padding(space::m())
            .radius(size::ROW_RADIUS)
            .child(
                schnellui::widgets::Row::new()
                    .gap(space::s())
                    .align(schnellui::widgets::Align::Start)
                    .child(
                        MdIcon::outlined("info", outlined::ICON_INFO)
                            .size(size::glyph_small())
                            .color(t.text_muted),
                    )
                    .child(
                        schnellui::widgets::Flex::new()
                            .grow(crate::theme::GROW)
                            .shrink(crate::theme::SHRINK)
                            .basis(space::none())
                            .min_width(space::none())
                            .child(
                                Column::new()
                                    .gap(space::xs())
                                    .align(schnellui::widgets::Align::Stretch)
                                    .child(body_wrapped(ui.t("power.read_only")))
                                    .child(muted_wrapped(t, own)),
                            ),
                    ),
            ),
    )
}

fn form(ui: &Ui, t: &Theme, key: &PowerKey) -> Column {
    let d = &key.dialog;
    let enabled = d.editable();
    // What core's check would refuse is disabled here too: requirements above the user's
    // level, and members at or above it (or a creator).
    let may_set = |field: PowerField| {
        enabled
            && d.loaded.as_ref().is_some_and(|l| match (field, &d.member) {
                (PowerField::Member, Some(m)) => l.levels.may_set_member(&l.own, m),
                (PowerField::Member, None) => false,
                (f, _) => l.levels.may_set_requirement(&l.own, f),
            })
    };
    let mut form = Column::new()
        .gap(space::m())
        .width(dialog_form())
        .align(schnellui::widgets::Align::Stretch);
    // The user's own level leads the form on a line of its own: it is what the role choices
    // and the locked rows are measured against. At the right of the member's heading it read
    // as that member's level ("Creator" beside "Your level: 100").
    if let Some(loaded) = &d.loaded {
        let own = if loaded.levels.is_creator(&loaded.own) {
            ui.t("power.own_creator")
        } else {
            let level = loaded.levels.level_of(&loaded.own).to_string();
            ui.f("power.own_level", &[("level", &level)])
        };
        if loaded.editable {
            form = form.child(muted_wrapped(t, own));
        } else {
            // Someone who may change nothing reads why in a note on its own ground, with the
            // level it is measured by under it: as a line of body text under the level it
            // read as one more hint, and the rows under it as a form that had broken.
            form = form.child(read_only_note(ui, t, own));
        }
    }
    // Whether the member is the user: the dialog then speaks to them, not of them.
    let mine = is_self(key);
    // Whether the member's role can be changed here: then that is what the dialog is for, and
    // the room's requirements, which bind everyone, start folded away under it.
    let mut member_editable = false;
    if let (Some(role), Some(name)) = (key.role, key.member_name.as_deref()) {
        let heading = if mine {
            ui.t("power.member_self")
        } else {
            ui.f("power.member", &[("name", &name)])
        };
        form = form.child(label_line(heading.clone()));
        let creator = d
            .loaded
            .as_ref()
            .zip(d.member.as_ref())
            .is_some_and(|(l, m)| l.levels.is_creator(m));
        let member_enabled = may_set(PowerField::Member);
        member_editable = member_enabled && !creator;
        if creator {
            // A creator's level has no number and nobody can change it.
            form = form.child(body_wrapped(ui.t("power.creator")));
        } else if member_enabled {
            let choice = |r: Role| {
                let pick_ui = ui.clone();
                let words = ui.t(role_id(r));
                Choice {
                    swatch: None,
                    split: false,
                    label: words.clone(),
                    name: words,
                    detail: None,
                    on: role == r,
                    pick: Box::new(move || pick_ui.set_power_role(r)),
                }
            };
            form = form.child(radio_list_keyed(
                ui,
                t,
                "power-role",
                &heading,
                true,
                vec![
                    choice(Role::Admin),
                    choice(Role::Moderator),
                    choice(Role::Default),
                    choice(Role::Custom(role.level())),
                ],
            ));
        } else {
            form = form.child(body_wrapped(ui.t(role_id(role))));
        }
        if role.is_custom() && !creator {
            form = form.child(number(ui, t, PowerField::Member, member_enabled, false));
        }
        if let Some(line) = problem(ui, t, key, PowerField::Member) {
            form = form.child(line);
        }
    }
    // While the dialog asks about a change to a member's level, the requirements stay out of
    // it: they cannot be typed into then, and their greyed fields under the question read as
    // a form that had broken. Go back shows them again.
    if matches!(d.state, PowerDialogState::Confirm(_)) && key.role.is_some() {
        return form;
    }
    // A rule between the member's role and the room's requirements: two groups, not one.
    form = form.child(schnellui::widgets::Divider::new());
    // Opened to change one member's role, the dialog shows the room's requirements only on
    // request: seven fields that bind everyone, under a role change and saved by the same
    // button, put a promotion one slip away from a change to the whole room. A problem in
    // one of them keeps them in sight.
    if member_editable {
        let has_problem = REQUIREMENTS
            .iter()
            .any(|f| problem(ui, t, key, *f).is_some());
        let open = key.rules_open || has_problem;
        form = form.child(rules_toggle(ui, t, open, !has_problem));
        if !open {
            return form;
        }
    }
    // The heading names the column of numbers at its right, so the fields read as levels:
    // bare numbers under "Minimum level required to" left the user to guess what they were.
    form = form.child(
        schnellui::widgets::Row::new()
            .gap(space::s())
            .align(schnellui::widgets::Align::End)
            .child(
                schnellui::widgets::Flex::new()
                    .grow(crate::theme::GROW)
                    .shrink(crate::theme::SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(label_line(ui.t("power.requirements"))),
            )
            .child(
                Column::new()
                    .width(crate::theme::level_field())
                    .min_width(crate::theme::level_field())
                    .child(label_line(ui.t("power.level_column"))),
            ),
    );
    // The rows of the requirements stand closer than the form's groups.
    let mut rows = Column::new()
        .gap(space::s())
        .align(schnellui::widgets::Align::Stretch);
    let mut any_locked = false;
    for field in REQUIREMENTS {
        // Off only because the user's level does not reach it: it wears a lock.
        let why_off = enabled && !may_set(field);
        any_locked |= why_off;
        rows = rows.child(number(ui, t, field, may_set(field), why_off));
        if let Some(line) = problem(ui, t, key, field) {
            rows = rows.child(line);
        }
    }
    let form = form.child(rows);
    // Why the locked rows are locked, once, under the list they are in.
    if any_locked {
        form.child(
            schnellui::widgets::Row::new()
                .gap(space::s())
                .align(schnellui::widgets::Align::Start)
                .child(
                    MdIcon::outlined("lock", outlined::ICON_LOCK)
                        .size(size::glyph_small())
                        .color(t.text_muted),
                )
                .child(
                    schnellui::widgets::Flex::new()
                        .grow(crate::theme::GROW)
                        .shrink(crate::theme::SHRINK)
                        .basis(space::none())
                        .min_width(space::none())
                        .child(muted_wrapped(t, ui.t("power.above_own_field"))),
                ),
        )
    } else {
        form
    }
}

/// Whether the dialog is about the user's own role.
fn is_self(key: &PowerKey) -> bool {
    let d = &key.dialog;
    d.loaded
        .as_ref()
        .zip(d.member.as_ref())
        .is_some_and(|(l, m)| *m == l.own)
}

/// The fold of the room's requirements under a member's role: what they are, and Show or
/// Hide at the right. `can_fold` is false while a requirement has a problem to fix.
fn rules_toggle(ui: &Ui, t: &Theme, open: bool, can_fold: bool) -> AnyView {
    let words = Column::new()
        .gap(space::xs())
        .align(schnellui::widgets::Align::Stretch)
        .child(label_line(ui.t("power.rules_title")))
        .child(muted_wrapped(t, ui.t("power.rules_about")));
    let mut row = schnellui::widgets::Row::new()
        .gap(space::s())
        .align(schnellui::widgets::Align::Center)
        .child(
            schnellui::widgets::Flex::new()
                .grow(crate::theme::GROW)
                .shrink(crate::theme::SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(words),
        );
    if can_fold {
        let toggle_ui = ui.clone();
        row = row.child(
            crate::views::common::link_action(
                button(ui.t(if open {
                    "power.rules_hide_name"
                } else {
                    "power.rules_show_name"
                }))
                .display(ui.t(if open {
                    "power.rules_hide"
                } else {
                    "power.rules_show"
                })),
            )
            .on_click(move || toggle_ui.toggle_power_rules()),
        );
    }
    boxed(row)
}

/// The power levels editor of a room.
pub(super) fn dialog(ui: &Ui, t: &Theme, key: &PowerKey) -> AnyView {
    let d = &key.dialog;
    let mut body = Column::new()
        .align(schnellui::widgets::Align::Stretch)
        .gap(space::m())
        .width(dialog_body());
    match &d.state {
        PowerDialogState::Loading => {
            body = body.child(super::common::loading_line(t, ui.t("power.loading")))
        }
        PowerDialogState::LoadFailed(why) => {
            body = body.child(error_line(
                t,
                &ui.f(
                    "message.reasoned",
                    &[("what", &ui.t("power.load_failed")), ("why", &ui.why(why))],
                ),
            ));
        }
        _ => {
            // Tall enough to read a role and several levels at once; the first line keeps
            // air under the title's rule.
            // As tall as the form, up to what the window allows, as the new room form is: a
            // tall window shows every requirement at once. A warning, an error or the saving
            // line under the form takes its own height: then the form keeps the shorter list
            // height.
            let most = if matches!(d.state, PowerDialogState::Editing { .. }) {
                crate::theme::room_form_height(crate::theme::dialog_window(ui.inner.window.get().1))
                    .max(size::dialog_list_tall())
            } else {
                size::dialog_list_tall()
            };
            body = body.child(super::common::scroll_under_title(
                Column::new()
                    .width(dialog_body())
                    .align(schnellui::widgets::Align::Stretch)
                    .child(
                        // What scrolls out fades into the dialog at both edges, over the rule
                        // above the buttons, so a row is not cut off bare.
                        schnellui::widgets::Flex::new().max_height(most).child(
                            super::common::scroll_edges(
                                t.surface,
                                Scroll::new()
                                    .label(ui.t("power.title"))
                                    .scrollbar(true)
                                    .fit_width()
                                    .child(super::common::scroll_pad(form(ui, t, key))),
                            ),
                        ),
                    ),
            ));
        }
    }
    match &d.state {
        PowerDialogState::Saving => {
            body = body.child(super::common::loading_line(t, ui.t("power.saving")));
        }
        PowerDialogState::Failed(why) => {
            body = body.child(error_line(
                t,
                &ui.f(
                    "message.reasoned",
                    &[("what", &ui.t("power.failed")), ("why", &ui.why(why))],
                ),
            ));
        }
        PowerDialogState::Confirm(w) => {
            let id = match w {
                PowerWarning::LowerSelf => "power.warn.lower_self",
                PowerWarning::LastAdmin => "power.warn.last_admin",
            };
            // The change first, from the old level to the new, then what it costs.
            let change = d
                .loaded
                .as_ref()
                .zip(d.member.as_ref())
                .zip(key.role.zip(key.member_name.as_deref()))
                .map(|((loaded, member), (role, name))| {
                    ui.f(
                        if *member == loaded.own {
                            "power.warn.change_self"
                        } else {
                            "power.warn.change"
                        },
                        &[
                            ("name", &name),
                            ("from", &loaded.levels.level_of(member).to_string()),
                            ("to", &role.level().to_string()),
                        ],
                    )
                });
            let words = match change {
                Some(change) => format!("{change} {}", ui.t(id)),
                None => ui.t(id),
            };
            body = body.child(super::common::warning_panel(t, words));
        }
        _ => {}
    }
    let (close_ui, dismiss_ui) = (ui.clone(), ui.clone());
    // A greyed Save alone did not say why it waits: the footer says so at its left until a
    // level or the role differs from the room's.
    let mut aside = None;
    let buttons = if matches!(d.state, PowerDialogState::Confirm(_)) {
        let (back_ui, confirm_ui) = (ui.clone(), ui.clone());
        vec![
            boxed(
                cancel_button(ui.t("power.back")).on_click(move || back_ui.dismiss_power_warning()),
            ),
            // Saving past the warning is the last step of a risky change: the filled red
            // button every such step has. Go back comes first, so the keyboard meets it first.
            boxed(super::common::danger_confirm(
                t,
                button(ui.t("power.confirm")).on_click(move || confirm_ui.save_power_levels(true)),
            )),
        ]
    } else if read_only(ui) {
        // Nothing here can change: one filled button that closes the dialog, as every dialog
        // with a single way out has.
        vec![boxed(
            button(ui.t("dialog.close")).on_click(move || close_ui.close_power_levels()),
        )]
    } else {
        let (save_ui, changed_ui, said_ui) = (ui.clone(), ui.clone(), ui.clone());
        let (enabled, typed) = (d.editable(), ui.inner.sig.power_typed);
        if enabled {
            let unchanged = ui.t("power.unchanged");
            aside = Some(super::common::muted_dynamic(t, move || {
                typed.get();
                if said_ui.power_changed() {
                    String::new()
                } else {
                    unchanged.clone()
                }
            }));
        }
        vec![
            boxed(
                cancel_button(ui.t("dialog.cancel"))
                    .on_click(move || close_ui.close_power_levels()),
            ),
            boxed(
                button(ui.t("power.save"))
                    .on_click(move || save_ui.save_power_levels(false))
                    // Nothing to send until a level differs from the room's.
                    .reactive_attr(Attribute::Disabled, move || {
                        typed.get();
                        !enabled || !changed_ui.power_changed()
                    }),
            ),
        ]
    };
    body = body.child(dialog_footer(dialog_body(), aside, buttons));
    super::common::dialog_frame(ui, t, ui.t("power.title"), body, move || {
        dismiss_ui.close_power_levels()
    })
}
