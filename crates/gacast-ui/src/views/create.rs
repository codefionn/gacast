//! The New message and New room dialogs.

use gacast_core::{Access, RoomField, RoomKind};
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Divider, Dropdown, DropdownOption, Flex,
    ListRow, Pad, Row, Scroll, Switch, Text, TextArea, TextInput, Theme, View as _, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    Choice, boxed, caption, error_dynamic, muted, muted_wrapped, outcome_dynamic,
    radio_list_described, with_label,
};
use crate::theme::{GROW, SHRINK, dialog_body, size, space, text};
use crate::ui::{AnyViewRef, DropdownRef, RoomKey, Ui};

/// Names for the New message dialog.
pub mod dm_names {
    pub const TITLE: &str = "New message";
    /// The dialog's own title: the button says "New message" beside the chats, the dialog
    /// says what kind of message it starts.
    pub const DIALOG: &str = "New direct message";
    pub const USER: &str = "Name or user ID";
    pub const START: &str = "Start";
    pub const CANCEL: &str = "Cancel";
}

/// Names for the New room dialog.
pub mod room_names {
    pub const TITLE: &str = "New room";
    pub const NAME: &str = "Room name";
    pub const SPACE_NAME: &str = "Space name";
    pub const CREATE: &str = "Create";
    pub const CANCEL: &str = "Cancel";
    pub const TOPIC: &str = "Topic";
    pub const PRIVATE: &str = "Private";
    pub const SPACE_MEMBERS: &str = "Space members";
    pub const KNOCK: &str = "Ask to join";
    pub const PUBLIC: &str = "Public";
    pub const ADDRESS: &str = "Address";
    pub const IN_SPACE: &str = "In space";
    pub const ADVANCED: &str = "Advanced options";
    pub const FOUNDER: &str = "Founder user ID";
    pub const ADD_FOUNDER: &str = "Add founder";
    pub const ENCRYPTION: &str = "End-to-end encryption";
    pub const FEDERATION: &str = "Allow people on other servers to join";
}

/// The people the account knows, to start a chat with by name: the peers of its direct
/// messages and the members of the open room, each once, without the account itself.
fn known_people(ui: &Ui) -> Vec<(gacast_core::UserId, String)> {
    ui.with_state(|s| {
        let me = s.active_account.as_ref().map(|a| a.as_str().to_owned());
        let mut people: Vec<(gacast_core::UserId, String)> = Vec::new();
        let dms = s
            .rooms
            .iter()
            .filter_map(|r| r.dm_peer.clone().map(|peer| (peer, r.name.clone())));
        let members = s.members.iter().flat_map(|(_, list)| {
            list.iter().map(|m| {
                (
                    m.user.clone(),
                    m.name.clone().unwrap_or_else(|| m.user.as_str().to_owned()),
                )
            })
        });
        for (user, name) in dms.chain(members) {
            if Some(user.as_str()) != me.as_deref() && !people.iter().any(|(u, _)| *u == user) {
                people.push((user, name));
            }
        }
        people
    })
}

/// Whether `typed`, trimmed and in any case, is part of the person's name or id.
fn finds(typed: &str, user: &gacast_core::UserId, name: &str) -> bool {
    let needle = typed.trim().to_lowercase();
    !needle.is_empty()
        && (name.to_lowercase().contains(&needle) || user.as_str().to_lowercase().contains(&needle))
}

/// The first known person `typed` finds: Enter and Start take them where the text is a
/// name and not a whole user id.
pub(crate) fn new_dm_pick(ui: &Ui, typed: &str) -> Option<gacast_core::UserId> {
    known_people(ui)
        .into_iter()
        .find(|(user, name)| finds(typed, user, name))
        .map(|(user, _)| user)
}

/// The people the field finds, as the Invite dialog lists them: a row each, under the
/// field, in the order Enter and Start take them. A row starts the chat.
pub(super) fn dm_people(ui: &Ui, t: &Theme, typed: &str) -> AnyView {
    let mut list = Column::new().align(Align::Stretch);
    for (user, name) in known_people(ui)
        .into_iter()
        .filter(|(user, name)| finds(typed, user, name))
    {
        let (go, id) = (ui.clone(), user.clone());
        let row = ListRow::new(name.clone())
            .width(dialog_body())
            .height(crate::theme::row_title())
            .padding(space::s())
            .leading_mark(
                gacast_core::space_initials(&name),
                crate::theme::avatar_tint(t, user.as_str()),
                crate::theme::avatar_ink(t, user.as_str()),
                size::row_mark(),
            )
            .leading_mark_text(text::body())
            .title_size(text::body())
            .meta_size(text::caption())
            .subtitle(user.as_str().to_owned())
            .on_click(move || {
                id.as_str()
                    .clone_into(&mut go.inner.forms.borrow_mut().dm_user);
                go.submit_new_dm();
            });
        list = list.child(schnellui::widgets::ThemeProvider::new(
            crate::theme::list_rows(*t),
            row,
        ));
    }
    boxed(list)
}

pub(super) fn new_dm_dialog(ui: &Ui, t: &Theme) -> AnyView {
    let sig = ui.inner.sig;
    let (pending, pending_a, local, last_error) = (
        sig.dm_pending,
        sig.dm_pending,
        sig.dialog_local,
        sig.dm_error,
    );
    let said_ui = ui.clone();
    let draft = ui.inner.forms.borrow().dm_user.clone();
    let creating = ui.t("create.dm.creating");
    let (input_ui, start_ui, close_ui, dismiss_ui, enter_ui) =
        (ui.clone(), ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let label = ui.t("create.dm.user");
    // A name finds the people the account knows, as in the Invite dialog; a whole user id
    // still starts a chat with anyone. Enter takes the first person found.
    let input = super::common::with_label(
        TextInput::new(&draft)
            .width(dialog_body())
            .text_size(text::body())
            .height(size::field())
            .on_input(move |v| {
                input_ui.inner.forms.borrow_mut().dm_user = v.to_owned();
                input_ui.inner.sig.dm_text.set(v.to_owned());
            })
            .on_submit(move || enter_ui.submit_new_dm()),
        label.clone(),
    );
    let body = Column::new()
        .gap(space::m())
        .width(dialog_body())
        .child(super::common::body_wrapped(ui.t("create.dm.about")))
        .child(super::common::captioned(
            label,
            AnyViewRef::new(ui.kept_ref(crate::ui::DIALOG_FOCUS_DM_USER), input),
        ))
        // How a user id is written, small under the field it belongs to.
        .child({
            let color = t.text_muted;
            Text::new(ui.t("create.dm.format"))
                .size(text::caption())
                .reactive_attr(Attribute::Color, move || color)
        })
        .child(super::common::scroll_frame(
            Scroll::new()
                .label(ui.t("create.dm.people"))
                .scrollbar(true)
                .size(dialog_body(), crate::theme::invite_list())
                .child({
                    let typed = ui.inner.sig.dm_text.get();
                    let rows = ui.inner.regions.dm_people.begin(typed.clone());
                    AnyViewRef::new(rows, dm_people(ui, t, &typed))
                }),
        ))
        .child(outcome(t, move || {
            if pending.get() {
                return (creating.clone(), false);
            }
            match local.get() {
                Some(message) => (said_ui.m(&message), true),
                None => (last_error.get(), true),
            }
        }))
        .child(crate::views::common::dialog_footer(
            dialog_body(),
            None,
            vec![
                boxed(
                    crate::views::common::cancel_button(ui.t("dialog.cancel"))
                        .on_click(move || close_ui.close_new_dm()),
                ),
                boxed(
                    crate::views::common::button(ui.t("create.dm.start"))
                        .on_click(move || start_ui.submit_new_dm())
                        .reactive_attr(Attribute::Disabled, move || pending_a.get()),
                ),
            ],
        ));
    super::common::dialog_frame(ui, t, ui.t("create.dm.dialog_title"), body, move || {
        dismiss_ui.close_new_dm()
    })
}

/// `line` with no height while `empty` says it has no words. A text with no words still takes
/// a line, and that line reads as a hole in the form.
pub(super) fn collapsing(line: AnyView, empty: impl Fn() -> bool + 'static) -> AnyView {
    boxed(
        Column::new()
            .align(Align::Stretch)
            .child(line)
            .reactive_attr(Attribute::MaxHeight, move || {
                if empty() {
                    space::none()
                } else {
                    // More than any message needs.
                    size::dialog()
                }
            }),
    )
}

/// A dialog's progress or error line, which takes no room while there is nothing to say.
pub(super) fn outcome(t: &Theme, f: impl Fn() -> (String, bool) + Clone + 'static) -> AnyView {
    let words = f.clone();
    collapsing(outcome_dynamic(t, f), move || words().0.is_empty())
}

/// Whether core's problem is with `field`, for its error outline.
fn refused(ui: &Ui, field: RoomField) -> impl Fn() -> bool + 'static {
    let problem = ui.inner.sig.room_problem;
    move || problem.get().0 == Some(field)
}

/// A line under a field that shows the problem core found with that field, and nothing else.
fn problem_line(ui: &Ui, t: &Theme, field: RoomField) -> AnyView {
    let problem = ui.inner.sig.room_problem;
    let words = move || {
        let (at, text) = problem.get();
        if at == Some(field) {
            text
        } else {
            String::new()
        }
    };
    // The air over the line is inside it, so it goes with the line and an empty line adds
    // nothing under its field.
    collapsing(
        boxed(
            Pad::insets(EdgeInsets {
                top: space::xs(),
                ..EdgeInsets::default()
            })
            .child(error_dynamic(t, words)),
        ),
        move || words().is_empty(),
    )
}

/// A labelled control with a line under it.
fn labelled(label: String, child: AnyView) -> AnyView {
    // Air over the caption, as `captioned` has, so every caption in the form stands as far
    // from the field above it.
    boxed(
        Pad::insets(EdgeInsets {
            top: space::xs(),
            ..EdgeInsets::default()
        })
        .child(
            Column::new()
                .gap(space::xs())
                .align(Align::Stretch)
                .child(caption(label))
                .child(child),
        ),
    )
}

/// A switch with its name, and under the name one line that says what it does.
fn switch_row(
    ui: &Ui,
    t: &Theme,
    kept: &str,
    name: String,
    about: AnyView,
    on: bool,
    toggle: impl Fn(&Ui, bool) + 'static,
) -> AnyView {
    let toggle_ui = ui.clone();
    boxed(
        Row::new()
            .gap(space::m())
            .align(Align::Start)
            .child(AnyViewRef::new(
                ui.kept_ref(kept),
                with_label(
                    // Off is outlined in the muted ink, so it reads as a live switch that is
                    // off and not as a faint, disabled one.
                    schnellui::widgets::ThemeProvider::new(
                        crate::theme::strong_switch(t),
                        Switch::new(on).on_toggle(move |v| toggle(&toggle_ui, v)),
                    ),
                    name.clone(),
                ),
            ))
            .child(
                // The label column shrinks and its name wraps, so a long name in a large
                // layout or in German stays inside the dialog.
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(
                        Column::new()
                            .gap(space::xs())
                            .align(Align::Stretch)
                            .child(
                                Text::new(name)
                                    .size(text::body())
                                    .wrap(WrapMode::Word)
                                    .bold(),
                            )
                            .child(about),
                    ),
            ),
    )
}

fn access_radios(ui: &Ui, t: &Theme, key: &RoomKey) -> AnyView {
    let mut options = vec![(Access::Private, "private")];
    if key.shape.parent.is_some() && key.restricted {
        options.push((Access::SpaceMembers, "space"));
    }
    if key.knock {
        options.push((Access::Knock, "knock"));
    }
    options.push((Access::Public, "public"));
    let choices = options
        .into_iter()
        .map(|(access, id)| {
            let pick_ui = ui.clone();
            Choice {
                swatch: None,
                split: false,
                name: ui.t(&format!("create.room.access_{id}")),
                label: ui.t(&format!("create.room.access_{id}")),
                detail: Some(ui.t(&format!("create.room.access_{id}_about"))),
                on: key.shape.access == access,
                pick: Box::new(move || pick_ui.set_room_access(access)),
            }
        })
        .collect();
    // What each choice means stands under its name, so the names and the meanings each start
    // at one edge.
    radio_list_described(
        ui,
        t,
        "new-room-access",
        &ui.t("create.room.access"),
        true,
        choices,
    )
}

/// The caption of the space choice. For a new space "In space" with "None" under it was
/// unclear: it is the space above the new one, and most spaces have none.
fn in_space_label(ui: &Ui, key: &RoomKey) -> String {
    ui.t(if key.shape.kind == RoomKind::Space {
        "create.room.parent_space"
    } else {
        "create.room.in_space"
    })
}

fn space_dropdown(ui: &Ui, key: &RoomKey) -> AnyView {
    let open = key.shape.spaces_open;
    let toggle_ui = ui.clone();
    let current = key
        .shape
        .parent
        .as_ref()
        .and_then(|p| key.spaces.iter().find(|(id, _)| id == p))
        .map_or_else(|| ui.t("create.room.no_space"), |(_, name)| name.clone());
    let mut dropdown = Dropdown::new(in_space_label(ui, key))
        .open(open)
        .text_size(text::body())
        .min_height(size::field())
        .min_width(dialog_body())
        .placeholder(current)
        .on_toggle(move || toggle_ui.toggle_room_spaces());
    let none_ui = ui.clone();
    dropdown = dropdown.option(
        DropdownOption::new(ui.t("create.room.no_space"))
            .selected(key.shape.parent.is_none())
            .on_select(move || none_ui.set_room_parent(None)),
    );
    for (id, name) in &key.spaces {
        let (pick_ui, pick) = (ui.clone(), id.clone());
        dropdown = dropdown.option(
            DropdownOption::new(name.clone())
                .selected(key.shape.parent.as_ref() == Some(id))
                .on_select(move || pick_ui.set_room_parent(Some(pick.clone()))),
        );
    }
    boxed(DropdownRef(
        dropdown,
        ui.kept_ref(crate::ui::ROOM_FOCUS_SPACE),
    ))
}

fn founders(ui: &Ui, t: &Theme, key: &RoomKey) -> AnyView {
    let mut list = Column::new().gap(space::none()).align(Align::Stretch);
    // The founders are a plain list with a hairline between the rows and at its ends. A box
    // round each row made them look like fields, and the muted ground under rows as tall as
    // a field still read as a stack of disabled fields.
    // With no ground under them the rows start at the form's edge, as the captions do.
    let plate = |row: Row| {
        Pad::insets(EdgeInsets {
            top: space::xs(),
            bottom: space::xs(),
            ..EdgeInsets::default()
        })
        .child(row)
    };
    // As tall as a row with its Remove button, and in body text: the row is a founder like
    // the others, not a hint. Where the others have Remove it says why it has none.
    list = list.child(plate(
        Row::new()
            .height(size::field())
            .gap(space::m())
            .align(Align::Center)
            .child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(
                        Text::new(ui.f("create.room.founder_you", &[("user", &key.me)]))
                            .size(text::body())
                            .wrap(WrapMode::Anywhere),
                    ),
            )
            .child(super::common::muted(t, ui.t("create.room.founder_always"))),
    ));
    for user in &key.shape.founders {
        let (remove_ui, gone) = (ui.clone(), user.clone());
        list = list.child(Divider::new());
        list = list.child(plate(
            Row::new()
                .min_height(size::field())
                .gap(space::m())
                .align(Align::Center)
                // The id takes the room that is left and wraps, so a long one never runs
                // into Remove.
                .child(
                    Flex::new()
                        .grow(GROW)
                        .shrink(SHRINK)
                        .basis(space::none())
                        .min_width(space::none())
                        .child(
                            Text::new(user.as_str().to_owned())
                                .size(text::body())
                                .wrap(WrapMode::Anywhere),
                        ),
                )
                .child(
                    // The name says whom; the button says what it does, so the long German
                    // label does not push the row past the form. In the attention color, as
                    // every action that takes something away is.
                    crate::views::common::danger(
                        t,
                        crate::views::common::button(
                            ui.f("create.room.founder_remove", &[("user", &user.as_str())]),
                        )
                        .display(ui.t("create.room.remove"))
                        .height(size::SMALL)
                        .on_click(move || remove_ui.remove_founder(&gone)),
                    ),
                ),
        ));
    }
    let (input_ui, add_ui) = (ui.clone(), ui.clone());
    let draft = ui.inner.forms.borrow().founder_input.clone();
    // Add founder has nothing to add until the field has text, as Join of the Add dialog.
    let typed = ui.inner.sig.founder_typed;
    typed.set(!draft.trim().is_empty());
    let local = ui.inner.sig.founder_local;
    let said_ui = ui.clone();
    let problem = ui.inner.sig.room_problem;
    boxed(
        Column::new()
            .gap(space::s())
            .align(Align::Stretch)
            .child(caption(ui.t("create.room.founders")))
            .child(muted_wrapped(t, ui.t("create.room.founders_about")))
            .child(
                Column::new()
                    .gap(space::none())
                    .align(Align::Stretch)
                    .child(Divider::new())
                    .child(list)
                    .child(Divider::new()),
            )
            .child(
                // The field is as wide as the room's name, since a user id can be long, and the
                // button sits under it. More air over its label than between the founders, so
                // the label does not read as part of the last founder's row.
                Pad::insets(EdgeInsets {
                    top: space::s(),
                    ..EdgeInsets::default()
                })
                .child(crate::views::common::captioned(
                    ui.t("create.room.founder"),
                    // Add stands beside the field it takes from, as Join beside the address of
                    // the Add dialog: off beside an empty field it reads as waiting for the
                    // field, where alone under it an off outline looked broken.
                    Row::new()
                        .width(dialog_body())
                        .gap(space::s())
                        .align(Align::Center)
                        .child(AnyViewRef::new(
                            ui.kept_ref(crate::ui::ROOM_FOCUS_FOUNDER),
                            with_label(
                                TextInput::new(&draft)
                                    .width(crate::theme::founder_field())
                                    .text_size(text::body())
                                    .height(size::field())
                                    // The shape of an id, as the New chat field says it.
                                    .hint(ui.t("create.room.founder_hint"))
                                    .on_input(move |v| {
                                        input_ui.inner.forms.borrow_mut().founder_input =
                                            v.to_owned();
                                        let has = !v.trim().is_empty();
                                        if typed.get() != has {
                                            typed.set(has);
                                        }
                                    }),
                                ui.t("create.room.founder"),
                            ),
                        ))
                        .child(
                            // Outlined: Create is the dialog's one filled button. Its name says
                            // what it adds. It ends where the fields above it end.
                            crate::views::common::button(ui.t("create.room.founder_add"))
                                .display(ui.t("create.room.founder_add_short"))
                                .width(crate::theme::founder_add())
                                .appearance(ButtonAppearance::Outline)
                                .on_click(move || add_ui.add_founder())
                                .reactive_attr(Attribute::Disabled, move || !typed.get()),
                        ),
                )),
            )
            // No words, no line: an empty one reads as a hole over the switches.
            .child({
                let words = move || {
                    let (at, text) = problem.get();
                    if at == Some(RoomField::Founders) {
                        text
                    } else {
                        said_ui.said(local.get().as_ref())
                    }
                };
                let empty = words.clone();
                collapsing(error_dynamic(t, words), move || empty().is_empty())
            }),
    )
}

fn advanced(ui: &Ui, t: &Theme, key: &RoomKey) -> AnyView {
    let shape = &key.shape;
    let toggle_ui = ui.clone();
    let mut column = Column::new().gap(space::m()).align(Align::Stretch).child(
        // A row that opens and closes the options under it: the arrow says which.
        Row::new()
            .gap(space::xs())
            .align(Align::Center)
            .child(
                if shape.advanced {
                    MdIcon::outlined("expand_more", outlined::ICON_EXPAND_MORE)
                } else {
                    MdIcon::outlined("chevron_right", outlined::ICON_CHEVRON_RIGHT)
                }
                .size(size::glyph())
                .color(t.text),
            )
            .child(AnyViewRef::new(
                ui.kept_ref("new-room-advanced"),
                crate::views::common::button(ui.t("create.room.advanced"))
                    .appearance(ButtonAppearance::Ghost)
                    // The arrow belongs to these words, so little room lies between them.
                    .side_pad(space::xs())
                    .on_click(move || toggle_ui.toggle_room_advanced()),
            )),
    );
    if !shape.advanced {
        return boxed(column);
    }
    column = column.child(founders(ui, t, key));
    if shape.kind == RoomKind::Room {
        // On: it cannot be turned off later, which is worth knowing before it is on. Off: the
        // line says what that means, in the warning color for a room that is not public.
        let about = if shape.encrypted {
            muted_wrapped(t, ui.t("create.room.encrypt_about"))
        } else if shape.access != Access::Public {
            // A risky choice, not a failed action: the triangle of every warning.
            super::common::warning_wrapped(t, ui.t("create.room.encrypt_off"))
        } else {
            muted_wrapped(t, ui.t("create.room.encrypt_off"))
        };
        column = column
            .child(switch_row(
                ui,
                t,
                "new-room-encryption",
                ui.t("create.room.encryption"),
                about,
                shape.encrypted,
                |ui, on| ui.set_room_encrypted(on),
            ))
            .child(problem_line(ui, t, RoomField::Encryption));
    }
    column = column.child(switch_row(
        ui,
        t,
        "new-room-federation",
        ui.t("create.room.federation"),
        muted_wrapped(t, ui.t("create.room.federation_about")),
        shape.federate,
        |ui, on| ui.set_room_federate(on),
    ));
    boxed(column)
}

/// The fields of the New room form, without the buttons.
/// The fields of the New room form, `gap` apart.
fn room_fields(ui: &Ui, t: &Theme, key: &RoomKey, gap: f32) -> AnyView {
    let shape = &key.shape;
    let (name_ui, topic_ui, alias_ui) = (ui.clone(), ui.clone(), ui.clone());
    let (name, topic, alias) = {
        let forms = ui.inner.forms.borrow();
        (
            forms.room_name.clone(),
            forms.room_topic.clone(),
            forms.room_alias.clone(),
        )
    };
    let is_space = shape.kind == RoomKind::Space;
    let name_label = ui.t(if is_space {
        "create.room.space_name"
    } else {
        "create.room.name"
    });
    // The fields are as wide as the dialog's body, so they end where its rules and buttons
    // do. The scrollbar of a form that scrolls stands right of them (see `new_room_dialog`).
    let mut column = Column::new()
        .gap(gap)
        .width(dialog_body())
        .align(Align::Stretch);
    // The form makes what it was opened as: a room from New room, a space from New space. A
    // Type choice here made a second way to a new space beside the Add dialog's, and its
    // caption stood inline where every other caption stands over its field.
    column = column
        .child(boxed(
            Column::new()
                .gap(space::none())
                .align(Align::Stretch)
                .child(super::common::field_kept_checked(
                    ui,
                    crate::ui::DIALOG_FOCUS_ROOM_NAME,
                    name_label,
                    dialog_body(),
                    &name,
                    refused(ui, RoomField::Name),
                    move |v| {
                        name_ui.inner.forms.borrow_mut().room_name = v.to_owned();
                    },
                ))
                .child(problem_line(ui, t, RoomField::Name)),
        ))
        // The caption says it may stay empty, so that stays in view once words are typed.
        // The field's name is the plain word.
        .child(crate::views::common::captioned(
            ui.t("create.room.topic_caption"),
            crate::views::common::with_label(
                TextArea::new(topic)
                    // Says what goes in it.
                    .placeholder(ui.t("create.room.topic_hint"))
                    .rows(if gap < space::m() {
                        crate::theme::TOPIC_ROWS_PACKED
                    } else {
                        size::TOPIC_ROWS
                    })
                    .size(text::body())
                    .wrap(WrapMode::Word)
                    .on_input(move |v| topic_ui.inner.forms.borrow_mut().room_topic = v.to_owned()),
                ui.t("create.room.topic"),
            ),
        ))
        // The space comes before who may join: "Space members" means the members of the
        // space picked here, so the choice under it reads with the space already in view.
        .child(labelled(in_space_label(ui, key), space_dropdown(ui, key)))
        .child(labelled(
            ui.t("create.room.access"),
            boxed(
                Column::new()
                    .gap(space::none())
                    .align(Align::Stretch)
                    .child(access_radios(ui, t, key))
                    .child(problem_line(ui, t, RoomField::Access)),
            ),
        ));
    if shape.access == Access::Public {
        column = column.child(labelled(
            ui.t("create.room.address"),
            boxed(
                Column::new()
                    .gap(space::none())
                    .align(Align::Stretch)
                    .child(
                        Row::new()
                            .gap(space::xs())
                            .align(Align::Center)
                            .child(Text::new("#").size(text::body()))
                            // The line above names the field, so it has no floating label and
                            // its text sits on the line of the "#" and the server.
                            .child(with_label(
                                TextInput::new(alias)
                                    .width(size::room_address())
                                    .text_size(text::body())
                                    .height(size::field())
                                    .on_input(move |v| {
                                        alias_ui.inner.forms.borrow_mut().room_alias = v.to_owned()
                                    })
                                    .reactive_attr(
                                        Attribute::Invalid,
                                        refused(ui, RoomField::Alias),
                                    ),
                                ui.t("create.room.address"),
                            ))
                            .child(muted(t, format!(":{}", key.server))),
                    )
                    .child(problem_line(ui, t, RoomField::Alias)),
            ),
        ));
    }
    column = column
        // No rule above Advanced: at the scroll area's lower edge it stood right over the
        // area's own rule, two lines a few pixels apart.
        .child(advanced(ui, t, key));
    boxed(column)
}

pub(super) fn new_room_dialog(ui: &Ui, t: &Theme, key: &RoomKey) -> AnyView {
    let sig = ui.inner.sig;
    let (pending, pending_a, local, last_error) = (
        sig.room_pending,
        sig.room_pending,
        sig.dialog_local,
        sig.room_error,
    );
    let said_ui = ui.clone();
    let creating = ui.t(if key.shape.kind == RoomKind::Space {
        "create.room.creating_space"
    } else {
        "create.room.creating"
    });
    let (create_ui, close_ui, dismiss_ui) = (ui.clone(), ui.clone(), ui.clone());
    // A space gets a line that says what a space is, which scrolls with the form. A room
    // gets none: its two lines pushed the access choices below the fold at 700 pixels, and
    // the form's own labels say the same. The form has air inside the scroll area at both
    // ends, and what scrolls out fades at the area's edges.
    let about = if key.shape.kind == RoomKind::Space {
        super::common::body_wrapped(ui.t("create.room.about_space"))
    } else {
        super::common::nothing()
    };
    let window_h = ui.inner.window.get().1;
    let form_height = crate::theme::room_form_height(crate::theme::dialog_window(window_h))
        + crate::theme::dialog_edge_gain(window_h);
    // A window too short for the whole form packs it closer, so at 700 pixels Advanced
    // options still shows whole above the area's edge and does not lie half under its fade.
    let (gap, air) = if form_height < crate::theme::room_form_whole() {
        (space::s(), space::xs())
    } else {
        (space::m(), space::m())
    };
    let form = super::common::scroll_edges(
        t.surface,
        Scroll::new()
            .label(ui.t("create.room.form"))
            .scrollbar(true)
            .fit_width()
            // Air over the first and under the last field, so the form's ends do not
            // sit on the edge of the scroll area.
            .child(
                Pad::insets(EdgeInsets {
                    // A space's form opens with its line about spaces, which stands as far
                    // under the title's rule as every dialog's first line does. Packed closer,
                    // it read as stuck to the rule.
                    top: if key.shape.kind == RoomKind::Space {
                        space::m()
                    } else {
                        air
                    },
                    // Under the last field always the full air, as deep as the fade at the
                    // area's foot: packed closer, the last line ended right on the rule.
                    bottom: space::m(),
                    ..EdgeInsets::default()
                })
                .child(
                    Column::new()
                        .gap(gap)
                        .width(dialog_body())
                        .align(Align::Stretch)
                        .child(about)
                        .child(room_fields(ui, t, key, gap)),
                ),
            ),
    );
    let body = Column::new()
        .gap(space::m())
        .width(dialog_body())
        // The form lies between the title's rule and a rule of its own, and fades into the
        // dialog's color at both. The column gives the area its size: as high as the window
        // allows, so a tall window shows the whole form.
        // A short form (a space's) leaves no air above the buttons: the area is as tall as
        // the form, up to what the window allows.
        // The area is wider than the body by the scrollbar's strip, which lies in the dialog's
        // padding at its right. The fields keep the body's width either way, so they end where
        // the rules and the buttons do: with the strip inside the body they stopped short of
        // them by its width, also where nothing scrolled.
        .child({
            let rule = || {
                Column::new()
                    .width(dialog_body())
                    .align(Align::Stretch)
                    .child(Divider::new())
            };
            Column::new()
                .gap(space::none())
                .align(Align::Start)
                .child(rule())
                .child(
                    Column::new()
                        .width(dialog_body() + crate::theme::dialog_bar_strip())
                        .align(Align::Stretch)
                        .child(Flex::new().max_height(form_height).child(form)),
                )
                .child(rule())
        })
        .child(outcome(t, move || {
            if pending.get() {
                return (creating.clone(), false);
            }
            match local.get() {
                Some(message) => (said_ui.m(&message), true),
                None => (last_error.get(), true),
            }
        }))
        .child(crate::views::common::dialog_footer(
            dialog_body(),
            None,
            vec![
                boxed(
                    crate::views::common::cancel_button(ui.t("dialog.cancel"))
                        .on_click(move || close_ui.close_new_room()),
                ),
                boxed(
                    crate::views::common::button(ui.t("create.room.create"))
                        .on_click(move || create_ui.submit_new_room())
                        .reactive_attr(Attribute::Disabled, move || pending_a.get()),
                ),
            ],
        ));
    boxed(
        super::common::dialog_shell(ui, t, ui.t("create.room.title"))
            .child(
                // No rule of the title's own: the scroll area's top rule is right under it.
                Column::new()
                    .gap(space::m())
                    .align(Align::Stretch)
                    // The dialog keeps one name; the heading says which of the two it makes.
                    .child(super::common::heading(ui.t(
                        if key.shape.kind == RoomKind::Space {
                            "create.room.title_space"
                        } else {
                            "create.room.title"
                        },
                    )))
                    .child(body),
            )
            .on_dismiss(move || dismiss_ui.close_new_room()),
    )
}
