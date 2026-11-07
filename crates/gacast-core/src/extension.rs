//! Extension state as the UI sees it. The host (gacast-ext) lives elsewhere and core knows
//! nothing about the VM; the app turns host reports into the events that fill these types.

use crate::id::RoomId;
use crate::message::Message;

/// A capability an extension can ask for. The set is versioned by the extension API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Capability {
    /// Read new text messages in chosen rooms.
    MessagesRead,
    /// Send text messages in chosen rooms.
    MessagesSend,
    /// Show a panel.
    Panel,
    /// Keep data in the extension's own database.
    Storage,
    /// See who is in the calls of chosen rooms.
    CallsRead,
}

impl Capability {
    pub const ALL: [Self; 5] = [
        Self::MessagesRead,
        Self::MessagesSend,
        Self::Panel,
        Self::Storage,
        Self::CallsRead,
    ];

    /// The name used in manifests and in the grant table.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MessagesRead => "messages.read",
            Self::MessagesSend => "messages.send",
            Self::Panel => "panel",
            Self::Storage => "storage",
            Self::CallsRead => "calls.read",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == name)
    }

    /// Whether a grant names rooms. A grant of a scoped capability is one per room.
    #[must_use]
    pub const fn room_scoped(self) -> bool {
        matches!(
            self,
            Self::MessagesRead | Self::MessagesSend | Self::CallsRead
        )
    }
}

/// What an extension is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtStatus {
    Disabled,
    Running,
    /// The host or the app stopped it. The reason is a message (`ext.reason.slice`, the
    /// `ext.stop.*` ids, or an app error), translated inside the status line.
    Stopped(crate::message::Message),
    /// The manifest or the files are unusable. The reason is an `ext.invalid.*` message,
    /// translated inside the status line.
    Invalid(crate::message::Message),
}

/// One requested capability and what the user granted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityGrant {
    pub capability: Capability,
    /// For a room-scoped capability this is true exactly when `rooms` is not empty.
    pub granted: bool,
    pub rooms: Vec<RoomId>,
}

impl CapabilityGrant {
    #[must_use]
    pub const fn requested(capability: Capability) -> Self {
        Self {
            capability,
            granted: false,
            rooms: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub enabled: bool,
    pub status: ExtStatus,
    /// The capabilities the manifest asks for, in manifest order.
    pub capabilities: Vec<CapabilityGrant>,
    pub last_error: Option<Message>,
}

impl ExtensionInfo {
    /// Whether `capability` is granted, for `room` when it is room-scoped.
    #[must_use]
    pub fn has(&self, capability: Capability, room: Option<&RoomId>) -> bool {
        self.capabilities
            .iter()
            .find(|g| g.capability == capability)
            .is_some_and(|g| match room {
                Some(room) => g.rooms.contains(room),
                None => g.granted,
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelItem {
    Text(String),
    Button { id: String, label: String },
}

/// What a running extension with the `panel` grant shows. Plain text only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Panel {
    /// The extension id.
    pub extension: String,
    pub title: String,
    pub items: Vec<PanelItem>,
}
