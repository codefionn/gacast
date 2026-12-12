//! The home page: what needs the user (notices) and the accounts. The home server entry
//! at the top of the rail opens it. It takes the room list's place too. Nothing covers the
//! window.

use gacast_core::{Command, InviteAnswer, NoticeKind, space_initials};
use schnellui::a11y::Role;
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, Button, ButtonAppearance, Column, Divider, Flex, Justify, Pad,
    Panel, Row, Scroll, Stack, Text, Theme, View as _,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    boxed, card_grow, error_line, muted, muted_wrapped, with_label, with_role, with_value,
};
use crate::theme::{GROW, SHRINK, size, space, text};
use crate::ui::{HomeAccount, HomeKey, HomeNotice, SettingsTab, Ui};

/// Names the e2e tests click and read.
pub mod names {
    pub const PAGE: &str = "Home";
    pub const NOTIFICATIONS: &str = "Notifications";
    pub const NOTHING_NEW: &str = "No new notifications or invites";
    pub const ACCOUNTS: &str = "Accounts";
    /// The accessible value of the active account's button.
    pub const ACTIVE: &str = "Active";
    pub const ADD_ACCOUNT: &str = "Add account";
    pub const SETTINGS: &str = "Account settings";
    pub const SIGN_OUT: &str = "Sign out";
    pub const JOIN: &str = "Join";
    pub const DECLINE: &str = "Decline";
    pub const ACCEPT: &str = "Accept";
    pub const OK: &str = "OK";
    pub const VERIFY: &str = "Verify";
    pub const VERIFY_AGAIN: &str = "Verify again";
    pub const WITHDRAW: &str = "Withdraw verification";
    pub const SET_UP_RECOVERY: &str = "Set up recovery";
    pub const DISMISS: &str = "Dismiss";

    // Each card's buttons say what they act on, so several cards stay apart.
    /// The Accept button of the invitation to `room`.
    pub fn accept_invite(room: &str) -> String {
        format!("{ACCEPT} invite to {room}")
    }
    pub fn decline_invite(room: &str) -> String {
        format!("{DECLINE} invite to {room}")
    }
    pub fn ok(user: &str) -> String {
        format!("Accept {user}'s new identity")
    }
    pub fn withdraw(user: &str) -> String {
        format!("{WITHDRAW} for {user}")
    }
    pub fn verify_again(user: &str) -> String {
        format!("Verify {user} again")
    }
    pub fn verify_session() -> &'static str {
        "Verify this session"
    }
    /// The notice id keeps two finished verifications with the same user apart.
    pub fn dismiss(user: &str, notice: u64) -> String {
        format!("{DISMISS} verification with {user}, notice {notice}")
    }

    /// The Dismiss button of the notice that the user was removed from `room`.
    pub fn dismiss_removed(room: &str, notice: u64) -> String {
        format!("{DISMISS} removal from {room}, notice {notice}")
    }

    /// The Install button of the notice that gacast `version` is out.
    pub fn install_update(version: &str) -> String {
        format!("Install gacast {version}")
    }

    /// The button of the same notice where the app does not install releases itself.
    pub fn release_page(version: &str) -> String {
        format!("Open release page for gacast {version}")
    }

    /// The Dismiss button of the notice that gacast `version` was installed.
    pub fn dismiss_installed(version: &str, notice: u64) -> String {
        format!("{DISMISS} update to gacast {version}, notice {notice}")
    }
}

/// The page: the Notifications section, then Accounts.
pub(super) fn home(ui: &Ui, t: &Theme, key: &HomeKey) -> AnyView {
    let mut cards = Column::new().gap(space::m()).align(Align::Stretch);
    // A changed identity is the one warning among them: it comes first, the rest keep the
    // order they came in.
    let warning = |n: &&HomeNotice| matches!(n.kind, NoticeKind::IdentityChange { .. });
    for notice in key.notices.iter().filter(warning) {
        cards = cards.child(notice_card(ui, t, notice));
    }
    for notice in key.notices.iter().filter(|n| !warning(n)) {
        cards = cards.child(notice_card(ui, t, notice));
    }
    // Nothing to act on is one quiet line, not an empty card.
    let notifications: AnyView = if key.notices.is_empty() {
        muted(t, ui.t("home.nothing_new"))
    } else {
        boxed(cards)
    };
    let track = ui.clone();
    let notifications = section(ui.t("home.notifications"), notifications);
    let accounts = section(ui.t("home.accounts"), accounts(ui, t, &key.accounts));
    // Notifications head the page in every state, so the sections never swap places when the
    // last notice goes. With nothing new it is one quiet line over the accounts.
    let body = Column::new()
        .gap(space::xl())
        .align(Align::Stretch)
        .child(notifications)
        .child(accounts);
    // Air under the head's rule, and room under the last card, so it does not end at the
    // window's edge.
    let page = Pad::insets(EdgeInsets {
        top: space::m(),
        bottom: space::xxl(),
        ..EdgeInsets::default()
    })
    .child(
        // The column sits in the middle of the page, so a wide window has the same air on
        // both sides of it.
        centered(body),
    );
    boxed(
        Column::new()
            .fill()
            .align(Align::Stretch)
            // The head stays while the cards scroll under its rule. It is as wide as the
            // cards. They are centered in what the scrollbar leaves, so the head keeps the
            // same strip free and stands right over them.
            .child(
                Row::new()
                    .align(Align::Start)
                    .child(Flex::new().grow(GROW).basis(space::none()).child(
                        centered(Column::new().align(Align::Stretch).child(
                            super::common::page_header(
                                super::settings::nav_buttons(ui, t, key.back, key.forward),
                                ui.t("home.page"),
                            ),
                        )),
                    ))
                    // As wide as the strip the scroll under it keeps free for its bar, so the
                    // head and the cards have the same middle.
                    .child(Column::new().width(size::GUTTER)),
            )
            .child(
                // A card that scrolls out fades at the edge and is not cut through.
                Flex::new()
                    .grow(GROW)
                    .basis(space::none())
                    .child(super::common::scroll_edges(
                        t.page,
                        Scroll::new()
                            .label(ui.t("home.page"))
                            .scrollbar(true)
                            // The cards take the pane's width, not their own: a narrow
                            // window shrinks them instead of cutting their buttons off.
                            .fit_width()
                            // The strip for the bar is always there, so the cards do not
                            // move sideways when the page grows past the window.
                            .stable_gutter(true)
                            .initial_offset(ui.scroll_start(&ui.inner.home_scroll))
                            .on_scroll(move |y| track.inner.home_scroll.set(y))
                            .child(page),
                    )),
            ),
    )
}

fn section(title: String, body: AnyView) -> AnyView {
    boxed(
        Column::new()
            .gap(space::s())
            .align(Align::Stretch)
            // The heading of a group of cards, a step above the cards' own titles, so the page
            // reads as two sections and not as one list of cards under small grey words.
            .child(
                Text::new(title)
                    .size(text::title())
                    .bold()
                    .role(schnellui::a11y::Role::Heading),
            )
            .child(body),
    )
}

/// The accounts in one card: a row each with the user, the homeserver and a button, then what
/// applies to the active one.
fn accounts(ui: &Ui, t: &Theme, list: &[HomeAccount]) -> AnyView {
    let mut column = Column::new().gap(space::m()).align(Align::Stretch);
    let mut first = true;
    for account in list {
        let (pick_ui, id) = (ui.clone(), account.id.clone());
        // The person's own avatar colors, as everywhere else they appear. "Active account"
        // says which account is active.
        let seed = account.id.as_str();
        let (disc, ink) = (
            crate::theme::avatar_tint(t, seed),
            crate::theme::avatar_ink(t, seed),
        );
        let mark = Stack::new()
            .size(size::account_mark(), size::account_mark())
            .child(
                Panel::new()
                    .width(size::account_mark())
                    .height(size::account_mark())
                    .no_outline()
                    .radius(size::ROUND)
                    .surface(disc),
            )
            .child(
                Column::new()
                    .size(size::account_mark(), size::account_mark())
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .child(
                        Text::new(space_initials(account.id.as_str()))
                            .size(text::body())
                            .bold()
                            .reactive_attr(Attribute::Color, move || ink),
                    ),
            );
        // The user id names the server already, so no line under it repeats it.
        let mut words = Column::new().gap(space::none()).align(Align::Start).child(
            Text::new(account.id.as_str().to_owned())
                .size(text::body())
                .bold()
                .ellipsis(),
        );
        if account.active {
            let color = t.positive;
            words = words.child(
                Row::new()
                    .gap(space::xs())
                    .align(Align::Center)
                    .child(
                        MdIcon::outlined("check", outlined::ICON_CHECK)
                            .size(size::glyph_small())
                            .color(color),
                    )
                    .child(
                        Text::new(ui.t("home.signed_in_here"))
                            .size(text::caption())
                            .reactive_attr(Attribute::Color, move || color),
                    ),
            );
        }
        // The button is named by the account, so two rows stay apart. The active one leaves
        // the page for the chats, the others switch.
        let button = crate::views::common::button(account.id.as_str().to_owned())
            .display(if account.active {
                ui.t("home.open")
            } else {
                ui.t("home.switch")
            })
            // Outlined on every row: the notices over the card hold the page's filled
            // buttons, and Go to chats is a way out of the page, not a task on it.
            .appearance(ButtonAppearance::Outline)
            .on_click(move || pick_ui.dispatch(Command::SwitchAccount(id.clone())));
        let button: AnyView = if account.active {
            boxed(with_value(button, ui.t("home.active")))
        } else {
            boxed(button)
        };
        // Every account's actions stand in its own row at the right edge, in one line: Account
        // settings, then Go to chats (or Switch), and Sign out last, in the attention color, as every action that takes something away is. Spread over two
        // lines and both edges of the card, which button belonged to which account was a
        // guess.
        let mut row = Row::new()
            .gap(space::m())
            // The mark, the words and the row's buttons share one middle: an account that is
            // one line, its id, stands level with its mark.
            .align(Align::Center)
            .child(mark)
            .child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(words),
            );
        let mut buttons = Row::new().gap(space::s()).align(Align::Center);
        if account.active {
            let settings_ui = ui.clone();
            buttons = buttons.child(
                crate::views::common::button(ui.t("home.settings"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || settings_ui.open_settings(SettingsTab::Account)),
            );
        }
        buttons = buttons.child(button);
        // Sign out stands in the same line at the same gap: it keeps its attention color, and
        // a wider gap before it only made the row uneven.
        if account.active {
            let out_ui = ui.clone();
            buttons = buttons.child(crate::views::common::danger(
                t,
                crate::views::common::button(ui.t("home.sign_out"))
                    .tooltip(ui.f("home.sign_out_of", &[("user", &account.id.as_str())]))
                    .on_click(move || out_ui.dispatch(Command::SignOut)),
            ));
        }
        row = row.child(buttons);
        // A rule between two accounts, so each one's lines plainly belong together.
        if !first {
            column = column.child(Divider::new());
        }
        first = false;
        column = column.child(row);
    }
    let add_ui = ui.clone();
    // Adding one is about all the accounts, so it stands under them, apart from any row.
    column = column.child(Divider::new()).child(
        Row::new().align(Align::Center).child(
            crate::views::common::button(ui.t("home.add_account"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || add_ui.dispatch(Command::AddAccount)),
        ),
    );
    boxed(card_grow(t, column))
}

/// A button that reads `shown` and is named `name`.
fn action(name: impl Into<String>, shown: String, outline: bool) -> Button {
    crate::views::common::button(name.into())
        .display(shown)
        .appearance(if outline {
            ButtonAppearance::Outline
        } else {
            ButtonAppearance::Solid
        })
}

fn notice_card(ui: &Ui, t: &Theme, n: &HomeNotice) -> AnyView {
    let mut actions = Row::new().gap(space::s());
    let mut lines: Vec<String> = Vec::new();
    let title: String;
    match &n.kind {
        NoticeKind::VerificationRequest {
            user,
            self_verification,
        } => {
            title = if *self_verification {
                ui.t("notice.verify.title_self")
            } else {
                ui.f("notice.verify.title", &[("name", &n.name)])
            };
            if !*self_verification && n.name != user.as_str() {
                lines.push(user.as_str().to_owned());
            }
            lines.push(ui.t(if *self_verification {
                "notice.verify.body_self"
            } else {
                "notice.verify.body"
            }));
            let (accept_ui, decline_ui) = (ui.clone(), ui.clone());
            actions = actions
                .child(
                    action(
                        ui.t("notice.verify.accept_name"),
                        ui.t("home.accept"),
                        false,
                    )
                    .on_click(move || accept_ui.dispatch(Command::AcceptVerification)),
                )
                .child(
                    action(
                        ui.t("notice.verify.decline_name"),
                        ui.t("home.decline"),
                        true,
                    )
                    .on_click(move || decline_ui.dispatch(Command::CancelVerification)),
                );
        }
        NoticeKind::Invite {
            room,
            name,
            inviter,
        } => {
            title = ui.f("notice.invite.title", &[("name", name)]);
            lines.push(ui.f("notice.invite.by", &[("inviter", inviter)]));
            let in_flight = n.answer.as_ref().is_some_and(|a| a.error.is_none());
            match &n.answer {
                Some(InviteAnswer {
                    error: None,
                    accept,
                }) => {
                    lines.push(ui.t(if *accept {
                        "notice.invite.joining"
                    } else {
                        "notice.invite.declining"
                    }));
                }
                Some(InviteAnswer {
                    error: Some(error), ..
                }) => lines.push(ui.m(error)),
                None => {}
            }
            let (join_ui, decline_ui) = (ui.clone(), ui.clone());
            let (join_room, decline_room) = (room.clone(), room.clone());
            actions = actions
                .child(
                    // Accept, as the invitations in the direct messages say it.
                    action(
                        ui.f("home.accept_invite_named", &[("room", name)]),
                        ui.t("home.accept"),
                        false,
                    )
                    .disabled(in_flight)
                    .on_click(move || {
                        join_ui.dispatch(Command::AcceptInvite {
                            room: join_room.clone(),
                        });
                    }),
                )
                .child(
                    action(
                        ui.f("home.decline_invite", &[("room", name)]),
                        ui.t("home.decline"),
                        true,
                    )
                    .disabled(in_flight)
                    .on_click(move || {
                        decline_ui.dispatch(Command::DeclineInvite {
                            room: decline_room.clone(),
                        });
                    }),
                );
        }
        NoticeKind::IdentityChange { user, was_verified } => {
            title = ui.f("notice.identity.title", &[("name", &n.name)]);
            if n.name != user.as_str() {
                lines.push(user.as_str().to_owned());
            }
            let (ui_a, user_a) = (ui.clone(), user.clone());
            if *was_verified {
                lines.push(ui.t("notice.identity.body_verified"));
                let (ui_b, user_b) = (ui.clone(), user.clone());
                // Verify again is the safe answer, so it is first and filled. Withdrawing
                // takes the verification away and stays outlined. With verification with
                // other people off, only Withdraw is left.
                if ui.with_state(|s| s.peer_verification) {
                    actions = actions.child(
                        action(
                            ui.f("home.verify_again_named", &[("user", &user.as_str())]),
                            ui.t("home.verify_again"),
                            false,
                        )
                        .on_click(move || {
                            ui_b.dispatch(Command::RequestUserVerification {
                                user: user_b.clone(),
                            });
                        }),
                    );
                }
                actions = actions
                    // A wider gap than the row's own sets the action that takes something
                    // away apart from Verify again, as Sign out stands apart in Accounts: a
                    // slip off one must not land on the other.
                    .child(
                        Pad::insets(EdgeInsets {
                            left: space::m(),
                            ..EdgeInsets::default()
                        })
                        .child(crate::views::common::danger(
                            t,
                            action(
                                ui.f("home.withdraw_named", &[("user", &user.as_str())]),
                                ui.t("home.withdraw"),
                                true,
                            )
                            .on_click(move || {
                                ui_a.dispatch(Command::WithdrawVerification {
                                    user: user_a.clone(),
                                });
                            }),
                        )),
                    );
            } else {
                lines.push(ui.t("notice.identity.body"));
                actions = actions.child(
                    action(
                        ui.f("home.ok_named", &[("user", &user.as_str())]),
                        ui.t("home.ok"),
                        false,
                    )
                    .on_click(move || {
                        ui_a.dispatch(Command::PinIdentity {
                            user: user_a.clone(),
                        });
                    }),
                );
            }
        }
        NoticeKind::SessionNotVerified => {
            title = ui.t("notice.session.title");
            lines.push(ui.t("notice.session.body"));
            let verify_ui = ui.clone();
            actions = actions.child(
                action(ui.t("home.verify_session"), ui.t("home.verify"), false)
                    .on_click(move || verify_ui.dispatch(Command::RequestSelfVerification)),
            );
        }
        NoticeKind::SetUpRecovery => {
            title = ui.t("notice.recovery.title");
            lines.push(ui.t("notice.recovery.body"));
            let settings_ui = ui.clone();
            actions = actions.child(
                action(
                    ui.t("home.set_up_recovery"),
                    ui.t("home.set_up_recovery"),
                    false,
                )
                .on_click(move || settings_ui.open_settings(SettingsTab::Security)),
            );
        }
        NoticeKind::VerificationEnded {
            user,
            self_verification,
            cancelled,
        } => {
            if !*self_verification && n.name != user.as_str() {
                lines.push(user.as_str().to_owned());
            }
            match cancelled {
                None => {
                    // A line under the title says what the verification changed, so the
                    // card is not a title over a lone button.
                    let (heading, body) = if *self_verification {
                        (
                            ui.t("notice.verify.done_self"),
                            ui.t("notice.verify.done_body_self"),
                        )
                    } else {
                        (
                            ui.f("notice.verify.done", &[("who", &n.name)]),
                            ui.t("notice.verify.done_body"),
                        )
                    };
                    title = heading;
                    lines.push(body);
                }
                Some(reason) => {
                    title = ui.t("notice.verify.cancelled");
                    lines.push(ui.m(reason));
                }
            }
            let (dismiss_ui, id) = (ui.clone(), n.id);
            actions = actions.child(
                action(
                    ui.f(
                        "home.dismiss_named",
                        &[("user", &user.as_str()), ("id", &n.id)],
                    ),
                    ui.t("home.dismiss"),
                    true,
                )
                .on_click(move || dismiss_ui.dispatch(Command::DismissNotice(id))),
            );
        }
        NoticeKind::UpdateAvailable { version, installs } => {
            title = ui.f("notice.update.title", &[("version", version)]);
            if *installs {
                lines.push(ui.t("notice.update.body"));
                let install_ui = ui.clone();
                actions = actions.child(
                    action(
                        ui.f("home.install_update_named", &[("version", version)]),
                        ui.t("home.install_update"),
                        false,
                    )
                    .on_click(move || install_ui.dispatch(Command::InstallUpdate)),
                );
            } else {
                lines.push(ui.t("notice.update.body_by_hand"));
                // The page of the release that was found, through the same opener as every
                // other link.
                let open_ui = ui.clone();
                actions = actions.child(
                    action(
                        ui.f("home.release_page_named", &[("version", version)]),
                        ui.t("home.release_page"),
                        false,
                    )
                    .on_click(move || {
                        if let Some(page) = open_ui.with_state(|s| s.update.page.clone()) {
                            (open_ui.inner.opener.borrow())(&page);
                        }
                    }),
                );
            }
        }
        NoticeKind::UpdateInstalled { version } => {
            title = ui.f("notice.update.installed", &[("version", version)]);
            lines.push(ui.t("notice.update.restart"));
            let (dismiss_ui, restart_ui, id) = (ui.clone(), ui.clone(), n.id);
            // Restart now is the one filled button: the update waits for it. Dismiss, outlined,
            // leaves the restart for later.
            actions = actions.child(
                action(ui.t("home.restart_now"), ui.t("home.restart_now"), false)
                    .on_click(move || restart_ui.restart_app()),
            );
            actions = actions.child(
                action(
                    ui.f(
                        "home.dismiss_installed_named",
                        &[("version", version), ("id", &n.id)],
                    ),
                    ui.t("home.dismiss"),
                    true,
                )
                .on_click(move || dismiss_ui.dispatch(Command::DismissNotice(id))),
            );
        }
        NoticeKind::RemovedFromRoom {
            name,
            by,
            reason,
            banned,
            ..
        } => {
            let id = if *banned {
                "notice.removed.banned"
            } else {
                "notice.removed.kicked"
            };
            title = ui.f(id, &[("room", name), ("who", by)]);
            if let Some(reason) = reason {
                lines.push(ui.f("notice.removed.reason", &[("reason", reason)]));
            }
            let (dismiss_ui, id) = (ui.clone(), n.id);
            actions = actions.child(
                action(
                    ui.f(
                        "home.dismiss_removed_named",
                        &[("room", name), ("id", &n.id)],
                    ),
                    ui.t("home.dismiss"),
                    true,
                )
                .on_click(move || dismiss_ui.dispatch(Command::DismissNotice(id))),
            );
        }
    }
    // A changed identity is a trust warning, so it looks like the warning in the room: the
    // attention tint with its outline and the warning icon before the title.
    let warning = matches!(n.kind, NoticeKind::IdentityChange { .. });
    // Every card starts with an icon of its kind, in the same place, so the list reads as
    // one list: a shield for a verification, an envelope for an invitation, the warning
    // triangle in the attention color for a changed identity, the green check for good news.
    let (glyph, ink) = match &n.kind {
        NoticeKind::IdentityChange { .. } => (
            MdIcon::outlined("warning", outlined::ICON_WARNING),
            t.attention,
        ),
        NoticeKind::VerificationEnded {
            cancelled: None, ..
        } => (
            MdIcon::outlined("check_circle", outlined::ICON_CHECK_CIRCLE),
            t.positive,
        ),
        NoticeKind::VerificationEnded { .. } => {
            (MdIcon::outlined("info", outlined::ICON_INFO), t.text_muted)
        }
        NoticeKind::Invite { .. } => (MdIcon::outlined("mail", outlined::ICON_MAIL), t.text),
        // The way out of a room, as the timeline marks a leave.
        NoticeKind::RemovedFromRoom { .. } => {
            (MdIcon::outlined("logout", outlined::ICON_LOGOUT), t.text)
        }
        NoticeKind::SetUpRecovery => (MdIcon::outlined("key", outlined::ICON_KEY), t.text),
        NoticeKind::UpdateAvailable { .. } => (
            MdIcon::outlined("system_update_alt", outlined::ICON_SYSTEM_UPDATE_ALT),
            t.text,
        ),
        NoticeKind::UpdateInstalled { .. } => (
            MdIcon::outlined("check_circle", outlined::ICON_CHECK_CIRCLE),
            t.positive,
        ),
        // A request waits for an answer: its shield is in the accent, as on its card in the
        // direct messages.
        NoticeKind::VerificationRequest { .. } => {
            (MdIcon::outlined("shield", outlined::ICON_SHIELD), t.accent)
        }
        NoticeKind::SessionNotVerified => {
            (MdIcon::outlined("shield", outlined::ICON_SHIELD), t.text)
        }
    };
    // A warning's title has the attention color too, as the room's banner has it.
    let title_ink = if warning { t.attention } else { t.text };
    // News that asks nothing of the user, a verification that ended or an update that went
    // in, says so by its rule only: every card has one form and one title size.
    let title_size = text::lead();
    let head = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .child(glyph.size(size::glyph()).color(ink))
        .child(
            Text::new(title.clone())
                .size(title_size)
                .bold()
                .reactive_attr(Attribute::Color, move || title_ink),
        );
    let mut column = Column::new()
        .gap(space::s())
        .align(Align::Start)
        .child(head);
    for line in lines {
        column = column.child(muted_wrapped(t, line));
    }
    if let Some(error) = &n.error {
        column = column.child(error_line(t, &ui.why(error)));
    }
    column = column.child(actions);
    // Every notice is one kind of card: the plain card with a rule down its left side in
    // the color of its icon, the severity. Four styles (a red tint, a blue tint, a plain card
    // and a bare edge) read as four kinds of thing. A plain notice has the outline's grey.
    let rule = if warning {
        t.attention
    } else if matches!(n.kind, NoticeKind::Invite { .. }) {
        // An invitation waits for an answer, as a verification request does.
        t.accent
    } else if ink == t.text {
        t.outline
    } else {
        ink
    };
    let card = card_grow(
        t,
        Row::new()
            .gap(space::m())
            .align(Align::Stretch)
            .child(
                Panel::new()
                    .width(crate::theme::notice_rule())
                    .radius(size::ROUND)
                    .no_outline()
                    .surface(rule),
            )
            .child(
                Flex::new()
                    .grow(crate::theme::GROW)
                    .shrink(crate::theme::SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(column),
            ),
    );
    boxed(with_label(with_role(card, Role::Group), title))
}

/// `child` in the page column, in the middle of the pane: as wide as the column where the
/// pane has room, as wide as the pane where it has not, so a narrow window never cuts a
/// card's buttons off.
pub(super) fn centered(child: impl schnellui::widgets::View + 'static) -> Column {
    super::common::centered(crate::theme::page_column(), child)
}
