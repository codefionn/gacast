//! Knocking: the Ask to join preview of a knock room, with an optional reason and the
//! pending state after it, and the Requests to join section of the member list.

use gacast_core::{Command, KnockRequests, KnockState, Message, PublicRoom, space_initials};
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, ListRow, Row, Spacer, TextInput, Theme,
    ThemeProvider, View as _,
};

use super::common::{body_wrapped, boxed, button, error_line, muted_wrapped};
use crate::theme::{dialog_body, size, space, text};
use crate::ui::Ui;

/// Names the tests look for.
pub mod names {
    /// The button of a knock room in Explore, and the preview's title, without the room.
    pub const ASK: &str = "Ask to join";
    pub const REQUESTED: &str = "Requested";
    pub const REASON: &str = "Introduce yourself (optional)";
    pub const SEND: &str = "Send request";
    pub const REQUESTS: &str = "Requests to join";
    pub const DENY_REASON: &str = "Reason for denial (optional)";
    /// The way back out of a denial before it is sent.
    pub const KEEP: &str = "Cancel";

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
    /// The Deny of `name`'s request: the first click opens the reason in their row, the
    /// second, in the attention fill, sends the denial.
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
    /// The person whose request is being denied: their row asks for the reason.
    pub denying: Option<gacast_core::UserId>,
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

    /// Opens the reason of a denial in the row of `user`, or closes it with `None`. The
    /// reason starts empty, so words meant for one person never go to another.
    pub fn ask_deny_reason(&self, user: Option<gacast_core::UserId>) {
        self.inner.knock_form.borrow_mut().deny_reason.clear();
        self.inner.sig.knock_denying.set(user);
    }

    /// Denies the request of `user` in the open room, with the typed reason.
    pub fn deny_knock(&self, user: gacast_core::UserId) {
        let Some(room) = self.with_state(|s| s.timeline.as_ref().map(|(r, _)| r.clone())) else {
            return;
        };
        let reason = gacast_core::knock_reason(&self.inner.knock_form.borrow().deny_reason);
        self.ask_deny_reason(None);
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
        let denying = self.inner.sig.knock_denying.get();
        self.with_state(|s| {
            let list = s.knock_requests.clone()?;
            let open = matches!(&s.timeline, Some((r, _)) if *r == list.room);
            // A request that went away takes its open reason with it.
            let denying = denying.filter(|user| list.requests.iter().any(|r| r.user == *user));
            (open && !list.requests.is_empty()).then(|| RequestsKey {
                list,
                answering: s.pending.contains(&gacast_core::PendingOp::AnswerKnock),
                error: s.error_of(gacast_core::PendingOp::AnswerKnock).cloned(),
                denying,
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
        // What happens next is the dialog's news now: in the text color, not the muted grey
        // of a side note.
        body = body.child(
            schnellui::widgets::Text::new(ui.t("knock.pending"))
                .size(text::body())
                .wrap(schnellui::widgets::WrapMode::Word)
                .role(schnellui::a11y::Role::Status),
        );
    } else {
        // The field has its caption over it, as every field of the app has: with only a
        // hint inside it, typed words left the field with nothing to say what it is for.
        body = body
            .child(body_wrapped(ui.t("knock.about")))
            .child(super::common::named_caption(
                ui.t("knock.reason"),
                TextInput::new(ui.knock_reason())
                    .hint(ui.t("knock.reason_hint"))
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
            ));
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
    super::common::dialog_frame(ui, t, title, body, move || dismiss_ui.close_knock())
}

/// The Requests to join section above the member list: each person who knocked, what they
/// said, and Approve and Deny where the user's power allows.
pub(super) fn requests(ui: &Ui, t: &Theme, key: &RequestsKey, width: u32) -> AnyView {
    let mut column = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        // How many wait, in a quiet pill beside the heading, so a long list says its length
        // before it is scrolled.
        .child(
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(super::common::label_line(ui.t("knock.requests")))
                // In the accent: the requests wait for an answer, as an unread count does.
                .child(super::explore::pill(
                    t,
                    t.accent,
                    key.list.requests.len().to_string(),
                )),
        );
    let can_answer = key.list.can_invite || key.list.can_kick;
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
        let busy = key.answering;
        let denying = key.list.can_kick && key.denying.as_ref() == Some(&request.user);
        // The answers stand under the person, Deny then Approve, as labelled buttons at the
        // row's right end. Icons alone beside the name told the two apart by color only. The
        // rule between two requests keeps each pair with its person. While a denial's reason
        // is open, its own Deny and Cancel stand under the field instead.
        let mut answers = Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(Spacer::new());
        if key.list.can_kick && !denying {
            let (deny_ui, user) = (ui.clone(), request.user.clone());
            answers = answers.child(super::common::danger(
                t,
                button(ui.f("knock.deny_named", &[("name", &name)]))
                    .display(ui.t("knock.deny"))
                    .disabled(busy)
                    .on_click(move || {
                        if !busy {
                            deny_ui.ask_deny_reason(Some(user.clone()));
                        }
                    }),
            ));
        }
        if key.list.can_invite && !denying {
            let (approve_ui, user, room) =
                (ui.clone(), request.user.clone(), key.list.room.clone());
            answers = answers.child(
                button(ui.f("knock.approve_named", &[("name", &name)]))
                    .display(ui.t("knock.approve"))
                    .disabled(busy)
                    .on_click(move || {
                        if !busy {
                            approve_ui.dispatch(Command::ApproveKnock {
                                room: room.clone(),
                                user: user.clone(),
                            });
                        }
                    }),
            );
        }
        let answering = (key.list.can_kick || key.list.can_invite) && !denying;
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
        // What they said starts under their name, past the avatar, with a step of air under it.
        if let Some(reason) = &request.reason {
            column = column.child(
                schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                    left: space::s() + size::row_mark() + space::s(),
                    bottom: space::xs(),
                    ..schnellui::layout::EdgeInsets::default()
                })
                .child(said(ui, t, reason)),
            );
        }
        if answering {
            column = column.child(
                Row::new()
                    .width(width as f32)
                    .child(answers.width(width as f32)),
            );
        }
        // Deny asks for the reason in the person's own row, so a reason can only go with the
        // request it was written for. One field under all the requests sent it with whichever
        // was denied next.
        if denying {
            column = column.child(deny_reason(ui, t, &name, &request.user, busy, width));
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
    // A rule under the last request, as between two of them, so the members' caption under
    // it starts a section of its own and is not read as one more request.
    column = column.child(schnellui::widgets::Divider::new());
    boxed(column)
}

/// The reason of a denial, open in the row of the person denied: the field, who reads it, and
/// Cancel beside the Deny that sends it. Enter in the field sends it too.
fn deny_reason(
    ui: &Ui,
    t: &Theme,
    name: &str,
    user: &gacast_core::UserId,
    busy: bool,
    width: u32,
) -> AnyView {
    let (input_ui, submit_ui, deny_ui, keep_ui) = (ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let (submit_user, deny_user) = (user.clone(), user.clone());
    let field = super::common::captioned(
        ui.t("knock.deny_reason"),
        super::common::with_label(
            TextInput::new(ui.inner.knock_form.borrow().deny_reason.clone())
                .hint(ui.t("knock.deny_hint"))
                .text_size(text::body())
                .height(size::field())
                .width(width as f32)
                .on_input(move |typed| input_ui.set_deny_reason(typed))
                .on_submit(move || {
                    if !busy {
                        submit_ui.deny_knock(submit_user.clone());
                    }
                })
                .reactive_attr(Attribute::Disabled, move || busy),
            ui.t("knock.deny_reason"),
        ),
    );
    let actions = Row::new()
        .gap(space::s())
        .child(Spacer::new())
        .child(
            super::common::cancel_button(ui.t("dialog.cancel"))
                .on_click(move || keep_ui.ask_deny_reason(None)),
        )
        .child(super::common::danger_confirm(
            t,
            button(ui.f("knock.deny_named", &[("name", &name)]))
                .display(ui.t("knock.deny"))
                .on_click(move || {
                    if !busy {
                        deny_ui.deny_knock(deny_user.clone());
                    }
                })
                .disabled(busy),
        ));
    boxed(
        Column::new()
            .gap(space::s())
            .align(Align::Stretch)
            .child(field)
            .child(muted_wrapped(
                t,
                ui.f("knock.deny_reason_about", &[("name", &name)]),
            ))
            .child(actions),
    )
}

/// What a person wrote with their request, as a quote: a rule in the outline color beside
/// their words in the text color. "Message:" in front of grey words read as a field label.
fn said(ui: &Ui, t: &Theme, reason: &str) -> AnyView {
    let (rule, ink) = (t.outline, t.text);
    boxed(super::common::with_label(
        Row::new()
            .gap(space::s())
            .align(schnellui::widgets::Align::Stretch)
            .child(
                schnellui::widgets::Panel::new()
                    .width(size::QUOTE_RULE)
                    .no_outline()
                    .surface(rule),
            )
            .child(
                schnellui::widgets::Flex::new()
                    .grow(crate::theme::GROW)
                    .shrink(crate::theme::SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(
                        schnellui::widgets::Text::new(reason.to_owned())
                            .size(text::body())
                            .wrap(schnellui::widgets::WrapMode::Word)
                            .reactive_attr(Attribute::Color, move || ink),
                    ),
            ),
        ui.f("knock.said", &[("reason", &reason)]),
    ))
}
