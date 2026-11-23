//! The room settings dialog of the open room: opening and closing it, what it shows, and the
//! changes its controls send.

use gacast_core::{Command, RoomId, RoomSettingsPanel, SettingChange};

use super::Ui;

/// What the user typed into the dialog and has not saved. `None` shows the room's value.
#[derive(Debug, Default)]
pub(crate) struct RoomSettingsDrafts {
    pub name: Option<String>,
    pub topic: Option<String>,
    /// The local part of a new address.
    pub alias: String,
    /// The space the restricted join rule names, picked before the rule is chosen.
    pub space: Option<RoomId>,
    /// The space dropdown is open.
    pub spaces_open: bool,
    /// How often an edit was undone. The dialog is built again each time, so its field
    /// shows the room's value again.
    pub undone: u64,
}

/// The room settings dialog: the settings, the per-field state, and what the join rule
/// choice offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RoomSettingsKey {
    pub panel: RoomSettingsPanel,
    /// The user's joined spaces, for the restricted join rule.
    pub spaces: Vec<(RoomId, String)>,
    /// The space the dropdown shows.
    pub space: Option<RoomId>,
    pub spaces_open: bool,
    /// Counts undone edits, so an undo builds the dialog again.
    pub undone: u64,
    /// The server has room versions with the knock and the restricted join rule.
    pub knock: bool,
    pub restricted: bool,
    /// The room's own notification mode, `None` when it follows the account default.
    pub notify_mode: Option<gacast_core::NotificationMode>,
    /// The pixels of the room's picture are in, so the dialog shows it once they come.
    pub avatar_ready: bool,
}

/// The foot of the room settings dialog: what it says and offers follows the typing in its
/// own region, so the field being typed in keeps the keyboard.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RoomSettingsFootKey {
    /// The settings are not there yet: Cancel is the way out.
    pub loading: bool,
    /// The name and the topic hold typed words the room does not have yet.
    pub unsaved: (bool, bool),
    /// Something typed is not on its way yet, so Save has work to do.
    pub idle: bool,
}

impl Ui {
    /// The foot of the open room settings dialog, `None` while it is closed.
    pub(crate) fn room_settings_foot_key(&self) -> Option<RoomSettingsFootKey> {
        let (loading, saving) = self.with_state(|s| {
            let panel = s.room_settings.as_ref().filter(|p| p.open)?;
            Some((panel.settings.is_none(), panel.saving.clone()))
        })?;
        let unsaved = self.room_drafts_unsaved();
        let idle = (unsaved.0 && !saving.contains(&gacast_core::SettingsField::Name))
            || (unsaved.1 && !saving.contains(&gacast_core::SettingsField::Topic));
        Some(RoomSettingsFootKey {
            loading,
            unsaved,
            idle,
        })
    }

    /// Opens the settings dialog of the open room, with nothing typed.
    pub fn open_room_settings(&self) {
        let Some(room) = self.inner.timeline_room.borrow().clone() else {
            return;
        };
        *self.inner.room_settings_drafts.borrow_mut() = RoomSettingsDrafts::default();
        self.inner.sig.room_drafts_changed.set((false, false));
        self.dispatch(Command::OpenRoomSettings { room });
    }

    /// Opens the settings dialog of the space `space`, with nothing typed.
    pub fn open_space_settings(&self, space: &RoomId) {
        *self.inner.room_settings_drafts.borrow_mut() = RoomSettingsDrafts::default();
        self.inner.sig.room_drafts_changed.set((false, false));
        self.dispatch(Command::OpenRoomSettings {
            room: space.clone(),
        });
    }

    /// Changes whether the name or topic draft differs from the room's, so its Save button
    /// follows.
    pub(crate) fn mark_room_draft(&self, f: impl FnOnce(&mut (bool, bool))) {
        let sig = self.inner.sig.room_drafts_changed;
        let mut next = sig.peek(|v| *v);
        f(&mut next);
        if sig.peek(|v| *v) != next {
            sig.set(next);
        }
    }

    /// Closes the settings dialog. A name or topic typed and not saved goes with it, so the
    /// dialog never drops an edit when it closes this way; a change on its way still goes.
    pub fn close_room_settings(&self) {
        self.save_room_drafts();
        self.dispatch(Command::CloseRoomSettings);
    }

    /// Whether the name and the topic hold typed words the room does not have. Read afresh
    /// from the drafts and the room, so a saved draft stops counting once the room has it.
    pub(crate) fn room_drafts_unsaved(&self) -> (bool, bool) {
        let drafts = self.inner.room_settings_drafts.borrow();
        self.with_state(|s| {
            let Some(settings) = s.room_settings.as_ref().and_then(|p| p.settings.as_ref()) else {
                return (false, false);
            };
            (
                drafts.name.as_ref().is_some_and(|n| *n != settings.name),
                drafts.topic.as_ref().is_some_and(|t| *t != settings.topic),
            )
        })
    }

    /// Sends the typed name and topic that the room does not have yet and are not on their
    /// way already: the footer's Save.
    pub fn save_room_drafts(&self) {
        let (name, topic) = self.room_drafts_unsaved();
        let saving = self.with_state(|s| {
            s.room_settings
                .as_ref()
                .map(|p| p.saving.clone())
                .unwrap_or_default()
        });
        if name && !saving.contains(&gacast_core::SettingsField::Name) {
            self.save_room_name();
        }
        if topic && !saving.contains(&gacast_core::SettingsField::Topic) {
            self.save_room_topic();
        }
    }

    /// Drops the typed name and topic, so the fields show the room's again: the footer's
    /// Discard.
    pub(crate) fn discard_room_drafts(&self) {
        let (name, topic) = self.room_drafts_unsaved();
        if name {
            self.undo_room_draft(true);
        }
        if topic {
            self.undo_room_draft(false);
        }
    }

    /// Escape or a click beside the dialog: it closes and what was not saved is dropped.
    pub fn dismiss_room_settings(&self) {
        self.dispatch(Command::CloseRoomSettings);
    }

    /// Sends `change` for the room of the settings dialog. Core drops one the user's power
    /// level does not allow.
    pub fn change_room_setting(&self, change: SettingChange) {
        let Some(room) = self.with_state(|s| s.room_settings.as_ref().map(|p| p.room.clone()))
        else {
            return;
        };
        self.dispatch(Command::ChangeRoomSetting { room, change });
    }

    /// Saves the name typed into the dialog.
    pub fn save_room_name(&self) {
        let name = self.inner.room_settings_drafts.borrow().name.clone();
        if let Some(name) = name {
            self.change_room_setting(SettingChange::Name(name));
        }
    }

    /// Saves the topic typed into the dialog.
    pub fn save_room_topic(&self) {
        let topic = self.inner.room_settings_drafts.borrow().topic.clone();
        if let Some(topic) = topic {
            self.change_room_setting(SettingChange::Topic(topic));
        }
    }

    /// Drops what was typed into the name (`name`) or the topic field, so the field shows the
    /// room's value again. For an edit the server refused.
    pub(crate) fn undo_room_draft(&self, name: bool) {
        self.edit_room_settings(|d| {
            if name {
                d.name = None;
            } else {
                d.topic = None;
            }
            d.undone += 1;
        });
        self.mark_room_draft(|c| {
            if name {
                c.0 = false;
            } else {
                c.1 = false;
            }
        });
    }

    /// Makes the address typed into the dialog and adds it to the room.
    pub fn add_room_alias(&self) {
        let local = self.inner.room_settings_drafts.borrow().alias.clone();
        self.change_room_setting(SettingChange::AddAlias(local));
    }

    /// Asks for a new picture of the room through the system's file dialog.
    pub fn pick_room_avatar(&self) {
        let Some((room, space)) =
            self.with_state(|s| s.room_settings.as_ref().map(|p| (p.room.clone(), p.space)))
        else {
            return;
        };
        self.dispatch(Command::PickRoomAvatar {
            room,
            title: self.t(if space {
                "room_settings.avatar_pick_space"
            } else {
                "room_settings.avatar_pick"
            }),
        });
    }

    /// Shows or hides the warning before encryption goes on.
    pub fn ask_room_encryption(&self, ask: bool) {
        self.dispatch(Command::AskRoomEncryption { ask });
    }

    /// Changes one draft of the dialog.
    pub(crate) fn edit_room_settings(&self, edit: impl FnOnce(&mut RoomSettingsDrafts)) {
        edit(&mut self.inner.room_settings_drafts.borrow_mut());
    }

    /// The space the dialog offers for the restricted join rule: the one picked, else the
    /// one the rule names, else the first space.
    fn settings_space(
        &self,
        panel: &RoomSettingsPanel,
        spaces: &[(RoomId, String)],
    ) -> Option<RoomId> {
        if let Some(picked) = self.inner.room_settings_drafts.borrow().space.clone() {
            return Some(picked);
        }
        if let Some(gacast_core::JoinRule::Restricted(Some(space))) =
            panel.settings.as_ref().map(|s| &s.join_rule)
        {
            return Some(space.clone());
        }
        spaces.first().map(|(id, _)| id.clone())
    }

    /// The settings dialog that shows.
    pub(crate) fn room_settings_key(&self) -> Option<RoomSettingsKey> {
        let (panel, spaces, knock, restricted, notify_mode, avatar_ready) =
            self.with_state(|s| {
                let panel = s.room_settings.clone().filter(|p| p.open)?;
                let spaces = s
                    .spaces
                    .iter()
                    // A space cannot let in the members of itself.
                    .filter(|sp| sp.id != panel.room)
                    .map(|sp| (sp.id.clone(), sp.name.clone()))
                    .collect::<Vec<_>>();
                let mode = gacast_core::room_mode(s, &panel.room);
                let ready = panel
                    .settings
                    .as_ref()
                    .and_then(|settings| settings.avatar.as_ref())
                    .is_some_and(|mxc| {
                        matches!(s.avatars.get(mxc), Some(gacast_core::MediaState::Ready(_)))
                    });
                Some((
                    panel,
                    spaces,
                    s.server_knock,
                    s.server_restricted,
                    mode,
                    ready,
                ))
            })?;
        let space = self.settings_space(&panel, &spaces);
        Some(RoomSettingsKey {
            space,
            spaces_open: self.inner.room_settings_drafts.borrow().spaces_open,
            undone: self.inner.room_settings_drafts.borrow().undone,
            panel,
            spaces,
            knock,
            restricted,
            notify_mode,
            avatar_ready,
        })
    }
}
