//! Power levels editor: the form behind it, filled once the room's levels arrive, and the
//! open, role, save and close clicks.

use gacast_core::{
    Command, PowerDialog, PowerDraft, PowerField, REQUIREMENTS, Role, RoomId, UserId,
};

use super::Ui;

/// The kept reference key of Go back under the warning of a risky change.
pub(crate) const POWER_BACK: &str = "power/back";

/// The power levels editor: the dialog as core holds it, the role the form shows, and the
/// member's name. The numbers typed stay in `Forms`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PowerKey {
    pub dialog: PowerDialog,
    /// The role picked for the member; `None` when the editor is for the room alone.
    pub role: Option<Role>,
    pub member_name: Option<String>,
    /// The room's requirements show under the member's role.
    pub rules_open: bool,
    /// The requirements whose role choice is Custom, with their number field under it.
    pub custom: Vec<PowerField>,
    /// The requirement whose role choice is open.
    pub open: Option<PowerField>,
}

impl Ui {
    /// Opens the power levels editor of `room`, for `member` or for the room alone. The form
    /// fills when the levels arrive.
    pub fn open_power_levels(&self, room: RoomId, member: Option<UserId>) {
        {
            let mut forms = self.inner.forms.borrow_mut();
            forms.power_filled = false;
            forms.power_member.clear();
            forms.power_custom = false;
            forms.power_rules_open = false;
            forms.power_requirements.clear();
            forms.power_custom_fields.clear();
            forms.power_open = None;
        }
        self.dispatch(Command::OpenPowerLevels { room, member });
    }

    /// Opens the editor of the open room for `member`.
    pub fn open_member_power(&self, member: &UserId) {
        if let Some(room) = self.open_room() {
            self.open_power_levels(room, Some(member.clone()));
        }
    }

    pub fn close_power_levels(&self) {
        self.dispatch(Command::ClosePowerLevels);
    }

    /// Fills the form from the levels that arrived, once per opening.
    pub(crate) fn fill_power_form(&self) {
        let Some(d) = self.with_state(|s| s.power_levels.clone()) else {
            return;
        };
        let Some(loaded) = d.loaded.as_ref() else {
            return;
        };
        let mut forms = self.inner.forms.borrow_mut();
        if forms.power_filled {
            return;
        }
        forms.power_filled = true;
        if let Some(member) = &d.member {
            let level = loaded.levels.level_of(member);
            forms.power_member = level.to_string();
            forms.power_custom = Role::of(level).is_custom();
        }
        forms.power_requirements = REQUIREMENTS
            .iter()
            .map(|f| (*f, loaded.levels.requirement(*f).to_string()))
            .collect();
        // A level that is no role's starts on Custom, with its number in sight.
        forms.power_custom_fields = REQUIREMENTS
            .iter()
            .copied()
            .filter(|f| Role::of(loaded.levels.requirement(*f)).is_custom())
            .collect();
    }

    /// Opens or closes the role choice of the requirement `field`.
    pub(crate) fn toggle_power_choice(&self, field: PowerField) {
        let mut forms = self.inner.forms.borrow_mut();
        forms.power_open = if forms.power_open == Some(field) {
            None
        } else {
            Some(field)
        };
    }

    /// Picks the level a role stands for as the requirement `field`, or Custom (`None`),
    /// which keeps the number and shows its field.
    pub(crate) fn pick_power_level(&self, field: PowerField, level: Option<i64>) {
        {
            let mut forms = self.inner.forms.borrow_mut();
            forms.power_open = None;
            forms.power_custom_fields.retain(|f| *f != field);
            if level.is_none() {
                forms.power_custom_fields.push(field);
            }
        }
        if let Some(level) = level {
            self.set_power_field(field, &level.to_string());
        }
    }

    /// Shows or folds away the room's requirements under a member's role.
    pub fn toggle_power_rules(&self) {
        let mut forms = self.inner.forms.borrow_mut();
        forms.power_rules_open = !forms.power_rules_open;
        drop(forms);
        let typed = self.inner.sig.power_typed;
        typed.set(typed.peek(|n| n.wrapping_add(1)));
    }

    /// Picks `role` for the member. `Custom` keeps the number and shows its field.
    pub fn set_power_role(&self, role: Role) {
        let mut forms = self.inner.forms.borrow_mut();
        forms.power_custom = role.is_custom();
        if !role.is_custom() {
            forms.power_member = role.level().to_string();
        }
        drop(forms);
        let typed = self.inner.sig.power_typed;
        typed.set(typed.peek(|n| n.wrapping_add(1)));
    }

    /// Whether the form differs from the levels the room has: Save waits for a change. Text
    /// that is no number counts as one, so Save can say what is wrong with it.
    pub(crate) fn power_changed(&self) -> bool {
        let Some((member, loaded)) = self.with_state(|s| {
            s.power_levels
                .as_ref()
                .and_then(|d| d.loaded.clone().map(|l| (d.member.clone(), l)))
        }) else {
            return false;
        };
        let forms = self.inner.forms.borrow();
        let differs = |typed: &str, was: i64| typed.trim().parse::<i64>().ok() != Some(was);
        member.is_some_and(|m| differs(&forms.power_member, loaded.levels.level_of(&m)))
            || forms
                .power_requirements
                .iter()
                .any(|(field, typed)| differs(typed, loaded.levels.requirement(*field)))
    }

    pub(crate) fn set_power_field(&self, field: PowerField, value: &str) {
        let mut forms = self.inner.forms.borrow_mut();
        if field == PowerField::Member {
            forms.power_member = value.to_owned();
        } else if let Some(slot) = forms
            .power_requirements
            .iter_mut()
            .find(|(f, _)| *f == field)
        {
            slot.1 = value.to_owned();
        }
        drop(forms);
        let typed = self.inner.sig.power_typed;
        typed.set(typed.peek(|n| n.wrapping_add(1)));
    }

    /// The text of `field` in the form.
    pub(crate) fn power_field(&self, field: PowerField) -> String {
        let forms = self.inner.forms.borrow();
        if field == PowerField::Member {
            return forms.power_member.clone();
        }
        forms
            .power_requirements
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }

    /// Saves the form. `confirmed` goes past a warning the user saw.
    pub fn save_power_levels(&self, confirmed: bool) {
        let Some((room, member)) = self.with_state(|s| {
            s.power_levels
                .as_ref()
                .map(|d| (d.room.clone(), d.member.clone()))
        }) else {
            return;
        };
        let draft = {
            let forms = self.inner.forms.borrow();
            PowerDraft {
                member: member.map(|m| (m, forms.power_member.clone())),
                requirements: forms.power_requirements.clone(),
            }
        };
        self.dispatch(Command::SavePowerLevels {
            room,
            draft,
            confirmed,
        });
    }

    /// Go back while the editor asks about a risky change: the keyboard starts on the way
    /// back, not on the red button, so Enter does not save the risky change by habit.
    pub(crate) fn power_focus(&self) -> Option<schnellui::scene::ComponentRef> {
        self.with_state(|s| {
            s.power_levels
                .as_ref()
                .is_some_and(|d| matches!(d.state, gacast_core::PowerDialogState::Confirm(_)))
        })
        .then(|| self.kept_ref(POWER_BACK))
    }

    pub fn dismiss_power_warning(&self) {
        self.dispatch(Command::DismissPowerWarning);
    }

    pub(crate) fn power_key(&self) -> Option<PowerKey> {
        let (dialog, member_name) = self.with_state(|s| {
            let d = s.power_levels.clone()?;
            let name = d.member.as_ref().map(|m| {
                s.members
                    .as_ref()
                    .filter(|(r, _)| *r == d.room)
                    .and_then(|(_, list)| list.iter().find(|x| x.user == *m))
                    .and_then(|x| x.name.clone())
                    .unwrap_or_else(|| m.as_str().to_owned())
            });
            Some((d, name))
        })?;
        let role = dialog.member.as_ref().map(|_| {
            let forms = self.inner.forms.borrow();
            let typed = forms.power_member.trim().parse::<i64>().ok();
            match typed {
                Some(level) if !forms.power_custom => Role::of(level),
                _ => Role::Custom(typed.unwrap_or(0)),
            }
        });
        let forms = self.inner.forms.borrow();
        Some(PowerKey {
            dialog,
            role,
            member_name,
            rules_open: forms.power_rules_open,
            custom: forms.power_custom_fields.clone(),
            open: forms.power_open,
        })
    }
}
