//! The "Add existing rooms" picker of a space and the "Remove from space" confirm. Both send
//! in the background and show the request on its way and the server's refusal. The space's
//! room list follows on sync.

use gacast_core::{Command, DialogState, RoomId, SpaceChildrenDialog, space_candidates};
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Checkbox, Column, Flex, HoverWithin, Pad, Panel,
    Row, Scroll, Spacer, Stack, Text, TextInput, Theme, ThemeProvider, View as _,
};

use super::common::{body_wrapped, boxed, button, error_line, muted_wrapped, titled};
use crate::theme::{dialog_body, size, space, text};
use crate::ui::{AnyViewRef, Ui};

/// Names the tests look for.
pub mod names {
    pub const ADD_EXISTING: &str = "Add existing rooms";
    pub const FILTER: &str = "Find a room";
    pub const ROOMS: &str = "Rooms";
    pub const ADD: &str = "Add to space";
    pub const NO_ROOMS: &str = "Every room you are in is already in this space.";
    pub const NO_MATCH: &str = "No room matches";
    /// What the footer says while no room is ticked and Add waits.
    pub const PICK_FIRST: &str = "Choose at least one room";
    pub const ADD_FAILED: &str = "The rooms could not be added";
    /// The room row's menu entry and the confirm's button.
    pub const REMOVE: &str = "Remove from space";
    pub const REMOVE_FAILED: &str = "The room could not be removed";
}

/// The dialog that shows. The picker's rows and filter are not part of it, so typing keeps
/// the caret in the field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SpaceChildrenKey {
    Add {
        space: String,
        state: DialogState,
    },
    Remove {
        space: String,
        room: String,
        state: DialogState,
    },
}

/// The rooms the picker lists under its filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpaceRowsKey {
    /// Id, name, the line under the name and whether it is ticked.
    pub rooms: Vec<(RoomId, String, String, bool)>,
    /// No room is outside the space at all, whatever the filter.
    pub none_at_all: bool,
    pub busy: bool,
    /// How many rooms are ticked, also those the filter hides.
    pub chosen: u64,
    /// How many rooms the picker offers with no filter.
    pub offered: usize,
}

impl Ui {
    /// Opens the "Add existing rooms" picker of `space`.
    pub fn open_add_to_space(&self, space: &RoomId) {
        self.dispatch(Command::OpenAddToSpace {
            space: space.clone(),
        });
    }

    /// Puts the `matrix.to` link to `space` on the clipboard.
    pub fn copy_space_link(&self, space: &RoomId) {
        let link = self.with_state(|s| gacast_core::space_link(s, space));
        // A clipboard that refuses leaves the text where it was: nothing to tell.
        let _ = self.inner.clipboard.borrow().write_text(&link);
    }

    /// Marks the rooms of `space` as read.
    pub fn mark_space_read(&self, space: &RoomId) {
        self.dispatch(Command::MarkSpaceRead {
            space: space.clone(),
            rooms: Vec::new(),
            private: false,
        });
    }

    /// Gives every joined room of `space` the notification mode `mode`, or the account
    /// default for `None`.
    pub fn set_space_mode(&self, space: &RoomId, mode: Option<gacast_core::NotificationMode>) {
        for room in self.with_state(|s| gacast_core::space_rooms(s, space)) {
            self.dispatch(Command::SetRoomNotificationMode { room, mode });
        }
    }

    /// Opens the "Remove from space" confirm for `room`.
    pub fn open_remove_from_space(&self, space: &RoomId, room: &RoomId) {
        self.dispatch(Command::OpenRemoveFromSpace {
            space: space.clone(),
            room: room.clone(),
        });
    }

    pub fn close_space_children(&self) {
        self.dispatch(Command::CloseSpaceChildren);
    }

    pub fn set_add_to_space_filter(&self, text: &str) {
        self.dispatch(Command::SetAddToSpaceFilter(text.to_owned()));
    }

    pub fn toggle_add_to_space(&self, room: &RoomId) {
        self.dispatch(Command::ToggleAddToSpace { room: room.clone() });
    }

    /// Sends the open picker's ticked rooms or the open remove confirm.
    pub fn confirm_space_children(&self) {
        let Some(d) = self.with_state(|s| s.space_children.clone()) else {
            return;
        };
        match d {
            SpaceChildrenDialog::Add(d) => self.dispatch(Command::AddToSpace {
                space: d.space,
                rooms: Vec::new(),
            }),
            SpaceChildrenDialog::Remove(d) => self.dispatch(Command::RemoveFromSpace {
                space: d.space,
                room: d.room,
            }),
        }
    }

    /// The user may add rooms to `space` and remove them.
    #[must_use]
    pub fn can_edit_space(&self, space: &RoomId) -> bool {
        self.with_state(|s| {
            s.spaces
                .iter()
                .any(|sp| sp.id == *space && sp.can_add_children)
        })
    }

    pub(crate) fn space_children_key(&self) -> Option<SpaceChildrenKey> {
        self.with_state(|s| {
            let space_name = |id: &RoomId| {
                s.spaces
                    .iter()
                    .find(|sp| sp.id == *id)
                    .map_or_else(|| id.as_str().to_owned(), |sp| sp.name.clone())
            };
            Some(match s.space_children.as_ref()? {
                SpaceChildrenDialog::Add(d) => SpaceChildrenKey::Add {
                    space: space_name(&d.space),
                    state: d.state.clone(),
                },
                SpaceChildrenDialog::Remove(d) => SpaceChildrenKey::Remove {
                    space: space_name(&d.space),
                    room: s
                        .rooms
                        .iter()
                        .find(|r| r.id == d.room)
                        .map_or_else(|| d.room.as_str().to_owned(), |r| r.name.clone()),
                    state: d.state.clone(),
                },
            })
        })
    }

    pub(crate) fn space_rows_key(&self) -> SpaceRowsKey {
        self.with_state(|s| {
            let Some(SpaceChildrenDialog::Add(d)) = s.space_children.as_ref() else {
                return SpaceRowsKey {
                    rooms: Vec::new(),
                    none_at_all: true,
                    busy: false,
                    chosen: 0,
                    offered: 0,
                };
            };
            SpaceRowsKey {
                rooms: space_candidates(&s.rooms, &d.space, &d.filter)
                    .into_iter()
                    .map(|r| {
                        (
                            r.id.clone(),
                            r.name.clone(),
                            self.room_facts(r.alias.as_deref(), r.encrypted),
                            d.selected.contains(&r.id),
                        )
                    })
                    .collect(),
                none_at_all: space_candidates(&s.rooms, &d.space, "").is_empty(),
                busy: d.state == DialogState::Sending,
                chosen: d.selected.len() as u64,
                offered: space_candidates(&s.rooms, &d.space, "").len(),
            }
        })
    }

    /// The line under a room's name in the picker: its address and whether it is encrypted,
    /// as the space's page says it, so two rooms with alike names stay apart.
    fn room_facts(&self, alias: Option<&str>, encrypted: bool) -> String {
        let lock = self.t(if encrypted {
            "timeline.encrypted"
        } else {
            "timeline.not_encrypted"
        });
        match alias {
            Some(alias) => self.f("overview.facts", &[("first", &alias), ("rest", &lock)]),
            None => lock,
        }
    }

    /// How many rooms the open picker offers with no filter.
    fn add_to_space_offered(&self) -> usize {
        self.with_state(|s| match s.space_children.as_ref() {
            Some(SpaceChildrenDialog::Add(d)) => space_candidates(&s.rooms, &d.space, "").len(),
            _ => 0,
        })
    }

    fn add_to_space_filter(&self) -> String {
        self.with_state(|s| match s.space_children.as_ref() {
            Some(SpaceChildrenDialog::Add(d)) => d.filter.clone(),
            _ => String::new(),
        })
    }
}

/// The status under the body: on the way, or refused with the server's words.
fn state_lines(ui: &Ui, t: &Theme, state: &DialogState, sending: &str, failed: &str) -> Column {
    let mut body = Column::new().gap(space::s());
    match state {
        DialogState::Editing => {}
        DialogState::Sending => body = body.child(super::common::loading_line(t, ui.t(sending))),
        DialogState::Failed(why) => {
            body = body
                .child(error_line(t, &ui.t(failed)))
                .child(muted_wrapped(t, ui.why(why)));
        }
    }
    body
}

/// Cancel and the confirm button. A removal takes the room out of the space, so its button is
/// the filled red one that ends a question about taking something away. Add waits for a
/// ticked room, and the footer says so while none is.
fn buttons(ui: &Ui, t: &Theme, confirm: String, sending: bool, removes: bool) -> Row {
    let (cancel_ui, confirm_ui) = (ui.clone(), ui.clone());
    let chosen = ui.inner.sig.space_chosen;
    let count_ui = ui.clone();
    let confirm = button(confirm).on_click(move || {
        if !sending {
            confirm_ui.confirm_space_children();
        }
    });
    let confirm: AnyView = if removes {
        super::leave::confirm_red(t, confirm.disabled(sending))
    } else {
        boxed(confirm.reactive_attr(Attribute::Disabled, move || sending || chosen.get() == 0))
    };
    let mut row = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .width(dialog_body());
    // How many are ticked, also those the filter hides, at the footer's left as the
    // extensions' room picker has it. With none ticked it says what Add waits for: the
    // disabled button alone looked broken.
    // The words take the room the buttons leave and wrap in it, so a long language or a
    // large text size never pushes Add out of the dialog.
    row = if removes {
        row.child(Spacer::new())
    } else {
        row.child(Flex::new().child(super::common::muted_dynamic_wrapped(
            t,
            schnellui::widgets::TextAlign::Start,
            move || match chosen.get() {
                0 => count_ui.t("space_children.pick_first"),
                n => count_ui.n("ext.picker_chosen", n, &[]),
            },
        )))
    };
    row.child(
        button(ui.t("dialog.cancel"))
            .appearance(ButtonAppearance::Outline)
            .on_click(move || cancel_ui.close_space_children()),
    )
    .child(confirm)
}

pub(super) fn dialog(ui: &Ui, t: &Theme, key: &SpaceChildrenKey) -> AnyView {
    let dismiss_ui = ui.clone();
    let (title, body) = match key {
        SpaceChildrenKey::Add { space, state } => {
            let input_ui = ui.clone();
            let rows_key = ui.space_rows_key();
            // Every room the user is in is in the space already: nothing to find, tick or
            // add. The dialog says so and closes. A search field, an empty list and an
            // Add that waited for a tick all asked for something that cannot be done.
            if rows_key.none_at_all && *state == DialogState::Editing {
                let (close_ui, new_ui) = (ui.clone(), ui.clone());
                // The way on is a new room in this space, as the empty space's page offers:
                // Close alone left the user to find it.
                let new_room = button(ui.t("create.room.title"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || {
                        let space = new_ui.with_state(|s| match s.space_children.as_ref() {
                            Some(SpaceChildrenDialog::Add(d)) => Some(d.space.clone()),
                            _ => None,
                        });
                        new_ui.close_space_children();
                        new_ui.open_new_room();
                        // The form starts in the open space; this one is the space the
                        // dialog was for, wherever it was opened from.
                        if space.is_some() {
                            new_ui.set_room_parent(space);
                            // A new room needs a name first, as the form opens for it.
                            new_ui
                                .inner
                                .room_focus
                                .set(Some(crate::ui::DIALOG_FOCUS_ROOM_NAME));
                        }
                    });
                let body = Column::new()
                    .align(Align::Stretch)
                    .gap(space::m())
                    .width(dialog_body())
                    .child(body_wrapped(ui.t("space_children.no_rooms")))
                    .child(muted_wrapped(t, ui.t("space_children.no_rooms_about")))
                    .child(super::common::dialog_footer(
                        dialog_body(),
                        None,
                        vec![
                            boxed(new_room),
                            boxed(
                                button(ui.t("dialog.close"))
                                    .on_click(move || close_ui.close_space_children()),
                            ),
                        ],
                    ));
                // Placed as every other dialog is: a share of the window under its top edge.
                return boxed(
                    super::common::dialog_shell(ui, t, ui.t("space_children.add_title"))
                        .child(titled(ui.t("space_children.add_title"), body))
                        .on_dismiss(move || dismiss_ui.close_space_children()),
                );
            }
            let rows = ui.inner.regions.space_rows.begin(rows_key.clone());
            let body = Column::new()
                .align(Align::Stretch)
                .gap(space::m())
                .width(dialog_body())
                .child(body_wrapped(
                    ui.f("space_children.add_about", &[("space", space)]),
                ))
                .child(boxed(
                    TextInput::new(ui.add_to_space_filter())
                        .hint(ui.t("space_children.filter"))
                        .text_size(text::body())
                        .height(size::field())
                        .width(dialog_body())
                        .on_input(move |typed| input_ui.set_add_to_space_filter(typed)),
                ))
                .child(super::common::scroll_frame(
                    Scroll::new()
                        .label(ui.t("space_children.rooms"))
                        .scrollbar(true)
                        // As tall as its rooms, up to the most a picker shows: three rooms
                        // in a box for six left a hole over the footer.
                        .size(
                            dialog_body(),
                            crate::theme::add_rooms_list(ui.add_to_space_offered()),
                        )
                        .child(AnyViewRef::new(rows, rows_view(ui, t, &rows_key))),
                ))
                .child(state_lines(
                    ui,
                    t,
                    state,
                    "space_children.adding",
                    "space_children.add_failed",
                ))
                .child(buttons(
                    ui,
                    t,
                    ui.t("space_children.add"),
                    *state == DialogState::Sending,
                    false,
                ));
            (ui.t("space_children.add_title"), body)
        }
        SpaceChildrenKey::Remove { space, room, state } => {
            let body = Column::new()
                .align(Align::Stretch)
                .gap(space::m())
                .width(dialog_body())
                .child(body_wrapped(ui.f(
                    "space_children.remove_about",
                    &[("room", room), ("space", space)],
                )))
                .child(state_lines(
                    ui,
                    t,
                    state,
                    "space_children.removing",
                    "space_children.remove_failed",
                ))
                .child(buttons(
                    ui,
                    t,
                    ui.t("space_children.remove"),
                    *state == DialogState::Sending,
                    true,
                ));
            (ui.f("space_children.remove_title", &[("room", room)]), body)
        }
    };
    boxed(
        super::common::dialog_shell(ui, t, title.clone())
            .child(titled(title, body))
            .on_dismiss(move || dismiss_ui.close_space_children()),
    )
}

/// The rooms the filter leaves, each with a box to tick.
pub(super) fn rows_view(ui: &Ui, t: &Theme, key: &SpaceRowsKey) -> AnyView {
    let mut list = Column::new().align(Align::Start).gap(space::xs());
    if key.rooms.is_empty() {
        let words = if key.none_at_all {
            "space_children.no_rooms"
        } else {
            "space_children.no_match"
        };
        // Said in the middle of the list, as the forward and room filters say it, so the
        // empty box does not look like one that failed to load.
        let said = ui.t(words);
        return boxed(
            Column::new()
                .width(crate::theme::dialog_body())
                .align(Align::Center)
                .child(Column::new().height(space::l()))
                .child(super::common::muted_dynamic_wrapped(
                    t,
                    schnellui::widgets::TextAlign::Center,
                    move || said.clone(),
                )),
        );
    }
    let hover = ui.inner.sig.space_row_hover;
    // The wash of a list row under the pointer, and the tint of a ticked one, short of the
    // strip the scrollbar takes while the rooms scroll. With no scrollbar they run to the
    // list's edge: a strip kept for one that was not there read as a fill that stopped short.
    let wash = crate::theme::list_rows(*t).interactions.hover.background;
    // Each row has the room's name and under it its address, so it is a list row's height.
    let tall = size::row();
    let pitch = tall + space::xs();
    let scrolls = key.rooms.len() as f32 * pitch - space::xs()
        > crate::theme::add_rooms_list(ui.add_to_space_offered());
    let width = if scrolls {
        crate::theme::dialog_body() - size::SCROLLBAR
    } else {
        crate::theme::dialog_body()
    };
    for (index, (room, name, facts, ticked)) in key.rooms.iter().enumerate() {
        let (tick_ui, room_seed, room) = (ui.clone(), room.clone(), room.clone());
        let busy = key.busy;
        let at = index as u64 + 1;
        let lit = move |full: f32| {
            move || {
                if hover.get() == at {
                    full
                } else {
                    space::none()
                }
            }
        };
        let mut row = Stack::new().size(width, tall);
        // A ticked room keeps a thin tint of the accent across its row, so the chosen rooms
        // stand out from the list and not only by their small boxes.
        if *ticked {
            row = row.child(
                Panel::new()
                    .padding(space::none())
                    .no_outline()
                    .radius(size::ROW_RADIUS)
                    .surface(crate::theme::mark_tint(t, t.accent, t.surface).0)
                    .child(Column::new().width(width).height(tall)),
            );
        }
        if let Some(wash) = wash {
            // A stack stretches what lies in it. The column lets the fill keep its own
            // size, which is nothing while the pointer is elsewhere.
            row = row.child(
                Column::new().align(Align::Start).child(
                    Panel::new()
                        .padding(space::none())
                        .no_outline()
                        .radius(size::ROW_RADIUS)
                        .surface(wash)
                        .child(
                            Column::new()
                                .reactive_attr(Attribute::MinWidth, lit(width))
                                .reactive_attr(Attribute::MinHeight, lit(tall)),
                        ),
                ),
            );
        }
        let row = row.child(
            Pad::insets(EdgeInsets {
                left: space::s(),
                right: space::s(),
                ..EdgeInsets::default()
            })
            .child(
                Row::new()
                    .gap(space::s())
                    .height(tall)
                    .align(Align::Center)
                    .child(ThemeProvider::new(
                        crate::theme::tick_edge(t),
                        Checkbox::new(*ticked)
                            .name(name.clone())
                            .on_toggle(move |_| {
                                if !busy {
                                    tick_ui.toggle_add_to_space(&room);
                                }
                            }),
                    ))
                    // The room's mark, as its row in the room list has it.
                    .child(super::common::avatar(
                        t,
                        room_seed.as_str(),
                        name,
                        size::SMALL,
                    ))
                    .child(
                        Flex::new()
                            .grow(crate::theme::GROW)
                            .shrink(crate::theme::SHRINK)
                            .basis(space::none())
                            .min_width(space::none())
                            .child(
                                Column::new()
                                    .gap(space::none())
                                    .align(Align::Stretch)
                                    .child(Text::new(name.clone()).size(text::body()).ellipsis())
                                    .child({
                                        let color = t.text_muted;
                                        Text::new(facts.clone())
                                            .size(text::caption())
                                            .ellipsis()
                                            .reactive_attr(Attribute::Color, move || color)
                                    }),
                            ),
                    ),
            ),
        );
        list = list.child(HoverWithin::new(row).on_change(move |inside| {
            if inside {
                hover.set(at);
            } else if hover.peek(|now| *now == at) {
                hover.set(0);
            }
        }));
    }
    // While the filter hides some rooms, how many it leaves of all, under the last one, as
    // the room list's filter says it: one room over an empty box did not say whether the
    // others were gone or only hidden.
    if key.rooms.len() < key.offered {
        let said = ui.f(
            "space_children.shown",
            &[("shown", &key.rooms.len()), ("all", &key.offered)],
        );
        list = list.child(
            Column::new()
                .width(crate::theme::dialog_body())
                .align(Align::Center)
                .child(Column::new().height(space::s()))
                .child(super::common::muted(t, said)),
        );
    }
    boxed(list)
}
