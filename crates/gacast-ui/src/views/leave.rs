//! The Leave question about a joined room or space. It warns when the user is the room's last admin
//! and when coming back needs an invite. Leave leaves the room, then forgets it.

use gacast_core::LeaveDialog;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Flex, Panel, Row, Spacer, Text, Theme,
    View as _, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{body_wrapped, boxed, button, error_with_cause, warning_panel};
use crate::theme::{dialog_body, size, space, text};
use crate::ui::Ui;

/// Names the tests look for.
pub mod names {
    /// The room row's menu entry and the header's button.
    pub const MENU: &str = "Leave room";
    pub const BUTTON: &str = "Leave room";
    pub const CONFIRM: &str = "Leave";
    pub const LAST_ADMIN: &str = "You are the last admin. Once you leave, nobody can change this room's settings or give admin to anyone.";
    pub const PRIVATE: &str = "This room is not public. To come back, someone has to invite you.";
    pub const CHECKING: &str = "Checking room…";
    pub const FAILED: &str = "Could not leave the room";
    /// The entry of a space's menu.
    pub const SPACE_MENU: &str = "Leave space";
    pub const ABOUT_SPACE: &str =
        "You will leave the space. You stay in its rooms until you leave them too.";
    pub const LAST_ADMIN_SPACE: &str = "You are the last admin. Once you leave, nobody can change this space's settings or give admin to anyone.";
    pub const PRIVATE_SPACE: &str =
        "This space is not public. To come back, someone has to invite you.";

    pub fn title(room: &str) -> String {
        format!("Leave {room}?")
    }
}

pub(super) fn dialog(ui: &Ui, t: &Theme, d: &LeaveDialog) -> AnyView {
    let (cancel_ui, leave_ui, dismiss_ui) = (ui.clone(), ui.clone(), ui.clone());
    let title = ui.f("leave.title", &[("room", &d.name)]);
    // A space has its own words: leaving it keeps the user in its rooms.
    let words = |room: &'static str, space: &'static str| ui.t(if d.space { space } else { room });
    let mut body = Column::new()
        .align(schnellui::widgets::Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        .child(body_wrapped(words("leave.about", "leave.about_space")));
    match d.rights {
        None => {
            body = body.child(super::common::loading_line(
                t,
                words("leave.checking", "leave.checking_space"),
            ))
        }
        Some(rights) => {
            // A card in the body color, not a thin amber line: it has to be read before the
            // red button under it. Both warnings share one card: two amber cards stacked
            // weighed more than the question.
            let mut lines = Vec::new();
            if rights.last_admin {
                lines.push(words("leave.last_admin", "leave.last_admin_space"));
                // The safer way, where to find it.
                lines.push(words("leave.last_admin_way", "leave.last_admin_way_space"));
            }
            if !rights.public {
                lines.push(words("leave.private", "leave.private_space"));
            }
            match lines.len() {
                0 => {}
                1 => body = body.child(warning_panel(t, lines.remove(0))),
                _ => body = body.child(warnings(t, lines)),
            }
        }
    }
    if d.leaving {
        body = body.child(super::common::loading_line(t, ui.t("leave.leaving")));
    }
    if let Some(why) = &d.error {
        body = body.child(error_with_cause(
            t,
            &words("leave.failed", "leave.failed_space"),
            &ui.why(why),
        ));
    }
    // Leave waits for the check: a warning that the user is the last admin, or that coming
    // back needs an invite, has to be read before the click.
    let leaving = d.leaving || d.rights.is_none();
    let body = body.child(
        Row::new()
            .width(dialog_body())
            .gap(space::s())
            .child(Spacer::new())
            // The keyboard starts on Cancel and stays there when the check comes back.
            .child(crate::ui::AnyViewRef::new(
                ui.kept_ref(crate::ui::DIALOG_FOCUS_LEAVE_CANCEL),
                boxed(
                    button(ui.t("dialog.cancel"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || cancel_ui.close_leave_room()),
                ),
            ))
            // The last step of a question about taking something away: the one filled red
            // button, so it does not weigh the same as Cancel beside it.
            .child(confirm_red(
                t,
                button(ui.t("leave.confirm"))
                    .disabled(leaving)
                    .on_click(move || leave_ui.confirm_leave_room()),
            )),
    );
    super::common::dialog_frame(ui, t, title, body, move || dismiss_ui.close_leave_room())
}

/// One warning card with several paragraphs, built as `common::warning_panel` is: the mark
/// once at the top and each paragraph a text of its own.
fn warnings(t: &Theme, lines: Vec<String>) -> AnyView {
    let mark = crate::theme::caution(t);
    let ink = t.text;
    let mut words = Column::new().gap(space::s()).align(Align::Stretch);
    for line in lines {
        words = words.child(
            Text::new(line)
                .size(text::body())
                .wrap(WrapMode::Word)
                .reactive_attr(Attribute::Color, move || ink),
        );
    }
    boxed(
        Panel::new()
            .padding(space::s())
            .radius(size::CARD_RADIUS)
            .outline(mark)
            .surface(crate::theme::attention_surface(&crate::theme::cautioned(t)))
            .child(
                Row::new()
                    .gap(space::s())
                    .align(Align::Start)
                    .child(
                        MdIcon::outlined("warning", outlined::ICON_WARNING)
                            .size(size::glyph())
                            .color(mark),
                    )
                    .child(
                        Flex::new()
                            .grow(crate::theme::GROW)
                            .shrink(crate::theme::SHRINK)
                            .basis(space::none())
                            .min_width(space::none())
                            .child(words),
                    ),
            ),
    )
}

/// `button` as the filled red button that ends a question about taking something away, the
/// one every such dialog has.
pub(super) fn confirm_red(t: &Theme, button: schnellui::widgets::Button) -> AnyView {
    boxed(super::common::danger_confirm(t, button))
}
