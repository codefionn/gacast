//! The bar under the room header that ties a room to its upgrade. In a room that was
//! replaced it says so and offers to join the new room, or to open it once joined. In the
//! new room it links back to the old one, whose history stays readable.

use gacast_core::{Command, Message, RoomId};
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Divider, Panel, Row, Spacer, Text, Theme,
    View,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, button, error_line, with_label};
use crate::theme::{size, space, text};
use crate::ui::{Ui, room_name_of};

/// Names the tests look for.
pub mod names {
    /// The banner of a replaced room.
    pub const REPLACED: &str = "This room has been replaced";
    /// The button that joins the new room.
    pub const JOIN: &str = "Join the new room";
    /// The button that opens the new room once joined.
    pub const OPEN: &str = "Open the new room";
    /// The line of the new room that leads back.
    pub const CONTINUES: &str = "This room continues an older room";
    /// The button that opens the old room's history.
    pub const OPEN_OLD: &str = "Open the old room";
    /// What the composer says in a replaced room. The bar over the timeline says why and
    /// leads to the new room, so this line only says what the user cannot do.
    pub const COMPOSER: &str = "New messages can't be sent here.";
}

/// What the bar shows for the open room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TombstoneKey {
    /// The room that replaced the open one, and whether the user is in it.
    pub successor: Option<(RoomId, bool)>,
    /// The room that is open.
    pub room: Option<RoomId>,
    /// The room the open one replaced.
    pub predecessor: Option<RoomId>,
    /// A join is on its way.
    pub joining: bool,
    /// Why the last join failed.
    pub error: Option<Message>,
}

impl Ui {
    /// The tombstone bar of the open room.
    pub(crate) fn tombstone_key(&self) -> TombstoneKey {
        let room = self.inner.timeline_room.borrow().clone();
        self.with_state(|s| {
            let Some(room) = room else {
                return TombstoneKey {
                    successor: None,
                    room: None,
                    predecessor: None,
                    joining: false,
                    error: None,
                };
            };
            TombstoneKey {
                successor: gacast_core::successor_of(s, &room)
                    .map(|next| (next.clone(), gacast_core::is_joined(s, next))),
                predecessor: gacast_core::predecessor_of(s, &room).cloned(),
                joining: s.successor_joins.contains(&room),
                error: s.successor_errors.get(&room).cloned(),
                room: Some(room),
            }
        })
    }
}

pub(super) fn bar(ui: &Ui, t: &Theme, key: &TombstoneKey) -> AnyView {
    if key.successor.is_none() && key.predecessor.is_none() {
        return boxed(Column::new());
    }
    let mut column = Column::new().gap(space::xs()).align(Align::Stretch);
    let mut label = String::new();
    if let Some((next, joined)) = &key.successor {
        let action = if *joined {
            let (ui2, next) = (ui.clone(), next.clone());
            button(ui.t("tombstone.open"))
                .on_click(move || ui2.dispatch(Command::SelectRoom(next.clone())))
        } else {
            // The adapter joins through the servers the tombstone and the old room name.
            let (ui2, room) = (ui.clone(), key.room.clone());
            button(ui.t("tombstone.join"))
                .disabled(key.joining)
                .on_click(move || {
                    if let Some(room) = room.clone() {
                        ui2.dispatch(Command::JoinSuccessor { room });
                    }
                })
        };
        label = ui.t("tombstone.replaced");
        // On a thin tint of the accent, so it reads as a notice about the whole room and not
        // as one more line of the timeline's ground.
        let (tint, _) = crate::theme::mark_tint(t, t.accent, t.page);
        column = column.child(
            Panel::new()
                .padding(space::s())
                .radius(size::ROW_RADIUS)
                .no_outline()
                .surface(tint)
                .child(line(
                    t,
                    MdIcon::outlined("arrow_forward", outlined::ICON_ARROW_FORWARD),
                    ui.t("tombstone.replaced"),
                    boxed(action),
                )),
        );
        if let Some(error) = &key.error
            && !*joined
        {
            column = column.child(error_line(t, &ui.why(error)));
        }
    }
    if let Some(old) = &key.predecessor {
        let (ui2, old) = (ui.clone(), old.clone());
        let words = ui.with_state(|s| room_name_of(s, &old));
        // The same bar as the replaced room's, on the muted ground and with an outlined
        // button: a way back to read, not the room's next step. As a bare line its link
        // stood against the pane's edge.
        let open = button(ui.t("tombstone.open_old"))
            .appearance(ButtonAppearance::Outline)
            .on_click(move || ui2.dispatch(Command::SelectRoom(old.clone())));
        if label.is_empty() {
            label = ui.t("tombstone.continues");
        }
        column = column.child(
            super::common::inset_panel(t)
                .padding(space::s())
                .radius(size::ROW_RADIUS)
                .child(line(
                    t,
                    MdIcon::outlined("history", outlined::ICON_HISTORY),
                    ui.f("tombstone.continues_from", &[("room", &words)]),
                    boxed(open),
                )),
        );
    }
    boxed(with_label(column.child(Divider::new()), label))
}

/// One line of the bar: an icon, what it says, and its button at the end.
fn line(t: &Theme, icon: MdIcon, words: String, action: AnyView) -> AnyView {
    let ink = t.text;
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(icon.size(size::glyph()).color(t.accent))
            .child(
                Text::new(words)
                    .size(text::body())
                    .reactive_attr(Attribute::Color, move || ink),
            )
            .child(Spacer::new())
            .child(action),
    )
}
