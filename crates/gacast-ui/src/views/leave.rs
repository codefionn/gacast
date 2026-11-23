//! The Leave question about a joined room or space. It warns when the user is the room's last admin
//! and when coming back needs an invite. Leave leaves the room, then forgets it.

use gacast_core::LeaveDialog;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Flex, Panel, Row, Spacer, Text, Theme,
    View as _, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{body_wrapped, boxed, button, error_with_cause};
use crate::theme::{dialog_body, size, space, text};
use crate::ui::Ui;

/// Names the tests look for.
pub mod names {
    /// The room row's menu entry and the header's button.
    pub const MENU: &str = "Leave room";
    pub const BUTTON: &str = "Leave room";
    pub const CONFIRM: &str = "Leave";
    pub const LAST_ADMIN: &str = "After you leave, nobody can change this room's settings. To hand it over, make someone an admin in the member list first.";
    pub const PRIVATE: &str = "This room is not public.";
    pub const CHECKING: &str = "Checking room…";
    pub const FAILED: &str = "Could not leave the room";
    /// The entry of a space's menu.
    pub const SPACE_MENU: &str = "Leave space";
    pub const ABOUT_SPACE: &str =
        "You will leave the space. You stay in its rooms until you leave them too.";
    pub const LAST_ADMIN_SPACE: &str = "After you leave, nobody can change this space's settings. To hand it over, make someone an admin in its member list first.";
    pub const PRIVATE_SPACE: &str = "This space is not public.";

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
            // weighed more than the question. Each leads with what it means in bold, then one
            // short line of why and what to do: paragraphs of plain text took long to read.
            let mut lines = Vec::new();
            if rights.last_admin {
                lines.push((
                    ui.t("leave.last_admin_title"),
                    words("leave.last_admin", "leave.last_admin_space"),
                ));
            }
            if !rights.public {
                lines.push((
                    ui.t("leave.private_title"),
                    words("leave.private", "leave.private_space"),
                ));
            }
            // A room's last admin gets the way to the member list right in the warning, so
            // handing the room over is one click and not a hunt. A space has no member list
            // of its own to open.
            // An outlined button and not a link: it is the way out of the warning, and a
            // link's small words were easy to pass over for the red Leave.
            let hand_over = (rights.last_admin && !d.space).then(|| {
                let (open_ui, room) = (ui.clone(), d.room.clone());
                boxed(
                    button(ui.t("leave.open_members"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || {
                            open_ui.close_leave_room();
                            open_ui.dispatch(gacast_core::Command::SelectRoom(room.clone()));
                            open_ui.dispatch(gacast_core::Command::OpenMembers);
                        }),
                )
            });
            // Only that coming back needs an invite: a plain note on the muted ground. In
            // the amber of the last-admin warning it weighed as much as losing the room.
            if lines.len() == 1 && !rights.last_admin {
                let (lead, line) = lines.remove(0);
                body = body.child(note(t, lead, line));
            } else if !lines.is_empty() {
                body = body.child(warnings(t, lines, hand_over));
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
    let last_admin = d.rights.is_some_and(|r| r.last_admin);
    let leave = button(ui.t("leave.confirm"))
        .disabled(leaving)
        .on_click(move || leave_ui.confirm_leave_room());
    // The last admin's Leave is outlined in red, not filled: leaving strands the room, and
    // the filled button was the strongest thing in a dialog that asks to hand it over first.
    let leave = if last_admin {
        boxed(super::common::danger(
            t,
            leave.appearance(ButtonAppearance::Outline),
        ))
    } else {
        // The last step of a question about taking something away: the one filled red
        // button, so it does not weigh the same as Cancel beside it.
        confirm_red(t, leave)
    };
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
            .child(leave),
    );
    super::common::dialog_frame(ui, t, title, body, move || dismiss_ui.close_leave_room())
}

/// One warning card with a short bold lead and a line under it per warning, built as
/// `common::warning_panel` is: the mark once at the top. `action` goes under the first
/// warning's line, as the way to do what it asks.
fn warnings(t: &Theme, lines: Vec<(String, String)>, mut action: Option<AnyView>) -> AnyView {
    let mark = crate::theme::caution(t);
    let ink = t.text;
    let mut words = Column::new().gap(space::s()).align(Align::Stretch);
    for (index, (lead, line)) in lines.into_iter().enumerate() {
        // A rule between two warnings, so the second reads as a warning of its own and not
        // as the end of the first.
        if index > 0 {
            words = words.child(schnellui::widgets::Divider::new());
        }
        let mut warning = Column::new()
            .gap(space::none())
            .align(Align::Stretch)
            .child(
                Text::new(lead)
                    .size(text::body())
                    .bold()
                    .wrap(WrapMode::Word)
                    .reactive_attr(Attribute::Color, move || ink),
            )
            .child(
                Text::new(line)
                    .size(text::body())
                    .wrap(WrapMode::Word)
                    .reactive_attr(Attribute::Color, move || ink),
            );
        if index == 0
            && let Some(action) = action.take()
        {
            warning = warning.child(Row::new().align(Align::Start).child(action));
        }
        words = words.child(warning);
    }
    boxed(
        Panel::new()
            .padding(space::s())
            .radius(size::CARD_RADIUS)
            .outline(mark)
            .surface(crate::theme::caution_surface(t))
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

/// A note that needs no warning: a bold lead and a line under it on the muted ground, with the
/// info mark where the warning has its triangle.
fn note(t: &Theme, lead: String, line: String) -> AnyView {
    let (ink, muted) = (t.text, t.text_muted);
    boxed(
        super::common::inset_panel(t)
            .padding(space::s())
            .radius(size::CARD_RADIUS)
            .child(
                Row::new()
                    .gap(space::s())
                    .align(Align::Start)
                    .child(
                        MdIcon::outlined("info", outlined::ICON_INFO)
                            .size(size::glyph())
                            .color(muted),
                    )
                    .child(
                        Flex::new()
                            .grow(crate::theme::GROW)
                            .shrink(crate::theme::SHRINK)
                            .basis(space::none())
                            .min_width(space::none())
                            .child(
                                Column::new()
                                    .gap(space::none())
                                    .align(Align::Stretch)
                                    .child(
                                        Text::new(lead)
                                            .size(text::body())
                                            .bold()
                                            .wrap(WrapMode::Word)
                                            .reactive_attr(Attribute::Color, move || ink),
                                    )
                                    .child(
                                        Text::new(line)
                                            .size(text::body())
                                            .wrap(WrapMode::Word)
                                            .reactive_attr(Attribute::Color, move || ink),
                                    ),
                            ),
                    ),
            ),
    )
}

/// `button` as the filled red button that ends a question about taking something away, the
/// one every such dialog has.
pub(super) fn confirm_red(t: &Theme, button: schnellui::widgets::Button) -> AnyView {
    boxed(super::common::danger_confirm(t, button))
}
