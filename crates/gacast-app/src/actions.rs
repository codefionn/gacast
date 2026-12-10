//! What the shell outside the window can ask of gacast: the tray menu, the
//! taskbar jump list, the dock menu, a desktop file action, or a later start
//! with `--action`. All of them end up here.

use gacast_core::{AppState, Command, Membership, RoomId, RoomSummary};
use gacast_ui::Ui;
use schnellui::{RedrawSignal, WindowRequest};

/// The argument a later start passes an action with.
pub const ACTION_ARG: &str = "--action";

/// One thing to do, by its id on a command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellAction {
    /// `open`: show the window and bring it to the front.
    Open,
    /// `quit`: end gacast.
    Quit,
    /// `toggle-mute`: mute or unmute the microphone in the call.
    ToggleMute,
    /// `toggle-deafen`: turn the call sound off or back on.
    ToggleDeafen,
    /// `leave-call`: leave the call.
    LeaveCall,
    /// `join:<room id>`: join the call of a voice room the user is in.
    Join(RoomId),
}

impl ShellAction {
    /// The action with this id, `None` for an unknown one.
    pub fn parse(id: &str) -> Option<Self> {
        Some(match id {
            "open" => Self::Open,
            "quit" => Self::Quit,
            "toggle-mute" => Self::ToggleMute,
            "toggle-deafen" => Self::ToggleDeafen,
            "leave-call" => Self::LeaveCall,
            _ => Self::Join(RoomId::new(id.strip_prefix("join:")?.to_owned()).ok()?),
        })
    }

    /// The id `parse` reads back.
    pub fn id(&self) -> String {
        match self {
            Self::Open => "open".into(),
            Self::Quit => "quit".into(),
            Self::ToggleMute => "toggle-mute".into(),
            Self::ToggleDeafen => "toggle-deafen".into(),
            Self::LeaveCall => "leave-call".into(),
            Self::Join(room) => format!("join:{room}"),
        }
    }

    /// The message a later start sends the running gacast: nothing to bring
    /// up the window, else the action.
    pub fn message(action: Option<&Self>) -> Vec<String> {
        action.map_or_else(Vec::new, |a| vec![ACTION_ARG.to_owned(), a.id()])
    }

    /// The action in a later start's message. An empty message opens the
    /// window; one that makes no sense does nothing.
    pub fn from_message(message: &[String]) -> Option<Self> {
        match message {
            [] => Some(Self::Open),
            [flag, id] if flag == ACTION_ARG => Self::parse(id),
            _ => None,
        }
    }
}

/// Whether `room` is a voice room the user joined, so its call may start
/// from outside the window.
pub(crate) fn joinable(s: &AppState, room: &RoomId) -> bool {
    s.rooms
        .iter()
        .any(|r| r.id == *room && is_voice_room_joined(r))
}

/// Whether the user is in this room and it is made for calls.
pub(crate) fn is_voice_room_joined(room: &RoomSummary) -> bool {
    room.is_call && room.membership == Membership::Joined
}

/// Does `action`. Actions on a call do nothing without one; joining a room
/// the user is not in, or that has no calls, does nothing either.
pub(crate) fn perform(ui: &Ui, redraw: &RedrawSignal, action: &ShellAction) {
    let call = ui.with_state(|s| {
        s.active_call
            .as_ref()
            .map(|c| (c.room.clone(), c.muted, c.deafened))
    });
    match action {
        ShellAction::Open => {
            redraw.request_window(WindowRequest::Show);
            redraw.request_focus();
        }
        ShellAction::Quit => redraw.request_window(WindowRequest::Quit),
        ShellAction::ToggleMute => {
            if let Some((_, muted, _)) = call {
                ui.dispatch(Command::SetMuted(!muted));
            }
        }
        ShellAction::ToggleDeafen => {
            if let Some((_, _, deafened)) = call {
                ui.dispatch(Command::SetDeafened(!deafened));
            }
        }
        ShellAction::LeaveCall => {
            if call.is_some() {
                ui.dispatch(Command::LeaveCall);
            }
        }
        ShellAction::Join(room) => {
            if call.is_some_and(|(here, ..)| here == *room) {
                return;
            }
            if ui.with_state(|s| joinable(s, room)) {
                ui.dispatch(Command::JoinCall { room: room.clone() });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_read_back() {
        let room = RoomId::new("!lounge:example.org".to_owned()).unwrap();
        for action in [
            ShellAction::Open,
            ShellAction::Quit,
            ShellAction::ToggleMute,
            ShellAction::ToggleDeafen,
            ShellAction::LeaveCall,
            ShellAction::Join(room.clone()),
        ] {
            assert_eq!(ShellAction::parse(&action.id()), Some(action));
        }
        assert_eq!(ShellAction::Join(room).id(), "join:!lounge:example.org");
        assert_eq!(ShellAction::parse("join:not a room"), None);
        assert_eq!(ShellAction::parse("dance"), None);
    }

    #[test]
    fn messages_carry_the_action_or_nothing() {
        assert_eq!(ShellAction::message(None), Vec::<String>::new());
        let message = ShellAction::message(Some(&ShellAction::ToggleMute));
        assert_eq!(message, ["--action", "toggle-mute"]);
        assert_eq!(
            ShellAction::from_message(&message),
            Some(ShellAction::ToggleMute)
        );
        assert_eq!(ShellAction::from_message(&[]), Some(ShellAction::Open));
        assert_eq!(ShellAction::from_message(&["--evil".into()]), None);
    }
}
