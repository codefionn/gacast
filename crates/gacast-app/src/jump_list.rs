//! The menu of gacast's taskbar button (a jump list on Windows) or dock icon
//! (macOS): mute, deafen and leave while in a call, and the favourite voice
//! rooms to join.
//!
//! Windows starts gacast again for a chosen task, with `--action <id>`; the
//! new process hands the action to this one through the single instance
//! channel (see `AppHandle::on_instance_message`). macOS reports it in
//! process.

use gacast_ui::Ui;
use schnellui::platform::{JumpCategory, JumpList, JumpListEvent, JumpTask};
use schnellui::{App, JumpListController};

use crate::actions::{ACTION_ARG, ShellAction, perform};
use crate::tray::TrayState;

/// The jump list of a running app.
pub(crate) struct JumpMenu {
    controller: JumpListController,
    /// What a task's shortcut passes before `--action <id>`, such as the data
    /// folder.
    launch_args: Vec<String>,
}

impl JumpMenu {
    /// Fills the jump list or dock menu where the system has one.
    pub(crate) fn install(app: &mut App, ui: &Ui, launch_args: Vec<String>) -> Option<Self> {
        if !App::jump_list_supported() {
            return None;
        }
        let redraw = app.redraw_signal();
        app.on_jump_list_event({
            let ui = ui.clone();
            move |event| match event {
                JumpListEvent::Task(id) => {
                    if let Some(action) = ShellAction::parse(&id) {
                        perform(&ui, &redraw, &action);
                    }
                }
                JumpListEvent::Failed(error) => tracing::warn!("no jump list: {error}"),
            }
        });
        let menu = Self {
            controller: app.jump_list(),
            launch_args,
        };
        menu.refresh(ui);
        Some(menu)
    }

    /// Builds the list for what core says now; only a change reaches the
    /// system.
    pub(crate) fn refresh(&self, ui: &Ui) {
        let state = ui.with_state(TrayState::of);
        let words = Words::of(ui, &state);
        self.controller
            .set(jump_list(&state, &words, &self.launch_args));
    }
}

/// The list's words in the window's language.
pub(crate) struct Words {
    mute: String,
    deafen: String,
    leave: String,
    favourites: String,
    /// "Join the call in {room}" for each favourite, in order.
    join_in: Vec<String>,
}

impl Words {
    fn of(ui: &Ui, state: &TrayState) -> Self {
        let (muted, deafened) = state.call.as_ref().map_or((false, false), |c| (c.1, c.2));
        Self {
            mute: ui.t(if muted {
                "call.tip.unmute"
            } else {
                "call.tip.mute"
            }),
            deafen: ui.t(if deafened {
                "call.tip.undeafen"
            } else {
                "call.tip.deafen"
            }),
            leave: ui.t("call.leave"),
            favourites: ui.t("tray.favourites"),
            join_in: state
                .favourites
                .iter()
                .map(|(_, name, _)| ui.f("call.join_in", &[("room", &name.as_str())]))
                .collect(),
        }
    }
}

/// The list for `state`. A jump list shows no check marks, so the call tasks
/// say what they do: "Unmute microphone" while muted.
pub(crate) fn jump_list(state: &TrayState, words: &Words, launch_args: &[String]) -> JumpList {
    let mut args = launch_args.to_vec();
    args.push(ACTION_ARG.to_owned());
    let mut list = JumpList::new().launch_args(args);
    if state.call.is_some() {
        for (action, label) in [
            (ShellAction::ToggleMute, &words.mute),
            (ShellAction::ToggleDeafen, &words.deafen),
            (ShellAction::LeaveCall, &words.leave),
        ] {
            list = list.task(JumpTask::new(action.id(), label).running_only());
        }
    }
    let mut favourites = JumpCategory::new(&words.favourites);
    for ((room, name, _), tip) in state.favourites.iter().zip(&words.join_in) {
        favourites = favourites
            .task(JumpTask::new(ShellAction::Join(room.clone()).id(), name).description(tip));
    }
    list.category(favourites)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(n: usize) -> Words {
        Words {
            mute: "Unmute microphone".into(),
            deafen: "Turn off call sound".into(),
            leave: "Leave call".into(),
            favourites: "Favourite voice rooms".into(),
            join_in: (0..n).map(|i| format!("Join the call in {i}")).collect(),
        }
    }

    fn room(id: &str) -> gacast_core::RoomId {
        gacast_ui::fixtures::room_id(id)
    }

    #[test]
    fn without_a_call_only_the_favourites_show() {
        let state = TrayState {
            call: None,
            favourites: vec![(room("a"), "Lounge".into(), false)],
        };
        let list = jump_list(&state, &words(1), &[]);
        assert!(list.tasks().is_empty());
        assert_eq!(list.launch_arguments(), ["--action"]);
        let category = &list.categories()[0];
        assert_eq!(category.title(), "Favourite voice rooms");
        let task = &category.tasks()[0];
        assert_eq!(task.id(), "join:!a:synapse.test");
        assert_eq!(task.label(), "Lounge");
        assert_eq!(task.description_text(), "Join the call in 0");
        assert!(!task.is_running_only());
    }

    #[test]
    fn in_a_call_the_call_tasks_go_first_and_leave_with_the_app() {
        let state = TrayState {
            call: Some(("Lounge".into(), true, false)),
            favourites: Vec::new(),
        };
        let launch = ["--data-dir".to_owned(), "/d".to_owned()];
        let list = jump_list(&state, &words(0), &launch);
        assert_eq!(list.launch_arguments(), ["--data-dir", "/d", "--action"]);
        let tasks: Vec<_> = list
            .tasks()
            .iter()
            .map(|t| (t.id(), t.label(), t.is_running_only()))
            .collect();
        assert_eq!(
            tasks,
            vec![
                ("toggle-mute", "Unmute microphone", true),
                ("toggle-deafen", "Turn off call sound", true),
                ("leave-call", "Leave call", true),
            ]
        );
        assert!(list.persistent().is_empty());
    }
}
