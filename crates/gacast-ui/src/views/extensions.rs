//! The Extensions section of the Profile, the room picker and confirmation
//! dialogs, and the panel of a running extension.
//!
//! Everything an extension supplies (its name, description, panel text, error
//! text) is drawn as plain text. Nothing here parses markup.

use gacast_core::{
    Capability, CapabilityGrant, Command, ExtStatus, ExtensionInfo, Panel, PanelItem,
};
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Flex, ListRow, Pad, Panel as Surface, Row,
    Scroll, Stack, Switch, Text, TextInput, Theme, View as _, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    action_lines, boxed, error_line, muted, muted_wrapped, settings_card, status_line, titled,
    with_label,
};
use crate::theme::{GROW, SHRINK, dialog_body, size, space, text};
use crate::ui::{AnyViewRef, ConfirmKey, ExtensionsKey, PickerKey, PickerRowsKey, SettingsTab, Ui};

/// Names the e2e tests and the simulator tests click and read.
pub mod names {
    use gacast_core::Capability;

    /// The tab's page title.
    pub const TITLE: &str = "Extensions";
    /// The titles of its cards.
    pub const INSTALLED: &str = "Installed extensions";
    pub const ADD_TITLE: &str = "Add an extension";
    /// The folder field of Add extension.
    pub const PATH: &str = "Extension folder";
    pub const ADD: &str = "Add extension";
    pub const PICKER_TITLE: &str = "Choose rooms";
    pub const PICKER_DONE: &str = "Done";
    pub const CONFIRM_TITLE: &str = "Allow access?";
    pub const ALLOW: &str = "Allow";
    pub const DENY: &str = "Don't allow";
    pub const NO_PANEL: &str = "This panel is not open.";

    /// The switch that turns an extension on.
    #[must_use]
    pub fn enable(name: &str) -> String {
        format!("Enable {name}")
    }
    #[must_use]
    pub fn remove(name: &str) -> String {
        format!("Remove {name}")
    }
    #[must_use]
    pub fn restart(name: &str) -> String {
        format!("Restart {name}")
    }
    #[must_use]
    pub fn open_panel(name: &str) -> String {
        format!("Open {name} panel")
    }
    /// Grants a capability that has no rooms.
    #[must_use]
    pub fn grant(name: &str, capability: Capability) -> String {
        format!("Grant {} to {name}", capability.as_str())
    }
    #[must_use]
    pub fn revoke(name: &str, capability: Capability) -> String {
        format!("Revoke {} from {name}", capability.as_str())
    }
    /// Opens the room picker of a room-scoped capability.
    #[must_use]
    pub fn rooms(name: &str, capability: Capability) -> String {
        format!("Choose rooms for {name} ({})", capability.as_str())
    }
}

/// What a capability lets the extension do, in words.
#[must_use]
pub(super) fn capability_text(ui: &Ui, capability: Capability) -> String {
    ui.t(match capability {
        Capability::MessagesRead => "ext.capability.messages_read",
        Capability::MessagesSend => "ext.capability.messages_send",
        Capability::Panel => "ext.capability.panel",
        Capability::Storage => "ext.capability.storage",
        Capability::CallsRead => "ext.capability.calls_read",
    })
}

/// An extension's status in words.
#[must_use]
pub(super) fn status_text(ui: &Ui, info: &ExtensionInfo) -> String {
    match &info.status {
        ExtStatus::Disabled => ui.t("ext.status.off"),
        ExtStatus::Running => ui.t("ext.status.running"),
        ExtStatus::Stopped(why) => ui.f("ext.status.stopped", &[("why", &ui.why(why))]),
        ExtStatus::Invalid(why) => ui.f("ext.status.invalid", &[("why", &ui.why(why))]),
    }
}

fn confirm_text(ui: &Ui, key: &ConfirmKey) -> String {
    let who = &key.name;
    match (&key.room, key.capability) {
        (Some((_, room)), Capability::MessagesRead) => {
            ui.f("ext.confirm.read", &[("who", who), ("room", room)])
        }
        (Some((_, room)), Capability::MessagesSend) => {
            ui.f("ext.confirm.send", &[("who", who), ("room", room)])
        }
        (Some((_, room)), Capability::CallsRead) => {
            ui.f("ext.confirm.calls", &[("who", who), ("room", room)])
        }
        (_, Capability::Panel) => ui.f("ext.confirm.panel", &[("who", who)]),
        (_, Capability::Storage) => ui.f("ext.confirm.storage", &[("who", who)]),
        (None, Capability::MessagesRead | Capability::MessagesSend | Capability::CallsRead) => {
            ui.f("ext.confirm.generic", &[("who", who)])
        }
    }
}

pub(super) fn extensions_section(ui: &Ui, t: &Theme, key: &ExtensionsKey) -> AnyView {
    // The extensions are parts of the one card, a rule between each two, as the parts of
    // every other settings card are: each on a grey ground of its own was a card in a card
    // in the page.
    let mut installed = Column::new().gap(space::l()).align(Align::Stretch);
    if key.extensions.is_empty() {
        installed = installed.child(muted_wrapped(t, ui.t("ext.none")));
    }
    // A rule over every extension, the first too: the card's intro then stands off the list
    // as one extension does from the next.
    for info in &key.extensions {
        installed = installed
            .child(schnellui::widgets::Divider::new())
            .child(extension_card(ui, t, key, info));
    }
    let add = action_lines(
        ui,
        t,
        Column::new()
            .gap(space::s())
            .align(Align::Stretch)
            .child(add_row(ui, key)),
        &key.add,
    );
    boxed(
        Column::new()
            .gap(space::m())
            .align(Align::Stretch)
            .child(settings_card(
                t,
                ui.t("ext.installed"),
                ui.t("ext.installed_about"),
                installed,
            ))
            .child(settings_card(
                t,
                ui.t("ext.add_title"),
                ui.t("ext.add_about"),
                add,
            )),
    )
}

fn add_row(ui: &Ui, key: &ExtensionsKey) -> AnyView {
    let (input_ui, add_ui) = (ui.clone(), ui.clone());
    let draft = ui.inner.forms.borrow().extension_path.clone();
    let busy = key.add.busy.is_some();
    // Add extension has nothing to load until the field names a folder.
    let typed = ui.inner.sig.ext_typed;
    typed.set(!draft.trim().is_empty());
    crate::views::common::captioned(
        ui.t("ext.path"),
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(crate::views::common::field_input(
                ui.t("ext.path"),
                size::ext_path(),
                &draft,
                move |v| {
                    input_ui.inner.forms.borrow_mut().extension_path = v.to_owned();
                    let has = !v.trim().is_empty();
                    if typed.get() != has {
                        typed.set(has);
                    }
                },
            ))
            .child(
                crate::views::common::button(ui.t("ext.add"))
                    .on_click(move || add_ui.submit_add_extension())
                    .reactive_attr(Attribute::Disabled, move || busy || !typed.get()),
            ),
    )
}

fn extension_card(ui: &Ui, t: &Theme, key: &ExtensionsKey, info: &ExtensionInfo) -> AnyView {
    let invalid = matches!(info.status, ExtStatus::Invalid(_));
    let name = info.name.as_str();
    let mut title = Row::new()
        .gap(space::s())
        .align(Align::Center)
        // A step over the permissions under it, as a settings card's title is over its
        // fields: each extension starts with a name that stands out of the card.
        .child(
            Text::new(info.name.clone())
                .size(crate::theme::settings_card_title())
                .bold(),
        );
    // An extension whose manifest names no version says so, as the others name theirs: a
    // bare id with nothing after it looked like a row that had not loaded.
    if info.version.is_empty() {
        title = title.child(muted(t, ui.t("ext.version_unknown")));
    } else {
        title = title.child(muted(t, ui.f("ext.version", &[("version", &info.version)])));
    }
    let (remove_ui, id) = (ui.clone(), info.id.clone());
    // Remove ends the extension's head line, a bin after the switch and a wide gap away from
    // it, so a click meant for one does not land on the other. On a line of its own under the
    // permissions, an outlined red button left a dead band in every extension, and at the
    // line's end an outlined red Remove in every card was the loudest thing on the page. At
    // the end it stands in one column in every card: before the switch it moved right in a
    // card that has none.
    let remove_name = ui.f("ext.remove", &[("name", &name)]);
    // One Remove for every row, a labelled button in the attention color and not a bin: the
    // first click asks under the row what goes, the second removes.
    // Neutral and outlined until armed: then it turns red, as the line under it says why.
    let asking = schnellui::signal::create_signal(false);
    let group = format!("ext-remove/{}", info.id);
    ui.set_secret_shown(&group, false);
    let remove = {
        let (label, word, group_in) = (remove_name.clone(), ui.t("ext.remove_word"), group.clone());
        ui.secret_field(
            group.clone(),
            group.clone(),
            remove_name.clone(),
            move |armed| {
                let (click_ui, id, group) = (remove_ui.clone(), id.clone(), group_in.clone());
                let button = crate::views::common::button(label.clone())
                    .display(word.clone())
                    .on_click(move || {
                        if click_ui.secret_shown(&group) {
                            click_ui.dispatch(Command::RemoveExtension { id: id.clone() });
                        } else {
                            click_ui.set_secret_shown(&group, true);
                            asking.set(true);
                        }
                    });
                if armed {
                    boxed(crate::views::common::themed(move |t| {
                        boxed(crate::views::common::danger(t, button))
                    }))
                } else {
                    boxed(button.appearance(schnellui::widgets::ButtonAppearance::Outline))
                }
            },
        )
    };
    let remove_note = ui.f("ext.remove_confirm", &[("name", &name)]);
    let mut actions = Row::new().gap(space::s()).align(Align::Center);
    // An extension that cannot load has no switch.
    if !invalid {
        let toggle_ui = ui.clone();
        let id = info.id.clone();
        // The word stands before the switch, as it does beside every switch of Settings. It
        // names what the switch sets and nothing more: "Enabled, stopped" beside a switch mixed
        // the user's choice with the host's state, which the red status line under the
        // description says with its reason and Restart.
        actions = actions
            .child(Text::new(ui.t("ext.enabled")).size(text::body()))
            .child(with_label(
                Switch::new(info.enabled).on_toggle(move |on| {
                    let command = if on {
                        Command::EnableExtension { id: id.clone() }
                    } else {
                        Command::DisableExtension { id: id.clone() }
                    };
                    toggle_ui.dispatch(command);
                }),
                ui.f("ext.enable", &[("name", &name)]),
            ))
            .child(Column::new().width(space::l()));
    }
    let actions = actions.child(remove);
    let mut details = Column::new().gap(space::s()).align(Align::Stretch).child(
        Row::new()
            .gap(space::m())
            .align(Align::Center)
            .child(Flex::new().grow(GROW).child(title))
            .child(actions),
    );
    details = details.child(super::create::collapsing(
        super::common::error_dynamic(t, move || {
            if asking.get() {
                remove_note.clone()
            } else {
                String::new()
            }
        }),
        move || !asking.get(),
    ));
    if !info.description.is_empty() {
        details = details.child(muted_wrapped(t, info.description.clone()));
    }
    details = details.child(status_row(ui, t, info));
    // An extension that cannot load can only go, so the card says what helps besides
    // Remove: a version that works with this app.
    if invalid {
        details = details.child(muted_wrapped(t, ui.t("ext.invalid_hint")));
    }
    if let Some(error) = &info.last_error {
        details = details.child(error_line(
            t,
            &ui.f("ext.last_error", &[("error", &ui.m(error))]),
        ));
    }
    // The permissions are a group of their own: a gap as wide as the one between them parts
    // them from the status line, so the status does not read as the first permission's.
    if !info.capabilities.is_empty() {
        details = details.child(Column::new().height(space::xs()));
    }
    for grant in &info.capabilities {
        details = details.child(capability_row(ui, t, key, info, grant));
    }
    boxed(details)
}

/// The status in words, with Restart when the host stopped the extension and
/// Open panel when there is a panel to open.
fn status_row(ui: &Ui, t: &Theme, info: &ExtensionInfo) -> AnyView {
    let mut row = Row::new().gap(space::s()).align(Align::Center);
    let words = status_text(ui, info);
    // The words take their own width, so Restart stands right after what it answers.
    row = row.child(
        Flex::new()
            .shrink(SHRINK)
            .min_width(space::none())
            .child(match info.status {
                ExtStatus::Stopped(_) | ExtStatus::Invalid(_) => error_line(t, &words),
                // A running extension has a green check, as a stopped one has its red mark, so the
                // state does not read as one more line of the description.
                ExtStatus::Running => boxed(super::timeline::marker(
                    MdIcon::outlined("check_circle", outlined::ICON_CHECK_CIRCLE),
                    words,
                    t.positive,
                )),
                ExtStatus::Disabled => status_line(t, &words),
            }),
    );
    if info.enabled && matches!(info.status, ExtStatus::Stopped(_)) {
        let (restart_ui, id) = (ui.clone(), info.id.clone());
        // Beside the line that says the extension stopped: in the column of the permission
        // buttons it stood far from what it answers. As tall as the card's other buttons.
        row = row.child(
            crate::views::common::button(ui.f("ext.restart", &[("name", &info.name)]))
                .display(ui.t("ext.restart_word"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || {
                    restart_ui.dispatch(Command::RestartExtension { id: id.clone() })
                }),
        );
    }
    boxed(row)
}

fn capability_row(
    ui: &Ui,
    t: &Theme,
    key: &ExtensionsKey,
    info: &ExtensionInfo,
    grant: &CapabilityGrant,
) -> AnyView {
    let capability = grant.capability;
    let state = if capability.room_scoped() {
        if grant.rooms.is_empty() {
            ui.t("ext.state.no_rooms")
        } else {
            let names: Vec<&str> = grant
                .rooms
                .iter()
                .map(|r| {
                    key.rooms
                        .iter()
                        .find(|(id, _)| id == r)
                        .map_or(r.as_str(), |(_, n)| n.as_str())
                })
                .collect();
            ui.f("ext.state.rooms", &[("rooms", &names.join(", "))])
        }
    } else if grant.granted {
        ui.t("ext.state.allowed")
    } else {
        ui.t("ext.state.not_allowed")
    };
    let (id, name) = (info.id.clone(), info.name.clone());
    let action: AnyView = if capability.room_scoped() {
        let pick_ui = ui.clone();
        boxed(
            crate::views::common::button(ui.f(
                "ext.rooms",
                &[("capability", &capability.as_str()), ("name", &name)],
            ))
            // The link stands on the line of the permission it changes, so it can say only
            // what it does. Its accessible name says which permission.
            .display(ui.t("ext.rooms_word.choose"))
            .appearance(ButtonAppearance::Link)
            .on_click(move || pick_ui.open_room_picker(&id, capability)),
        )
    } else if grant.granted {
        let revoke_ui = ui.clone();
        boxed(
            crate::views::common::button(ui.f(
                "ext.revoke",
                &[("capability", &capability.as_str()), ("name", &name)],
            ))
            .display(ui.t("ext.revoke_word"))
            .appearance(ButtonAppearance::Link)
            .on_click(move || {
                revoke_ui.dispatch(Command::RevokeCapability {
                    id: id.clone(),
                    capability,
                    room: None,
                });
            }),
        )
    } else {
        let ask_ui = ui.clone();
        boxed(
            crate::views::common::button(ui.f(
                "ext.grant",
                &[("capability", &capability.as_str()), ("name", &name)],
            ))
            .display(ui.t("ext.grant_word"))
            .appearance(ButtonAppearance::Link)
            .on_click(move || ask_ui.ask_grant(&id, capability, None)),
        )
    };
    let mut extra: Vec<AnyView> = Vec::new();
    if capability == Capability::Panel
        && grant.granted
        && info.status == ExtStatus::Running
        && key.panels.contains(&info.id)
    {
        let (open_ui, id) = (ui.clone(), info.id.clone());
        extra.push(boxed(
            crate::views::common::button(ui.f("ext.open_panel", &[("name", &info.name)]))
                .display(ui.t("ext.open_panel_word"))
                .appearance(ButtonAppearance::Link)
                .on_click(move || open_ui.open_extension_panel(&id)),
        ));
    }
    // What the permission is, and under it its state with the action on the same line, as
    // a link: the card's actions stand at its left, and a column of buttons at the right
    // edge stood far from the line each one acts on.
    let mut state_line = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .child(super::common::muted(t, state))
        .child(action);
    for view in extra {
        state_line = state_line.child(view);
    }
    boxed(
        Column::new()
            .align(Align::Start)
            // In the text color over its grey state line, so each permission heads its own
            // line. Not bold: bold permissions were hardly weaker than the extension's name,
            // and the eye did not find where one extension ends.
            .child(Text::new(capability_text(ui, capability)).size(text::body()))
            .child(state_line),
    )
}

pub(super) fn picker_dialog(ui: &Ui, t: &Theme, key: &PickerKey) -> AnyView {
    let (done_ui, dismiss_ui, input_ui) = (ui.clone(), ui.clone(), ui.clone());
    let hint = ui.f(
        match key.capability {
            Capability::MessagesSend => "ext.picker_hint_send",
            Capability::CallsRead => "ext.picker_hint_calls",
            _ => "ext.picker_hint_read",
        },
        &[("name", &key.name)],
    );
    let mut body = Column::new()
        .gap(space::m())
        .width(dialog_body())
        .child(super::common::body_wrapped(hint));
    // A filter over the rooms, as "Add existing rooms" has one: a user in many rooms found
    // the one to tick by scrolling. With no room at all there is nothing to find.
    if key.offered > 0 {
        body = body.child(boxed(
            TextInput::new(ui.room_picker_filter())
                .hint(ui.t("ext.picker_filter"))
                .text_size(text::body())
                .height(size::field())
                .width(dialog_body())
                .on_input(move |typed| input_ui.set_room_picker_filter(typed)),
        ));
    }
    let rows = ui.picker_rows_key();
    let list: AnyView = match rows {
        Some(rows) => {
            let reference = ui.inner.regions.ext_rows.begin(rows.clone());
            boxed(AnyViewRef::new(reference, picker_rows(ui, t, &rows)))
        }
        None => boxed(Column::new()),
    };
    let body = body
        .child(super::common::scroll_frame(
            Scroll::new()
                .label(ui.t("ext.rooms_list"))
                .scrollbar(true)
                // The rows fade out at an edge with more beyond it, so the last whole row
                // does not read as the end of the list.
                .edge_fade(t.surface, crate::theme::fade_height())
                // As many whole rows as fit the list's height, and the air under the last.
                .size(
                    dialog_body(),
                    (size::picker_list() / size::field()).floor() * size::field() + space::s(),
                )
                .child(list),
        ))
        .child(crate::views::common::dialog_footer(
            dialog_body(),
            // How many are ticked, also those scrolled out of view or hidden by the filter.
            Some(super::common::muted(
                t,
                ui.n("ext.picker_chosen", key.chosen, &[]),
            )),
            vec![boxed(
                crate::views::common::button(ui.t("ext.picker_done"))
                    .on_click(move || done_ui.close_room_picker()),
            )],
        ));
    boxed(
        crate::views::common::dialog_shell(ui, t, ui.t("ext.picker_title"))
            .child(titled(ui.t("ext.picker_title"), body))
            .on_dismiss(move || dismiss_ui.close_room_picker()),
    )
}

/// The rooms of the room picker that its filter leaves, each a row with a box to tick.
pub(super) fn picker_rows(ui: &Ui, t: &Theme, key: &PickerRowsKey) -> AnyView {
    // The rows lie one under the other with no gap, so the scroll area ends on a row's
    // edge: it is a whole number of rows high.
    let mut list = Column::new().align(Align::Start);
    if key.rooms.is_empty() {
        let words = if key.offered == 0 {
            "ext.no_rooms"
        } else {
            "ext.picker_no_match"
        };
        // Said in the middle of the list, as the other room filters say it, so the empty
        // box does not look like one that failed to load.
        let said = ui.t(words);
        return boxed(
            Column::new()
                .width(dialog_body())
                .align(Align::Center)
                .child(Column::new().height(space::l()))
                .child(super::common::muted_dynamic_wrapped(
                    t,
                    schnellui::widgets::TextAlign::Center,
                    move || said.clone(),
                )),
        );
    }
    // A heading over the direct messages and one over the rooms, each a row high, so a chat
    // with Bob and a room named Bob are told apart.
    let mut heading: Option<bool> = None;
    // The list scrolls only when its rows and headings are taller than the place for them.
    // Only then do the rows stop short of the strip for the scrollbar; a list that fits has
    // rows to the dialog's edge, as the rules above and below it.
    let headings = key
        .rooms
        .iter()
        .fold((None, usize::MIN), |(before, count), (_, _, _, dm)| {
            (Some(*dm), count + usize::from(before != Some(*dm)))
        })
        .1;
    let lines = (key.rooms.len() + headings) as f32;
    let scrolls =
        lines * size::field() > (size::picker_list() / size::field()).floor() * size::field();
    let gutter = if scrolls { space::l() } else { space::none() };
    for (room, room_name, granted, dm) in &key.rooms {
        if heading != Some(*dm) {
            heading = Some(*dm);
            // Small and bold in the muted ink, at the foot of its row: the room above it
            // stands a gap off, and the heading sits on the rows it heads, so it does not read
            // as one more room. It starts at the dialog's text edge and its boxes stand in
            // from it, as a caption stands over its radio circles.
            let muted = t.text_muted;
            list = list.child(
                Row::new().height(size::field()).align(Align::End).child(
                    Text::new(ui.t(if *dm {
                        "ext.picker_dms"
                    } else {
                        "ext.picker_rooms"
                    }))
                    .size(text::caption())
                    .bold()
                    .reactive_attr(Attribute::Color, move || muted),
                ),
            );
        }
        let granted_now = *granted;
        let (toggle_ui, id, room, capability) = (
            ui.clone(),
            key.extension.clone(),
            room.clone(),
            key.capability,
        );
        // One control per room: the whole row is a button named after the room. Clicking the
        // name toggles the grant. A granted row is selected and its box is ticked. The tick
        // says it, so the row has no fill of its own: a fill is for the pointer and the
        // keyboard.
        // The box before the name is drawn only: it shows the state the way a checkbox does,
        // and the row stays the one control.
        let row_width = dialog_body() - gutter;
        // Ticked, it is drawn as the toolkit's checkbox is, as on the sign-up page: a filled
        // box with a tick in the accent's ink. Not ticked, an empty box of the same size and
        // place, outlined in the muted text, so the box does not jump when it is ticked.
        let edge = size::CHECK_EDGE;
        let mark: AnyView = if *granted {
            let (fill, ink) = crate::theme::strong_fill(t.accent);
            boxed(
                Stack::new()
                    .size(edge, edge)
                    .child(
                        Surface::new()
                            .width(edge)
                            .height(edge)
                            .radius(size::CHECK_RADIUS)
                            .no_outline()
                            .surface(fill),
                    )
                    .child(
                        MdIcon::outlined("check", outlined::ICON_CHECK)
                            .size(edge)
                            .color(ink),
                    ),
            )
        } else {
            boxed(
                Surface::new()
                    .width(edge)
                    .height(edge)
                    .radius(size::CHECK_RADIUS)
                    .outline(t.text_muted)
                    .surface(t.surface),
            )
        };
        let row = ListRow::new(room_name.clone())
            .width(row_width)
            .height(size::field())
            .padding(size::glyph() + space::s() + space::s())
            .title_size(text::body())
            .selected(*granted)
            .selected_background(crate::theme::CLEAR)
            // Rounded as a radio row is, so the keyboard's ring has the same corners.
            .selected_radius(size::ROW_RADIUS)
            .on_click(move || {
                if !granted_now {
                    toggle_ui.ask_grant(&id, capability, Some(room.clone()));
                } else {
                    toggle_ui.dispatch(Command::RevokeCapability {
                        id: id.clone(),
                        capability,
                        room: Some(room.clone()),
                    });
                }
            });
        list = list.child(
            Stack::new()
                .size(row_width, size::field())
                .child(row)
                // A container is transparent to the pointer, so the click lands on the row.
                .child(
                    Row::new()
                        .size(row_width, size::field())
                        .align(Align::Center)
                        .child(Column::new().width(space::s()))
                        .child(mark),
                ),
        );
    }
    // No inset at the left: the boxes stand where the radio circles of the other dialogs
    // stand. Air under the last row keeps its box off the rule.
    boxed(
        Pad::insets(EdgeInsets {
            right: if scrolls { space::s() } else { space::none() },
            bottom: space::s(),
            ..EdgeInsets::default()
        })
        .child(list),
    )
}

pub(super) fn confirm_dialog(ui: &Ui, t: &Theme, key: &ConfirmKey) -> AnyView {
    let (allow_ui, deny_ui, dismiss_ui) = (ui.clone(), ui.clone(), ui.clone());
    let body = Column::new()
        .gap(space::m())
        .width(dialog_body())
        .child(
            Text::new(confirm_text(ui, key))
                .size(text::lead())
                .wrap(WrapMode::Word),
        )
        .child(super::common::body_wrapped(ui.t("ext.confirm_note")))
        .child(crate::views::common::dialog_footer(
            dialog_body(),
            None,
            vec![
                boxed(
                    crate::views::common::cancel_button(ui.t("ext.deny"))
                        .on_click(move || deny_ui.cancel_grant()),
                ),
                boxed(
                    crate::views::common::button(ui.t("ext.allow"))
                        .on_click(move || allow_ui.allow_grant()),
                ),
            ],
        ));
    boxed(
        crate::views::common::dialog_shell(ui, t, ui.t("ext.confirm_title"))
            .persistent()
            .child(titled(ui.t("ext.confirm_title"), body))
            .on_dismiss(move || dismiss_ui.cancel_grant()),
    )
}

/// What heads an extension's panel: whose it is.
pub(super) struct PanelHead<'a> {
    pub name: &'a str,
    pub version: &'a str,
    pub about: &'a str,
}

/// The head of an extension's panel: the extension's name and version, its description, and
/// a link back to its permissions. A card of bare buttons said nothing of whose they were.
fn panel_head(ui: &Ui, t: &Theme, head: &PanelHead<'_>) -> AnyView {
    let mut title = Row::new()
        .gap(space::s())
        .align(Align::Center)
        // The size of every settings card's title: the extension's own card is one of them.
        .child(
            Text::new(head.name.to_owned())
                .size(crate::theme::settings_card_title())
                .bold(),
        );
    if !head.version.is_empty() {
        title = title.child(muted(t, ui.f("ext.version", &[("version", &head.version)])));
    }
    let back_ui = ui.clone();
    // The link ends the title's line, centred on it as the switch and the bin are on an
    // extension's line in Settings: at the top of a column of its own it floated between the
    // title and the description.
    title = title
        .child(Flex::new().grow(GROW).child(Column::new()))
        .child(
            crate::views::common::button(ui.f("ext.panel_permissions", &[("name", &head.name)]))
                .display(ui.t("ext.panel_permissions_word"))
                .appearance(ButtonAppearance::Link)
                .on_click(move || back_ui.select_settings_tab(SettingsTab::Extensions)),
        );
    let mut words = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        .child(title);
    if !head.about.is_empty() {
        words = words.child(muted_wrapped(t, head.about.to_owned()));
    }
    boxed(words)
}

/// The main pane for an extension's panel: its head, then plain text and buttons.
/// The breadcrumb above the card ends in the extension's name and leads back to Settings.
pub(super) fn panel_pane(
    ui: &Ui,
    t: &Theme,
    head: PanelHead<'_>,
    panel: Option<&Panel>,
) -> AnyView {
    let mut body = Column::new()
        .gap(space::m())
        .align(Align::Stretch)
        .child(panel_head(ui, t, &head))
        .child(super::common::part_rule());
    match panel {
        None => body = body.child(muted_wrapped(t, ui.t("ext.no_panel"))),
        Some(panel) => {
            for item in &panel.items {
                body = body.child(match item {
                    PanelItem::Text(content) => boxed(
                        Text::new(content.clone())
                            .size(text::body())
                            .wrap(WrapMode::Word),
                    ),
                    PanelItem::Button { id, label } => {
                        let (click_ui, extension, button) =
                            (ui.clone(), panel.extension.clone(), id.clone());
                        boxed(Row::new().child(
                            crate::views::common::button(label.clone()).on_click(move || {
                                click_ui.dispatch(Command::PanelButton {
                                    id: extension.clone(),
                                    button: button.clone(),
                                });
                            }),
                        ))
                    }
                });
            }
        }
    }
    // The panel is a page of Settings: the tab list stays beside it, with Extensions selected,
    // and the bar and its rule sit where they sit over every other page.
    boxed(
        Row::new()
            .fill()
            .gap(space::l())
            .align(Align::Stretch)
            .child(
                Flex::new()
                    .shrink(space::none())
                    .child(super::settings::tabs(ui, SettingsTab::Extensions, None)),
            )
            .child(
                Flex::new().grow(GROW).basis(space::none()).child(
                    Column::new()
                        .fill()
                        .gap(space::m())
                        .align(Align::Stretch)
                        .child(super::settings::nav_bar(super::settings::nav(
                            ui,
                            &ui.settings_nav_key(),
                        )))
                        .child(
                            Flex::new().grow(GROW).basis(space::none()).child(
                                super::common::scroll_edges(
                                    t.page,
                                    Scroll::new()
                                        .label(ui.t("ext.panel"))
                                        .scrollbar(true)
                                        // The strip for the bar is always there, so the cards keep their right edge
                                        // on a page that fits and on one that scrolls.
                                        .stable_gutter(true)
                                        .fit_width()
                                        .child(super::common::scroll_pad(
                                            Pad::insets(EdgeInsets {
                                                right: size::SCROLLBAR,
                                                ..EdgeInsets::default()
                                            })
                                            // As wide as the page, as every card of
                                            // Settings is: a card as wide as its words
                                            // stood alone at the page's left.
                                            .child(
                                                Surface::new()
                                                    .padding(space::l())
                                                    .radius(size::CARD_RADIUS)
                                                    .surface(t.surface)
                                                    .child(body),
                                            ),
                                        )),
                                ),
                            ),
                        ),
                ),
            ),
    )
}
