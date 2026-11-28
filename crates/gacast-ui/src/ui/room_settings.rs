//! The room settings dialog of the open room: opening and closing it, what it shows, and the
//! changes its controls send.

use gacast_core::{Command, RoomId, RoomSettingsPanel, SettingChange, SettingsField};

use super::Ui;

/// A page of the room settings dialog. The dialog shows one page at a time under a row of
/// tabs: all the settings at once were taller than a 700 px window, and the scroll area cut
/// a row in half at its foot.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RoomSettingsPage {
    /// The name, the topic and the picture.
    #[default]
    General,
    /// Who can join and who can read the history.
    Access,
    /// The addresses and the room directory.
    Addresses,
    /// Encryption and the user's own notifications. A space has no messages, so no such page.
    Messages,
}

impl RoomSettingsPage {
    /// The pages of the dialog of a space (`space`) or a room, in the order of the tabs.
    pub(crate) fn of(space: bool) -> &'static [RoomSettingsPage] {
        use RoomSettingsPage::{Access, Addresses, General, Messages};
        if space {
            &[General, Access, Addresses]
        } else {
            &[General, Access, Addresses, Messages]
        }
    }

    /// The catalog id of the page's tab.
    pub(crate) fn label_id(self) -> &'static str {
        match self {
            RoomSettingsPage::General => "room_settings.page.general",
            RoomSettingsPage::Access => "room_settings.page.access",
            RoomSettingsPage::Addresses => "room_settings.page.addresses",
            RoomSettingsPage::Messages => "room_settings.page.messages",
        }
    }

    /// The kept reference key of the page's tab, so the tab keeps the keyboard when the dialog
    /// is built again on the page it opened.
    pub(crate) fn focus_key(self) -> &'static str {
        match self {
            RoomSettingsPage::General => "room-settings/tab/general",
            RoomSettingsPage::Access => "room-settings/tab/access",
            RoomSettingsPage::Addresses => "room-settings/tab/addresses",
            RoomSettingsPage::Messages => "room-settings/tab/messages",
        }
    }
}

/// What the user typed into the dialog and has not saved. `None` shows the room's value.
#[derive(Debug, Default)]
pub(crate) struct RoomSettingsDrafts {
    /// The page that shows. Opening the dialog starts on the first.
    pub page: RoomSettingsPage,
    /// A tab was picked: the dialog built again gives the keyboard back to it.
    pub tab_focus: bool,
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
    /// The name and the topic last sent, so leaving a field whose words the server refused
    /// does not send them again. Enter does.
    pub sent: (Option<String>, Option<String>),
    /// The name (`true`) or the topic field has the keyboard, so the dialog built again
    /// gives it back.
    pub editing: Option<bool>,
    /// The fields that had a change on its way when the dialog was last looked at.
    pub was_saving: Vec<SettingsField>,
    /// The fields whose last change went through, so their section says Saved until the
    /// next change starts or fails.
    pub saved: Vec<SettingsField>,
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
    /// The fields whose last change went through (see [`RoomSettingsDrafts::saved`]).
    pub saved: Vec<SettingsField>,
    /// The page that shows.
    pub page: RoomSettingsPage,
}

impl Ui {
    /// Opens the settings dialog of the open room, with nothing typed.
    pub fn open_room_settings(&self) {
        let Some(room) = self.inner.timeline_room.borrow().clone() else {
            return;
        };
        self.open_room_settings_of(&room);
    }

    /// Opens the settings dialog of `room`, open or not, with nothing typed: a room's menu
    /// in the room list has it as its header's menu does.
    pub fn open_room_settings_of(&self, room: &RoomId) {
        *self.inner.room_settings_drafts.borrow_mut() = RoomSettingsDrafts::default();
        self.dispatch(Command::OpenRoomSettings { room: room.clone() });
    }

    /// Opens the settings dialog of the space `space`, with nothing typed.
    pub fn open_space_settings(&self, space: &RoomId) {
        self.open_room_settings_of(space);
    }

    /// Closes the settings dialog with Done, Escape or a click beside it. A name or topic
    /// still being typed is saved as if its field had lost the keyboard: every setting of the
    /// dialog saves on its own, so no way out drops an edit.
    pub fn close_room_settings(&self) {
        // A field whose change failed is not sent again on the way out: while one has, the
        // button reads Discard and close, and the typed words go with the dialog.
        let (name_failed, topic_failed) = self.with_state(|s| {
            s.room_settings.as_ref().map_or((false, false), |p| {
                (
                    p.errors.contains_key(&gacast_core::SettingsField::Name),
                    p.errors.contains_key(&gacast_core::SettingsField::Topic),
                )
            })
        });
        if !name_failed {
            self.save_room_field(true, false);
        }
        if !topic_failed {
            self.save_room_field(false, false);
        }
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

    /// Sends the typed name and topic that the room does not have yet: what closing the
    /// dialog does for a field that still has the keyboard.
    pub fn save_room_drafts(&self) {
        self.save_room_field(true, false);
        self.save_room_field(false, false);
    }

    /// The keyboard went into the name (`name`) or the topic field, or left it: then it saves.
    pub(crate) fn room_field_focus(&self, name: bool, inside: bool) {
        if inside {
            self.edit_room_settings(|d| d.editing = Some(name));
            return;
        }
        self.edit_room_settings(|d| {
            if d.editing == Some(name) {
                d.editing = None;
            }
        });
        self.save_room_field(name, false);
    }

    /// The kept reference of the room settings field that had the keyboard, so the dialog
    /// built again while it is typed in gives the keyboard back to it. After a tab was picked
    /// it is that tab, once: the page under it is new, and the keyboard was on the tab.
    pub(crate) fn room_settings_focus(&self) -> Option<schnellui::scene::ComponentRef> {
        let (editing, tab) = {
            let mut drafts = self.inner.room_settings_drafts.borrow_mut();
            let tab = std::mem::take(&mut drafts.tab_focus).then_some(drafts.page);
            (drafts.editing, tab)
        };
        if let Some(editing) = editing {
            return Some(self.kept_ref(if editing {
                "room-settings/name"
            } else {
                "room-settings/topic"
            }));
        }
        tab.map(|page| self.kept_ref(page.focus_key()))
    }

    /// Shows `page` of the settings dialog. A name or topic typed on the page that goes away
    /// saves first, as when the keyboard leaves its field.
    pub(crate) fn show_room_settings_page(&self, page: RoomSettingsPage) {
        self.save_room_drafts();
        self.edit_room_settings(|d| {
            // The shown tab picked again builds nothing, so it hands no keyboard back later.
            d.tab_focus = d.page != page;
            d.page = page;
            d.editing = None;
            d.spaces_open = false;
        });
    }

    /// The keyboard went into the part of the dialog for `field`, or into one that is for no
    /// setting of the room: the name or the topic, when that is not where it went, has lost it
    /// and saves.
    pub(crate) fn room_settings_entered(&self, field: Option<gacast_core::SettingsField>) {
        if field != Some(gacast_core::SettingsField::Name) {
            self.save_room_field(true, false);
        }
        if field != Some(gacast_core::SettingsField::Topic) {
            self.save_room_field(false, false);
        }
    }

    /// Sends what was typed into the name (`name`) or the topic field, when the room does not
    /// have it yet and it is not on its way already. Enter in the field sends it (`retry`),
    /// and so does the field losing the keyboard, unless the server refused these very words:
    /// every other setting of the dialog saves on its own too.
    pub fn save_room_field(&self, name: bool, retry: bool) {
        let field = if name {
            gacast_core::SettingsField::Name
        } else {
            gacast_core::SettingsField::Topic
        };
        let (unsaved, (saving, refused)) = (
            self.room_drafts_unsaved(),
            self.with_state(|s| {
                s.room_settings.as_ref().map_or((false, false), |p| {
                    (p.saving.contains(&field), p.errors.contains_key(&field))
                })
            }),
        );
        if saving || !(if name { unsaved.0 } else { unsaved.1 }) {
            return;
        }
        let (draft, sent) = {
            let drafts = self.inner.room_settings_drafts.borrow();
            if name {
                (drafts.name.clone(), drafts.sent.0.clone())
            } else {
                (drafts.topic.clone(), drafts.sent.1.clone())
            }
        };
        let Some(draft) = draft else { return };
        if refused && !retry && sent.as_ref() == Some(&draft) {
            return;
        }
        self.edit_room_settings(|d| {
            if name {
                d.sent.0 = Some(draft.clone());
            } else {
                d.sent.1 = Some(draft.clone());
            }
        });
        self.change_room_setting(if name {
            SettingChange::Name(draft)
        } else {
            SettingChange::Topic(draft)
        });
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
        // A field that was saving and no longer is, with no refusal, went through. Core
        // keeps no record of that, so the dialog notes it here as it watches the fields.
        let saved = {
            let mut drafts = self.inner.room_settings_drafts.borrow_mut();
            let done: Vec<SettingsField> = drafts
                .was_saving
                .iter()
                .copied()
                .filter(|f| !panel.saving.contains(f) && !panel.errors.contains_key(f))
                .collect();
            drafts
                .saved
                .retain(|f| !panel.saving.contains(f) && !panel.errors.contains_key(f));
            for field in done {
                if !drafts.saved.contains(&field) {
                    drafts.saved.push(field);
                }
            }
            drafts.was_saving = panel.saving.iter().copied().collect();
            drafts.saved.clone()
        };
        Some(RoomSettingsKey {
            saved,
            page: self.inner.room_settings_drafts.borrow().page,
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
