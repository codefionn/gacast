//! The settings of the open room: what the room settings dialog shows, which of its controls
//! the user's power level allows, and the per-field saving and error state.
//!
//! The adapter reports the settings as [`RoomSettings`] when a room opens and whenever its
//! state changes. Each change the user makes goes out as one [`SettingChange`]; core checks
//! it against the power flags first, so a control the user may not use never sends.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::{Message, RoomId, alias_is_well_formed};

/// Who may join the room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinRule {
    /// Only people who were invited.
    Invite,
    /// Anyone.
    Public,
    /// People can ask, and members let them in.
    Knock,
    /// Members of the space `0` can join. `None` when the rule names no room.
    Restricted(Option<RoomId>),
    /// A rule gacast does not offer (private, knock_restricted, a custom one). It can be read
    /// but not chosen.
    Other,
}

/// Who can read the room's history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryVisibility {
    /// Members, all of it, also from before they joined.
    Shared,
    /// Members, from when they were invited.
    Invited,
    /// Members, from when they joined.
    Joined,
    /// Anyone, members or not.
    WorldReadable,
}

/// Which settings the user's power level allows to change: one flag per state event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SettingsPower {
    pub name: bool,
    pub topic: bool,
    pub avatar: bool,
    pub join_rule: bool,
    pub history: bool,
    /// `m.room.canonical_alias`: the main address and the other addresses.
    pub aliases: bool,
    pub encryption: bool,
    /// Publishing to the room directory. Servers check the power for
    /// `m.room.canonical_alias` here too.
    pub directory: bool,
}

/// The settings of one room as the adapter last read them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomSettings {
    pub name: String,
    pub topic: String,
    /// The `mxc` URI of the room's picture.
    pub avatar: Option<String>,
    pub join_rule: JoinRule,
    pub history: HistoryVisibility,
    /// The main address, `#local:server`.
    pub canonical_alias: Option<String>,
    /// The other addresses.
    pub alt_aliases: Vec<String>,
    pub encrypted: bool,
    /// Whether the room is in the server's room directory. `None` when this report does not
    /// say, so core keeps what it knew.
    pub published: Option<bool>,
    /// The user's server, which new addresses are made on.
    pub server: String,
    pub power: SettingsPower,
}

impl RoomSettings {
    /// Every address of the room, the main one first.
    #[must_use]
    pub fn aliases(&self) -> Vec<String> {
        let mut all: Vec<String> = self.canonical_alias.iter().cloned().collect();
        for a in &self.alt_aliases {
            if !all.contains(a) {
                all.push(a.clone());
            }
        }
        all
    }

    fn allowed(&self, field: SettingsField) -> bool {
        let p = &self.power;
        match field {
            SettingsField::Name => p.name,
            SettingsField::Topic => p.topic,
            SettingsField::Avatar => p.avatar,
            SettingsField::JoinRule => p.join_rule,
            SettingsField::History => p.history,
            SettingsField::Aliases => p.aliases,
            SettingsField::Encryption => p.encryption && !self.encrypted,
            SettingsField::Directory => p.directory,
        }
    }
}

/// One control of the room settings dialog, for its saving and error state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SettingsField {
    Name,
    Topic,
    Avatar,
    JoinRule,
    History,
    Aliases,
    Encryption,
    Directory,
}

/// One change to a room's settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingChange {
    Name(String),
    Topic(String),
    /// A new picture from this file, or none.
    Avatar(Option<PathBuf>),
    JoinRule(JoinRule),
    History(HistoryVisibility),
    /// Makes the address `#local:server` on the user's server through the room directory
    /// and adds it to the room's other addresses. The UI sends the local part; core makes it
    /// the full address before the adapter gets it.
    AddAlias(String),
    /// Takes the address out of the room's addresses and out of the room directory.
    RemoveAlias(String),
    /// Makes one of the room's addresses the main one, or leaves it with none.
    SetCanonical(Option<String>),
    /// Turns encryption on. There is no way back.
    EnableEncryption,
    /// Lists the room in the server's room directory, or takes it out.
    Published(bool),
}

impl SettingChange {
    /// The control the change belongs to.
    #[must_use]
    pub fn field(&self) -> SettingsField {
        match self {
            SettingChange::Name(_) => SettingsField::Name,
            SettingChange::Topic(_) => SettingsField::Topic,
            SettingChange::Avatar(_) => SettingsField::Avatar,
            SettingChange::JoinRule(_) => SettingsField::JoinRule,
            SettingChange::History(_) => SettingsField::History,
            SettingChange::AddAlias(_)
            | SettingChange::RemoveAlias(_)
            | SettingChange::SetCanonical(_) => SettingsField::Aliases,
            SettingChange::EnableEncryption => SettingsField::Encryption,
            SettingChange::Published(_) => SettingsField::Directory,
        }
    }
}

/// The room settings of the open room, and the dialog over them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomSettingsPanel {
    pub room: RoomId,
    /// `None` until the adapter reports them.
    pub settings: Option<RoomSettings>,
    /// The dialog shows.
    pub open: bool,
    /// The dialog was opened for a space from its menu, not for the open room.
    pub space: bool,
    /// The fields with a change on its way.
    pub saving: BTreeSet<SettingsField>,
    /// Why the last change of a field failed, or what core found wrong with it.
    pub errors: BTreeMap<SettingsField, Message>,
    /// The warning before encryption is turned on shows.
    pub confirm_encryption: bool,
}

impl RoomSettingsPanel {
    fn new(room: RoomId) -> Self {
        Self {
            room,
            settings: None,
            open: false,
            space: false,
            saving: BTreeSet::new(),
            errors: BTreeMap::new(),
            confirm_encryption: false,
        }
    }

    /// The user may change `field` now: the power level allows it and no change of it is on
    /// its way.
    #[must_use]
    pub fn can_change(&self, field: SettingsField) -> bool {
        !self.saving.contains(&field) && self.settings.as_ref().is_some_and(|s| s.allowed(field))
    }

    /// The user's power level allows `field`, whether or not a change is on its way.
    #[must_use]
    pub fn allowed(&self, field: SettingsField) -> bool {
        self.settings.as_ref().is_some_and(|s| s.allowed(field))
    }
}

/// Opens the dialog for `room`, which is a space when `space` says so.
pub(crate) fn open(panel: &mut Option<RoomSettingsPanel>, room: &RoomId, space: bool) {
    match panel {
        Some(p) if p.room == *room => {
            p.open = true;
            p.errors.clear();
            p.confirm_encryption = false;
        }
        _ => {
            let mut p = RoomSettingsPanel::new(room.clone());
            p.open = true;
            p.space = space;
            *panel = Some(p);
        }
    }
}

pub(crate) fn close(panel: &mut Option<RoomSettingsPanel>) {
    if let Some(p) = panel {
        p.open = false;
        p.confirm_encryption = false;
    }
}

/// Shows or hides the encryption warning, where the user may turn encryption on.
pub(crate) fn ask_encryption(panel: &mut Option<RoomSettingsPanel>, ask: bool) -> bool {
    match panel {
        Some(p) if p.open && (!ask || p.can_change(SettingsField::Encryption)) => {
            if p.confirm_encryption == ask {
                return false;
            }
            p.confirm_encryption = ask;
            true
        }
        _ => false,
    }
}

/// Checks `change` for `room`, marks its field as saving, and returns the change the adapter
/// must make. `None` when the user may not make it, when it changes nothing, or when it is
/// malformed (then the field shows why).
pub(crate) fn prepare(
    panel: &mut Option<RoomSettingsPanel>,
    room: &RoomId,
    change: &SettingChange,
    server_restricted: bool,
) -> Option<SettingChange> {
    let p = panel.as_mut().filter(|p| p.room == *room)?;
    let field = change.field();
    if !p.can_change(field) {
        return None;
    }
    let s = p.settings.as_ref()?;
    let out = match change {
        SettingChange::Name(name) => {
            let name = name.trim();
            (name != s.name).then(|| SettingChange::Name(name.to_owned()))
        }
        SettingChange::Topic(topic) => {
            let topic = topic.trim();
            (topic != s.topic).then(|| SettingChange::Topic(topic.to_owned()))
        }
        SettingChange::Avatar(None) => s.avatar.is_some().then(|| change.clone()),
        SettingChange::Avatar(Some(_)) => Some(change.clone()),
        SettingChange::JoinRule(rule) => match rule {
            JoinRule::Other | JoinRule::Restricted(None) => None,
            JoinRule::Restricted(Some(_)) if !server_restricted => None,
            rule if *rule == s.join_rule => None,
            _ => Some(change.clone()),
        },
        SettingChange::History(h) => (*h != s.history).then(|| change.clone()),
        SettingChange::AddAlias(local) => {
            let local = local.trim().trim_start_matches('#');
            if !alias_is_well_formed(local) {
                p.errors
                    .insert(field, Message::new("room_settings.alias_invalid"));
                return None;
            }
            let full = format!("#{local}:{}", s.server);
            (!s.aliases().contains(&full)).then_some(SettingChange::AddAlias(full))
        }
        SettingChange::RemoveAlias(alias) => s.aliases().contains(alias).then(|| change.clone()),
        SettingChange::SetCanonical(alias) => match alias {
            _ if *alias == s.canonical_alias => None,
            Some(a) if !s.aliases().contains(a) => None,
            _ => Some(change.clone()),
        },
        SettingChange::EnableEncryption => {
            p.confirm_encryption = false;
            Some(change.clone())
        }
        SettingChange::Published(on) => (s.published != Some(*on)).then(|| change.clone()),
    }?;
    p.saving.insert(field);
    p.errors.remove(&field);
    Some(out)
}

/// The adapter read `settings` for `room`. A report for another room replaces the panel
/// unless its dialog is open.
pub(crate) fn changed(
    panel: &mut Option<RoomSettingsPanel>,
    room: &RoomId,
    mut settings: RoomSettings,
) -> bool {
    match panel {
        Some(p) if p.room == *room => {
            if settings.published.is_none() {
                settings.published = p.settings.as_ref().and_then(|s| s.published);
            }
            if p.settings.as_ref() == Some(&settings) {
                return false;
            }
            p.settings = Some(settings);
            true
        }
        Some(p) if p.open => false,
        _ => {
            let mut p = RoomSettingsPanel::new(room.clone());
            p.settings = Some(settings);
            *panel = Some(p);
            true
        }
    }
}

/// A change of `field` in `room` went through, or failed with `error`.
pub(crate) fn saved(
    panel: &mut Option<RoomSettingsPanel>,
    room: &RoomId,
    field: SettingsField,
    error: Option<Message>,
) -> bool {
    let Some(p) = panel.as_mut().filter(|p| p.room == *room) else {
        return false;
    };
    p.saving.remove(&field);
    match error {
        Some(e) => {
            p.errors.insert(field, e);
        }
        None => {
            p.errors.remove(&field);
        }
    }
    true
}
