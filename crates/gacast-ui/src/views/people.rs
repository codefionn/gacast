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
            Pad::insets(EdgeInsets {
                right: size::GUTTER,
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
    d.room as f32 - size::GUTTER
}

fn person_actions(ui: &Ui, t: &Theme, d: &UserDock, mut actions: Column) -> Column {
    let user = d.user.as_str();
    // Every action is as wide as the panel, so the stack has one left and one right edge.
    let wide = panel_column(d);
    // The buttons keep one order in every state: verifying (with Withdraw verification after
    // Verify again), Message and Change role, then, a gap apart, Ignore. A slip lands on the
    // gap, not on an action that takes something away, and Unignore no longer jumps to the
    // top and pushes Verify down.
    // An ignored person's panel says so first, as the state under the name does.
    if d.ignored {
        actions = actions.child(ignored_note(ui, t, d));
    }
    match d.violation {
        Some(true) => {
            let (withdraw_ui, again_ui) = (ui.clone(), ui.clone());
            let (withdraw_user, again_user) = (d.user.clone(), d.user.clone());
            // Verifying again is the way back to a trusted person, so it is the filled one
            // and comes first, as in the banner under the room header.
            actions = actions.child(
                crate::views::common::button(ui.f("home.verify_again_named", &[("user", &user)]))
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
            // A link across the panel under Verify again: it only takes back
            // a verification that no longer holds, the quieter answer to the changed identity.
            // As one more outlined button the panel stacked four rows of buttons and pushed
            // the devices under the fold. Under the red Ignore the two read as one pair of
            // equally dangerous actions, so Ignore stands alone under the gap.
            let mut taken = Column::new().gap(space::s()).align(Align::Start).child(
                crate::views::common::link_action(
                    crate::views::common::button(ui.f("home.withdraw_named", &[("user", &user)]))
                        .display(ui.t("home.withdraw"))
                        .width(wide),
                )
                .on_click(move || {
                    withdraw_ui.dispatch(Command::WithdrawVerification {
                        user: withdraw_user.clone(),
                    });
                }),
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
            if !verified {
                let (verify_ui, verify_user) = (ui.clone(), d.user.clone());
                // Until their identity is known there is nothing to verify yet.
                let busy = d.busy || d.identity.is_none();
                // Filled, unless the person is ignored: Unignore in the note above is then the
                // one filled action, the step this state is about.
                let button = Column::new().gap(space::xs()).align(Align::Start).child(
                    crate::views::common::button(ui.f("people.verify", &[("name", &d.name)]))
                        .width(wide)
                        .appearance(if d.ignored {
                            ButtonAppearance::Outline
                        } else {
                            ButtonAppearance::Solid
                        })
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
    // verify button and the gap before Ignore, the panel ran past a short window and its
    // devices went under the fold. Outside a room Message has the line to itself.
    let in_room = ui.open_room().is_some();
    let half = crate::theme::pair_half(wide);
    let message = crate::views::common::button(ui.f("people.message", &[("name", &d.name)]))
        .display(ui.t("people.message_word"))
        .width(if in_room { half } else { wide })
        .appearance(ButtonAppearance::Outline)
        .on_click(move || message_ui.message_user(&message_user));
    let actions = actions.child(
        Row::new()
            .gap(space::s())
            .child(message)
            .child(change_role(ui, d, half)),
    );
    // What takes something away stands apart under a gap. Unignore gives something back and
    // stands in the note that says the person is ignored.
    if d.ignored {
        return actions;
    }
    let apart = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(ignore_button(ui, t, d));
    actions.child(
        Pad::insets(EdgeInsets {
            top: space::s(),
            ..EdgeInsets::default()
        })
        .child(apart),
    )
}

/// Change role, in a room, `width` wide: opens the roles dialog on this person. Nothing
/// outside a room.
fn change_role(ui: &Ui, d: &UserDock, width: f32) -> AnyView {
    if ui.open_room().is_none() {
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
        .child(ignore_button(ui, t, d));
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

/// Ignore, in the attention color as every action that takes something away, across the
/// panel, or Unignore, filled and as wide as its words, in the note of an ignored person.
/// Both ask first.
fn ignore_button(ui: &Ui, t: &Theme, d: &UserDock) -> AnyView {
    let (key, word) = if d.ignored {
        ("ignore.unignore", "ignore.unignore_word")
    } else {
        ("ignore.ignore", "ignore.ignore_word")
    };
    let (ignore_ui, ignore_user, ignore) = (ui.clone(), d.user.clone(), !d.ignored);
    let button = crate::views::common::button(ui.f(key, &[("name", &d.name)]))
        .display(ui.t(word))
        .on_click(move || ignore_ui.open_ignore(&ignore_user, ignore));
    if d.ignored {
        boxed(button)
    } else {
        boxed(crate::views::common::danger(
            t,
            button.width(panel_column(d)),
        ))
    }
}

/// The docked member list of the open room: a filter, then the people it leaves.
pub(super) fn member_panel(ui: &Ui, t: &Theme, d: &MembersDock) -> AnyView {
    let rows = ui.inner.regions.member_rows.begin(ui.member_rows_key(d));
    let scroll = Scroll::new()
        .label(ui.t("people.member_panel"))
        .scrollbar(true)
        .child(crate::ui::AnyViewRef::new(rows, member_rows(ui, t, d)));
    let mut body = Column::new().gap(space::s()).align(Align::Stretch);
    if d.can_invite {
        let invite_ui = ui.clone();
        body = body.child(
            super::common::button(ui.t("invite.button"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || invite_ui.open_invite()),
        );
    }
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
            // With a Banned section under them, the members in the room have a caption too,
            // so the list reads as two groups and not as members with a few banned at the end.
            let joined = list.iter().filter(|m| matches(m)).count();
            if !banned.is_empty() && joined > 0 {
                rows = rows.child(label_line(ui.f(
                    "members.section",
                    &[("name", &ui.t("members.joined")), ("count", &joined)],
                )));
            }
            for member in list {
                if !matches(member) {
                    continue;
                }
                any = true;
                rows = rows.child(member_row(ui, t, d, member, (menus, dots), false));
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
                    rows = rows.child(member_row(ui, t, d, member, (menus, dots), true));
                }
            }
        }
    }
    boxed(rows)
}

/// One row of the member list: the person, their role and identity mark, and the
/// moderation button when `menus` (then a row with nothing to offer keeps its room). With
/// `dots`, a row without presence keeps an unseen dot's room. A `banned` person's row steps
/// back: their name in the muted ink and their initials on a grey disc, so they do not look
/// like someone in the room.
fn member_row(
    ui: &Ui,
    t: &Theme,
    d: &MembersDock,
    member: &crate::ui::MemberRow,
    (menus, dots): (bool, bool),
    banned: bool,
) -> AnyView {
    let width = if menus {
        d.room as f32 - size::ACTION - space::xs()
    } else {
        d.room as f32
    };
    let (row_ui, user) = (ui.clone(), member.user.clone());
    let initial = space_initials(&member.name);
    let (disc, ink) = if banned {
        (t.surface_muted, t.text_muted)
    } else {
        (
            crate::theme::avatar_tint(t, member.user.as_str()),
            crate::theme::avatar_ink(t, member.user.as_str()),
        )
    };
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
    // id is the part that can go.
    let role = member.role.map(|r| super::members::role_words(ui, r));
    let id_line = match &role {
        Some(role) => format!("{role} · {}", member.user.as_str()),
        None => member.user.as_str().to_owned(),
    };
    row = row.subtitle(id_line.clone());
    // The dot before the name; its words show on hover and go into the accessible value.
    let presence = member.presence.as_ref().map(|p| presence_words(ui, p));
    if let (Some(p), Some(words)) = (&member.presence, &presence) {
        row = row
            .dot(crate::theme::presence_dot(t, p.kind))
            .dot_shape(crate::theme::presence_shape(p.kind))
            .tooltip(words.clone());
    } else if dots {
        row = row.dot(crate::theme::no_presence_dot());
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
        (None, None) => id_line,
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
    let ground = if banned { crate::theme::dimmed(t) } else { *t };
    let row = boxed(ThemeProvider::new(crate::theme::rows(ground), row));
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
