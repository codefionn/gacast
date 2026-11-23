//! The trust screens: sessions, recovery, the verification panel, the
//! dialogs they open and the banners.
//!
//! Every state is said in words. The icon and the color repeat the words.

use gacast_core::{
    AppState, Command, CrossSigning, Dehydration, QrPurpose, Recovery, Session, UserId,
    Verification, VerificationPhase,
};
use schnellui::a11y::Role;
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, Button, ButtonAppearance, Column, Divider, Flex, Justify,
    LoadingSpinner, Pad, Panel, PasswordInput, Row, Spacer, Switch, Text, Theme, View as _,
    WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    action_lines, body_wrapped, boxed, error_dynamic, error_line, muted, muted_dynamic,
    muted_wrapped, qr_image_within, settings_card, titled, with_name, with_role,
};
use super::timeline::{marker, marker_body};
use super::video;
use crate::theme::{
    GROW, attention_surface, banner_list, banner_list_body, dialog_body, size, space, text,
};
use crate::ui::{
    Action, AnyViewRef, CardKey, RecoveryKey, RoomBannerKey, ScanKey, SessionsKey, Ui,
    VerifyStatus, display_name_of, verify_target_device, verify_target_self, verify_target_user,
};

/// Names the e2e tests click and read.
pub mod names {
    pub const SESSIONS: &str = "Sessions";
    pub const THIS_SESSION: &str = "This session";
    pub const VERIFIED: &str = "Verified";
    pub const NOT_VERIFIED: &str = "Not verified";
    /// The banner's button. Session rows name theirs "Verify <device id>".
    pub const VERIFY: &str = "Verify";
    pub const CARD_TITLE: &str = "This session is not verified";
    pub const BANNER: &str = "This session is not verified. Verify it to read encrypted history.";
    pub const VERIFY_WITH_SESSION: &str = "Verify with another session";
    pub const RECOVERY: &str = "Recovery";
    pub const SET_UP_RECOVERY: &str = "Set up recovery";
    pub const ENTER_KEY: &str = "Enter recovery key";
    /// The dehydrated device's switch.
    pub const DEHYDRATION: &str = "Receive messages while signed out";
    pub const CHANGE_KEY: &str = "Change recovery key";

    pub const SIGN_OUT_TITLE: &str = "Sign out a session";
    pub const PASSWORD: &str = "Password";
    pub const SIGN_OUT_SESSION: &str = "Sign out session";
    pub const CANCEL: &str = "Cancel";

    /// The field of the Enter recovery key dialog.
    pub const KEY_FIELD: &str = "Recovery key";
    pub const RECOVER: &str = "Recover";

    /// The dialog that shows a fresh key.
    pub const KEY_TITLE: &str = "Your recovery key";
    /// The read-only field that holds the key.
    pub const KEY_VALUE: &str = "Recovery key value";
    pub const COPY: &str = "Copy";
    pub const SAVED: &str = "I saved it";

    pub const VERIFICATION: &str = "Verification";
    /// The docked panel the flow runs in: a labelled group on the right of the window.
    pub const PANEL: &str = "Verification panel";
    /// Closes the panel, which cancels a flow that is still open.
    pub const CLOSE_PANEL: &str = "Close verification panel";
    pub const ACCEPT: &str = "Accept verification";
    pub const DECLINE: &str = "Decline verification";
    pub const CANCEL_FLOW: &str = "Cancel verification";
    pub const MATCH: &str = "They match";
    pub const MISMATCH: &str = "They don't match";
    pub const QUESTION: &str = "Do these match?";
    pub const DONE: &str = "Done";
    pub const CLOSE_FLOW: &str = "Close verification";
    pub const CANCELLED: &str = "Verification cancelled";
    /// The choice of methods.
    pub const CHOOSE: &str = "Choose how to verify.";
    pub const SHOW_QR: &str = "Show QR code";
    pub const SCAN_THEIRS: &str = "Scan code on the other device";
    pub const COMPARE_EMOJI: &str = "Compare emoji";
    pub const SCAN_THIS: &str = "Scan this with the other device.";
    /// The accessible name of our verification code. The bytes are not in any node.
    pub const QR_CODE: &str = "Verification QR code";
    pub const OTHER_WAYS: &str = "Other ways to verify";
    pub const STOP_SCANNING: &str = "Stop scanning";
    pub const CONFIRM_SCAN: &str = "Confirm";
    pub const DENY_SCAN: &str = "Deny";
    pub const SCANNED_QUESTION: &str = "Does the other device show a green checkmark?";

    pub const IDENTITY_OK: &str = "OK";
    pub const IDENTITY_WITHDRAW: &str = "Withdraw verification";
    pub const IDENTITY_VERIFY_AGAIN: &str = "Verify again";
    /// The button of the identity banner that opens the person's panel.
    pub const IDENTITY_REVIEW: &str = "Review identity";
    /// The spinner of a step that waits for the other side.
    pub const WAITING: &str = "In progress";
}

// ---- the alert ----

/// What every warning about trust starts with: a warning icon and a bold title in the
/// attention color, and under them what it means in the text color. The caller adds its
/// buttons and hands the column to `alert`.
pub(super) fn alert_lines(t: &Theme, title: String, body: String) -> Column {
    Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(marker_body(
            MdIcon::outlined("warning", outlined::ICON_WARNING),
            title,
            t.attention,
        ))
        // The text color at full contrast: the muted grey is hard to read on the alert's
        // pink in a light window and on its maroon in a dark one.
        .child(Text::new(body).size(text::body()).wrap(WrapMode::Word))
}

/// The box of a warning: a tint of the attention color with an outline in it. One look for
/// a session that is not verified, an identity that changed and a file that is not
/// encrypted.
pub(super) fn alert(t: &Theme, lines: Column) -> Panel {
    Panel::new()
        .padding(space::l())
        .radius(size::CARD_RADIUS)
        .surface(attention_surface(t))
        .outline(t.attention)
        .child(lines)
}

/// A caution with no buttons, for a page of another module: advice in the amber box, not a
/// failure or a trust alarm in red.
pub(crate) fn alert_note(t: &Theme, title: String, body: String) -> AnyView {
    let fill = crate::theme::caution_surface(t);
    let t = &crate::theme::cautioned(t);
    boxed(alert(t, alert_lines(t, title, body)).surface(fill))
}

/// A warning with no buttons in the red of `t`, for a page of another module: a real
/// exposure, such as messages anyone with the computer's files can read, and not advice.
pub(crate) fn alert_warning(t: &Theme, title: String, body: String) -> AnyView {
    boxed(alert(t, alert_lines(t, title, body)))
}

/// A warning with a title in the red of `t`, at `width`, for a dialog's body.
pub(crate) fn alert_at(t: &Theme, width: f32, title: String, body: String) -> AnyView {
    boxed(alert(t, alert_lines(t, title, body)).width(width))
}

// ---- profile sections ----

/// The words for the recovery state.
fn recovery_text(ui: &Ui, recovery: Recovery) -> String {
    ui.t(match recovery {
        Recovery::Unknown => "trust.recovery.unknown",
        Recovery::Disabled => "trust.recovery.disabled",
        Recovery::Enabled => "trust.recovery.enabled",
        Recovery::Incomplete => "trust.recovery.incomplete",
    })
}

/// The card at the top of the profile when this session is unverified.
pub(super) fn unverified_card(ui: &Ui, t: &Theme, key: &CardKey) -> AnyView {
    let (verify_ui, key_ui) = (ui.clone(), ui.clone());
    let own = key.verify.of(&verify_target_self());
    let locked = key.verify.busy;
    let column = alert_lines(t, ui.t("trust.card_title"), ui.t("trust.card_body")).child(
        Row::new()
            .gap(space::s())
            .wrap()
            .child(
                crate::views::common::button(ui.t("trust.verify_with_session"))
                    .on_click(move || {
                        verify_ui.dispatch(Command::RequestSelfVerification);
                    })
                    .reactive_attr(Attribute::Disabled, move || locked),
            )
            .child(
                crate::views::common::button(ui.t("trust.enter_key"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || key_ui.open_recover()),
            ),
    );
    boxed(alert(t, action_lines(ui, t, column, &own)))
}

/// The Sessions list: every device with its state in words.
pub(super) fn sessions_section(ui: &Ui, t: &Theme, key: &SessionsKey) -> AnyView {
    let sessions = &key.sessions;
    let mut column = Column::new().gap(space::s()).align(Align::Stretch);
    if sessions.is_empty() {
        // The list is on its way: a spinner beside the words, as every wait has.
        let words = ui.t("trust.no_sessions");
        column = column.child(
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(
                    schnellui::widgets::LoadingSpinner::new()
                        .size(size::glyph_small())
                        .name(words.clone()),
                )
                .child(muted(t, words)),
        );
    }
    // While this session is unverified, the banner over the page holds the one filled
    // button: a filled Verify on a row beside it made two first steps.
    let banner = sessions.iter().any(|s| s.this_session && !s.verified);
    for session in sessions {
        column = column.child(session_row(ui, t, session, &key.verify, banner));
    }
    settings_card(
        t,
        ui.t("trust.sessions"),
        ui.t("trust.sessions_about"),
        column,
    )
}

fn session_row(
    ui: &Ui,
    t: &Theme,
    session: &Session,
    verify: &VerifyStatus,
    banner: bool,
) -> AnyView {
    let title = session
        .display_name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| session.device_id.clone());
    // The session in use is in use now: its last request is this very minute.
    let seen = match session.last_seen_ts {
        _ if session.this_session => ui.t("trust.active_now"),
        Some(ts) => ui.f("trust.last_seen", &[("when", &ui.date_time(ts))]),
        None => ui.t("trust.last_seen_unknown"),
    };
    let mut head = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .child(Text::new(title).size(text::body()).bold());
    if session.this_session {
        // A status pill, as Explore marks a space: muted words in a line read as body text.
        head = head.child(super::explore::pill(
            t,
            t.accent,
            ui.t("trust.this_session"),
        ));
    }
    // At body size, a step over the id and the last-seen line under it: the trust state is
    // what the card is for, and in the caption size it was the smallest words on it.
    let state = if session.verified {
        state_mark(
            MdIcon::outlined("verified_user", outlined::ICON_VERIFIED_USER),
            ui.t("trust.verified"),
            t.positive,
        )
    } else {
        // A session of your own that is not verified could be someone else's: it reads as a
        // risk, in the attention color, not as a calm grey. The plain shield, as an unverified
        // person has it: the shield with a mark is for an identity that changed.
        state_mark(
            MdIcon::outlined("shield", outlined::ICON_SHIELD),
            ui.t("trust.not_verified"),
            t.attention,
        )
    };
    let mut actions = Row::new().gap(space::s()).align(Align::Center);
    if !session.verified && !session.this_session {
        let (ui, device) = (ui.clone(), session.device_id.clone());
        let locked = verify.busy;
        actions = actions.child(
            crate::views::common::button(
                ui.f("trust.verify_device", &[("device", &session.device_id)]),
            )
            .display(ui.t("trust.verify"))
            .appearance(if banner {
                ButtonAppearance::Outline
            } else {
                ButtonAppearance::Solid
            })
            .on_click(move || {
                ui.dispatch(Command::RequestDeviceVerification {
                    device: device.clone(),
                });
            })
            .reactive_attr(Attribute::Disabled, move || locked),
        );
    }
    if !session.this_session {
        let (ui, device) = (ui.clone(), session.device_id.clone());
        // Neutral, as Verify's neighbour: a red button on every row drowned the one alarm of
        // the page, the banner of an unverified session. The dialog it opens asks in red.
        actions = actions.child(
            crate::views::common::button(
                ui.f("trust.sign_out_device", &[("device", &session.device_id)]),
            )
            .display(ui.t("home.sign_out"))
            .appearance(ButtonAppearance::Outline)
            .on_click(move || ui.open_sign_out(&device)),
        );
    }
    let own = verify.of(&verify_target_device(&session.device_id));
    let mut details = Column::new()
        .gap(space::xs())
        .align(Align::Start)
        .child(head)
        // The state is a small mark with words under the name. The buttons at the right are
        // the row's only actions.
        .child(state)
        .child(subdued(t, session.device_id.clone()))
        .child(subdued(t, seen));
    details = action_lines(ui, t, details, &own);
    boxed(
        // The card's own surface with a hairline: on the muted ground the three tiles were
        // the heaviest blocks of the page, heavier than the cards around them.
        Panel::new()
            .surface(t.surface)
            .outline(t.outline)
            .padding(space::m())
            .radius(size::ROW_RADIUS)
            .child(
                Column::new().align(Align::Stretch).child(
                    // The actions go under the details when the row is narrow:
                    // German words are longer, and a narrow window gives the row little room.
                    Row::new()
                        .gap(space::m())
                        .align(Align::Center)
                        .wrap()
                        .child(Flex::new().grow(GROW).child(details))
                        .child(actions),
                ),
            ),
    )
}

/// A session's trust state: its mark and the words in `color`, at body size.
fn state_mark(glyph: MdIcon, words: String, color: schnellui::scene::Color) -> AnyView {
    boxed(
        Row::new()
            .gap(space::xs())
            .align(Align::Center)
            .child(glyph.size(size::glyph_small()).color(color))
            .child(
                Text::new(words)
                    .size(text::body())
                    .reactive_attr(Attribute::Color, move || color),
            ),
    )
}

fn subdued(t: &Theme, content: String) -> AnyView {
    let color = t.text_muted;
    boxed(
        Text::new(content)
            .size(text::caption())
            .reactive_attr(Attribute::Color, move || color),
    )
}

/// The Recovery section: the state in words and the actions that fit it.
pub(super) fn recovery_section(ui: &Ui, t: &Theme, key: &RecoveryKey) -> AnyView {
    let (recovery, cross_signing) = (key.recovery, key.cross_signing);
    let locked = key.locked;
    let mut actions = Row::new().gap(space::s());
    let (setup_ui, enter_ui, change_ui) = (ui.clone(), ui.clone(), ui.clone());
    let mut any = false;
    if recovery == Recovery::Disabled {
        any = true;
        actions = actions.child(
            crate::views::common::button(ui.t("home.set_up_recovery"))
                .on_click(move || setup_ui.dispatch(Command::SetupRecovery))
                .reactive_attr(Attribute::Disabled, move || locked),
        );
    }
    // The unverified card has its own Enter recovery key button.
    if recovery == Recovery::Incomplete && !key.unverified {
        any = true;
        actions = actions.child(
            crate::views::common::button(ui.t("trust.enter_key"))
                .on_click(move || enter_ui.open_recover()),
        );
    }
    if matches!(recovery, Recovery::Enabled | Recovery::Incomplete) {
        any = true;
        actions = actions.child(
            crate::views::common::button(ui.t("trust.change_key"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || change_ui.dispatch(Command::ResetRecoveryKey))
                .reactive_attr(Attribute::Disabled, move || locked),
        );
    }
    let words = recovery_text(ui, recovery);
    // While the state is on its way, a spinner beside the words, as every wait has.
    let state: AnyView = if recovery == Recovery::Unknown {
        boxed(
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(
                    schnellui::widgets::LoadingSpinner::new()
                        .size(size::glyph_small())
                        .name(words.clone()),
                )
                .child(muted(t, words)),
        )
    } else {
        // A mark before the words, as the Lock and Storage cards lead their state: the key in
        // green while recovery is on, in amber while this session misses secrets, grey off.
        let color = match recovery {
            Recovery::Enabled => t.positive,
            Recovery::Incomplete => crate::theme::caution(t),
            _ => t.text_muted,
        };
        boxed(
            Row::new()
                .gap(space::s())
                .align(Align::Start)
                .child(
                    Pad::insets(EdgeInsets {
                        top: size::error_mark_drop(),
                        ..EdgeInsets::default()
                    })
                    .child(
                        MdIcon::outlined("key", outlined::ICON_KEY)
                            .size(size::glyph_small())
                            .color(color),
                    ),
                )
                .child(
                    Flex::new()
                        .grow(GROW)
                        .shrink(crate::theme::SHRINK)
                        .basis(space::none())
                        .min_width(space::none())
                        .child(Text::new(words).size(text::body()).wrap(WrapMode::Word)),
                ),
        )
    };
    let mut column = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(state);
    if cross_signing == CrossSigning::NotSetUp {
        column = column.child(muted_wrapped(t, ui.t("trust.no_cross_signing")));
    }
    if any {
        column = column.child(actions);
    }
    // Each action says only its own words: Set up recovery and Change
    // recovery key are never shown together, so their lines do not clash.
    column = action_lines(ui, t, column, &key.setup);
    column = action_lines(ui, t, column, &key.reset);
    if recovery == Recovery::Enabled {
        // A rule parts the switch from Change recovery key: right under the button, the
        // switch read as part of that button's row.
        column = column
            .child(super::common::part_rule())
            .child(dehydration_row(ui, t, key));
        column = action_lines(ui, t, column, &key.dehydrate);
    }
    settings_card(
        t,
        ui.t("trust.recovery_title"),
        ui.t("trust.recovery_about"),
        column,
    )
}

/// "Receive messages while signed out": the dehydrated device (MSC3814).
/// Only with recovery set up, since the device's key lives in Secret Storage.
/// A server without it shows the switch off and disabled, with a line why.
fn dehydration_row(ui: &Ui, t: &Theme, key: &RecoveryKey) -> AnyView {
    let unsupported = key.dehydration == Dehydration::Unsupported;
    let fixed =
        unsupported || key.dehydration == Dehydration::Unknown || key.dehydrate.busy.is_some();
    let on = key.dehydration == Dehydration::On || key.asking;
    let name = ui.t("trust.dehydration");
    let toggle = ui.clone();
    let about = if unsupported {
        ui.t("trust.dehydration_unsupported")
    } else {
        ui.t("trust.dehydration_about")
    };
    boxed(
        // The switch stands beside its bold name, however many lines of help follow.
        Row::new()
            .gap(space::m())
            .align(Align::Start)
            .child(AnyViewRef::new(
                ui.kept_ref(names::DEHYDRATION),
                super::common::with_label(
                    // Disabled from the start and not only once the attribute is read, so the
                    // switch is drawn faded, as every switch that cannot move is.
                    Switch::new(on)
                        .disabled(fixed)
                        .on_toggle(move |v| toggle.set_dehydration(v))
                        .reactive_attr(Attribute::Disabled, move || fixed),
                    name.clone(),
                ),
            ))
            .child({
                // A server without the feature: the name is of normal weight, so the row does
                // not read as a switch that is merely off, but in the text color: muted beside
                // the faded switch it read as a broken row. Only the switch fades; the line
                // under it says why it cannot be turned on.
                let title = if unsupported {
                    boxed(Text::new(name).size(text::body()))
                } else {
                    boxed(Text::new(name).size(text::body()).bold())
                };
                // The name, then what the switch does, then what is wrong with it now and
                // its fix: a warning between the name and its help pushed the help under
                // the action it explains.
                // Stretched, so the warning panel below spans the column; the button keeps
                // its own width in a row.
                let mut words = Column::new()
                    .gap(space::xs())
                    .align(Align::Stretch)
                    .child(title)
                    .child(muted_wrapped(t, about));
                // After a restart the SDK can not refresh the device without Secret Storage,
                // which only the recovery key opens (see gacast-matrix's dehydration.rs).
                if key.dehydration == Dehydration::On && !key.rotating && !key.asking {
                    let refresh = ui.clone();
                    words = words
                        .child(Column::new().height(space::xs()))
                        // A panel in the caution colors, as the other problems on the
                        // security pages have: one amber line under a switch that is on
                        // read as a row in good health.
                        .child(super::common::warning_panel(
                            t,
                            ui.t("trust.dehydration_stale"),
                        ))
                        // An outlined button, as Change recovery key above it: a bare blue
                        // word read as a link to somewhere else.
                        .child(
                            Row::new().child(
                                super::common::button(ui.t("trust.dehydration_refresh"))
                                    .appearance(ButtonAppearance::Outline)
                                    .on_click(move || refresh.set_dehydration(true))
                                    .reactive_attr(Attribute::Disabled, move || fixed),
                            ),
                        );
                }
                words
            }),
    )
}

// ---- banners ----

/// The app-wide banner: this session is not verified. Verify opens Settings
/// on Security, where the Sessions card is.
fn trust_banner(ui: &Ui, t: &Theme, in_list: bool) -> AnyView {
    let verify_label = ui.t("trust.verify");
    let ui = ui.clone();
    let mut lines = alert_lines(t, ui.t("trust.not_verified"), ui.t("trust.banner"));
    if in_list {
        lines = lines.width(banner_list_body());
    }
    // A row, so the stretching column does not stretch the button.
    let lines = lines.child(
        Row::new().child(
            // Outlined: a filled accent button on the alert's tint is one color too many.
            crate::views::common::button(verify_label)
                .appearance(ButtonAppearance::Outline)
                .on_click(move || {
                    ui.open_settings(crate::ui::SettingsTab::Security);
                }),
        ),
    );
    let mut panel = alert(t, lines).padding(space::s()).radius(size::ROW_RADIUS);
    if in_list {
        panel = panel.width(banner_list());
    }
    boxed(panel)
}

/// The top of a room list: a verification request that waits for an answer, then on the DM
/// list the trust banner. Nothing when neither applies.
pub(super) fn list_banner(ui: &Ui, t: &Theme) -> AnyView {
    let key = ui.list_banner_key();
    let mut column = Column::new().gap(space::s()).align(Align::Start);
    if let Some((name, own)) = &key.request {
        column = column.child(request_banner(ui, t, name, *own));
    }
    if key.unverified {
        column = column.child(trust_banner(ui, t, true));
    }
    boxed(column)
}

/// Someone asks to verify: who, and Accept and Decline, where the user is looking. The home
/// page has the same request as a card.
fn request_banner(ui: &Ui, t: &Theme, name: &str, own: bool) -> AnyView {
    let title = if own {
        ui.t("notice.verify.title_self")
    } else {
        ui.f("notice.verify.title", &[("name", &name)])
    };
    let (accept_ui, decline_ui) = (ui.clone(), ui.clone());
    let column = Column::new()
        .width(banner_list_body())
        .gap(space::s())
        .align(Align::Stretch)
        // The title in the text color, as the same request's card on Home has it: a title in
        // the accent read as a link. A step larger than the list's rows, with the shield in
        // the accent, so the card reads as a request and not as one more selected row.
        .child(
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(
                    MdIcon::outlined("shield", outlined::ICON_SHIELD)
                        .size(size::glyph())
                        .color(t.accent),
                )
                .child(
                    Flex::new()
                        .grow(GROW)
                        .shrink(crate::theme::SHRINK)
                        .basis(space::none())
                        .min_width(space::none())
                        .child(
                            Text::new(title)
                                .size(text::lead())
                                .bold()
                                .wrap(WrapMode::Word),
                        ),
                ),
        )
        // Which session asks, by its name and id: "another session" alone left the user to
        // guess whether it was their new laptop or someone else's device.
        .child(muted_wrapped(
            t,
            if own && !name.is_empty() {
                ui.f("notice.verify.body_self_device", &[("device", &name)])
            } else if own {
                ui.t("notice.verify.body_self")
            } else {
                ui.t("notice.verify.body")
            },
        ))
        .child(
            // The buttons go on two lines where the German words are too long for one. They
            // have the height of an invite's Accept and Decline in the same list.
            Row::new()
                .gap(space::s())
                .wrap()
                .child(
                    crate::views::common::button(ui.t("notice.verify.accept_name"))
                        .display(ui.t("home.accept"))
                        .on_click(move || accept_ui.dispatch(Command::AcceptVerification)),
                )
                .child(
                    crate::views::common::button(ui.t("notice.verify.decline_name"))
                        .display(ui.t("home.decline"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || decline_ui.dispatch(Command::CancelVerification)),
                ),
        );
    // A card with an outline all round and no rule at its left: a rule there is what a
    // selected room row has, and the card read as one. A tint of the accent and an edge in
    // it: on the plain surface the request looked like one more row of the list, and it is
    // the one thing in the list that waits for an answer.
    let (fill, _) = crate::theme::mark_tint(t, t.accent, crate::theme::list_surface(t));
    boxed(
        Panel::new()
            .width(banner_list())
            .padding(space::m())
            .radius(size::CARD_RADIUS)
            .surface(fill)
            .outline(t.accent)
            .child(column),
    )
}

/// Under the room header: the trust banner and one red banner per user whose
/// identity changed.
pub(super) fn room_banner(ui: &Ui, t: &Theme, key: &RoomBannerKey) -> AnyView {
    let mut column = Column::new().gap(space::s()).align(Align::Stretch);
    if key.unverified {
        column = column.child(trust_banner(ui, t, false));
    }
    let many = key.warnings.len() > 1;
    for (user, name, was_verified) in &key.warnings {
        let error = if *was_verified {
            key.withdraw_error.as_ref()
        } else {
            key.acknowledge_error.as_ref()
        }
        .map(|m| ui.m(m));
        let error = error.as_deref();
        column = column.child(identity_banner(
            ui,
            t,
            &IdentityBanner {
                user,
                name,
                was_verified: *was_verified,
                many,
                error,
                verify: key.verify.of(&verify_target_user(user)),
                in_panel: key.panel_user.as_ref() == Some(user),
            },
        ));
    }
    // A rule ends the banners: the messages scroll out under a line, as they do under the
    // room's bar, and not under the edge of a card.
    if key.unverified || !key.warnings.is_empty() {
        column = column.child(schnellui::widgets::Divider::new());
    }
    boxed(column)
}

/// What one identity banner shows.
struct IdentityBanner<'a> {
    user: &'a UserId,
    name: &'a str,
    was_verified: bool,
    many: bool,
    error: Option<&'a str>,
    /// How Verify again goes: the person's panel starts it, and the banner says it too.
    verify: Action,
    /// The person's panel is open beside the room, with Verify again and Withdraw
    /// verification in it.
    in_panel: bool,
}

fn identity_banner(ui: &Ui, t: &Theme, banner: &IdentityBanner) -> AnyView {
    let IdentityBanner {
        user,
        name,
        was_verified,
        many,
        error,
        verify,
        in_panel,
    } = banner;
    let (was_verified, many) = (*was_verified, *many);
    // One banner reads "OK". With several, the user id keeps names apart.
    let label = |base: &str| {
        if many {
            format!("{base} {}", user.as_str())
        } else {
            base.to_owned()
        }
    };
    // Someone we verified needs their verification withdrawn: pinning does not
    // clear that warning. Someone we never verified needs one click of OK.
    let (advice, button) = if was_verified && *in_panel {
        // The panel that Review opens is open: its buttons are the next step, and a second
        // filled button here only took the words' width.
        (ui.t("trust.identity_advice_verified"), None)
    } else if was_verified {
        // What to do about it is in the person's panel, with who they are and their
        // devices: Verify again and Withdraw verification have one place.
        let (review_ui, review_user) = (ui.clone(), (*user).clone());
        (
            ui.t("trust.identity_advice_verified"),
            Some(boxed(
                Row::new().child(
                    // Filled: it is the banner's one next step.
                    crate::views::common::button(label(&ui.t("trust.review")))
                        .display(ui.t("trust.review"))
                        .on_click(move || {
                            review_ui.dispatch(Command::OpenUserPanel(review_user.clone()));
                        }),
                ),
            )),
        )
    } else {
        let (ui, user) = (ui.clone(), (*user).clone());
        (
            ui.t("notice.identity.body"),
            // A row, so the banner's stretching column does not stretch the button.
            Some(boxed(
                Row::new().child(
                    // Filled: it is the banner's one next step.
                    crate::views::common::button(label(&ui.t("home.ok")))
                        .display(ui.t("home.ok"))
                        .on_click(move || {
                            ui.dispatch(Command::PinIdentity { user: user.clone() });
                        }),
                ),
            )),
        )
    };
    // The words and the button share one row, so the banner takes little of the timeline's
    // height. The words wrap at what the button leaves them.
    let words = alert_lines(t, ui.f("trust.identity_changed", &[("name", name)]), advice);
    let mut line = Row::new().gap(space::m()).align(Align::Center).child(
        Flex::new()
            .grow(GROW)
            .shrink(crate::theme::SHRINK)
            .basis(space::none())
            .min_width(space::none())
            .child(words),
    );
    if let Some(button) = button {
        line = line.child(button);
    }
    let mut column = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(line);
    if let Some(error) = error {
        column = column.child(error_line(t, error));
    }
    column = action_lines(ui, t, column, verify);
    boxed(alert(t, column).radius(size::CARD_RADIUS))
}

// ---- dialogs ----

fn dialog_row(buttons: Row) -> Row {
    Row::new()
        .width(dialog_body())
        .gap(space::s())
        .child(Spacer::new())
        .child(buttons)
}

/// Sign out another session. The server wants the account password.
pub(super) fn sign_out_dialog(ui: &Ui, t: &Theme, device: &str) -> AnyView {
    let sig = ui.inner.sig;
    let (pending, pending_a, local, remote) = (
        sig.signout_pending,
        sig.signout_pending,
        sig.dialog_local,
        sig.signout_error,
    );
    let said_ui = ui.clone();
    let label = ui.with_state(|s| {
        s.trust
            .sessions
            .iter()
            .find(|x| x.device_id == device)
            .map(|x| match &x.display_name {
                Some(name) if !name.trim().is_empty() => format!("{name} ({device})"),
                _ => device.to_owned(),
            })
            .unwrap_or_else(|| device.to_owned())
    });
    let (input_ui, submit_ui, cancel_ui, dismiss_ui) =
        (ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let signing_out = ui.t("trust.signing_out");
    let body = Column::new()
        .gap(space::m())
        .width(dialog_body())
        .child(body_wrapped(
            ui.f("trust.sign_out_hint", &[("label", &label)]),
        ))
        .child(crate::views::common::named_caption(
            ui.t("login.password"),
            PasswordInput::new(String::new())
                .text_size(text::body())
                .width(dialog_body())
                .height(size::field())
                .on_input(move |v| {
                    input_ui.inner.forms.borrow_mut().signout_password = v.to_owned()
                }),
        ))
        .child(muted_dynamic(t, move || {
            if pending.get() {
                signing_out.clone()
            } else {
                String::new()
            }
        }))
        .child(error_dynamic(t, move || match local.get() {
            Some(message) => said_ui.m(&message),
            None => remote.get(),
        }))
        .child(dialog_row(
            Row::new()
                .gap(space::s())
                .child(
                    crate::views::common::button(ui.t("dialog.cancel"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || cancel_ui.close_sign_out()),
                )
                .child(crate::views::common::danger_confirm(
                    t,
                    crate::views::common::button(ui.t("trust.sign_out_session"))
                        .on_click(move || submit_ui.submit_sign_out())
                        .reactive_attr(Attribute::Disabled, move || pending_a.get()),
                )),
        ));
    boxed(
        crate::views::common::dialog_shell(ui, t, ui.t("trust.sign_out_title"))
            .persistent()
            .child(titled(ui.t("trust.sign_out_title"), body))
            .on_dismiss(move || dismiss_ui.close_sign_out()),
    )
}

/// Enter the recovery key.
pub(super) fn recover_dialog(ui: &Ui, t: &Theme) -> AnyView {
    let sig = ui.inner.sig;
    let (pending, pending_a, local, remote) = (
        sig.recover_pending,
        sig.recover_pending,
        sig.dialog_local,
        sig.recover_error,
    );
    let said_ui = ui.clone();
    let dehydrate = ui.recover_dehydrates();
    let checking = ui.t("trust.checking_key");
    let (input_ui, submit_ui, cancel_ui, dismiss_ui) =
        (ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let body = Column::new()
        .gap(space::m())
        .width(dialog_body())
        .child(body_wrapped(ui.t(if dehydrate {
            "trust.dehydration_key_hint"
        } else {
            "trust.recover_hint"
        })))
        .child(crate::views::common::named_caption(
            ui.t("trust.key_field"),
            PasswordInput::new(String::new())
                .text_size(text::body())
                .width(dialog_body())
                .height(size::field())
                .on_input(move |v| input_ui.inner.forms.borrow_mut().recovery_input = v.to_owned()),
        ))
        .child(muted_dynamic(t, move || {
            if pending.get() {
                checking.clone()
            } else {
                String::new()
            }
        }))
        .child(error_dynamic(t, move || match local.get() {
            Some(message) => said_ui.m(&message),
            None => remote.get(),
        }))
        .child(dialog_row(
            Row::new()
                .gap(space::s())
                .child(
                    crate::views::common::button(ui.t("dialog.cancel"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || cancel_ui.close_recover()),
                )
                .child(
                    crate::views::common::button(ui.t(if dehydrate {
                        "trust.dehydration_turn_on"
                    } else {
                        "trust.recover"
                    }))
                    .on_click(move || submit_ui.submit_recover())
                    .reactive_attr(Attribute::Disabled, move || pending_a.get()),
                ),
        ));
    boxed(
        crate::views::common::dialog_shell(ui, t, ui.t("trust.enter_key"))
            .persistent()
            .child(titled(ui.t("trust.enter_key"), body))
            .on_dismiss(move || dismiss_ui.close_recover()),
    )
}

/// A fresh recovery key, shown once. "I saved it" makes core drop it.
pub(super) fn recovery_key_dialog(ui: &Ui, t: &Theme) -> AnyView {
    // The key also sits in a block of text on the screen. That block holds its own copy
    // of the text. The copy belongs to the widget, so gacast cannot zeroize it. Only the
    // `Zeroizing` copies below are ours to wipe.
    let key: zeroize::Zeroizing<String> = ui.with_state(|s| {
        zeroize::Zeroizing::new(
            s.trust
                .recovery_key
                .as_ref()
                .map(|k| k.as_str().to_owned())
                .unwrap_or_default(),
        )
    });
    let groups: Vec<&str> = key.split_whitespace().collect();
    let lines: Vec<zeroize::Zeroizing<String>> = groups
        .chunks(size::KEY_GROUPS_PER_LINE)
        .map(|line| zeroize::Zeroizing::new(line.join(" ")))
        .collect();
    let (saved_ui, dismiss_ui, copy_ui) = (ui.clone(), ui.clone(), ui.clone());
    let note = ui.inner.sig.copy_note;
    let said_ui = ui.clone();
    let body = Column::new()
        .gap(space::m())
        .width(dialog_body())
        .align(Align::Stretch)
        // That the key is shown once is what the user must not miss: it leads, bold, and the
        // rest of the advice follows in body text.
        .child(
            Column::new()
                .gap(space::xs())
                .align(Align::Stretch)
                .child(
                    Text::new(ui.t("trust.key_once"))
                        .size(text::body())
                        .bold()
                        .wrap(WrapMode::Word),
                )
                .child(body_wrapped(ui.t("trust.key_hint"))),
        )
        .child(
            // The key is a block that is read and copied, not a field to type in: no caret,
            // and the keyboard starts on Copy. It is set in the mono face, in the groups of
            // four the key comes in, so 0 and O or l and I are told apart. The block says
            // its text as its value, the way the field it replaced did.
            Panel::new()
                .padding(space::m())
                .radius(size::ROW_RADIUS)
                .outline(t.separator)
                .surface(t.surface_muted)
                .child(with_role(
                    crate::views::common::with_value(
                        // Four groups a line, so the key is copied to paper and checked
                        // a line at a time.
                        crate::views::common::mono_lines(
                            t,
                            &lines.iter().map(|l| l.as_str()).collect::<Vec<_>>(),
                            text::lead(),
                            ui.t("trust.key_value"),
                        ),
                        key.as_str().to_owned(),
                    ),
                    Role::MultilineTextInput,
                )),
        )
        // Copy and I saved it share the footer: Copy at the left, under the block it copies,
        // and the dialog's one filled button at the right. What the copy did is said on the
        // line above them.
        .child(super::create::collapsing(
            crate::views::common::muted_dynamic_wrapped(
                t,
                schnellui::widgets::TextAlign::Start,
                move || said_ui.said(note.get().as_ref()),
            ),
            move || note.get().is_none(),
        ))
        .child(crate::views::common::dialog_footer(
            dialog_body(),
            Some(boxed(
                crate::views::common::button(ui.t("trust.copy"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || copy_ui.copy_recovery_key()),
            )),
            vec![boxed(
                crate::views::common::button(ui.t("trust.saved"))
                    .on_click(move || saved_ui.dismiss_recovery_key()),
            )],
        ));
    boxed(
        crate::views::common::dialog_shell(ui, t, ui.t("trust.key_title"))
            .persistent()
            .child(titled(ui.t("trust.key_title"), body))
            .on_dismiss(move || dismiss_ui.dismiss_recovery_key()),
    )
}

// ---- the verification panel ----

/// Who the flow is with, in the three shapes a sentence needs.
struct Who {
    /// Mid-sentence: "your session X", "Bob".
    plain: String,
    /// At the start of a sentence: "Your session X", "Bob".
    start: String,
    /// After "verify": "with your session X", "with Bob".
    with: String,
}

/// A session of the own account as the user knows it: its name and its id, or the id alone
/// when it has no name.
pub(crate) fn session_label(s: &AppState, id: &str) -> String {
    s.trust
        .sessions
        .iter()
        .find(|x| x.device_id == id)
        .and_then(|x| x.display_name.clone())
        .filter(|n| !n.trim().is_empty())
        .map(|n| format!("{n} ({id})"))
        .unwrap_or_else(|| id.to_owned())
}

/// Who a request on its way goes to, from the target the Verify button named, mid-sentence.
fn target_who(ui: &Ui, s: &AppState, target: &str) -> Option<String> {
    if target == verify_target_self() {
        return Some(ui.t("trust.who.another"));
    }
    if let Some(device) = target.strip_prefix(crate::ui::VERIFY_TARGET_DEVICE) {
        return Some(session_label(s, device));
    }
    let user = target.strip_prefix(crate::ui::VERIFY_TARGET_USER)?;
    UserId::new(user).ok().map(|u| display_name_of(s, &u))
}

fn who(ui: &Ui, s: &AppState, v: &Verification) -> Who {
    if v.self_verification {
        let device = v.other_device.as_deref().map(|id| session_label(s, id));
        match device {
            Some(device) => {
                let args: &[(&str, &dyn std::fmt::Display)] = &[("device", &device)];
                Who {
                    plain: ui.f("trust.who.session", args),
                    start: ui.f("trust.who.session_start", args),
                    with: ui.f("trust.who.with_session", args),
                }
            }
            None => Who {
                plain: ui.t("trust.who.another"),
                start: ui.t("trust.who.another_start"),
                with: ui.t("trust.who.with_another"),
            },
        }
    } else {
        let name = display_name_of(s, &v.other_user);
        Who {
            with: ui.f("trust.who.with_person", &[("name", &name)]),
            start: name.clone(),
            plain: name,
        }
    }
}

fn emoji_grid(ui: &Ui, t: &Theme, emoji: &[(String, String)], span: f32) -> AnyView {
    // On a dark panel a dark emoji (the top hat) all but vanished, and these pictures are
    // what the user compares. Each stands on a chip with an edge.
    // A mid tone in dark, so a black emoji still reads and the chips are not the brightest
    // blocks in the window; the muted surface in light. A hairline gives each its edge.
    let chip = crate::theme::emoji_chip(t);
    // A full first row spans the panel from edge to edge; a shorter last row is centred
    // under it, so seven emoji in rows of four and three do not leave a hole at the right.
    let mut grid = Column::new().gap(space::m()).align(Align::Center);
    // All seven on one line where the panel is wide enough, so they read in one sweep as the
    // other side shows them; else in two rows, the first one longer.
    // A cell never so wide that four of them overrun the panel: a larger layout widens the
    // cells, the pictures keep their size.
    let cell =
        size::emoji_cell().min((span + space::s()) / size::EMOJI_PER_ROW as f32 - space::s());
    let fit = ((span + space::s()) / (cell + space::s())).floor();
    let per_row = if fit >= emoji.len() as f32 {
        emoji.len().max(1)
    } else {
        size::EMOJI_PER_ROW
    };
    // Two rows share the panel's width out among their cells, so the grid ends where the
    // buttons under it end: four cells at their least width left half a wide panel empty.
    let cell = if per_row < emoji.len() {
        (span + space::s()) / per_row as f32 - space::s()
    } else {
        cell
    };
    for chunk in emoji.chunks(per_row) {
        let mut row = Row::new().gap(space::s());
        for (symbol, name) in chunk {
            let picture = Panel::new()
                .padding(space::xs())
                .radius(size::ROW_RADIUS)
                .outline(t.text_muted)
                .surface(chip)
                .child(super::sas_emoji::picture(symbol, name));
            row = row.child(
                Column::new()
                    .width(cell)
                    .gap(space::xs())
                    .align(Align::Center)
                    .child(picture)
                    .child(
                        // Body size: the names are half of what the two sides compare, and
                        // in the caption size they were the smallest words of the panel.
                        Text::new(super::sas_emoji::name(ui, name))
                            .size(text::body())
                            .role(Role::ListItem),
                    ),
            );
        }
        grid = grid.child(row);
    }
    boxed(grid)
}

/// A QR code on its plate: the paper of the code with the corners and the hairline of a card,
/// so in a dark window it reads as a card of the page and not as a white hole cut into it.
/// The plate has the code's own paper, so the quiet zone stays as wide as the standard asks.
pub(crate) fn qr_plate(t: &Theme, code: AnyView) -> AnyView {
    boxed(
        Panel::new()
            .padding(space::xs())
            .radius(size::CARD_RADIUS)
            .surface(crate::theme::QR_PAPER)
            .outline(t.outline)
            .child(code),
    )
}

/// The docked panel for the open verification flow: it sits beside the window's content and
/// covers nothing. `flow` is `None` while the request is on its way.
pub(super) fn verification_panel(
    ui: &Ui,
    t: &Theme,
    flow: Option<&Verification>,
    show_qr: bool,
    scan: Option<&ScanKey>,
    room: f32,
    span: f32,
) -> AnyView {
    let mut body = Column::new().gap(space::m()).align(Align::Stretch);
    // The answers of a step are stacked and as wide as the panel, the one that goes on
    // first. Every step has them in the same place, in English and in German.
    let mut answers: Vec<Button> = Vec::new();
    // The answer that ends the verification as failed: outlined in the attention color, as
    // every action that takes something away is.
    let mut refusal: Option<usize> = None;
    // A way back to the choice of methods, at the left of Cancel's line.
    let mut aside: Option<AnyView> = None;
    // The bar names the panel on every step, as the bars of the other side panels do. A
    // step's question is the body's heading.
    let title = ui.t("trust.verification");
    // The X of the Members and Person panels: it closes the panel, which ends a flow that is
    // still open. The head is as tall as the room's, so the rules under both are one line.
    let close_ui = ui.clone();
    let head = Row::new()
        .height(size::header())
        .gap(space::s())
        .align(Align::Center)
        .child(
            Flex::new()
                .grow(GROW)
                .shrink(crate::theme::SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(crate::views::common::bar_title(title)),
        )
        .child(crate::views::common::icon_button(
            t,
            ui.t("trust.close_panel"),
            MdIcon::outlined("close", outlined::ICON_CLOSE),
            move || close_ui.dispatch(Command::CloseSidePanel),
        ));
    let Some(v) = flow else {
        // Who the request goes to, as the step after it names them: a bare "Sending" left the
        // user to remember which Verify they pressed.
        let target = ui.verify_status().target;
        // The name goes in the line under the heading: in the heading it wrapped to a second
        // bold line in the narrow panel.
        let next = ui
            .with_state(|s| target.as_deref().and_then(|t| target_who(ui, s, t)))
            .map(|who| ui.f("trust.sending_next_to", &[("who", &who)]))
            .unwrap_or_else(|| ui.t("trust.sending_next"));
        body = body
            .child(waiting(ui, ui.t("trust.sending")))
            // What comes next, so the empty panel under the line is not a dead end.
            .child(muted_wrapped(t, next));
        // No flow exists to cancel yet: closing the panel cancels the one that arrives.
        let cancel_ui = ui.clone();
        let cancel = crate::views::common::cancel_button(ui.t("trust.cancel_flow"))
            .display(ui.t("dialog.cancel"))
            .on_click(move || cancel_ui.dispatch(Command::CloseSidePanel));
        return dock_panel(ui, t, head, body, None, None, Some(cancel));
    };
    let who = ui.with_state(|s| who(ui, s, v));
    match &v.phase {
        // The user accepted the notice, and the other side has not answered yet.
        VerificationPhase::Requested if v.incoming => {
            body = body.child(waiting(ui, ui.f("trust.accepting", &[("who", &who.plain)])));
        }
        VerificationPhase::Requested => {
            body = body
                .child(waiting(
                    ui,
                    ui.f("trust.waiting_accept", &[("who", &who.plain)]),
                ))
                // Where to accept it, as while the request was on its way.
                .child(muted_wrapped(t, ui.t("trust.sending_next")));
        }
        VerificationPhase::Ready | VerificationPhase::QrShown { .. } => {
            let payload = match &v.phase {
                VerificationPhase::QrShown { payload } => Some(payload),
                _ => None,
            };
            match (payload, show_qr, scan) {
                (Some(payload), true, _) => {
                    let back_ui = ui.clone();
                    aside = Some(other_ways(
                        crate::views::common::button(ui.t("trust.other_ways"))
                            .on_click(move || back_ui.show_verification_qr(false)),
                    ));
                    body = body
                        // Who is being verified, over the code: the panel beside an unrelated
                        // page did not say which device or person the code was for.
                        .child(body_wrapped(
                            ui.f("trust.verifying", &[("who", &who.plain)]),
                        ))
                        .child(muted_wrapped(t, ui.t("trust.scan_this")))
                        // The plate is as wide as the camera's picture of the scan step, the
                        // panel's width, with the code in its middle: the two steps of one
                        // flow had frames of two widths.
                        .child(qr_plate_across(
                            t,
                            room,
                            qr_image_within(
                                ui,
                                t,
                                payload,
                                ui.t("trust.qr_code"),
                                room - space::s(),
                            ),
                        ))
                        // The app waits for the other device, as every sign-in code says.
                        .child(super::login::progress_line(
                            ui,
                            t,
                            &ui.t("login.qr_waiting"),
                        ));
                }
                (_, _, Some(scan)) => {
                    let stop_ui = ui.clone();
                    // The QR code's way back, in the same place: it goes back to the ways to
                    // verify, which Cancel does not.
                    aside = Some(other_ways(
                        crate::views::common::button(ui.t("login.qr_stop_scan"))
                            .display(ui.t("trust.other_ways"))
                            .on_click(move || stop_ui.dispatch(Command::StopQrScan)),
                    ));
                    body = body
                        // Who is being verified, over the camera's picture, as over the code.
                        .child(body_wrapped(
                            ui.f("trust.verifying", &[("who", &who.plain)]),
                        ))
                        .child(video::scan_view_within(ui, t, scan, room));
                }
                _ => {
                    let (show_ui, scan_ui, sas_ui) = (ui.clone(), ui.clone(), ui.clone());
                    body = body.child(muted_wrapped(
                        t,
                        ui.f("trust.choose", &[("with", &who.with)]),
                    ));
                    let mut methods = Column::new().gap(space::s()).align(Align::Start);
                    if payload.is_some() {
                        methods = methods.child(
                            crate::views::common::button(ui.t("trust.show_qr"))
                                .on_click(move || show_ui.show_verification_qr(true)),
                        );
                    }
                    body = body.child(
                        methods
                            .child(
                                crate::views::common::button(ui.t("login.qr_scan_theirs"))
                                    .on_click(move || {
                                        scan_ui.dispatch(Command::StartQrScan(
                                            QrPurpose::Verification,
                                        ));
                                    }),
                            )
                            .child(
                                crate::views::common::button(ui.t("trust.compare_emoji"))
                                    .on_click(move || sas_ui.dispatch(Command::StartSas)),
                            ),
                    );
                }
            }
        }
        VerificationPhase::SasStarting => {
            // A short heading, and who the emoji are compared with on the line under it: in
            // the narrow panel the name alone wrapped to a second bold line.
            body = body
                .child(waiting(ui, ui.t("trust.starting_emoji")))
                .child(muted_wrapped(
                    t,
                    if v.self_verification {
                        ui.f("trust.starting_next_self", &[("who", &who.plain)])
                    } else {
                        ui.f("trust.starting_next", &[("who", &who.plain)])
                    },
                ));
        }
        VerificationPhase::Sas { emoji } => {
            let (match_ui, mismatch_ui) = (ui.clone(), ui.clone());
            body = body
                .child(
                    Text::new(ui.t("trust.question"))
                        .size(text::lead())
                        .bold()
                        .wrap(WrapMode::Word),
                )
                .child(body_wrapped(ui.f("trust.compare", &[("who", &who.plain)])))
                .child(emoji_grid(ui, t, emoji, span));
            answers.push(
                crate::views::common::button(ui.t("trust.match"))
                    .on_click(move || match_ui.dispatch(Command::ConfirmSas)),
            );
            refusal = Some(answers.len());
            answers.push(
                crate::views::common::button(ui.t("trust.mismatch"))
                    .on_click(move || mismatch_ui.dispatch(Command::MismatchSas)),
            );
        }
        VerificationPhase::QrScannedByOther => {
            let (yes_ui, no_ui) = (ui.clone(), ui.clone());
            let scanner = if v.self_verification {
                ui.t("trust.the_other_device")
            } else {
                who.start.clone()
            };
            body = body.child(muted_wrapped(
                t,
                ui.f("trust.scanned", &[("who", &scanner)]),
            ));
            answers.push(
                crate::views::common::button(ui.t("trust.confirm_scan"))
                    .on_click(move || yes_ui.dispatch(Command::ConfirmQrScanned)),
            );
            answers.push(
                crate::views::common::button(ui.t("trust.deny_scan"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || no_ui.dispatch(Command::DenyQrScanned)),
            );
        }
        VerificationPhase::WaitingForOther => {
            body = body.child(waiting(
                ui,
                ui.f("trust.waiting_confirm", &[("who", &who.plain)]),
            ));
        }
        VerificationPhase::Done => {
            let done_ui = ui.clone();
            // The end of the flow is plain from across the room: a large check, the word
            // and who is verified now.
            let positive = t.positive;
            body = body.child(
                Column::new()
                    .gap(space::s())
                    .align(Align::Center)
                    .child(
                        MdIcon::outlined("check_circle", outlined::ICON_CHECK_CIRCLE)
                            .size(size::VERIFY_DONE)
                            .color(positive),
                    )
                    // In the title size: the word is what the whole flow came to, and in the
                    // size of a step's question it stood smaller than the check over it.
                    .child(
                        Text::new(ui.t("trust.verified"))
                            .size(crate::theme::settings_card_title())
                            .bold()
                            .reactive_attr(Attribute::Color, move || positive),
                    ),
            );
            // Centered under the check and the word it explains, then what the verification
            // changes from now on, so the step does not end on a bare "done". Both in the
            // text color: a second paragraph in grey read as a weaker afterthought.
            body = body
                .child(boxed(
                    Text::new(if v.self_verification {
                        ui.f("trust.done_self", &[("who", &who.plain)])
                    } else {
                        ui.f("trust.done", &[("who", &who.start)])
                    })
                    .size(text::body())
                    .wrap(WrapMode::Word)
                    .align(schnellui::widgets::TextAlign::Center),
                ))
                .child(boxed(
                    Text::new(ui.t(if v.self_verification {
                        "trust.done_self_next"
                    } else {
                        "trust.done_next"
                    }))
                    .size(text::body())
                    .wrap(WrapMode::Word)
                    .align(schnellui::widgets::TextAlign::Center),
                ));
            answers.push(
                crate::views::common::button(ui.t("trust.done_button"))
                    .on_click(move || done_ui.dispatch(Command::CloseSidePanel)),
            );
        }
        VerificationPhase::Cancelled(reason) => {
            let close_ui = ui.clone();
            body = body
                .child(marker(
                    MdIcon::outlined("warning", outlined::ICON_WARNING),
                    ui.t("notice.verify.cancelled"),
                    t.attention,
                ))
                .child(muted_wrapped(t, ui.why(reason)));
            answers.push(
                crate::views::common::button(ui.t("trust.close_flow"))
                    .display(ui.t("dialog.close"))
                    .on_click(move || close_ui.dispatch(Command::CloseSidePanel)),
            );
        }
    }
    // Cancelling and closing both end the flow. Cancelling shows how it ended, closing goes.
    let cancel = (!v.phase.is_finished()).then(|| {
        let ui = ui.clone();
        crate::views::common::cancel_button(ui.t("trust.cancel_flow"))
            .display(ui.t("dialog.cancel"))
            .on_click(move || ui.dispatch(Command::CancelVerification))
    });
    // Each answer is as wide as the panel's content, so its edges are the edges of the
    // text above it at every width of the panel.
    let buttons = (!answers.is_empty()).then(|| {
        answers.into_iter().enumerate().fold(
            Column::new().gap(space::s()).align(Align::Stretch),
            |column, (at, answer)| {
                let answer = answer.width(span);
                // The refusal ends the flow, so it stands further off the answer over it: a
                // slip lands on the gap, not on it.
                if refusal == Some(at) {
                    column.child(
                        Pad::insets(EdgeInsets {
                            top: space::s(),
                            ..EdgeInsets::default()
                        })
                        .child(crate::views::common::danger(t, answer)),
                    )
                } else {
                    column.child(answer)
                }
            },
        )
    });
    dock_panel(ui, t, head, body, buttons, aside, cancel)
}

/// "Other ways to verify" as a link at the start of Cancel's line: a way back to the choice of
/// methods, which ends nothing.
fn other_ways(button: Button) -> AnyView {
    boxed(crate::views::common::link_action(
        button.side_pad(space::none()),
    ))
}

/// `qr_plate` `width` wide with the code in its middle, so the plate of the code to scan is as
/// wide as the camera's picture of the step that scans one.
fn qr_plate_across(t: &Theme, width: f32, code: AnyView) -> AnyView {
    boxed(
        Panel::new()
            .width(width)
            .padding(space::xs())
            .radius(size::CARD_RADIUS)
            .surface(crate::theme::QR_PAPER)
            .outline(t.outline)
            .child(
                Row::new()
                    .width(width - space::xs() - space::xs())
                    .justify(Justify::Center)
                    .child(code),
            ),
    )
}

/// A step that waits for the other side: a spinner and what it waits for. The words are the
/// step's heading, bold in the size of the emoji step's question: in body text the step had
/// no heading, and the line under it read as much as it did.
fn waiting(ui: &Ui, words: String) -> AnyView {
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Start)
            .child(
                // On the middle of the heading's first line.
                Pad::insets(EdgeInsets {
                    top: crate::theme::lead_spinner_drop(),
                    ..EdgeInsets::default()
                })
                .child(
                    LoadingSpinner::new()
                        .size(size::glyph_small())
                        .name(ui.t("login.busy")),
                ),
            )
            .child(
                Flex::new()
                    .grow(GROW)
                    .shrink(crate::theme::SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(
                        Text::new(words)
                            .size(text::lead())
                            .bold()
                            .wrap(WrapMode::Word),
                    ),
            ),
    )
}

/// The panel's frame: the header, the body, the buttons of the step stacked as wide as the
/// panel, and under them one line with `aside` at its start and Cancel at its end. It is a
/// labelled group, so a screen reader announces where the flow is.
fn dock_panel(
    ui: &Ui,
    t: &Theme,
    head: Row,
    body: Column,
    buttons: Option<Column>,
    aside: Option<AnyView>,
    cancel: Option<Button>,
) -> AnyView {
    let mut column = Column::new()
        .fill()
        .gap(space::m())
        .align(Align::Stretch)
        .child(head)
        .child(Divider::new())
        .child(body);
    if let Some(buttons) = buttons {
        column = column.child(buttons);
    }
    // Cancel is the way out of every step: an outlined button as wide as its word at the end
    // of the line under the answers, where a dialog has it. As wide as the answers it read as
    // one more answer under "They don't match", and as a blue word in the middle it read as a
    // link to somewhere else. A way back to the methods is a link at the line's start.
    // Where the two do not fit on one line (the German words are longer), Cancel goes under.
    // At the end in every step, with answers above or not: at the start in the steps that
    // wait it jumped from one side to the other as the flow went on.
    if aside.is_some() || cancel.is_some() {
        let mut line = Row::new()
            .gap(space::s())
            .wrap()
            .align(Align::Center)
            .justify(if aside.is_some() {
                Justify::SpaceBetween
            } else {
                Justify::End
            });
        if let Some(aside) = aside {
            line = line.child(aside);
        }
        if let Some(cancel) = cancel {
            line = line.child(cancel);
        }
        column = column.child(line);
    }
    // One rule on the side that meets the room sets the panel apart from it.
    let panel = crate::views::common::side_panel(
        t,
        column,
        ui.dock_place() == crate::ui::DockPlace::Beside,
    );
    boxed(with_name(
        with_role(panel, Role::Group),
        ui.t("trust.panel"),
    ))
}
