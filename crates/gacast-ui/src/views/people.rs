//! People: the identity marks beside names, the user panel and the member list in the dock.
//!
//! Every state is said in words. The icon and the color repeat the words.

use gacast_core::{Command, DeviceTrust, space_initials};
use schnellui::a11y::Role;
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Divider, Flex, ListRow, Pad, Row, Scroll,
    Stack, Text, TextInput, Theme, ThemeProvider, View, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    action_lines, boxed, error_line, label_line, muted_wrapped, with_label, with_name, with_role,
};
use super::timeline::marker;
use crate::theme::{GROW, size, space, text};
use crate::ui::{AnyViewRef, IdentityMark, MembersDock, Ui, UserDock};

/// Names the tests click and read.
pub mod names {
    /// The docked panel for one person.
    pub const USER_PANEL: &str = "User panel";
    /// The docked member list.
    pub const MEMBER_PANEL: &str = "Member list";
    pub const CLOSE_USER: &str = "Close user panel";
    pub const CLOSE_MEMBERS: &str = "Close member list";
    /// The mark of a verified identity. The words are the accessible name.
    pub const VERIFIED_MARK: &str = "Verified";
    /// The red mark of an identity that changed after it was verified.
    pub const CHANGED_MARK: &str = "Identity changed";
    pub const DEVICES: &str = "Devices";
    /// The heading of the account's own panel: the devices are its sessions.
    pub const OWN_SESSIONS: &str = "Your sessions";
    pub const NO_OWN_SESSIONS: &str = "No sessions found yet.";
    pub const MESSAGE: &str = "Message";
    pub const NO_DEVICES: &str = "No devices found yet.";
    pub const LOADING_MEMBERS: &str = "Loading members…";
    /// The filter field above the member list.
    pub const FILTER: &str = "Filter members";
    /// A filter that leaves no member.
    pub const NO_MATCH: &str = "No members match";

    /// The sender name above a message, and the DM header's button: both open the user panel.
    pub fn show(name: &str) -> String {
        format!("Show {name}")
    }
    /// The members button of the room header. The count is 0 until the header is live.
    pub fn members(count: u64) -> String {
        if count == 0 {
            "Members".to_owned()
        } else {
            format!("Members ({count})")
        }
    }
    pub fn verify(name: &str) -> String {
        format!("Verify {name}")
    }
    pub fn message(name: &str) -> String {
        format!("{MESSAGE} {name}")
    }
    /// The menu at the end of the person panel's Message line, which holds Ignore.
    pub fn more(name: &str) -> String {
        format!("More actions for {name}")
    }
}

/// The icon and the words of `mark`, or nothing for a person who is not verified.
pub(super) fn mark_view(ui: &Ui, t: &Theme, mark: IdentityMark) -> Option<AnyView> {
    match mark {
        IdentityMark::None => None,
        IdentityMark::Verified => Some(boxed(marker(
            MdIcon::outlined("verified_user", outlined::ICON_VERIFIED_USER),
            ui.t("people.verified_mark"),
            t.positive,
        ))),
        // A shield with a mark, not the warning triangle that an unreadable message has:
        // the two sat a line apart and read as one thing.
        IdentityMark::Changed => Some(boxed(marker(
            MdIcon::outlined("gpp_maybe", outlined::ICON_GPP_MAYBE),
            ui.t("people.changed_mark"),
            t.attention,
        ))),
    }
}

/// The room header's button that opens the member list.
pub(super) fn members_button(ui: &Ui, count: u64) -> AnyView {
    let ui = ui.clone();
    let name = if count == 0 {
        ui.t("people.members")
    } else {
        ui.f("people.members_count", &[("count", &count)])
    };
    // An icon and the count in one button: the header's one filled button is the call.
    boxed(crate::views::common::themed(move |t| {
        // The button keeps a fill while the member list is open, so the header shows which
        // panel it opened.
        let open = ui.inner.sig.members_open;
        crate::views::common::icon_button_on(
            t,
            name,
            MdIcon::outlined("group", outlined::ICON_GROUP),
            // While the count is not known the button is the icon alone, square as its
            // neighbours are: a blank slot left an odd gap in the row of icons.
            (count > 0).then(|| count.to_string()),
            open,
            move || ui.dispatch(Command::OpenMembers),
        )
    }))
}

/// The header's icon button that opens the user panel of `user`.
pub(super) fn person_button(ui: &Ui, t: &Theme, user: &gacast_core::UserId, name: &str) -> AnyView {
    let label = ui.f("people.show", &[("name", &name)]);
    let (ui, user) = (ui.clone(), user.clone());
    crate::views::common::header_icon_button(
        t,
        label,
        // Not a person's outline: beside the members button's two heads it read as the same
        // button. The "i" says what the panel is, details about this person.
        MdIcon::outlined("info", outlined::ICON_INFO),
        move || ui.dispatch(Command::OpenUserPanel(user.clone())),
    )
}

/// A button that opens the user panel of `user`.
pub(super) fn show_button(
    ui: &Ui,
    user: &gacast_core::UserId,
    name: &str,
    shown: String,
    appearance: ButtonAppearance,
    text_size: f32,
) -> AnyView {
    let label = ui.f("people.show", &[("name", &name)]);
    let (ui, user) = (ui.clone(), user.clone());
    // A name inside a line of text stays as tall as the text. A button on its own is as tall
    // as the other controls.
    let button = if appearance == ButtonAppearance::Link {
        crate::views::common::link_action(crate::views::common::inline_button(label))
    } else {
        crate::views::common::button(label)
    };
    boxed(
        button
            .display(shown)
            .appearance(appearance)
            .text_size(text_size)
            .on_click(move || ui.dispatch(Command::OpenUserPanel(user.clone()))),
    )
}

/// The panel's frame: a labelled group, so a screen reader announces where the keyboard is.
/// `under` is the gap between the rule and the body: the member list's filter stands as far
/// under the rule as the room list's filter does under its own, so the two fields beside each
/// other share one top edge.
pub(super) fn frame(
    t: &Theme,
    place: crate::ui::DockPlace,
    label: String,
    head: Row,
    under: f32,
    body: impl View,
) -> AnyView {
    // The bar keeps its height whatever the body holds, so its rule stays on the room
    // header's line: a tall body squeezed the bar and moved the rule.
    let bar = Column::new()
        .gap(space::none())
        .align(Align::Stretch)
        .child(head)
        .child(Column::new().height(space::m()))
        .child(Divider::new())
        .child(Column::new().height(under));
    let column = Column::new()
        .fill()
        .gap(space::none())
        .align(Align::Stretch)
        .child(Flex::new().shrink(crate::theme::KEEP).child(bar))
        .child(body);
    // One rule on the side that meets the room sets the panel apart from it.
    let panel = crate::views::common::side_panel(t, column, place == crate::ui::DockPlace::Beside);
    boxed(with_name(with_role(panel, Role::Group), label))
}

/// A side panel's title: `key`'s words, or `of_key`'s with the room's name while the panel
/// has taken the room's place and its header with it.
pub(super) fn title(ui: &Ui, key: &str, of_key: &str, room_name: Option<&str>) -> String {
    match room_name {
        Some(room) => ui.f(of_key, &[("room", &room)]),
        None => ui.t(key),
    }
}

pub(super) fn head(title: String, close_name: String, ui: &Ui) -> Row {
    // In a narrow window the panel stands in the room's place: the way back to the room is
    // an arrow before the title, where the eye starts, and not an X at the far end.
    let alone = ui.dock_place() == crate::ui::DockPlace::Alone;
    let ui = ui.clone();
    let mut way_out = Some(crate::views::common::themed(move |t| {
        let close_ui = ui.clone();
        crate::views::common::icon_button(
            t,
            close_name.clone(),
            if alone {
                MdIcon::outlined("arrow_back", outlined::ICON_ARROW_BACK)
            } else {
                MdIcon::outlined("close", outlined::ICON_CLOSE)
            },
            move || close_ui.dispatch(Command::CloseSidePanel),
        )
    }));
    // As tall as the room's header, so the rules under both are one line.
    let mut row = Row::new()
        .height(size::header())
        .gap(space::s())
        .align(Align::Center);
    if alone && let Some(back) = way_out.take() {
        row = row.child(back);
    }
    // The title sits on the close button's line, as the verification panel's does.
    row = row.child(
        Flex::new()
            .grow(GROW)
            .shrink(crate::theme::SHRINK)
            .basis(space::none())
            .min_width(space::none())
            .child(crate::views::common::bar_title(title)),
    );
    match way_out {
        Some(close) => row.child(close),
        None => row,
    }
}

/// A panel head with a step back before the title, to the panel this one was opened from,
/// and the X that closes the panel at its end.
pub(super) fn head_with_back(
    title: String,
    close_name: String,
    back_name: String,
    on_back: impl Fn() + Clone + 'static,
    ui: &Ui,
) -> Row {
    let ui = ui.clone();
    Row::new()
        .height(size::header())
        .gap(space::s())
        .align(Align::Center)
        .child(crate::views::common::themed(move |t| {
            let back = on_back.clone();
            crate::views::common::icon_button(
                t,
                back_name.clone(),
                MdIcon::outlined("arrow_back", outlined::ICON_ARROW_BACK),
                back,
            )
        }))
        .child(
            Flex::new()
                .grow(GROW)
                .shrink(crate::theme::SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(crate::views::common::bar_title(title)),
        )
        .child(crate::views::common::themed(move |t| {
            let close_ui = ui.clone();
            crate::views::common::icon_button(
                t,
                close_name.clone(),
                MdIcon::outlined("close", outlined::ICON_CLOSE),
                move || close_ui.dispatch(Command::CloseSidePanel),
            )
        }))
}

/// The words for what this account knows of the person's identity.
fn state_words(ui: &Ui, d: &UserDock) -> String {
    ui.t(if d.own {
        match (&d.identity, d.violation) {
            (None, _) => "people.state.own_checking",
            (Some(i), _) if i.verified => "people.state.own_verified",
            (Some(_), _) => "people.state.own_unverified",
        }
    } else {
        match (&d.identity, d.violation) {
            (_, Some(true)) => "people.state.changed_verified",
            (_, Some(false)) => "people.state.changed",
            (None, None) => "people.state.checking",
            (Some(i), None) if i.verified => "people.state.verified",
            (Some(_), None) => "people.state.unverified",
        }
    })
}

fn device_row(ui: &Ui, t: &Theme, device: &DeviceTrust) -> AnyView {
    let title = device
        .display_name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| device.device_id.clone());
    let (glyph, label, color) = if device.verified {
        (
            MdIcon::outlined("verified_user", outlined::ICON_VERIFIED_USER),
            // Signed, not "Verified": a device of a person whose identity is not verified
            // read as a contradiction under "Not verified".
            ui.t("people.device_signed"),
            t.positive,
        )
    } else {
        (
            MdIcon::outlined("shield", outlined::ICON_SHIELD),
            ui.t("people.device_unsigned"),
            t.text_muted,
        )
    };
    // A device with no name shows that it has none, so every box has a name, its state and
    // its id: the same three lines.
    let shown = if title == device.device_id {
        ui.t("people.device_unnamed")
    } else {
        title.clone()
    };
    let column = Column::new()
        .gap(space::xs())
        .align(Align::Start)
        .child(
            Text::new(shown)
                .size(text::body())
                .bold()
                .wrap(WrapMode::Word),
        )
        // The state under the name and the id small under it, in the order of the session
        // cards in Settings, so a device reads the same in both places.
        .child(marker(glyph, label.clone(), color))
        .child({
            let quiet = t.text_muted;
            Text::new(device.device_id.clone())
                .size(text::caption())
                .reactive_attr(schnellui::widgets::Attribute::Color, move || quiet)
        });
    let column = column
        // Too thin to see: it claims the panel's width, so every device box is as wide.
        .child(Divider::new().thickness(space::none()));
    boxed(with_label(
        with_role(
            crate::views::common::inset_panel(t)
                .padding(space::s())
                .radius(size::ROW_RADIUS)
                .child(column),
            Role::Group,
        ),
        format!("{title}, {label}"),
    ))
}

/// The words of a presence dot: "Away, active 5 minutes ago", or only the state when the
/// server gave no time. They are the dot's accessible text.
pub(crate) fn presence_words(ui: &Ui, presence: &gacast_core::Presence) -> String {
    let now = (ui.inner.clock.borrow())();
    let (state, last) = gacast_core::presence_messages(presence, now);
    match last {
        Some(last) => ui.f(
            "presence.with_last",
            &[("state", &ui.m(&state)), ("last", &ui.m(&last))],
        ),
        None => ui.m(&state),
    }
}

/// The presence line of the person panel: the dot in its color, then its words.
fn presence_line(ui: &Ui, t: &Theme, presence: &gacast_core::Presence) -> AnyView {
    let words = presence_words(ui, presence);
    let color = crate::theme::presence_dot(t, presence.kind);
    boxed(with_name(
        Row::new()
            .gap(space::xs())
            .align(Align::Center)
            .child(
                Text::new(match presence.kind {
                    gacast_core::PresenceKind::Online => PRESENCE_DOT,
                    gacast_core::PresenceKind::Unavailable => PRESENCE_AWAY,
                    gacast_core::PresenceKind::Offline => PRESENCE_OFF,
                })
                .size(text::body())
                .reactive_attr(Attribute::Color, move || color),
            )
            .child(super::common::muted(t, words.clone())),
        words,
    ))
}

/// The dot before the words of the person panel's presence line.
const PRESENCE_DOT: &str = "●";
/// The glyphs of away and offline: the shapes of the list's dots.
const PRESENCE_AWAY: &str = "◉";
const PRESENCE_OFF: &str = "○";

/// The docked panel for one person.
pub(super) fn user_panel(ui: &Ui, t: &Theme, d: &UserDock) -> AnyView {
    let who = Column::new()
        .gap(space::xs())
        .align(Align::Center)
        .child(super::common::face(
            t,
            d.avatar.as_ref(),
            d.user.as_str(),
            &d.name,
            size::PERSON_AVATAR,
        ))
        .child(
            Text::new(d.name.clone())
                .size(text::title())
                .bold()
                .wrap(WrapMode::Word)
                .align(schnellui::widgets::TextAlign::Center),
        )
        .child({
            // Under the picture, centered as the name is.
            let muted = t.text_muted;
            Text::new(d.user.as_str().to_owned())
                .size(text::body())
                .wrap(WrapMode::Word)
                .align(schnellui::widgets::TextAlign::Center)
                .reactive_attr(Attribute::Color, move || muted)
        });
    let who = match &d.presence {
        Some(p) => who.child(presence_line(ui, t, p)),
        None => who,
    };
    let mut body = Column::new()
        .gap(space::m())
        .align(Align::Stretch)
        .child(who);
    // The state belongs to who they are, so it is centered under the name as well. The
    // left edge starts at Devices.
    let mut state = Column::new().gap(space::xs()).align(Align::Center);
    if let Some(mark) = mark_view(ui, t, d.mark) {
        state = state.child(mark);
    } else if d.identity.as_ref().is_some_and(|i| !i.verified) {
        // Not verified has the plain shield and its words, built as the other marks, so
        // the block keeps one form and one height in every state.
        state = state.child(marker(
            MdIcon::outlined("shield", outlined::ICON_SHIELD),
            ui.t("trust.not_verified"),
            t.text_muted,
        ));
    }
    let muted = t.text_muted;
    // While the identity is still checked, the line has the spinner every wait line has.
    let checking = d.identity.is_none() && (d.own || d.violation.is_none());
    // Centred lines keep some air at the panel's sides, so a long one wraps before it
    // touches them.
    let line: AnyView = if checking {
        super::common::loading_line(t, state_words(ui, d))
    } else {
        boxed(
            Pad::insets(EdgeInsets {
                left: space::l(),
                right: space::l(),
                ..EdgeInsets::default()
            })
            .child(
                Text::new(state_words(ui, d))
                    .size(text::body())
                    .wrap(WrapMode::Word)
                    .align(schnellui::widgets::TextAlign::Center)
                    .reactive_attr(Attribute::Color, move || muted),
            ),
        )
    };
    body = body.child(state.child(line));

    // The actions come right under who the person is, above the devices: in a short window
    // they were under the fold, under two device cards.
    let mut actions = Column::new().gap(space::s()).align(Align::Stretch);
    if !d.own {
        actions = person_actions(ui, t, d, actions);
    }
    if d.own {
        actions = actions.child(change_role(ui, d, panel_column(d)));
    }
    body = body.child(actions);

    // A rule parts the centred block about the person from the lists under it, so the
    // change to left-aligned lines reads as a new section.
    body = body.child(Divider::new());
    let mut devices = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(label_line(ui.t(if d.own {
            "people.own_sessions"
        } else {
            "people.devices"
        })));
    match d.identity.as_ref().map(|i| i.devices.as_slice()) {
        Some([]) | None => {
            let none = ui.t(if d.own {
                "people.no_own_sessions"
            } else {
                "people.no_devices"
            });
            devices = devices.child(muted_wrapped(t, none));
        }
        Some(list) => {
            for device in list {
                devices = devices.child(device_row(ui, t, device));
            }
        }
    }
    body = body.child(devices);
    // The scrollbar paints over what is under it, so the column keeps its strip free: the
    // cards and the buttons end before it, scrolled or not.
    let scroll = Scroll::new()
        .label(ui.t("people.user_panel"))
        .scrollbar(true)
        .child(
            // A little air between the buttons' right edge and the bar, so the bar never
            // reads as part of them.
            Pad::insets(EdgeInsets {
                right: size::GUTTER + space::xs(),
                ..EdgeInsets::default()
            })
            .child(body),
        );
    frame(
        t,
        d.place,
        ui.t("people.user_panel"),
        // Opened from the member list, its arrow goes back there.
        if ui.inner.user_from_members.get() {
            let list_ui = ui.clone();
            head_with_back(
                ui.t("timeline.person"),
                ui.t("people.close_user"),
                ui.t("people.back_to_members"),
                move || list_ui.dispatch(Command::OpenMembers),
                ui,
            )
        } else {
            head(ui.t("timeline.person"), ui.t("people.close_user"), ui)
        },
        space::m(),
        Flex::new().grow(crate::theme::GROW).child(scroll),
    )
}

/// The width of the Person panel's column: the panel less the strip of its scrollbar. The
/// buttons, the rule and the device cards all end at it, so the panel has one right edge.
fn panel_column(d: &UserDock) -> f32 {
    d.room as f32 - size::GUTTER - space::xs()
}

fn person_actions(ui: &Ui, t: &Theme, d: &UserDock, mut actions: Column) -> Column {
    let user = d.user.as_str();
    // Every action is as wide as the panel, so the stack has one left and one right edge.
    let wide = panel_column(d);
    // The buttons keep one order in every state: verifying (with Withdraw verification after
    // Verify again), Message and Change role, then, a gap apart, Ignore. A slip lands on the
    // gap, not on an action that takes something away, and Unignore no longer jumps to the
    // top and pushes Verify down.
    match d.violation {
        Some(true) => {
            let (withdraw_ui, again_ui) = (ui.clone(), ui.clone());
            let (withdraw_user, again_user) = (d.user.clone(), d.user.clone());
            // Verifying again is the way back to a trusted person, so it is the filled one
            // and comes first, as in the banner under the room header. With verification
            // with other people off, only Withdraw verification is left.
            if d.peer_verification {
                actions = actions.child(
                    crate::views::common::button(
                        ui.f("home.verify_again_named", &[("user", &user)]),
                    )
                    .display(ui.t("home.verify_again"))
                    .width(wide)
                    .on_click(move || {
                        again_ui.dispatch(Command::RequestUserVerification {
                            user: again_user.clone(),
                        });
                    })
                    .reactive_attr(Attribute::Disabled, {
                        let busy = d.busy;
                        move || busy
                    }),
                );
                // Only a request under way or refused has a line here, under the button it is
                // about: an empty one doubled the gap under it.
                if d.verify.busy.is_some() || d.verify.error.is_some() {
                    actions = actions.child(action_lines(ui, t, Column::new(), &d.verify));
                }
            }
            // Withdraw verification takes the trust back, so it is outlined in the attention
            // color under Verify again, the pair's quieter and riskier answer. As a link it
            // read as a weak aside for something that cannot be undone with a click.
            let mut taken = Column::new().gap(space::s()).align(Align::Start).child(
                crate::views::common::danger(
                    t,
                    crate::views::common::button(ui.f("home.withdraw_named", &[("user", &user)]))
                        .display(ui.t("home.withdraw"))
                        .width(wide)
                        .on_click(move || {
                            withdraw_ui.dispatch(Command::WithdrawVerification {
                                user: withdraw_user.clone(),
                            });
                        }),
                ),
            );
            if let Some(error) = &d.withdraw_error {
                taken = taken.child(error_line(t, &ui.why(error)));
            }
            actions = actions.child(taken);
        }
        Some(false) => {
            let (ok_ui, ok_user) = (ui.clone(), d.user.clone());
            actions = actions.child(
                crate::views::common::button(ui.f("home.ok_named", &[("user", &user)]))
                    .display(ui.t("home.ok"))
                    .width(wide)
                    .on_click(move || {
                        ok_ui.dispatch(Command::PinIdentity {
                            user: ok_user.clone(),
                        });
                    }),
            );
            if let Some(error) = &d.pin_error {
                actions = actions.child(error_line(t, &ui.why(error)));
            }
        }
        None => {
            let verified = d.identity.as_ref().is_some_and(|i| i.verified);
            // Verify shows only while verification with other people is on.
            if !verified && d.peer_verification {
                let (verify_ui, verify_user) = (ui.clone(), d.user.clone());
                // Until their identity is known there is nothing to verify yet.
                let busy = d.busy || d.identity.is_none();
                // Filled in every state, so the panel's buttons keep one look whether or not
                // the person is ignored.
                let button = Column::new().gap(space::xs()).align(Align::Start).child(
                    crate::views::common::button(ui.f("people.verify", &[("name", &d.name)]))
                        .width(wide)
                        .appearance(ButtonAppearance::Solid)
                        .on_click(move || {
                            verify_ui.dispatch(Command::RequestUserVerification {
                                user: verify_user.clone(),
                            });
                        })
                        .reactive_attr(Attribute::Disabled, move || busy),
                );
                actions = actions.child(action_lines(ui, t, button, &d.verify));
            }
        }
    }
    let (message_ui, message_user) = (ui.clone(), d.user.clone());
    // Message and Change role share one line, half the column each: stacked, with the
    // verify button, the panel ran past a short window and its devices went under the fold.
    // Outside a room Message has the line to itself. Ignore is rare and takes something
    // away: it waits in the menu at the line's end instead of standing across the panel as
    // a red button as large as Verify. For an ignored person the same menu has Unignore, so
    // the line looks the same in both states.
    // Change role shows only where the account's level may change this person's: a button
    // that could only fail was a dead end.
    let in_room = ui.open_room().is_some() && d.may_change_role;
    let line = wide - size::ACTION - space::s();
    let half = crate::theme::pair_half(line);
    let message = crate::views::common::button(ui.f("people.message", &[("name", &d.name)]))
        .display(ui.t("people.message_word"))
        .width(if in_room { half } else { line })
        .appearance(ButtonAppearance::Outline)
        .on_click(move || message_ui.message_user(&message_user));
    let row = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .child(message)
        .child(change_role(ui, d, half))
        .child(more_menu(ui, t, d));
    actions = actions.child(row);
    // An ignored person's note comes under the buttons, which keep their place in every
    // state: above them it pushed Verify down when the person was ignored.
    if d.ignored {
        actions = actions.child(ignored_note(ui, t, d));
    }
    actions
}

/// The menu at the end of the Message line: Ignore, in the attention color, or Unignore for
/// an ignored person. Both ask first.
fn more_menu(ui: &Ui, t: &Theme, d: &UserDock) -> AnyView {
    let (ignore_ui, ignore_user, ignored) = (ui.clone(), d.user.clone(), d.ignored);
    let name = ui.f("people.more", &[("name", &d.name)]);
    let words = if ignored {
        ui.f("ignore.unignore", &[("name", &d.name)])
    } else {
        ui.f("ignore.ignore", &[("name", &d.name)])
    };
    let menu = schnellui::widgets::ContextMenu::new()
        .name(name.clone())
        .item(
            schnellui::widgets::ContextMenuItem::new(words)
                .danger(!ignored)
                .on_select(move || ignore_ui.open_ignore(&ignore_user, !ignored)),
        );
    super::members::menu_button_tip(t, name, ui.t("people.more_tip"), menu)
}

/// Change role, in a room, `width` wide: opens the roles dialog on this person. Nothing
/// outside a room.
fn change_role(ui: &Ui, d: &UserDock, width: f32) -> AnyView {
    if ui.open_room().is_none() || !d.may_change_role {
        return crate::views::common::nothing();
    }
    let (power_ui, power_user) = (ui.clone(), d.user.clone());
    boxed(
        crate::views::common::button(ui.f("power.open_named", &[("name", &d.name)]))
            .display(ui.t("power.open"))
            .width(width)
            .appearance(ButtonAppearance::Outline)
            .on_click(move || power_ui.open_member_power(&power_user)),
    )
}

/// The note that the person is ignored. The state is a note on the muted ground of an inset
/// panel, across the panel as the buttons under it are, with the mark of hidden things: a
/// loose left-aligned line under the centred name read as a stray caption. Unignore stands in
/// it, filled: it is the step this state is about, and an outlined button at the foot of the
/// stack read as the least of the actions.
fn ignored_note(ui: &Ui, t: &Theme, d: &UserDock) -> AnyView {
    let words = Column::new()
        .gap(space::s())
        .align(Align::Start)
        .child(super::common::body_wrapped(ui.t("ignore.ignored_note")))
        .child(unignore_button(ui, d));
    boxed(
        crate::views::common::inset_panel(t)
            .width(panel_column(d))
            .padding(space::m())
            .radius(size::ROW_RADIUS)
            .child(
                Row::new()
                    .gap(space::s())
                    .align(Align::Start)
                    .child(
                        MdIcon::outlined("visibility_off", outlined::ICON_VISIBILITY_OFF)
                            .size(size::glyph_small())
                            .color(t.text_muted),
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

/// Unignore, outlined and as wide as its words, in the note of an ignored person: Verify
/// above stays the panel's one filled button. It asks first. Ignore is in the menu at the end
/// of the Message line (`more_menu`).
fn unignore_button(ui: &Ui, d: &UserDock) -> AnyView {
    let (ignore_ui, ignore_user) = (ui.clone(), d.user.clone());
    boxed(
        crate::views::common::button(ui.f("ignore.unignore", &[("name", &d.name)]))
            .display(ui.t("ignore.unignore_word"))
            .appearance(ButtonAppearance::Outline)
            .on_click(move || ignore_ui.open_ignore(&ignore_user, false)),
    )
}

/// The docked member list of the open room: a filter, then the people it leaves.
pub(super) fn member_panel(ui: &Ui, t: &Theme, d: &MembersDock) -> AnyView {
    let rows = ui.inner.regions.member_rows.begin(ui.member_rows_key(d));
    let scroll = Scroll::new()
        .label(ui.t("people.member_panel"))
        .scrollbar(true)
        .child(crate::ui::AnyViewRef::new(rows, member_rows(ui, t, d)));
    // No Invite of its own: the room's header has it beside the members button, or in its
    // menu when narrow. A second one here, a small outlined button over the filter, was the
    // same action twice in one view.
    let mut body = Column::new().gap(space::s()).align(Align::Stretch);
    // Requests to join come first, apart from the members: the filter below finds members,
    // and the members get a caption of their own once a section stands above them.
    if let Some(requests) = &d.requests {
        body = body
            .child(super::knock::requests(ui, t, requests, d.room))
            .child(super::common::label_line(ui.t("people.in_room")));
    }
    let body = body
        .child({
            // The field and, while it holds text, the button that empties it at its right
            // end, as the room list's filter has. Both are regions of their own, so typing
            // never builds the field again under the caret.
            let regions = &ui.inner.regions;
            let field = regions
                .member_filter_field
                .begin(ui.inner.member_filter_serial.get());
            let filled = !ui.member_filter().is_empty();
            let clear = regions.member_filter_clear.begin(filled);
            Stack::new()
                .size(d.room as f32, size::field())
                .child(AnyViewRef::new(field, filter_field(ui, d)))
                .child(
                    Row::new()
                        .size(d.room as f32, size::field())
                        .justify(schnellui::widgets::Justify::End)
                        .align(Align::Center)
                        .child(AnyViewRef::new(clear, filter_clear(ui, t, filled)))
                        .child(Column::new().size(size::BADGE_RING, size::BADGE_RING)),
                )
        })
        .child(Flex::new().grow(crate::theme::GROW).child(scroll));
    frame(
        t,
        d.place,
        ui.t("people.member_panel"),
        // With the room's header gone, the title says whose members these are.
        head(
            title(
                ui,
                "people.members",
                "people.members_of",
                d.room_name.as_deref(),
            ),
            ui.t("people.close_members"),
            ui,
        ),
        space::s(),
        Flex::new().grow(crate::theme::GROW).child(body),
    )
}

/// The group of the member list for the staff, by role, in the order they show.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Admins,
    Moderators,
    Members,
}

/// Which group of the member list a role falls in: admins (and the creator), moderators,
/// everyone else. A custom level goes by the role whose level it reaches.
fn rank(role: Option<gacast_core::Role>) -> Rank {
    match role.map(|r| r.level()) {
        Some(level) if level >= gacast_core::Role::Admin.level() => Rank::Admins,
        Some(level) if level >= gacast_core::Role::Moderator.level() => Rank::Moderators,
        _ => Rank::Members,
    }
}

/// The rows of the member list that the filter leaves: a person stays when their name or
/// their id contains what was typed, whatever the case.
pub(super) fn member_rows(ui: &Ui, t: &Theme, d: &MembersDock) -> AnyView {
    let needle = ui.member_filter().trim().to_lowercase();
    let mut rows = Column::new().gap(space::xs()).align(Align::Stretch);
    match &d.members {
        None => {
            rows = rows.child(super::common::loading_line(
                t,
                ui.t("people.loading_members"),
            ));
        }
        Some(list) => {
            let mut any = false;
            let matches = |member: &crate::ui::MemberRow| {
                needle.is_empty()
                    || member.name.to_lowercase().contains(&needle)
                    || member.user.as_str().to_lowercase().contains(&needle)
            };
            // Every row leaves room for the moderation button when any row has one, so the
            // rows keep one width.
            let menus = list.iter().chain(&d.banned).any(|m| !m.actions.is_empty());
            // Likewise every row keeps the presence dot's room when any row has a dot, so
            // the avatars start at one x.
            let dots = list.iter().chain(&d.banned).any(|m| m.presence.is_some());
            let banned: Vec<_> = d.banned.iter().filter(|m| matches(m)).collect();
            // The people in the room in groups by role, admins first, each under a caption
            // with its count, when the room has any admin or moderator: a role in small grey
            // words under a name was easy to miss. Without them one group, captioned only
            // when a Banned section stands under it.
            let shown: Vec<_> = list.iter().filter(|m| matches(m)).collect();
            let staffed = shown.iter().any(|m| rank(m.role) < Rank::Members);
            let mut groups: Vec<(&str, Vec<&crate::ui::MemberRow>)> = if staffed {
                vec![
                    ("members.group.admins", Vec::new()),
                    ("members.group.moderators", Vec::new()),
                    ("members.group.members", Vec::new()),
                ]
            } else {
                vec![("members.joined", Vec::new())]
            };
            for member in &shown {
                let at = if staffed {
                    rank(member.role) as usize
                } else {
                    Rank::Admins as usize
                };
                groups[at].1.push(*member);
            }
            let captioned = staffed || !banned.is_empty();
            for (name, members) in groups.iter().filter(|(_, m)| !m.is_empty()) {
                if captioned {
                    // Air above every caption, the first too, as above "Banned": under the
                    // filter field the first caption stood closer than the others did.
                    rows = rows.child(Column::new().height(space::s()));
                    rows = rows.child(label_line(ui.f(
                        "members.section",
                        &[("name", &ui.t(name)), ("count", &members.len())],
                    )));
                }
                for member in members {
                    any = true;
                    rows = rows.child(member_row(ui, t, d, member, (menus, dots, staffed), false));
                }
            }
            if !any && !list.is_empty() {
                // Centred under the field, as every other filter says it finds nothing.
                let said = ui.t("people.no_match");
                rows = rows.child(
                    Column::new()
                        .width(d.room as f32)
                        .align(Align::Center)
                        .child(Column::new().height(space::m()))
                        .child(super::common::muted_dynamic_wrapped(
                            t,
                            schnellui::widgets::TextAlign::Center,
                            move || said.clone(),
                        )),
                );
            }
            if !banned.is_empty() {
                // Air above the section's heading, as above "In the room".
                rows = rows
                    .child(Column::new().height(space::s()))
                    .child(label_line(ui.f(
                        "members.section",
                        &[("name", &ui.t("members.banned")), ("count", &banned.len())],
                    )));
                for member in banned {
                    rows = rows.child(member_row(ui, t, d, member, (menus, dots, false), true));
                }
            }
        }
    }
    boxed(rows)
}

/// One row of the member list: the person, their role and identity mark, and the
/// moderation button when `menus` (then a row with nothing to offer keeps its room). With
/// `dots`, a row without presence keeps an unseen dot's room. A `banned` person's row looks
/// like the others, with their own avatar: the Banned caption over it says what they are, and
/// a grey disc under 1.5:1 read as a blank.
fn member_row(
    ui: &Ui,
    t: &Theme,
    d: &MembersDock,
    member: &crate::ui::MemberRow,
    (menus, dots, grouped): (bool, bool, bool),
    banned: bool,
) -> AnyView {
    // A banned person's way back is a labelled Unban beside the row: behind a menu with that
    // one entry it was a button that said nothing of what it did.
    let unban = banned
        && member
            .actions
            .contains(&gacast_core::ModerationAction::Unban);
    let width = if unban {
        d.room as f32
            - crate::theme::inline_action()
            - crate::theme::kebab_edge()
            - space::xs()
            - space::xs()
    } else if menus {
        d.room as f32 - size::ACTION - space::xs()
    } else {
        d.room as f32
    };
    let (row_ui, user) = (ui.clone(), member.user.clone());
    let initial = space_initials(&member.name);
    let (disc, ink) = (
        crate::theme::avatar_tint(t, member.user.as_str()),
        crate::theme::avatar_ink(t, member.user.as_str()),
    );
    let mut row = ListRow::new(member.name.clone())
        .width(width)
        .height(crate::theme::row_title())
        .padding(space::s())
        .leading_mark(initial, disc, ink, size::row_mark())
        .leading_mark_text(text::body())
        .title_size(text::body())
        .meta_size(text::caption())
        .on_click(move || {
            row_ui.inner.user_from_members.set(true);
            row_ui.dispatch(Command::OpenUserPanel(user.clone()));
        });
    // The role leads the line under the name: a narrow row cuts the end of the line, and the
    // id is the part that can go. Under a caption that names it, Admin and Moderator are not
    // said again; the creator and a custom level still say what they are.
    let role = member.role.map(|r| super::members::role_words(ui, r));
    let drawn_role = member
        .role
        .filter(|r| {
            !grouped || matches!(r, gacast_core::Role::Creator | gacast_core::Role::Custom(_))
        })
        .map(|r| super::members::role_words(ui, r));
    // Every state says so in words after the role, Online too: at the size of the dot on the
    // avatar's rim the shapes are small, and a row with words for two states and none for the
    // third read as if the third had none.
    let state = member.presence.as_ref().map(|p| ui.m(&p.kind.message()));
    let mut parts: Vec<String> = drawn_role.into_iter().chain(state).collect();
    parts.push(member.user.as_str().to_owned());
    let id_line = parts.join(" · ");
    // One line, cut at its end where it does not fit, so every row is as tall as the next:
    // a wrapped id made some rows a line taller than their neighbours.
    row = row.subtitle(id_line);
    // The dot before the name; its words show on hover and go into the accessible value.
    let presence = member.presence.as_ref().map(|p| presence_words(ui, p));
    // The hover names the whole id, which a narrow row cuts at its end, after the presence.
    let id = member.user.as_str();
    if let (Some(p), Some(words)) = (&member.presence, &presence) {
        row = row
            .dot(crate::theme::presence_dot(t, p.kind))
            .dot_shape(crate::theme::presence_shape(p.kind))
            .tooltip(ui.f("members.tip", &[("state", words), ("id", &id)]));
    } else {
        row = row.tooltip(id.to_owned());
        if dots {
            row = row.dot(crate::theme::no_presence_dot());
        }
    }
    let words = match member.mark {
        IdentityMark::None => None,
        IdentityMark::Verified => Some((ui.t("people.verified_mark"), t.positive)),
        IdentityMark::Changed => Some((ui.t("people.changed_mark"), t.attention)),
    };
    // The subtitle is only drawn, so the accessible value carries the id and the
    // mark's words.
    let value = match (&words, &role) {
        (Some((words, _)), Some(role)) => {
            format!("{}, {role}, {words}", member.user.as_str())
        }
        (Some((words, _)), None) => format!("{}, {words}", member.user.as_str()),
        (None, Some(role)) => format!("{}, {role}", member.user.as_str()),
        (None, None) => member.user.as_str().to_owned(),
    };
    let value = match presence {
        Some(p) => format!("{value}, {p}"),
        None => value,
    };
    row = row.value(value);
    if let Some((words, color)) = words {
        // Both marks are one kind of pill, a tint with colored words, and differ
        // in hue. A strong red fill beside a pale green one shouted.
        let (fill, ink) = crate::theme::mark_tint(t, color, t.surface);
        // On the name's line, right after the name: centred, the pill ran into the user id
        // under the name, and at the row's end it stood far from the name in a wide panel.
        row = row
            .trailing(words)
            .trailing_pill_ink(fill, ink)
            .trailing_after_title();
    } else if member.own {
        // The own row says so, as the own call tile and founder row do. A pill like the
        // marks', in the muted ink, so it stands where they stand and on their line.
        let (fill, ink) = crate::theme::mark_tint(t, t.text_muted, t.surface);
        row = row
            .trailing(ui.t("people.you"))
            .trailing_pill_ink(fill, ink)
            .trailing_after_title();
    }
    let row = boxed(ThemeProvider::new(crate::theme::rows(*t), row));
    if unban {
        let (unban_ui, user) = (ui.clone(), member.user.clone());
        return boxed(
            Row::new()
                .gap(space::xs())
                .align(Align::Center)
                .child(row)
                .child(
                    // Compact, a small word in a low outline, so the row keeps the room for
                    // the id: as wide as a dialog's button it cut the id after a few letters.
                    super::common::button(ui.f("members.unban", &[("name", &member.name)]))
                        .display(ui.t("members.unban_word"))
                        .appearance(ButtonAppearance::Outline)
                        .text_size(text::caption())
                        .height(crate::theme::inline_action_height())
                        .width(crate::theme::inline_action())
                        .on_click(move || {
                            unban_ui.open_moderation(&user, gacast_core::ModerationAction::Unban);
                        }),
                )
                // Unban ends where the dots of the other rows' menu buttons end, not at the
                // edge of their larger button, so the row ends read as one column.
                .child(Column::new().width(crate::theme::kebab_edge())),
        );
    }
    if !menus {
        return row;
    }
    let mut line = Row::new().gap(space::xs()).align(Align::Center).child(row);
    line = match super::members::moderate_button(ui, t, member) {
        Some(button) => line.child(button),
        None => line.child(Row::new().width(size::ACTION)),
    };
    boxed(line)
}

/// The member list's filter field. Every key narrows the rows at once.
pub(super) fn filter_field(ui: &Ui, d: &MembersDock) -> AnyView {
    let input_ui = ui.clone();
    boxed(
        TextInput::new(ui.member_filter())
            .hint(ui.t("people.filter"))
            .text_size(text::body())
            .height(size::field())
            .width(d.room as f32)
            .on_input(move |typed| input_ui.set_member_filter(typed)),
    )
}

/// The button that empties the member filter, or its empty place while there is nothing to
/// empty.
pub(super) fn filter_clear(ui: &Ui, t: &Theme, filled: bool) -> AnyView {
    if !filled {
        return boxed(Column::new().size(size::ACTION, size::ACTION));
    }
    let ui = ui.clone();
    crate::views::common::icon_button(
        t,
        ui.t("people.filter_clear"),
        MdIcon::outlined("close", outlined::ICON_CLOSE),
        move || {
            ui.clear_member_filter();
        },
    )
}
