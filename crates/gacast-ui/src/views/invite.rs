//! The Invite dialog of the open room: a field for a user id or a name, the people the user
//! directory finds as the user types, and the profile of the picked one before Send invite.

use gacast_core::{UserProfile, UserSearch};
use schnellui::widgets::{
    Align, AnyView, ButtonAppearance, Column, Image, ListRow, Row, Scroll, Spacer, Text, TextAlign,
    TextInput, Theme, View, WrapMode,
};

use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, button, error_line, muted_wrapped, with_label};
use crate::theme::{dialog_body, size, space, text};
use crate::ui::{AnyViewRef, InviteKey, InviteRowsKey, Ui};

/// Names the tests look for.
pub mod names {
    /// The header's and the member panel's button.
    pub const BUTTON: &str = "Invite";
    pub const FIELD: &str = "User ID or name";
    pub const RESULTS: &str = "People";
    pub const SEARCHING: &str = "Searching…";
    pub const NO_MATCH: &str = "Nobody found";
    pub const SEARCH_FAILED: &str = "The search failed";
    /// The group around the picked person's profile.
    pub const PREVIEW: &str = "Invite preview";
    pub const BACK: &str = "Back";
    pub const SEND: &str = "Send invite";
    pub const FAILED: &str = "The invite could not be sent";

    pub fn title(room: &str) -> String {
        format!("Invite to \"{room}\"")
    }
}

pub(super) fn dialog(ui: &Ui, t: &Theme, key: &InviteKey) -> AnyView {
    let (close_ui, dismiss_ui) = (ui.clone(), ui.clone());
    let title = ui.f("invite.title", &[("room", &key.room_name)]);
    let mut body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body());
    let mut buttons = Row::new()
        .width(dialog_body())
        .gap(space::s())
        .child(Spacer::new());
    if let Some(picked) = &key.picked {
        let (back_ui, send_ui) = (ui.clone(), ui.clone());
        // The person stands in the height the field and the list had, so Back and Invite
        // stay where Cancel was and do not jump up the window.
        // Centred, as the person is: a failure under them reads as theirs.
        let mut step = Column::new()
            .align(Align::Center)
            .gap(space::m())
            .justify(schnellui::widgets::Justify::Center)
            .min_height(crate::theme::invite_picker())
            .child(preview(ui, t, picked));
        if key.error.is_none() {
            // What Send invite does, in words, so the button is not a leap.
            step = step.child(
                Column::new()
                    .width(dialog_body())
                    .align(Align::Stretch)
                    .child(
                        Text::new(ui.f(
                            "invite.will_get",
                            &[("name", &picked.shown_name()), ("room", &key.room_name)],
                        ))
                        .size(text::body())
                        .wrap(WrapMode::Word)
                        .align(TextAlign::Center),
                    ),
            );
        }
        if key.sending {
            step = step.child(super::common::loading_line(t, ui.t("invite.sending")));
        }
        if let Some(why) = &key.error {
            // "Not allowed" names no cause; here it is known: the user's role in the room
            // does not let them invite.
            let cause = if super::room_settings::forbidden(why) {
                ui.t("invite.forbidden")
            } else {
                ui.why(why)
            };
            step = step.child(centered_error(
                t,
                ui.t("invite.failed"),
                super::common::full_stop(&cause),
            ));
        }
        body = body.child(step);
        let sending = key.sending;
        // After a refusal that asking again cannot change, Send goes and a filled Close takes
        // its place, as in every dialog; Back still picks someone else.
        let refused = key.error.as_ref().is_some_and(crate::i18n::final_refusal);
        // A role that may not invite may not invite anyone else either, so Back to the
        // search goes too, and Close is the one way on.
        let barred = key
            .error
            .as_ref()
            .is_some_and(super::room_settings::forbidden);
        if !barred {
            buttons = buttons.child(
                button(ui.t("invite.back"))
                    .appearance(ButtonAppearance::Outline)
                    .disabled(sending)
                    .on_click(move || back_ui.clear_invitee()),
            );
        }
        buttons = if refused {
            let shut_ui = close_ui.clone();
            buttons.child(button(ui.t("dialog.close")).on_click(move || shut_ui.close_invite()))
        } else {
            buttons.child(
                button(ui.t("invite.send"))
                    .disabled(sending)
                    .on_click(move || send_ui.send_invite()),
            )
        };
    } else {
        let (input_ui, enter_ui) = (ui.clone(), ui.clone());
        let rows_key = ui.invite_rows_key();
        let rows = ui.inner.regions.invite_rows.begin(rows_key.clone());
        // What to type is said in the list until a search fills it: a paragraph over the
        // field made this step taller than the preview, so the dialog jumped between steps,
        // and left the list a blank box under one line.
        body = body
            .child(
                TextInput::new(ui.invite_text())
                    .hint(ui.t("invite.field"))
                    .text_size(text::body())
                    .height(size::field())
                    .width(dialog_body())
                    .on_input(move |typed| input_ui.set_invite_text(typed))
                    // Enter takes the first person found, the row marked as the default.
                    .on_submit(move || {
                        let rows = enter_ui.invite_rows_key();
                        if let Some(first) = rows.first_invitable() {
                            enter_ui.pick_invitee(&first.user);
                        }
                    }),
            )
            .child(super::common::scroll_frame(
                Scroll::new()
                    .label(ui.t("invite.results"))
                    .scrollbar(true)
                    .size(dialog_body(), crate::theme::invite_list())
                    .child(AnyViewRef::new(rows, invite_rows(ui, t, &rows_key))),
            ));
        buttons = buttons.child(
            button(ui.t("dialog.cancel"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || close_ui.close_invite()),
        );
    }
    let body = body.child(buttons);
    super::common::dialog_frame(ui, t, title, body, move || dismiss_ui.close_invite())
}

/// What failed and why, centred under the person as their name is: the error mark and the
/// headline in the attention color, the cause under it in the text color. The left-aligned
/// block of other dialogs stood off the person's middle here.
fn centered_error(t: &Theme, headline: String, cause: String) -> AnyView {
    let (red, ink) = (t.attention, t.text);
    boxed(
        Column::new()
            .gap(space::xs())
            .align(Align::Center)
            .width(dialog_body())
            .child(
                Row::new()
                    .gap(space::xs())
                    .align(Align::Center)
                    .child(
                        schnellui_icons_md::MdIcon::outlined(
                            "error",
                            schnellui_icons_md::outlined::ICON_ERROR,
                        )
                        .size(size::glyph())
                        .color(red),
                    )
                    .child(
                        Text::new(headline)
                            .size(text::body())
                            .bold()
                            .role(schnellui::a11y::Role::Status)
                            .reactive_attr(schnellui::widgets::Attribute::Color, move || red),
                    ),
            )
            .child(
                Text::new(cause)
                    .size(text::body())
                    .wrap(WrapMode::Word)
                    .align(TextAlign::Center)
                    .reactive_attr(schnellui::widgets::Attribute::Color, move || ink),
            ),
    )
}

/// The picked person: picture, display name and user id, so the user sees who gets the
/// invite before it goes.
fn preview(ui: &Ui, t: &Theme, p: &UserProfile) -> AnyView {
    let name = p.shown_name().to_owned();
    let picture = match p.avatar.as_ref().and_then(|a| a.thumbnail.as_ref()) {
        Some(thumb) => boxed(
            Image::from_rgba(thumb.width, thumb.height, thumb.rgba.clone())
                .size(size::PERSON_AVATAR, size::PERSON_AVATAR),
        ),
        None => super::common::avatar(t, p.user.as_str(), &name, size::PERSON_AVATAR),
    };
    let muted = t.text_muted;
    let column = Column::new()
        .align(Align::Stretch)
        .gap(space::xs())
        .align(Align::Center)
        .width(dialog_body())
        .child(picture)
        .child(
            Text::new(name)
                .size(text::title())
                .bold()
                .wrap(WrapMode::Word)
                .align(TextAlign::Center),
        )
        .child(
            Text::new(p.user.as_str().to_owned())
                .size(text::body())
                .wrap(WrapMode::Word)
                .align(TextAlign::Center)
                .reactive_attr(schnellui::widgets::Attribute::Color, move || muted),
        );
    boxed(with_label(
        super::common::with_role(column, schnellui::a11y::Role::Group),
        ui.t("invite.preview"),
    ))
}

/// The people the search found, one row each. A click shows the profile.
pub(super) fn invite_rows(ui: &Ui, t: &Theme, key: &InviteRowsKey) -> AnyView {
    let mut list = Column::new().align(Align::Start);
    match &key.search {
        // Before a search the list says what will fill it, not a blank box.
        UserSearch::Empty => {
            // In the middle of the list, as the other pickers say what is not there yet, under
            // a large muted mark of a person search, so the empty list reads as the place the
            // people will come and not as a blank box.
            let said = ui.t("invite.empty");
            list = list.child(
                Column::new()
                    .width(crate::theme::dialog_body())
                    .gap(space::s())
                    .align(Align::Center)
                    .child(Column::new().height(space::l()))
                    .child(
                        MdIcon::outlined("person_search", outlined::ICON_PERSON_SEARCH)
                            .size(crate::theme::welcome_mark())
                            .color(t.text_muted),
                    )
                    .child(super::common::muted_dynamic_wrapped(
                        t,
                        schnellui::widgets::TextAlign::Center,
                        move || said.clone(),
                    )),
            );
        }
        UserSearch::Searching => {
            list = list.child(super::common::loading_line(t, ui.t("invite.searching")));
        }
        UserSearch::Failed(why) => {
            list = list
                .child(error_line(t, &ui.t("invite.search_failed")))
                .child(muted_wrapped(t, ui.why(why)));
        }
        UserSearch::Found(found) if found.is_empty() => {
            list = list.child(muted_wrapped(t, ui.t("invite.no_match")));
        }
        UserSearch::Found(found) => {
            let default = key.first_invitable().map(|p| p.user.clone());
            for p in found {
                let (pick_ui, user) = (ui.clone(), p.user.clone());
                // Someone without a display name has the local part of their id as the title
                // and the whole id under it, as every other row has: the id alone as the title
                // made that one row unlike the rest.
                let id_only = p.shown_name() == p.user.as_str();
                let name = if id_only {
                    p.user
                        .as_str()
                        .trim_start_matches('@')
                        .split(':')
                        .next()
                        .unwrap_or_default()
                        .to_owned()
                } else {
                    p.shown_name().to_owned()
                };
                let initial = gacast_core::space_initials(&name);
                let member = key.in_room.contains(&p.user);
                let picked = default.as_ref() == Some(&p.user);
                // As wide as the field above it, so the default's fill lines up with it.
                let mut row = ListRow::new(name.clone())
                    .width(dialog_body())
                    .height(crate::theme::row_title())
                    .padding(space::s())
                    .leading_mark(
                        initial,
                        crate::theme::avatar_tint(t, p.user.as_str()),
                        crate::theme::avatar_ink(t, p.user.as_str()),
                        size::row_mark(),
                    )
                    .leading_mark_text(text::body())
                    .title_size(text::body())
                    .meta_size(text::caption())
                    .subtitle(p.user.as_str().to_owned());
                let end: AnyView = if member {
                    // Someone already in the room cannot be invited: the row says so at its
                    // end and does nothing on a click.
                    row = row.value(ui.t("invite.in_room"));
                    super::common::muted(t, ui.t("invite.in_room"))
                } else {
                    let invite_ui = pick_ui.clone();
                    let invitee = user.clone();
                    row = row
                        // The first person who can be invited is the default: Enter in the
                        // field takes them, so their row has the selection's fill.
                        .selected(picked)
                        .selected_radius(size::ROW_RADIUS)
                        .on_click(move || pick_ui.pick_invitee(&user));
                    if picked {
                        // A small outlined Invite on the default row says what Enter and a
                        // click do.
                        boxed(
                            button(ui.f("invite.pick_named", &[("name", &name)]))
                                .display(ui.t("invite.pick"))
                                .appearance(ButtonAppearance::Outline)
                                .text_size(text::caption())
                                .height(crate::theme::inline_action_height())
                                .on_click(move || invite_ui.pick_invitee(&invitee)),
                        )
                    } else {
                        super::common::nothing()
                    }
                };
                // The word or button at its end keeps room for itself.
                let row = row.end_room(crate::theme::row_action_word());
                list = list.child(
                    Row::new()
                        .align(Align::Stretch)
                        .child(schnellui::widgets::ThemeProvider::new(
                            crate::theme::list_rows(*t),
                            row,
                        ))
                        .child(
                            Column::new()
                                .width(space::none())
                                .align(Align::End)
                                .justify(schnellui::widgets::Justify::Center)
                                .child(
                                    Row::new()
                                        .align(Align::Center)
                                        .child(end)
                                        .child(Column::new().width(space::s())),
                                ),
                        ),
                );
            }
        }
    }
    boxed(list)
}
