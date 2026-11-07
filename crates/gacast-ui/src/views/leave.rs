//! The Leave question about a joined room. It warns when the user is the room's last admin
//! and when coming back needs an invite. Leave leaves the room, then forgets it.

use gacast_core::LeaveDialog;
use schnellui::widgets::{AnyView, ButtonAppearance, Column, Dialog, Row, Spacer, Theme};

use super::common::{
    body_wrapped, boxed, button, danger, error_line, muted_wrapped, titled, warning_wrapped,
};
use crate::theme::{dialog_body, size, space};
use crate::ui::Ui;

/// Names the tests look for.
pub mod names {
    /// The room row's menu entry and the header's button.
    pub const MENU: &str = "Leave room";
    pub const BUTTON: &str = "Leave room";
    pub const CONFIRM: &str = "Leave";
    pub const LAST_ADMIN: &str = "You are the last admin. Once you leave, nobody can change this room's settings or give admin to anyone.";
    pub const PRIVATE: &str = "This room is not public. To come back, someone has to invite you.";
    pub const CHECKING: &str = "Checking the room…";
    pub const FAILED: &str = "The room could not be left";

    pub fn title(room: &str) -> String {
        format!("Leave {room}?")
    }
}

pub(super) fn dialog(ui: &Ui, t: &Theme, d: &LeaveDialog) -> AnyView {
    let (cancel_ui, leave_ui, dismiss_ui) = (ui.clone(), ui.clone(), ui.clone());
    let title = ui.f("leave.title", &[("room", &d.name)]);
    let mut body = Column::new()
        .align(schnellui::widgets::Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        .child(body_wrapped(ui.t("leave.about")));
    match d.rights {
        None => body = body.child(super::common::loading_line(t, ui.t("leave.checking"))),
        Some(rights) => {
            if rights.last_admin {
                body = body.child(warning_wrapped(t, ui.t("leave.last_admin")));
            }
            if !rights.public {
                body = body.child(warning_wrapped(t, ui.t("leave.private")));
            }
        }
    }
    if d.leaving {
        body = body.child(super::common::loading_line(t, ui.t("leave.leaving")));
    }
    if let Some(why) = &d.error {
        body = body
            .child(error_line(t, &ui.t("leave.failed")))
            .child(muted_wrapped(t, ui.why(why)));
    }
    // Leave waits for the check: a warning that the user is the last admin, or that coming
    // back needs an invite, has to be read before the click.
    let leaving = d.leaving || d.rights.is_none();
    let body = body.child(
        Row::new()
            .width(dialog_body())
            .gap(space::s())
            .child(Spacer::new())
            .child(
                button(ui.t("dialog.cancel"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || cancel_ui.close_leave_room()),
            )
            .child(danger(
                t,
                button(ui.t("leave.confirm"))
                    .disabled(leaving)
                    .on_click(move || leave_ui.confirm_leave_room()),
            )),
    );
    boxed(
        Dialog::new(title.clone())
            .undecorated()
            .backdrop(crate::theme::scrim(t))
            .modal()
            .non_fixed()
            .width(size::dialog())
            .padding(space::l())
            .child(titled(title, body))
            .on_dismiss(move || dismiss_ui.close_leave_room()),
    )
}
