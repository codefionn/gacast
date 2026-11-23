//! Ignoring a person: the dialog that says what Ignore and Unignore do before either goes to
//! the server, and the Ignored users card of the Account tab with Unignore per person.

use gacast_core::{Command, DialogState, UserId};
use schnellui::widgets::{
    Align, AnyView, ButtonAppearance, Column, Flex, Row, Text, Theme, WrapMode,
};

use super::common::{body_wrapped, boxed, button, muted_wrapped, settings_card, themed};
use super::moderation::{buttons, frame, state_lines};
use crate::theme::{dialog_body, size, space, text};
use crate::ui::Ui;

/// Names the tests look for.
pub mod names {
    /// The card of the Account tab.
    pub const IGNORED_LIST: &str = "Ignored users";
    pub const NO_IGNORED: &str = "You are not ignoring anyone.";
    /// Under it, where ignoring someone starts.
    pub const HOW_TO_IGNORE: &str = "To ignore someone, open their profile and choose Ignore.";
    /// The note in the person panel of an ignored person.
    pub const IGNORED_NOTE: &str =
        "You are ignoring this person. You will not see new messages or invites from them.";

    /// The dialog's confirm buttons.
    pub const CONFIRM_IGNORE: &str = "Ignore";
    pub const CONFIRM_UNIGNORE: &str = "Unignore";

    /// The person panel's button.
    pub fn ignore(name: &str) -> String {
        format!("Ignore {name}")
    }
    pub fn unignore(name: &str) -> String {
        format!("Unignore {name}")
    }

    /// The dialog's title: the question it asks, as every confirmation has it.
    pub fn ask_ignore(name: &str) -> String {
        format!("Ignore {name}?")
    }
    pub fn ask_unignore(name: &str) -> String {
        format!("Unignore {name}?")
    }
}

/// The Ignore dialog that shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IgnoreKey {
    pub name: String,
    pub ignore: bool,
    pub state: DialogState,
}

impl Ui {
    /// Opens the dialog that asks before ignoring (`ignore`) or unignoring `user`.
    pub fn open_ignore(&self, user: &UserId, ignore: bool) {
        self.dispatch(Command::OpenIgnore {
            user: user.clone(),
            ignore,
        });
    }

    pub fn close_ignore(&self) {
        self.dispatch(Command::CloseIgnore);
    }

    /// Sends what the open dialog asks.
    pub fn confirm_ignore(&self) {
        let Some(d) = self.with_state(|s| s.ignore_dialog.clone()) else {
            return;
        };
        if d.state != DialogState::Sending {
            self.dispatch(Command::SetIgnored {
                user: d.user,
                ignore: d.ignore,
            });
        }
    }

    pub(crate) fn ignore_key(&self) -> Option<IgnoreKey> {
        self.with_state(|s| {
            let d = s.ignore_dialog.as_ref()?;
            Some(IgnoreKey {
                name: d
                    .name
                    .clone()
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or_else(|| crate::ui::person_name(s, &d.user)),
                ignore: d.ignore,
                state: d.state.clone(),
            })
        })
    }
}

/// The Ignore or Unignore dialog: what it does, its state and the confirm button.
pub(super) fn ignore_dialog(ui: &Ui, t: &Theme, key: &IgnoreKey) -> AnyView {
    let (title_key, about_key, confirm_key) = if key.ignore {
        (
            "ignore.ask_ignore",
            "ignore.ignore_about",
            "ignore.ignore_word",
        )
    } else {
        (
            "ignore.ask_unignore",
            "ignore.unignore_about",
            "ignore.unignore_word",
        )
    };
    let title = super::moderation::title_for(
        &key.state,
        ui.f(title_key, &[("name", &key.name)]),
        &ui.t("moderation.failed"),
    );
    let (cancel_ui, confirm_ui, dismiss_ui) = (ui.clone(), ui.clone(), ui.clone());
    let body = Column::new()
        .gap(space::m())
        .width(dialog_body())
        .child(body_wrapped(ui.f(about_key, &[("name", &key.name)])))
        .child(state_lines(
            ui,
            t,
            &key.state,
            "moderation.sending",
            ui.t("moderation.failed"),
        ))
        // The confirm button is the bare verb: the panel's button already carries the title.
        .child(buttons(
            ui,
            ui.t(confirm_key),
            &key.state,
            key.ignore.then_some(t),
            move || cancel_ui.close_ignore(),
            move || confirm_ui.confirm_ignore(),
        ));
    frame(ui, t, title, body, move || dismiss_ui.close_ignore())
}

/// The Ignored users card, rebuilt in its own region when the list changes.
pub(crate) fn ignored_region(ui: &Ui, list: &[UserId]) -> AnyView {
    let (ui, list) = (ui.clone(), list.to_vec());
    boxed(themed(move |t| ignored_card(&ui, t, &list)))
}

/// Everyone the account ignores, each with Unignore, which asks first.
fn ignored_card(ui: &Ui, t: &Theme, list: &[UserId]) -> AnyView {
    // With nobody ignored, the line under the title says so and the body says where
    // ignoring starts: "You see no messages from these people" over an empty list told the
    // same nothing twice.
    if list.is_empty() {
        return settings_card(
            t,
            ui.t("ignore.list"),
            ui.t("ignore.none"),
            // Muted, as the description over it: a hint in the body's ink under a grey line
            // turned the order of the two round, the hint louder than the state.
            muted_wrapped(t, ui.t("ignore.none_how")),
        );
    }
    let mut body = Column::new().gap(space::s()).align(Align::Stretch);
    for user in list {
        let (open_ui, open_user) = (ui.clone(), user.clone());
        // A person as the member list shows them: their initials, the name they go by, and
        // the id under it. A bare id was hard to put a face to.
        // Someone with no display name known goes by the name part of their id, so every
        // row has a name over the id: a bold id alone made two kinds of row.
        let name = ui.with_state(|s| crate::ui::person_name(s, user));
        let name = if name == user.as_str() {
            // "@mallory:synapse.test" goes by "mallory".
            let id = user.as_str();
            id.trim_start_matches('@')
                .split(':')
                .next()
                .unwrap_or(id)
                .to_owned()
        } else {
            name
        };
        let who = Column::new()
            .gap(space::none())
            .align(Align::Stretch)
            .child(
                Text::new(name.clone())
                    .size(text::body())
                    .bold()
                    .wrap(WrapMode::Anywhere),
            )
            .child(muted_wrapped(t, user.as_str().to_owned()));
        body = body.child(
            Row::new()
                .gap(space::m())
                .align(Align::Center)
                .child(super::common::avatar(
                    t,
                    user.as_str(),
                    &name,
                    size::member_avatar(),
                ))
                .child(
                    Flex::new()
                        .grow(crate::theme::GROW)
                        .shrink(crate::theme::SHRINK)
                        .basis(space::none())
                        .min_width(space::none())
                        .child(who),
                )
                .child(
                    button(ui.f("ignore.unignore", &[("name", &user.as_str())]))
                        .display(ui.t("ignore.unignore_word"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || open_ui.open_ignore(&open_user, false)),
                ),
        );
    }
    settings_card(t, ui.t("ignore.list"), ui.t("ignore.list_about"), body)
}
