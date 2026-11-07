//! Knocking: the Ask to join preview of a knock room, with an optional reason and the
//! pending state after it, and the Requests to join section of the member list.

use gacast_core::{Command, KnockRequests, KnockState, Message, PublicRoom, space_initials};
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Dialog, ListRow, Row, Spacer, TextInput,
    Theme, ThemeProvider, View as _,
};

use super::common::{
    body_wrapped, boxed, button, danger, error_line, muted_wrapped, status_line, titled,
};
use crate::theme::{dialog_body, size, space, text};
use crate::ui::Ui;

/// Names the tests look for.
pub mod names {
    /// The button of a knock room in Explore, and the preview's title, without the room.
    pub const ASK: &str = "Ask to join";
    pub const REQUESTED: &str = "Requested";
    pub const REASON: &str = "Reason, optional";
    pub const SEND: &str = "Send request";
    pub const REQUESTS: &str = "Requests to join";
    pub const DENY_REASON: &str = "Reason sent with a denial (optional)";

    pub fn ask(room: &str) -> String {
        format!("Ask to join {room}")
    }
    /// The preview's title once the server has the request.
    pub fn sent(room: &str) -> String {
        format!("Request sent to {room}")
    }
    pub fn requested(room: &str) -> String {
        format!("Asked to join {room}")
    }
    pub fn accept(room: &str) -> String {
        format!("Accept the invite to {room}")
    }
    pub fn approve(name: &str) -> String {
        format!("Approve {name}")
    }
    pub fn deny(name: &str) -> String {
        format!("Deny {name}")
    }
}

/// What the user typed for knocking: the reason of a knock and the reason of a denial.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct KnockForm {
    pub reason: String,
    pub deny_reason: String,
}

/// The Ask to join preview that shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KnockKey {
    pub room: PublicRoom,
    pub state: KnockState,
}

/// The Requests to join section of the member list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestsKey {
    pub list: KnockRequests,
    /// An answer is on its way.
    pub answering: bool,
    pub error: Option<Message>,
}

impl Ui {
    /// Opens the Ask to join preview of the knock room `room`, with an empty reason.
    pub fn open_knock(&self, room: PublicRoom) {
        self.inner.knock_form.borrow_mut().reason.clear();
        self.dispatch(Command::OpenKnock { room });
    }

    pub fn close_knock(&self) {
        self.dispatch(Command::CloseKnock);
    }

    /// What the reason field of the preview holds.
    #[must_use]
    pub fn knock_reason(&self) -> String {
        self.inner.knock_form.borrow().reason.clone()
    }

    pub fn set_knock_reason(&self, text: &str) {
        text.clone_into(&mut self.inner.knock_form.borrow_mut().reason);
    }

    /// Knocks on the room of the open preview with the typed reason.
    pub fn send_knock(&self) {
        let Some(dialog) = self.with_state(|s| s.knock.clone()) else {
            return;
        };
        let reason = gacast_core::knock_reason(&self.inner.knock_form.borrow().reason);
        self.dispatch(Command::Knock {
            room: dialog.room.id.clone(),
            address: dialog.address(),
            reason,
        });
    }

    pub fn set_deny_reason(&self, text: &str) {
        text.clone_into(&mut self.inner.knock_form.borrow_mut().deny_reason);
    }

    /// Denies the request of `user` in the open room, with the typed reason.
    pub fn deny_knock(&self, user: gacast_core::UserId) {
        let Some(room) = self.with_state(|s| s.timeline.as_ref().map(|(r, _)| r.clone())) else {
            return;
        };
        let reason = gacast_core::knock_reason(&self.inner.knock_form.borrow().deny_reason);
        self.inner.knock_form.borrow_mut().deny_reason.clear();
        self.dispatch(Command::DenyKnock { room, user, reason });
    }

    /// The Ask to join preview that shows.
    pub(crate) fn knock_key(&self) -> Option<KnockKey> {
        let d = self.with_state(|s| s.knock.clone())?;
        Some(KnockKey {
            room: d.room,
            state: d.state,
        })
    }

    /// The Requests to join section of the open room, when someone knocked.
    pub(crate) fn requests_key(&self) -> Option<RequestsKey> {
        self.with_state(|s| {
            let list = s.knock_requests.clone()?;
            let open = matches!(&s.timeline, Some((r, _)) if *r == list.room);
            (open && !list.requests.is_empty()).then(|| RequestsKey {
                list,
                answering: s.pending.contains(&gacast_core::PendingOp::AnswerKnock),
                error: s.error_of(gacast_core::PendingOp::AnswerKnock).cloned(),
            })
        })
    }
}

/// The name a directory room goes by.
pub(super) fn room_title(room: &PublicRoom) -> String {
    room.name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .or_else(|| room.alias.clone())
        .unwrap_or_else(|| room.id.as_str().to_owned())
}

/// The Ask to join preview: the room, a reason field and Send request, then the pending
/// state once the server has the knock.
pub(super) fn dialog(ui: &Ui, t: &Theme, key: &KnockKey) -> AnyView {
    let (close_ui, dismiss_ui, send_ui, input_ui, submit_ui) =
        (ui.clone(), ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let name = room_title(&key.room);
    // Once the server has the request, the title says so and no longer asks.
    let title = ui.f(
        if key.state == KnockState::Pending {
            "knock.title_sent"
        } else {
            "knock.title"
        },
        &[("room", &name)],
    );
    let mut body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        .align(Align::Stretch)
        .child(
            Row::new()
                .gap(space::m())
                .align(Align::Center)
                .child(super::common::avatar(
                    t,
                    key.room.id.as_str(),
                    &name,
                    size::message_avatar(),
                ))
                .child(muted_wrapped(
                    t,
                    ui.n("explore.members", key.room.members, &[]),
                )),
        );
    if let Some(topic) = key.room.topic.clone().filter(|s| !s.trim().is_empty()) {
        body = body.child(body_wrapped(topic));
    }
    let pending = key.state == KnockState::Pending;
    let sending = key.state == KnockState::Sending;
    if pending {
        body = body.child(status_line(t, &ui.t("knock.pending")));
    } else {
        body = body.child(body_wrapped(ui.t("knock.about"))).child(
            TextInput::new(ui.knock_reason())
                .hint(ui.t("knock.reason"))
                .text_size(text::body())
                .height(size::field())
                .width(dialog_body())
                .on_input(move |typed| input_ui.set_knock_reason(typed))
                .on_submit(move || {
                    if !sending {
                        submit_ui.send_knock();
                    }
                })
                .reactive_attr(Attribute::Disabled, move || sending),
        );
    }
    match &key.state {
        KnockState::Editing | KnockState::Pending => {}
        KnockState::Sending => {
            body = body.child(super::common::loading_line(t, ui.t("knock.sending")))
        }
        KnockState::Failed(why) => {
            body = body
                .child(error_line(t, &ui.t("knock.failed")))
                .child(muted_wrapped(t, ui.why(why)));
        }
    }
    let mut actions = Row::new()
        .gap(space::s())
        .width(dialog_body())
        .child(Spacer::new());
    if pending {
        actions =
            actions.child(button(ui.t("dialog.close")).on_click(move || close_ui.close_knock()));
    } else {
        actions = actions
            .child(
                button(ui.t("dialog.cancel"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || close_ui.close_knock()),
            )
            .child(
                button(ui.t("knock.send"))
                    .on_click(move || {
                        if !sending {
                            send_ui.send_knock();
                        }
                    })
                    .reactive_attr(Attribute::Disabled, move || sending),
            );
    }
    let body = body.child(actions);
    boxed(
        Dialog::new(title.clone())
            .undecorated()
            .backdrop(crate::theme::scrim(t))
            .modal()
            .non_fixed()
            .width(size::dialog())
            .padding(space::l())
            .child(titled(title, body))
            .on_dismiss(move || dismiss_ui.close_knock()),
    )
}

/// The Requests to join section above the member list: each person who knocked, what they
/// said, and Approve and Deny where the user's power allows.
pub(super) fn requests(ui: &Ui, t: &Theme, key: &RequestsKey, width: u32) -> AnyView {
    let mut column = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        .child(super::common::label_line(ui.t("knock.requests")));
    let can_answer = key.list.can_invite || key.list.can_kick;
    // One reason goes with any denial, so its field stands above the requests it serves.
    if key.list.can_kick {
        let input_ui = ui.clone();
        let busy = key.answering;
        // A caption over it, so it does not read as a filter of the list, apart from the
        // section's heading above so the two do not read as one heading.
        column = column
            .child(Column::new().height(space::xs()))
            .child(super::common::captioned(
                ui.t("knock.deny_reason"),
                super::common::with_label(
                    TextInput::new(ui.inner.knock_form.borrow().deny_reason.clone())
                        .hint(ui.t("knock.deny_hint"))
                        .text_size(text::body())
                        .height(size::field())
                        .width(width as f32)
                        .on_input(move |typed| input_ui.set_deny_reason(typed))
                        .reactive_attr(Attribute::Disabled, move || busy),
                    ui.t("knock.deny_reason"),
                ),
            ));
    }
    for (index, request) in key.list.requests.iter().enumerate() {
        // A rule between two requests, so the buttons above it plainly belong to the person
        // above them.
        if index > 0 {
            column = column.child(schnellui::widgets::Divider::new());
        }
        let name = request
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| request.user.as_str().to_owned());
        let row = ListRow::new(name.clone())
            .width(width as f32)
            .height(crate::theme::row_title())
            .padding(space::s())
            .leading_mark(
                space_initials(&name),
                crate::theme::avatar_tint(t, request.user.as_str()),
                crate::theme::avatar_ink(t, request.user.as_str()),
                size::row_mark(),
            )
            .leading_mark_text(text::body())
            .title_size(text::body())
            .meta_size(text::caption())
            .subtitle(request.user.as_str().to_owned())
            .value(request.user.as_str().to_owned());
        column = column.child(ThemeProvider::new(crate::theme::rows(*t), row));
        // What they said starts under their name, past the avatar.
        if let Some(reason) = &request.reason {
            column = column.child(
                schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                    left: space::s() + size::row_mark() + space::s(),
                    ..schnellui::layout::EdgeInsets::default()
                })
                .child(muted_wrapped(t, ui.f("knock.said", &[("reason", reason)]))),
            );
        }
        let mut actions = Row::new().gap(space::s()).child(Spacer::new());
        if key.list.can_kick {
            let (deny_ui, user) = (ui.clone(), request.user.clone());
            let busy = key.answering;
            actions = actions.child(boxed(danger(
                t,
                button(ui.f("knock.deny_named", &[("name", &name)]))
                    .display(ui.t("knock.deny"))
                    .on_click(move || {
                        if !busy {
                            deny_ui.deny_knock(user.clone());
                        }
                    })
                    .disabled(busy),
            )));
        }
        if key.list.can_invite {
            let (approve_ui, user, room) =
                (ui.clone(), request.user.clone(), key.list.room.clone());
            let busy = key.answering;
            actions = actions.child(
                button(ui.f("knock.approve_named", &[("name", &name)]))
                    .display(ui.t("knock.approve"))
                    .on_click(move || {
                        if !busy {
                            approve_ui.dispatch(Command::ApproveKnock {
                                room: room.clone(),
                                user: user.clone(),
                            });
                        }
                    })
                    .reactive_attr(Attribute::Disabled, move || busy),
            );
        }
        if can_answer {
            column = column.child(actions);
        }
    }
    if !can_answer {
        column = column.child(muted_wrapped(t, ui.t("knock.no_power")));
    }
    if key.answering {
        column = column.child(super::common::loading_line(t, ui.t("knock.answering")));
    }
    if let Some(why) = &key.error {
        column = column.child(error_line(t, &ui.why(why)));
    }
    boxed(column)
}
