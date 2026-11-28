//! The power levels editor: a member's role and the levels the room's actions need, checked by
//! core before one `m.room.power_levels` change goes out.

use gacast_core::{PowerDialogState, PowerField, PowerWarning, REQUIREMENTS, Role};
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, Column, Dropdown, DropdownOption, Flex, Pad, Row, Scroll, Text,
    Theme, View as _,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    Choice, body_wrapped, boxed, button, cancel_button, dialog_footer, error_line, field_input,
    label_line, muted_wrapped, radio_list_keyed, with_label,
};
use crate::theme::{dialog_body, size, space};
use crate::ui::{AnyViewRef, DropdownRef, POWER_BACK, PowerKey, Ui};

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

    /// A requirement's level as a role, in its choice or in a row to read.
    pub const LEVEL_MODERATORS: &str = "Moderators (50)";

    pub fn open_named(name: &str) -> String {
        format!("Change the role of {name}")
    }

    /// The number field of the requirement `action` once Custom is chosen.
    pub fn custom_field(action: &str) -> String {
        format!("{action}: custom level")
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

/// The words of a requirement of `typed`: the role whose level it is, with its number
/// ("Moderators (50)"), or the bare level. Text that is no number shows as typed.
fn level_words(ui: &Ui, typed: &str) -> String {
    use gacast_core::{ADMIN_LEVEL, DEFAULT_LEVEL, MODERATOR_LEVEL};
    match typed.trim().parse::<i64>() {
        Ok(ADMIN_LEVEL) => ui.t("power.level.admins"),
        Ok(MODERATOR_LEVEL) => ui.t("power.level.moderators"),
        Ok(DEFAULT_LEVEL) => ui.t("power.level.everyone"),
        Ok(level) => ui.f("power.level.number", &[("level", &level.to_string())]),
        Err(_) => typed.trim().to_owned(),
    }
}

/// A requirement's row: what it is at the left, centered on the first line of `right`,
/// and `right` in the column of the levels.
fn requirement_row(label: String, right: impl schnellui::widgets::View) -> AnyView {
    // The wider gap keeps a long label such as "Notify the whole room with @room" off the
    // choice beside it.
    boxed(
        Row::new()
            .gap(space::m())
            .align(Align::Start)
            .child(
                Flex::new()
                    .grow(crate::theme::GROW)
                    .shrink(crate::theme::SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(
                        Row::new()
                            .min_height(size::field())
                            .align(Align::Center)
                            .child(
                                Flex::new()
                                    .grow(crate::theme::GROW)
                                    .shrink(crate::theme::SHRINK)
                                    .basis(space::none())
                                    .min_width(space::none())
                                    .child(body_wrapped(label)),
                            ),
                    ),
            )
            .child(
                Column::new()
                    .width(crate::theme::level_choice())
                    .min_width(crate::theme::level_choice())
                    .gap(space::xs())
                    .align(Align::Stretch)
                    .child(right),
            ),
    )
}

/// A requirement the user cannot change: its words, and the role its level stands for where
/// the choice would be ("Moderators (50)"): a bare number left the reader to guess who that
/// is. `locked` marks a row the user's own level does not reach with a lock before it.
fn fixed_row(ui: &Ui, t: &Theme, field: PowerField, label: String, locked: bool) -> AnyView {
    let value = ui.power_field(field);
    let heard = format!(
        "{label}: {}",
        ui.f(
            "power.read_value",
            &[("who", &who(ui, &value)), ("level", &value.trim())],
        )
    );
    let words = level_words(ui, &value);
    let ink = t.text;
    // A row the user's level does not reach is a choice that cannot be opened: the box of
    // the choices above and below it, on the muted ground, with the lock inside before the
    // role. Words alone left the column of choices ragged.
    let right: AnyView = if locked {
        boxed(
            schnellui::widgets::Panel::new()
                .width(crate::theme::level_choice())
                .height(size::field())
                .padding(space::none())
                .radius(size::ROW_RADIUS)
                .surface(t.surface_muted)
                .outline(t.outline)
                .child(
                    Row::new()
                        .fill()
                        .gap(space::xs())
                        .align(Align::Center)
                        .child(Column::new().width(space::xs()))
                        .child(
                            MdIcon::outlined("lock", outlined::ICON_LOCK)
                                .size(size::glyph_small())
                                .color(t.text_muted),
                        )
                        .child(
                            Text::new(words)
                                .size(crate::theme::text::body())
                                // The lock says it is off; the words stay in the text ink so
                                // they read at full contrast.
                                .reactive_attr(Attribute::Color, move || ink),
                        ),
                ),
        )
    } else {
        // Under the Level heading's first letter, as the boxes of the choices start there:
        // set in to the words inside a box, a column of bare words stood off the heading.
        boxed(
            Row::new()
                .min_height(size::field())
                .align(Align::Center)
                .child(Text::new(words).size(crate::theme::text::body())),
        )
    };
    boxed(with_label(requirement_row(label, right), heard))
}

/// The role choice of the requirement `field`: Everyone, Moderators, Admins, each with its
/// level, or Custom, which shows a number field under it. A column of bare numbers left the
/// user to guess what 50 or 75 meant.
fn role_choice(ui: &Ui, key: &PowerKey, field: PowerField, enabled: bool) -> AnyView {
    use gacast_core::{ADMIN_LEVEL, DEFAULT_LEVEL, MODERATOR_LEVEL};
    let label = ui.t(field_id(field));
    let value = ui.power_field(field);
    let custom = key.custom.contains(&field);
    let parsed = value.trim().parse::<i64>().ok();
    let shown = if custom {
        ui.t("power.level.custom")
    } else {
        level_words(ui, &value)
    };
    let toggle_ui = ui.clone();
    let mut dropdown = Dropdown::new(label.clone())
        .open(enabled && key.open == Some(field))
        .text_size(crate::theme::text::body())
        .min_height(size::field())
        .min_width(crate::theme::level_choice())
        .placeholder(shown)
        .on_toggle(move || {
            if enabled {
                toggle_ui.toggle_power_choice(field);
            }
        });
    for (level, id) in [
        (Some(DEFAULT_LEVEL), "power.level.everyone"),
        (Some(MODERATOR_LEVEL), "power.level.moderators"),
        (Some(ADMIN_LEVEL), "power.level.admins"),
        (None, "power.level.custom"),
    ] {
        let pick_ui = ui.clone();
        let selected = if custom {
            level.is_none()
        } else {
            level.is_some() && level == parsed
        };
        dropdown = dropdown.option(
            DropdownOption::new(ui.t(id))
                .selected(selected)
                .on_select(move || pick_ui.pick_power_level(field, level)),
        );
    }
    let choice = DropdownRef(dropdown, ui.kept_ref(&format!("power/choice/{field:?}")))
        .reactive_attr(Attribute::Disabled, move || !enabled);
    let mut right = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        .child(choice);
    if custom {
        let input_ui = ui.clone();
        right = right.child(
            field_input(
                ui.f("power.custom_field", &[("action", &label)]),
                crate::theme::level_choice(),
                &value,
                move |v| input_ui.set_power_field(field, v),
            )
            .reactive_attr(Attribute::Disabled, move || !enabled),
        );
    }
    requirement_row(label, right)
}

/// The member's custom level, or the role choice of a requirement `field`, disabled when the
/// user may not change it.
fn number(
    ui: &Ui,
    t: &Theme,
    key: &PowerKey,
    field: PowerField,
    enabled: bool,
    why_off: bool,
) -> AnyView {
    let label = ui.t(field_id(field));
    // Someone who may change nothing here reads the same rows with the role as words where
    // the choice would be: no choices that would never open, and one look for the dialog
    // either way. A requirement above the user's own level is such a row too, with a lock:
    // a greyed choice said the same less plainly, and one note under the list says why
    // instead of a line under each locked row.
    if field != PowerField::Member {
        if read_only(ui) || why_off {
            return fixed_row(ui, t, field, label, why_off);
        }
        return role_choice(ui, key, field, enabled);
    }
    let input_ui = ui.clone();
    let input = with_label(
        schnellui::widgets::TextInput::new(ui.power_field(field))
            .text_size(crate::theme::text::body())
            .height(size::field())
            .on_input(move |v| input_ui.set_power_field(field, v))
            .reactive_attr(Attribute::Disabled, move || !enabled),
        label.clone(),
    );
    // As `captioned` lays it out, but stretched, so the field spans the form.
    boxed(
        Pad::insets(EdgeInsets {
            top: space::xs(),
            ..EdgeInsets::default()
        })
        .child(
            Column::new()
                .gap(space::xs())
                .align(Align::Stretch)
                .child(super::common::caption(label))
                .child(input),
        ),
    )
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

/// The form, and whether a requirement is locked, for the note under the scroll area.
fn form(ui: &Ui, t: &Theme, key: &PowerKey) -> (Column, bool) {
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
    // No width of its own: the scroll area hands it the body's width, less the scrollbar's
    // strip only while the form overflows, so the fields reach the rules around them.
    let mut form = Column::new()
        .gap(space::m())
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
            form = form.child(number(
                ui,
                t,
                key,
                PowerField::Member,
                member_enabled,
                false,
            ));
        }
        if let Some(line) = problem(ui, t, key, PowerField::Member) {
            form = form.child(line);
        }
    }
    // While the dialog asks about a change to a member's level, the requirements stay out of
    // it: they cannot be typed into then, and their greyed fields under the question read as
    // a form that had broken. Go back shows them again.
    if matches!(d.state, PowerDialogState::Confirm(_)) && key.role.is_some() {
        return (form, false);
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
            return (form, false);
        }
    }
    // The heading names the column of numbers at its right, so the fields read as levels:
    // bare numbers under "Minimum level required to" left the user to guess what they were.
    form = form.child(
        schnellui::widgets::Row::new()
            .gap(space::m())
            .align(schnellui::widgets::Align::End)
            .child(
                schnellui::widgets::Flex::new()
                    .grow(crate::theme::GROW)
                    .shrink(crate::theme::SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    // Wraps, so in a large layout it keeps clear of the Level heading.
                    .child(
                        Text::new(ui.t("power.requirements"))
                            .size(crate::theme::text::body())
                            .bold()
                            .wrap(schnellui::widgets::WrapMode::Word),
                    ),
            )
            .child(
                Column::new()
                    .width(crate::theme::level_choice())
                    .min_width(crate::theme::level_choice())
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
        rows = rows.child(number(ui, t, key, field, may_set(field), why_off));
        if let Some(line) = problem(ui, t, key, field) {
            rows = rows.child(line);
        }
    }
    (form.child(rows), any_locked)
}

/// Why the locked rows are locked, once, under the scroll area of the list they are in and
/// over the buttons: at the end of the list it was cut off by the area's foot and its fade.
fn lock_legend(ui: &Ui, t: &Theme) -> AnyView {
    boxed(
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
        // A chevron after the word says it opens and closes the list under it.
        row = row.child(
            MdIcon::outlined(
                if open { "expand_less" } else { "expand_more" },
                if open {
                    outlined::ICON_EXPAND_LESS
                } else {
                    outlined::ICON_EXPAND_MORE
                },
            )
            .size(size::glyph())
            .color(t.accent),
        );
    }
    boxed(row)
}

/// The power levels editor of a room.
pub(super) fn dialog(ui: &Ui, t: &Theme, key: &PowerKey) -> AnyView {
    let d = &key.dialog;
    // As tall as what it shows, up to what the window allows, past which the form scrolls: a
    // fixed height left a short form over a white field. Once laid out the dialog's top stays
    // put, so Show, a warning or an error grows it downward.
    let height =
        crate::theme::room_form_height(crate::theme::dialog_window(ui.inner.window.get().1));
    // A warning, an error or the saving line stands under the form, in its scroll area: under
    // the area's foot it left a gap the height of the window between the role and the words
    // about it.
    let under = match &d.state {
        PowerDialogState::Saving => Some(super::common::loading_line(t, ui.t("power.saving"))),
        PowerDialogState::Failed(why) => Some(error_line(
            t,
            &ui.f(
                "message.reasoned",
                &[("what", &ui.t("power.failed")), ("why", &ui.why(why))],
            ),
        )),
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
            Some(super::common::warning_panel(t, words))
        }
        _ => None,
    };
    let mut area = Column::new()
        .width(dialog_body())
        .gap(space::m())
        .align(Align::Stretch);
    match &d.state {
        PowerDialogState::Loading => {
            area = area.child(super::common::loading_line(t, ui.t("power.loading")));
        }
        PowerDialogState::LoadFailed(why) => {
            area = area.child(error_line(
                t,
                &ui.f(
                    "message.reasoned",
                    &[("what", &ui.t("power.load_failed")), ("why", &ui.why(why))],
                ),
            ));
        }
        _ => {
            let (mut content, locked) = form(ui, t, key);
            if let Some(under) = under {
                content = content.child(under);
            }
            // What scrolls out fades into the dialog at both edges, over the rule above the
            // buttons, so a row is not cut off bare. The scroll area reaches into the dialog's
            // right padding by the scrollbar's strip, which it always keeps: the bar stands
            // in the padding, clear of the Level column, and the form keeps the body's width
            // whether it scrolls or not. The scroll area gives way, so the lock note under it
            // keeps its room.
            area = area.child(
                Flex::new()
                    .shrink(crate::theme::SHRINK)
                    .min_height(space::none())
                    .child(
                        Column::new()
                            .width(dialog_body() + size::GUTTER)
                            .align(Align::Stretch)
                            .child(super::common::scroll_edges(
                                t.surface,
                                Scroll::new()
                                    .label(ui.t("power.title"))
                                    .scrollbar(true)
                                    .stable_gutter(true)
                                    .fit_width()
                                    .child(super::common::scroll_pad(
                                        // Air under the last choice twice the usual, so
                                        // scrolled to the end it stands clear of the area's
                                        // foot and the fade over it, not cut at its edge.
                                        Pad::insets(EdgeInsets {
                                            bottom: space::m(),
                                            ..EdgeInsets::default()
                                        })
                                        .child(content),
                                    )),
                            )),
                    ),
            );
            if locked {
                // Air under it as over it, so it does not sit on the rule over the buttons.
                area = area.child(
                    Pad::insets(EdgeInsets {
                        bottom: space::m(),
                        ..EdgeInsets::default()
                    })
                    .child(lock_legend(ui, t)),
                );
            }
        }
    }
    let body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        .child(super::common::scroll_under_title(
            Flex::new()
                .max_height(height)
                .min_height(space::none())
                .child(area),
        ));
    let (close_ui, dismiss_ui) = (ui.clone(), ui.clone());
    // A greyed Save alone did not say why it waits: the footer says so at its left until a
    // level or the role differs from the room's.
    let mut aside = None;
    let buttons = if matches!(d.state, PowerDialogState::Confirm(_)) {
        let (back_ui, confirm_ui) = (ui.clone(), ui.clone());
        vec![
            // The keyboard starts here (`Ui::power_focus`), not on the red button.
            boxed(AnyViewRef::new(
                ui.kept_ref(POWER_BACK),
                cancel_button(ui.t("power.back")).on_click(move || back_ui.dismiss_power_warning()),
            )),
            // A wide gap between the way back and the risky step, so a click meant for one
            // does not land on the other.
            boxed(Column::new().width(crate::theme::risky_gap())),
            // Saving past the warning is the last step of a risky change: the filled red
            // button every such step has.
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
    let body = body.child(dialog_footer(dialog_body(), aside, buttons));
    super::common::dialog_frame(ui, t, ui.t("power.title"), body, move || {
        dismiss_ui.close_power_levels()
    })
}
