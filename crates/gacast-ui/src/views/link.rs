//! The Profile section that links a new device to this account (MSC4108).

use gacast_core::{Command, LinkDeviceState, QrPurpose};
use schnellui::widgets::{Align, AnyView, ButtonAppearance, Column, Justify, Row, Text, Theme};

use super::common::{
    body_wrapped, boxed, error_line, label_line, muted, muted_wrapped, nothing, qr_image,
    settings_card, status_line,
};
use super::login::{check_code_form, check_code_stack, user_code_view};
use super::video;
use crate::theme::{space, text};
use crate::ui::{LinkKey, Ui};

/// Names the e2e tests click and read.
pub mod names {
    pub const TITLE: &str = "Link a new device";
    pub const CONFIRM_TITLE: &str = "Confirm in your browser";
    pub const OPEN: &str = "Open";
    pub const CANCEL: &str = "Cancel";
    pub const CLOSE: &str = "Close";
    pub const SCAN_HINT: &str = "Scan this with the new device.";
}

/// The buttons that start a link, at the card's left edge, as every other settings form has
/// them.
fn actions(buttons: impl IntoIterator<Item = AnyView>) -> AnyView {
    let mut row = Row::new().gap(space::s()).justify(Justify::Start);
    for b in buttons {
        row = row.child(b);
    }
    boxed(row)
}

/// The buttons of a step once a link runs: at the card's left edge under the step, the main
/// one first, as every other settings form has them. At the card's right edge they stood
/// far from the narrow check code field they answer.
fn footer(buttons: impl IntoIterator<Item = AnyView>) -> AnyView {
    actions(buttons)
}

/// What to do on the two devices, as numbered lines: with only "Scan this" beside the code,
/// the user was not told what to open on the new device, or what comes after the scan.
fn steps(lines: impl IntoIterator<Item = String>) -> AnyView {
    let mut column = Column::new().gap(space::xs()).align(Align::Stretch);
    for (at, line) in lines.into_iter().enumerate() {
        column = column.child(
            Row::new()
                .gap(space::xs())
                .align(Align::Start)
                .child(Text::new(format!("{}.", at + 1)).size(text::body()))
                .child(
                    schnellui::widgets::Flex::new()
                        .grow(crate::theme::GROW)
                        .shrink(crate::theme::SHRINK)
                        .basis(space::none())
                        .min_width(space::none())
                        .child(body_wrapped(line)),
                ),
        );
    }
    boxed(column)
}

fn button(ui: &Ui, label: String, outline: bool, command: Command) -> AnyView {
    let ui = ui.clone();
    let b = crate::views::common::button(label).on_click(move || ui.dispatch(command.clone()));
    boxed(if outline {
        b.appearance(ButtonAppearance::Outline)
    } else {
        b
    })
}

pub(super) fn link_section(ui: &Ui, t: &Theme, key: &LinkKey) -> AnyView {
    // Only a server with QR login can link a device. A link that is already
    // under way stays visible if the offer goes away.
    if !key.offered && key.state.is_none() {
        return nothing();
    }
    let mut column = Column::new().gap(space::s()).align(Align::Stretch);
    let cancel = || button(ui, ui.t("dialog.cancel"), true, Command::CancelLinkDevice);
    match &key.state {
        None => match &key.scan {
            Some(scan) => {
                column = column
                    .child(video::scan_view(ui, t, scan))
                    .child(footer([button(
                        ui,
                        ui.t("login.qr_stop_scan"),
                        true,
                        Command::StopQrScan,
                    )]));
            }
            None => {
                column = column
                    .child(muted_wrapped(t, ui.t("link.about_scan")))
                    .child(actions([
                        button(
                            ui,
                            ui.t("link.title"),
                            true,
                            Command::LinkDevice { flow: 0 },
                        ),
                        button(
                            ui,
                            ui.t("login.qr_scan_theirs"),
                            true,
                            Command::StartQrScan(QrPurpose::LinkDevice),
                        ),
                    ]));
            }
        },
        Some(LinkDeviceState::ShowingCode { qr }) => {
            // The code at the card's left edge with its words beside it: what to do, that the
            // app waits, and Cancel under them. Centred under left-aligned words, the code
            // stood apart from them and Cancel sat alone at the far right.
            let beside = Column::new()
                .gap(space::m())
                .align(Align::Stretch)
                .child(steps([
                    ui.t("link.step_open"),
                    ui.t("link.scan_hint"),
                    ui.t("link.step_digits"),
                ]))
                // The app waits for the new device, as every shown code says.
                .child(super::login::progress_line(
                    ui,
                    t,
                    &ui.t("login.qr_waiting"),
                ))
                .child(Row::new().child(cancel()));
            column = column.child(boxed(
                Row::new()
                    .gap(space::l())
                    .align(Align::Start)
                    .child(crate::views::trust::qr_plate(t, qr_image(ui, t, qr)))
                    .child(
                        schnellui::widgets::Flex::new()
                            .grow(crate::theme::GROW)
                            .shrink(crate::theme::SHRINK)
                            .basis(space::none())
                            .min_width(space::none())
                            .child(beside),
                    ),
            ));
        }
        Some(LinkDeviceState::EnterCheckCode) => {
            column = column
                .child(muted_wrapped(t, ui.t("link.check_enter")))
                .child(boxed(check_code_form(ui, &key.message, t, true)))
                // The same stacked buttons as the sign-in card's check code.
                .child(check_code_stack(ui, true, Command::CancelLinkDevice));
        }
        Some(LinkDeviceState::ShowCheckCode { code }) => {
            column = column
                .child(muted_wrapped(t, ui.t("link.check_show")))
                .child(user_code_view(ui, t, &format!("{code:02}")))
                .child(footer([cancel()]));
        }
        Some(LinkDeviceState::Waiting) => {
            column = column
                .child(super::common::loading_line(t, ui.t("link.waiting")))
                .child(footer([cancel()]));
        }
        Some(LinkDeviceState::ConfirmInBrowser { url }) => {
            let (open_ui, link) = (ui.clone(), url.clone());
            column = column
                .child(label_line(ui.t("link.confirm_title")))
                .child(muted_wrapped(t, ui.t("link.confirm_hint")))
                .child(muted(t, url.clone()))
                .child(footer([
                    boxed(
                        crate::views::common::button(ui.t("link.open")).on_click(move || {
                            (open_ui.inner.opener.borrow())(&link);
                        }),
                    ),
                    cancel(),
                ]));
        }
        Some(LinkDeviceState::Done) => {
            column = column
                .child(status_line(t, &ui.t("link.done")))
                .child(footer([button(
                    ui,
                    ui.t("dialog.close"),
                    false,
                    Command::CancelLinkDevice,
                )]));
        }
        Some(LinkDeviceState::Failed(why)) => {
            column = column
                .child(error_line(t, &ui.why(why)))
                .child(footer([button(
                    ui,
                    ui.t("dialog.close"),
                    false,
                    Command::CancelLinkDevice,
                )]));
        }
    }
    settings_card(t, ui.t("link.title"), ui.t("link.about"), column)
}
