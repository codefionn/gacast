//! The Kick, Ban and Unban dialog of a member and the Report dialog of a message or the room.
//! Each takes an optional reason. The dialog shows its request on the way and the server's
//! refusal; it closes once the server took it.

use gacast_core::{Command, DialogState, ModerationAction, ReportTarget, TimelineId, UserId};
use schnellui::widgets::{
    AnyView, Attribute, ButtonAppearance, Column, Row, Spacer, Text, TextInput, Theme, View as _,
};

use super::common::{body_wrapped, boxed, button, error_with_cause};
use crate::theme::{dialog_body, size, space, text};
use crate::ui::Ui;

/// Names the tests look for.
pub mod names {
    pub const REASON: &str = "Reason (optional)";
    pub const REPORT_MESSAGE: &str = "Report message";
    pub const REPORT_ROOM: &str = "Report room";
    pub const SEND_REPORT: &str = "Send report";
    pub const REPORT_FAILED: &str = "The report could not be sent";
    pub const MODERATION_FAILED: &str = "The action failed.";

    /// The headline of a ban the server refused, and the dialog's title once it refused for
    /// good.
    pub fn failed_ban(name: &str) -> String {
        format!("{name} could not be banned")
    }

    /// The headline of an unban the server refused.
    pub fn failed_unban(name: &str) -> String {
        format!("The ban on {name} could not be lifted")
    }

    /// The dialog's title, which is also its confirm button.
    pub fn kick(name: &str) -> String {
        format!("Kick {name}")
    }
    pub fn ban(name: &str) -> String {
        format!("Ban {name}")
    }
    pub fn unban(name: &str) -> String {
        format!("Unban {name}")
    }
}

/// The moderation dialog that shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModerationKey {
    pub name: String,
    pub action: ModerationAction,
    pub state: DialogState,
}

/// The Report dialog that shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReportKey {
    pub room: bool,
    pub state: DialogState,
    /// What the report points at, as the dialog quotes it: the message's sender and time and
    /// its words, or the room's name.
    pub subject: Option<ReportSubject>,
}

/// The quote of a report's target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReportSubject {
    /// The sender and the time of a message, or the room's name.
    pub head: String,
    /// The message's words on one line; empty for a room.
    pub words: String,
}

impl Ui {
    /// Opens the Kick, Ban or Unban dialog for `user` of the open room, with no reason yet.
    pub fn open_moderation(&self, user: &UserId, action: ModerationAction) {
        let Some(room) = self.inner.timeline_room.borrow().clone() else {
            return;
        };
        self.inner.moderation_reason.borrow_mut().clear();
        self.dispatch(Command::OpenModeration {
            room,
            user: user.clone(),
            action,
        });
    }

    pub fn close_moderation(&self) {
        self.dispatch(Command::CloseModeration);
    }

    /// What the reason field of the moderation dialog holds.
    #[must_use]
    pub fn moderation_reason(&self) -> String {
        self.inner.moderation_reason.borrow().clone()
    }

    pub fn set_moderation_reason(&self, text: &str) {
        text.clone_into(&mut self.inner.moderation_reason.borrow_mut());
    }

    /// Sends the kick, ban or unban of the open dialog with its reason.
    pub fn confirm_moderation(&self) {
        let Some(d) = self.with_state(|s| s.moderation_dialog.clone()) else {
            return;
        };
        if d.state == DialogState::Sending {
            return;
        }
        self.dispatch(Command::Moderate {
            room: d.room,
            user: d.user,
            action: d.action,
            reason: self.moderation_reason().trim().to_owned(),
        });
    }

    /// Opens the Report dialog for the message `id` of the open room.
    pub fn open_report_message(&self, id: &TimelineId) {
        let room = self.inner.timeline_room.borrow().clone();
        let event = self.with_state(|s| {
            s.timeline.as_ref().and_then(|(_, items)| {
                items
                    .iter()
                    .find(|i| i.id == *id)
                    .and_then(|i| i.event_id.clone())
            })
        });
        if let (Some(room), Some(event)) = (room, event) {
            self.inner.report_reason.borrow_mut().clear();
            self.dispatch(Command::OpenReport {
                room,
                target: ReportTarget::Event(event),
            });
        }
        self.close_message_actions();
    }

    /// Opens the Report dialog for the open room.
    pub fn open_report_room(&self) {
        let room = self.inner.timeline_room.borrow().clone();
        if let Some(room) = room {
            self.open_report_of(room);
        }
    }

    /// Opens the Report dialog for `room`, open or not: the room list's menu has it too.
    pub fn open_report_of(&self, room: gacast_core::RoomId) {
        self.inner.report_reason.borrow_mut().clear();
        self.dispatch(Command::OpenReport {
            room,
            target: ReportTarget::Room,
        });
    }

    pub fn close_report(&self) {
        self.dispatch(Command::CloseReport);
    }

    #[must_use]
    pub fn report_reason(&self) -> String {
        self.inner.report_reason.borrow().clone()
    }

    pub fn set_report_reason(&self, text: &str) {
        text.clone_into(&mut self.inner.report_reason.borrow_mut());
    }

    /// Sends the report of the open dialog with its reason.
    pub fn send_report(&self) {
        let Some(d) = self.with_state(|s| s.report.clone()) else {
            return;
        };
        if d.state == DialogState::Sending {
            return;
        }
        self.dispatch(Command::Report {
            room: d.room,
            target: d.target,
            reason: self.report_reason().trim().to_owned(),
        });
    }

    pub(crate) fn moderation_key(&self) -> Option<ModerationKey> {
        let d = self.with_state(|s| s.moderation_dialog.clone())?;
        Some(ModerationKey {
            name: d
                .name
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| d.user.as_str().to_owned()),
            action: d.action,
            state: d.state,
        })
    }

    pub(crate) fn report_key(&self) -> Option<ReportKey> {
        let d = self.with_state(|s| s.report.clone())?;
        let subject = match &d.target {
            // "Room: help", not a lone bold "help": a bare name in the box did not say what
            // it was.
            ReportTarget::Room => Some(ReportSubject {
                head: self.f(
                    "report.subject_room",
                    &[(
                        "name",
                        &self.with_state(|s| crate::ui::room_name_of(s, &d.room)),
                    )],
                ),
                words: String::new(),
            }),
            ReportTarget::Event(event) => self
                .with_state(|s| {
                    s.timeline.as_ref().and_then(|(_, items)| {
                        items
                            .iter()
                            .find(|i| i.event_id.as_ref() == Some(event))
                            .map(|i| {
                                let name = i
                                    .sender_name
                                    .clone()
                                    .filter(|n| !n.trim().is_empty())
                                    .unwrap_or_else(|| i.sender.as_str().to_owned());
                                (name, i.timestamp_ms, i.body.clone())
                            })
                    })
                })
                .map(|(name, at, body)| ReportSubject {
                    head: self.f(
                        "report.subject",
                        &[("name", &name), ("time", &self.preview_time(at))],
                    ),
                    words: self.body_words(&body),
                }),
        };
        Some(ReportKey {
            room: d.target == ReportTarget::Room,
            state: d.state,
            subject,
        })
    }
}

/// The reason field under the caption that names it, as the fields of other forms are, so
/// it still says what it is once typed into. Enter sends.
/// The optional reason. After a refusal that asking again cannot change, the dialog only
/// reports: a reason the user gave stays readable in the field, which is off; with none, the
/// field goes, as an empty grey box said nothing. The same while the request is on its way:
/// an empty field that was off read as a reason that could not be seen.
fn reason_field(
    name: String,
    value: String,
    state: &DialogState,
    on_input: impl FnMut(&str) + 'static,
    on_submit: impl FnMut() + 'static,
) -> AnyView {
    let sending = blocked(state);
    let done = matches!(state, DialogState::Failed(why) if crate::i18n::final_refusal(why));
    if (done || sending) && value.trim().is_empty() {
        return super::common::nothing();
    }
    super::common::named_caption(
        name,
        TextInput::new(value)
            .text_size(text::body())
            .height(size::field())
            .width(dialog_body())
            .on_input(on_input)
            .on_submit(on_submit)
            .reactive_attr(Attribute::Disabled, move || sending),
    )
}

/// Whether the confirm button is off: the request is on its way, or the server refused in a
/// way that asking again cannot change.
pub(super) fn blocked(state: &DialogState) -> bool {
    match state {
        DialogState::Editing => false,
        DialogState::Sending => true,
        DialogState::Failed(why) => crate::i18n::final_refusal(why),
    }
}

/// Whether the server refused in a way that asking again cannot change.
pub(super) fn refused(state: &DialogState) -> bool {
    matches!(state, DialogState::Failed(why) if crate::i18n::final_refusal(why))
}

/// A dialog's title: its question while it asks, and what failed once the server refused for
/// good. "Ban Dave?" over a refusal still asked a question nobody could answer any more.
pub(super) fn title_for(state: &DialogState, ask: String, failed: &str) -> String {
    if refused(state) {
        failed.trim_end_matches('.').to_owned()
    } else {
        ask
    }
}

/// Why the server refused for good, under a title that already says what failed: its plain
/// words in the body's ink, then what the server said in its own words, muted, as a detail.
/// One run-on sentence said the same thing twice.
fn refusal(ui: &Ui, t: &Theme, why: &gacast_core::Message, unsupported: Option<&str>) -> AnyView {
    let mut lines = Column::new()
        .gap(space::xs())
        .align(schnellui::widgets::Align::Stretch);
    match ui.refusal_parts(why) {
        Some((plain, said)) => {
            // "This server does not support this" left the user to guess what "this" was: a
            // dialog that knows what it asked for says it.
            let plain = match unsupported {
                Some(id) if plain == ui.t("err.code.M_UNRECOGNIZED") => ui.t(id),
                _ => plain,
            };
            lines = lines.child(body_wrapped(plain));
            // The server's own words are a detail under the plain sentence, a size smaller:
            // at the same size, "The server said" read as the same thing said twice.
            if let Some(said) = said {
                let ink = t.text_muted;
                lines = lines.child(
                    Text::new(ui.f(
                        "dialog.server_said",
                        &[("said", &super::common::full_stop(&said))],
                    ))
                    .size(text::caption())
                    .wrap(schnellui::widgets::WrapMode::Word)
                    .reactive_attr(schnellui::widgets::Attribute::Color, move || ink),
                );
            }
        }
        None => lines = lines.child(body_wrapped(ui.why(why))),
    }
    // The warning mark before the lines, in the attention color, so a refusal does not look
    // like one more question with a Close button under it.
    boxed(
        Row::new()
            .gap(space::s())
            .align(schnellui::widgets::Align::Start)
            .child(
                schnellui_icons_md::MdIcon::outlined(
                    "warning",
                    schnellui_icons_md::outlined::ICON_WARNING,
                )
                .size(size::glyph())
                .color(t.attention),
            )
            // The lines take what the mark leaves of the dialog's width, so their words wrap.
            .child(lines.width(dialog_body() - size::glyph() - space::s())),
    )
}

/// The status of a dialog under its field: on the way, or refused with the server's words.
/// After a refusal for good the title says what failed (see [`title_for`]), so the body
/// only says why.
pub(super) fn state_lines(
    ui: &Ui,
    t: &Theme,
    state: &DialogState,
    sending: &str,
    failed: String,
) -> Column {
    state_lines_for(ui, t, state, sending, failed, None)
}

/// [`state_lines`] for a dialog that knows what it asked the server: `unsupported` is the id
/// of the sentence that says the server does not offer it.
fn state_lines_for(
    ui: &Ui,
    t: &Theme,
    state: &DialogState,
    sending: &str,
    failed: String,
    unsupported: Option<&str>,
) -> Column {
    let mut body = Column::new().gap(space::s());
    match state {
        DialogState::Editing => {}
        // Close stands beside the line while the request is on its way: the line under it
        // says that closing does not take the request back.
        DialogState::Sending => {
            body = body
                .child(super::common::loading_line(t, ui.t(sending)))
                .child(super::common::muted_wrapped(
                    t,
                    ui.t("dialog.close_running"),
                ));
        }
        // What failed and the server's reason as one block, not a red and a grey line.
        DialogState::Failed(why) if crate::i18n::final_refusal(why) => {
            body = body.child(refusal(ui, t, why, unsupported));
        }
        DialogState::Failed(why) => body = body.child(error_with_cause(t, &failed, &ui.why(why))),
    }
    body
}

pub(super) fn frame(
    ui: &Ui,
    t: &Theme,
    title: String,
    body: Column,
    on_dismiss: impl FnMut() + 'static,
) -> AnyView {
    super::common::dialog_frame(ui, t, title, body, on_dismiss)
}

/// The buttons at the bottom: Cancel and the confirm button.
/// `takes` is the theme when the step takes something away (kick, ban, ignore): the
/// confirm button is then the filled red of every last step that takes something away, as
/// Leave has it. The keyboard does not start on it: the reason field or Cancel comes first.
/// While `sending` the confirm
/// button is greyed, so a second click cannot send again.
/// After a refusal that asking again cannot change, the confirm button goes and Cancel
/// becomes Close: the one thing left to do is to leave.
pub(super) fn buttons(
    ui: &Ui,
    confirm: String,
    state: &DialogState,
    takes: Option<&Theme>,
    on_cancel: impl FnMut() + 'static,
    mut on_confirm: impl FnMut() + 'static,
) -> Row {
    let sending = blocked(state);
    let refused = matches!(state, DialogState::Failed(why) if crate::i18n::final_refusal(why));
    // While the request is on its way, the way out is Close: it shuts the dialog and the
    // request still goes. Cancel there promised to stop it.
    let on_way = *state == DialogState::Sending;
    let row = Row::new()
        .gap(space::s())
        .width(dialog_body())
        .child(Spacer::new())
        .child(
            button(ui.t(if refused || on_way {
                "dialog.close"
            } else {
                "dialog.cancel"
            }))
            .appearance(if refused {
                ButtonAppearance::Solid
            } else {
                ButtonAppearance::Outline
            })
            .on_click(on_cancel),
        );
    if refused {
        return row;
    }
    let go = button(confirm).disabled(sending).on_click(move || {
        if !sending {
            on_confirm();
        }
    });
    row.child(match takes {
        Some(t) => boxed(super::common::danger_confirm(t, go)),
        None => boxed(go),
    })
}

/// The Kick, Ban or Unban dialog: what the step does, the optional reason, and the button
/// that sends it.
pub(super) fn moderation_dialog(ui: &Ui, t: &Theme, key: &ModerationKey) -> AnyView {
    let (ask_key, title_key, about_key) = match key.action {
        ModerationAction::Kick => (
            "moderation.ask_kick",
            "moderation.kick_title",
            "moderation.kick_about",
        ),
        ModerationAction::Ban => (
            "moderation.ask_ban",
            "moderation.ban_title",
            "moderation.ban_about",
        ),
        ModerationAction::Unban => (
            "moderation.ask_unban",
            "moderation.unban_title",
            "moderation.unban_about",
        ),
    };
    // The title asks, as every confirmation does; the button says what it does.
    // The headline names what failed and whom.
    let failed = ui.f(
        match key.action {
            ModerationAction::Kick => "moderation.failed_kick",
            ModerationAction::Ban => "moderation.failed_ban",
            ModerationAction::Unban => "moderation.failed_unban",
        },
        &[("name", &key.name)],
    );
    let ask = title_for(&key.state, ui.f(ask_key, &[("name", &key.name)]), &failed);
    let title = ui.f(title_key, &[("name", &key.name)]);
    let (input_ui, submit_ui, cancel_ui, confirm_ui, dismiss_ui) =
        (ui.clone(), ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let mut body = Column::new()
        .align(schnellui::widgets::Align::Stretch)
        .gap(space::m())
        .width(dialog_body());
    // What the step would do matters only while it can still happen.
    if !refused(&key.state) {
        body = body.child(body_wrapped(ui.f(about_key, &[("name", &key.name)])));
    }
    let body = body
        .child(reason_field(
            ui.t("moderation.reason"),
            ui.moderation_reason(),
            &key.state,
            move |typed| input_ui.set_moderation_reason(typed),
            move || submit_ui.confirm_moderation(),
        ))
        .child(state_lines(ui, t, &key.state, "moderation.sending", failed))
        .child(buttons(
            ui,
            title.clone(),
            &key.state,
            (key.action != ModerationAction::Unban).then_some(t),
            move || cancel_ui.close_moderation(),
            move || confirm_ui.confirm_moderation(),
        ));
    frame(ui, t, ask, body, move || dismiss_ui.close_moderation())
}

/// What a report points at, quoted under the words that say where it goes: the sender and
/// time over the message's first line, or the room's name, in a muted inset box. Without it the
/// dialog never said which message or room it was about.
fn subject_quote(t: &Theme, subject: &ReportSubject) -> AnyView {
    let mut lines = Column::new()
        .gap(space::xs())
        .align(schnellui::widgets::Align::Stretch)
        .child(
            Text::new(subject.head.clone())
                .size(text::body())
                .bold()
                .ellipsis(),
        );
    if !subject.words.is_empty() {
        lines = lines.child(
            Text::new(subject.words.clone())
                .size(text::body())
                .ellipsis(),
        );
    }
    boxed(
        super::common::inset_panel(t)
            .padding(space::m())
            .radius(size::ROW_RADIUS)
            .child(lines),
    )
}

/// The Report dialog for a message or the room: who gets the report, the reason and Send.
pub(super) fn report_dialog(ui: &Ui, t: &Theme, key: &ReportKey) -> AnyView {
    let (title, about) = if key.room {
        (ui.t("report.room_title"), ui.t("report.about_room"))
    } else {
        (ui.t("report.message_title"), ui.t("report.about_message"))
    };
    let title = title_for(&key.state, title, &ui.t("report.failed"));
    let (input_ui, submit_ui, cancel_ui, confirm_ui, dismiss_ui) =
        (ui.clone(), ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let mut body = Column::new()
        .align(schnellui::widgets::Align::Stretch)
        .gap(space::m())
        .width(dialog_body());
    // Where the report goes matters only while it can still be sent.
    if !refused(&key.state) {
        body = body.child(body_wrapped(about));
    }
    if let Some(subject) = &key.subject {
        body = body.child(subject_quote(t, subject));
    }
    let body = body
        .child(reason_field(
            ui.t("moderation.reason"),
            ui.report_reason(),
            &key.state,
            move |typed| input_ui.set_report_reason(typed),
            move || submit_ui.send_report(),
        ))
        .child(state_lines_for(
            ui,
            t,
            &key.state,
            "report.sending",
            ui.t("report.failed"),
            Some(if key.room {
                "report.unsupported_room"
            } else {
                "report.unsupported_message"
            }),
        ))
        .child(buttons(
            ui,
            ui.t("report.send"),
            &key.state,
            None,
            move || cancel_ui.close_report(),
            move || confirm_ui.send_report(),
        ));
    frame(ui, t, title, body, move || dismiss_ui.close_report())
}
