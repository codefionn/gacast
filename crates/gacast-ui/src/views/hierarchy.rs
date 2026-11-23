//! Browse rooms: the rooms and sub-spaces of a space, from its `/hierarchy`.
//!
//! The page is keyed by everything it shows, so a new page of rooms, a join that started or
//! finished and an error each rebuild it. Nothing here waits: Join, More and Browse send a
//! command and the row or the list shows the pending state from core.

use std::collections::BTreeSet;

use gacast_core::{AppState, Command, HierarchyState, Message, RoomId, SpaceChild};
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Divider, Flex, Justify, Pad, Panel, Row,
    Scroll, Stack, Text, Theme, View as _, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, error_line, muted};
use crate::theme::{GROW, SHRINK, size, space, text};
use crate::ui::Ui;

/// Names the tests click.
pub mod names {
    /// The button in a space's list title that opens Browse rooms.
    pub const BROWSE: &str = "Browse rooms";
    /// The button that shows the next page of rooms.
    pub const MORE: &str = "Show more";
    /// The button that asks for the first page again after it failed.
    pub const RETRY: &str = "Retry";
    /// The scroll area that holds the rows.
    pub const LIST: &str = "Rooms of the space";

    /// The Join button of the row `room`.
    #[must_use]
    pub fn join(room: &str) -> String {
        format!("Join {room}")
    }

    /// The Open button of the joined row `room`.
    #[must_use]
    pub fn open(room: &str) -> String {
        format!("Open {room}")
    }

    /// The Browse button of the sub-space `room`.
    #[must_use]
    pub fn browse(room: &str) -> String {
        format!("Browse {room}")
    }

    /// The disabled button of the row `room` while it joins.
    #[must_use]
    pub fn joining(room: &str) -> String {
        format!("Joining {room}…")
    }
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HierarchyKey {
    pub state: HierarchyState,
    /// A page is on its way.
    pub pending: bool,
    pub error: Option<Message>,
    /// Rows the user is in by now, as sync reports it.
    pub in_rooms: BTreeSet<RoomId>,
    pub back: bool,
    pub forward: bool,
}

impl HierarchyKey {
    pub(crate) fn of(s: &AppState, back: bool, forward: bool) -> Self {
        let in_rooms = s
            .hierarchy
            .rooms
            .iter()
            .filter(|r| {
                s.rooms.iter().any(|x| x.id == r.id) || s.spaces.iter().any(|x| x.id == r.id)
            })
            .map(|r| r.id.clone())
            .collect();
        HierarchyKey {
            state: s.hierarchy.clone(),
            pending: s.hierarchy.pending(),
            error: s.hierarchy.error.clone(),
            in_rooms,
            back,
            forward,
        }
    }

    fn joined(&self, room: &SpaceChild) -> bool {
        self.state.is_joined(room) || self.in_rooms.contains(&room.id)
    }
}

pub(super) fn hierarchy(ui: &Ui, t: &Theme, key: &HierarchyKey) -> AnyView {
    let h = &key.state;
    let name = h.trail.last().map(|c| c.name.clone()).unwrap_or_default();
    let mut head_bar = Row::new()
        .height(size::ACTION)
        .gap(space::s())
        .align(Align::Center)
        .child(super::settings::nav_buttons(ui, t, key.back, key.forward));
    // The space browsed into is last; the one before it is where Back goes.
    if let [.., parent, _] = h.trail.as_slice() {
        let parent = parent.name.clone();
        let back = ui.clone();
        head_bar = head_bar.child(super::common::icon_button(
            t,
            ui.f("hierarchy.back_named", &[("space", &parent)]),
            MdIcon::outlined("arrow_back", outlined::ICON_ARROW_BACK),
            move || back.dispatch(Command::HierarchyBack),
        ));
    }
    let head = Column::new()
        .gap(space::m())
        .align(Align::Stretch)
        .child(
            head_bar.child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(
                        Text::new(ui.f("hierarchy.title", &[("space", &name)]))
                            .size(text::title())
                            .bold()
                            .ellipsis(),
                    ),
            ),
        )
        .child(Divider::new());
    // A failed first page has only its error: no count of rooms it never read. Loading, a
    // failed first page and an empty space are states of the whole list and stand in its
    // middle (`state_block`); the count is a caption over the rows.
    let empty = h.loaded && h.rooms.is_empty() && h.next.is_none() && key.error.is_none();
    // While the server has more pages the count is only what was read so far: "4 rooms and
    // spaces" over a Show more claimed a total it did not know, so it says what is shown.
    let status = (h.loaded && !h.failed() && !empty).then(|| {
        let words = if h.next.is_some() {
            "hierarchy.count_so_far"
        } else {
            "hierarchy.count"
        };
        ui.n(words, h.rooms.len() as u64, &[])
    });
    let mut rows = Column::new().gap(space::none()).align(Align::Stretch);
    for room in &h.rooms {
        rows = rows.child(row(ui, t, key, room));
    }
    if h.next.is_some() && h.loaded {
        let more = ui.clone();
        let label = ui.t(if key.pending {
            "hierarchy.more_loading"
        } else {
            "hierarchy.more"
        });
        let pending = key.pending;
        rows = rows.child(
            // The next page is the list's last row: an outlined button in its middle, with
            // the air of a row around it, so it reads as part of the list and not as a
            // stray link under it.
            Pad::insets(EdgeInsets {
                top: space::m(),
                bottom: space::m(),
                ..EdgeInsets::default()
            })
            .child(
                Row::new().justify(Justify::Center).child(
                    crate::views::common::button(ui.t("hierarchy.more"))
                        .display(label)
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || more.dispatch(Command::HierarchyMore))
                        .reactive_attr(Attribute::Disabled, move || pending),
                ),
            ),
        );
    }
    let mut page = Column::new()
        .fill()
        .gap(space::s())
        .align(Align::Stretch)
        // The head's rule ends where the rows and their Join buttons do, before the strip
        // the list keeps for its scrollbar, as on Explore.
        .child(
            Pad::insets(EdgeInsets {
                right: size::GUTTER,
                ..EdgeInsets::default()
            })
            .child(head),
        )
        .child(Column::new().height(space::none()));
    if let Some(status) = status {
        page = page.child(muted(t, status));
    }
    if !h.loaded {
        // The loading line stands where the count will, over grey rows in the shape of the
        // list, so the page has its layout before the rooms come and nothing jumps.
        page = page.child(super::common::loading_line(t, ui.t("hierarchy.loading")));
        rows = Column::new().gap(space::none()).align(Align::Stretch);
        for index in 0..crate::theme::SKELETON_ROWS {
            rows = rows.child(skeleton_row(t, index));
        }
    } else if h.failed() {
        // What failed, what to do and Retry as a button under it: a red line with a small
        // link at its end was the whole page. A connection that failed says to check it, and
        // the system's words stay under that in small print for whoever needs them.
        let retry = ui.clone();
        let (about, detail) = match key.error.as_ref() {
            Some(error) if error.id() == "err.connect" => {
                (Some(ui.t("hierarchy.failed_connect")), Some(ui.why(error)))
            }
            Some(error) => (Some(ui.why(error)), None),
            None => (None, None),
        };
        page = page.child(state_block(
            t,
            MdIcon::outlined("cloud_off", outlined::ICON_CLOUD_OFF),
            ui.t("hierarchy.failed"),
            (about, detail),
            // The one way on, so filled, as the first action of every other state is.
            vec![boxed(
                crate::views::common::button(ui.t("hierarchy.retry"))
                    .on_click(move || retry.dispatch(Command::HierarchyRetry)),
            )],
        ));
    } else if let Some(error) = &key.error {
        // A later page failed: the rows read so far stay, the error stands over them.
        page = page.child(error_line(t, &ui.why(error)));
    } else if empty {
        // An empty space the user may change offers the two ways to fill it.
        let mut buttons = Vec::new();
        let editor = h.space().filter(|s| ui.can_edit_space(s)).cloned();
        if let Some(space) = &editor {
            let (add_ui, new_ui, space) = (ui.clone(), ui.clone(), space.clone());
            buttons.push(boxed(
                crate::views::common::button(ui.t("create.room.title"))
                    .on_click(move || new_ui.open_new_room()),
            ));
            buttons.push(boxed(
                crate::views::common::button(ui.t("space_children.add_title"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || add_ui.open_add_to_space(&space)),
            ));
        }
        page = page.child(state_block(
            t,
            MdIcon::outlined("meeting_room", outlined::ICON_MEETING_ROOM),
            ui.t("hierarchy.none"),
            (
                Some(ui.t(if editor.is_some() {
                    "hierarchy.none_editor"
                } else {
                    "hierarchy.none_about"
                })),
                None,
            ),
            buttons,
        ));
    }
    page = page.child(
        Flex::new()
            .grow(GROW)
            .shrink(SHRINK)
            .basis(space::none())
            .min_height(space::none())
            .child(
                Scroll::new()
                    .label(ui.t("hierarchy.list"))
                    // A changed key rebuilds the pane; this key carries the
                    // offset across joins and new pages.
                    .restoration_key(format!(
                        "hierarchy:{}",
                        h.space().map_or("", |s| s.as_str())
                    ))
                    .scrollbar(true)
                    .stable_gutter(true)
                    .fit_width()
                    .child(rows),
            ),
    );
    // The column sits in the middle of a wide pane, as Explore does.
    boxed(
        Row::new().fill().justify(Justify::Center).child(
            Flex::new()
                .grow(GROW)
                .basis(space::none())
                .max_width(crate::theme::explore_page())
                .child(page),
        ),
    )
}

/// `view` in the middle of the pane's width, with air over it: a state of the whole list
/// stands where the list would, not at the top left as a caption.
fn state_air(view: impl schnellui::widgets::View) -> AnyView {
    boxed(
        Pad::insets(EdgeInsets {
            top: space::xl(),
            right: size::GUTTER,
            ..EdgeInsets::default()
        })
        .child(Row::new().justify(Justify::Center).child(view)),
    )
}

/// A state of the whole list: a large mark, a bold line that says what is the case, a muted
/// line that says why or what to do, the system's own words in small print, and the buttons
/// that act on it, centered under each other.
fn state_block(
    t: &Theme,
    mark: MdIcon,
    head: String,
    (about, detail): (Option<String>, Option<String>),
    buttons: Vec<AnyView>,
) -> AnyView {
    let muted = t.text_muted;
    let mut column = Column::new()
        .width(crate::theme::form_body())
        .gap(space::s())
        .align(Align::Center)
        .child(mark.size(crate::theme::state_mark()).color(muted))
        // The head a step over the body text, so it reads as the state's title and not as a
        // bold line of it.
        .child(
            Text::new(head)
                .size(text::lead())
                .bold()
                .wrap(WrapMode::Word)
                .align(schnellui::widgets::TextAlign::Center),
        );
    if let Some(about) = about {
        column = column.child(
            Text::new(about)
                .size(text::body())
                .wrap(WrapMode::Word)
                .align(schnellui::widgets::TextAlign::Center)
                .reactive_attr(Attribute::Color, move || muted),
        );
    }
    if let Some(detail) = detail {
        column = column.child(
            Text::new(detail)
                .size(text::caption())
                .wrap(WrapMode::Word)
                .align(schnellui::widgets::TextAlign::Center)
                .reactive_attr(Attribute::Color, move || muted),
        );
    }
    if !buttons.is_empty() {
        let mut row = Row::new().gap(space::s()).justify(Justify::Center);
        for button in buttons {
            row = row.child(button);
        }
        // Air between the words and what to do about them.
        column = column.child(Column::new().height(space::xs())).child(row);
    }
    state_air(column)
}

/// A small filled label beside a row's name: a thin tint of `hue` with the words stepped
/// toward the text color until they read on it, as a member's badge has. The accent on the
/// selection's fill was 3.8:1.
fn pill(t: &Theme, hue: schnellui::scene::Color, words: String) -> AnyView {
    let (fill, ink) = crate::theme::mark_tint(t, hue, t.page);
    boxed(
        Panel::new()
            .no_outline()
            .radius(size::ROUND)
            .surface(fill)
            .child(
                Pad::insets(EdgeInsets {
                    left: space::s(),
                    right: space::s(),
                    ..EdgeInsets::default()
                })
                .child(
                    Text::new(words)
                        .size(text::caption())
                        .bold()
                        .reactive_attr(Attribute::Color, move || ink),
                ),
            ),
    )
}

fn row(ui: &Ui, t: &Theme, key: &HierarchyKey, room: &SpaceChild) -> AnyView {
    let h = &key.state;
    let name = room.title();
    let shown =
        if room.name.as_deref().is_some_and(|n| !n.trim().is_empty()) || room.alias.is_some() {
            name.clone()
        } else {
            ui.t("explore.unnamed")
        };
    let color = t.text_muted;
    let mut title = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .child(Text::new(shown.clone()).size(text::body()).bold());
    // Space is a kind, in the accent as Explore marks it; Suggested is the space's advice,
    // in the quiet grey, so the two pills on one row are not one state twice.
    if room.suggested {
        title = title.child(pill(t, t.text_muted, ui.t("hierarchy.suggested")));
    }
    if room.is_space {
        title = title.child(pill(t, t.accent, ui.t("explore.space")));
    }
    // A joined room says so as Explore's rows do: Open beside Join looked alike, and nothing
    // else told the two apart.
    if key.joined(room) {
        title = title.child(pill(t, t.positive, ui.t("explore.joined")));
    }
    let kind = ui.t(if room.is_space {
        "explore.space"
    } else {
        "explore.room"
    });
    let members = ui.n("explore.members", room.members, &[]);
    let mut details = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        .child(title)
        // The pill already says Space, so the line shows the count only, as Explore's rows
        // do. A screen reader gets the kind with it, as the pill is not read.
        .child(super::common::with_label(
            Text::new(members.clone())
                .size(text::caption())
                .reactive_attr(Attribute::Color, move || color),
            ui.f("explore.kind", &[("kind", &kind), ("members", &members)]),
        ));
    if let Some(topic) = room.topic.clone().filter(|s| !s.trim().is_empty()) {
        details = details.child(
            Text::new(topic)
                .size(text::body())
                .wrap(WrapMode::Word)
                .reactive_attr(Attribute::Color, move || color),
        );
    }
    if let Some(error) = h.join_errors.get(&room.id) {
        details = details.child(error_line(t, &ui.why(error)));
    }
    let mut actions = Row::new().gap(space::s()).align(Align::Center);
    if room.is_space {
        let (go, id, n) = (ui.clone(), room.id.clone(), name.clone());
        actions = actions.child(
            crate::views::common::button(ui.f("hierarchy.browse_named", &[("room", &name)]))
                .display(ui.t("hierarchy.browse_into"))
                .width(crate::theme::button_min())
                .appearance(ButtonAppearance::Outline)
                .on_click(move || {
                    go.dispatch(Command::BrowseSpace {
                        space: id.clone(),
                        name: n.clone(),
                    });
                }),
        );
    }
    if h.joining.contains(&room.id) {
        // A spinner and the word in the muted text color, where the button was: a disabled
        // button's pale label was hard to read. The button under them paints nothing and
        // keeps the row's name for a screen reader.
        let width = crate::theme::joining_mark();
        actions = actions.child(
            Stack::new()
                .size(width, size::field())
                .child(
                    // Against the right edge, where the buttons of the other rows end, so the
                    // column of actions keeps one edge.
                    Row::new()
                        .gap(space::s())
                        .align(Align::Center)
                        .justify(Justify::End)
                        .child(schnellui::widgets::LoadingSpinner::new().size(size::glyph_small()))
                        .child(
                            Text::new(ui.t("hierarchy.joining"))
                                .size(text::control())
                                .reactive_attr(Attribute::Color, move || color),
                        ),
                )
                .child(
                    crate::views::common::button(
                        ui.f("hierarchy.joining_named", &[("room", &name)]),
                    )
                    .icon_only()
                    .width(width)
                    .appearance(ButtonAppearance::Ghost)
                    .reactive_attr(Attribute::Disabled, || true),
                ),
        );
    } else if !key.joined(room) {
        let (go, id, via) = (ui.clone(), room.id.clone(), room.via.clone());
        actions = actions.child(
            crate::views::common::button(ui.f("home.join_named", &[("room", &name)]))
                .display(ui.t("home.join"))
                .width(crate::theme::button_min())
                .appearance(ButtonAppearance::Outline)
                .on_click(move || {
                    go.dispatch(Command::JoinSpaceChild {
                        room: id.clone(),
                        via: via.clone(),
                    });
                }),
        );
    } else if !room.is_space {
        let (go, id) = (ui.clone(), room.id.clone());
        actions = actions.child(
            crate::views::common::button(ui.f("hierarchy.open_named", &[("room", &name)]))
                .display(ui.t("hierarchy.open"))
                .width(crate::theme::button_min())
                // Outlined, as Open is in Explore and as Join is beside it.
                .appearance(schnellui::widgets::ButtonAppearance::Outline)
                .on_click(move || go.dispatch(Command::SelectRoom(id.clone()))),
        );
    }
    // A space has the rail's shape, a rounded square, so a sub-space is told from a room
    // before its label is read.
    let face = if room.is_space {
        space_face(t, room.id.as_str(), &shown)
    } else {
        super::common::avatar(t, room.id.as_str(), &shown, size::message_avatar())
    };
    boxed(
        Column::new()
            .gap(space::m())
            .align(Align::Stretch)
            .child(Column::new().height(space::none()))
            .child(
                // In by a list row's padding, so the marks stand where the overview's do.
                Pad::insets(EdgeInsets {
                    left: space::s(),
                    right: space::s(),
                    ..EdgeInsets::default()
                })
                .child(
                    Row::new()
                        .gap(space::m())
                        .align(Align::Start)
                        .child(face)
                        .child(
                            Flex::new()
                                .grow(GROW)
                                .shrink(SHRINK)
                                .basis(space::none())
                                .min_width(space::none())
                                .child(
                                    // Where the pane is narrow the buttons go under the
                                    // words: beside them they squeezed the topic into a
                                    // thin column.
                                    Row::new()
                                        .wrap()
                                        .gap(space::m())
                                        .align(Align::Center)
                                        .child(
                                            Flex::new()
                                                .grow(GROW)
                                                .shrink(SHRINK)
                                                .basis(crate::theme::browse_words())
                                                .min_width(space::none())
                                                .child(details),
                                        )
                                        .child(actions),
                                ),
                        ),
                ),
            )
            .child(Divider::new()),
    )
}

/// A grey row in the shape of a room's row while the first page is on its way: a disc where the
/// picture goes, bars where the name, the member count and the topic go, and an outline where
/// the row's button goes, so the page does not change its shape when the rooms come. It is
/// only drawn. Each row's bars have their own lengths, so the rows read as a list and not as
/// one block.
fn skeleton_row(t: &Theme, index: usize) -> AnyView {
    let fill = crate::theme::skeleton(t);
    let bar = |width: f32| {
        Panel::new()
            .width(width)
            .height(crate::theme::skeleton_bar())
            .radius(size::ROUND)
            .no_outline()
            .surface(fill)
    };
    let (name, topic) = crate::theme::skeleton_widths(index);
    let edge = size::message_avatar();
    boxed(
        Column::new()
            .gap(space::m())
            .align(Align::Stretch)
            .child(Column::new().height(space::none()))
            .child(
                Pad::insets(EdgeInsets {
                    left: space::s(),
                    right: space::s(),
                    ..EdgeInsets::default()
                })
                .child(
                    // Centered down the row, as the loaded rows have their picture and button.
                    Row::new()
                        .gap(space::m())
                        .align(Align::Center)
                        .child(
                            Panel::new()
                                .width(edge)
                                .height(edge)
                                .radius(size::ROUND)
                                .no_outline()
                                .surface(fill),
                        )
                        .child(
                            Flex::new().grow(GROW).basis(space::none()).child(
                                Column::new()
                                    .gap(space::s())
                                    .align(Align::Start)
                                    .child(bar(name))
                                    .child(bar(crate::theme::skeleton_count_bar()))
                                    .child(bar(topic)),
                            ),
                        )
                        // The outline of the Join button each loaded row has at its end.
                        .child(
                            Panel::new()
                                .width(crate::theme::button_min())
                                .height(size::field())
                                .radius(size::ROW_RADIUS)
                                .outline(fill)
                                .surface(t.page),
                        ),
                ),
            )
            // The rule the loaded rows have under them, so the list keeps its look when the
            // rooms come.
            .child(Divider::new()),
    )
}

/// The initials of a sub-space on its color, in the rail's rounded square.
fn space_face(t: &Theme, seed: &str, name: &str) -> AnyView {
    let edge = size::message_avatar();
    let ink = crate::theme::avatar_ink(t, seed);
    boxed(
        Stack::new()
            .size(edge, edge)
            .child(
                Panel::new()
                    .width(edge)
                    .height(edge)
                    .no_outline()
                    .radius((edge * crate::server::SPACE_CORNER).round())
                    .surface(crate::theme::avatar_tint(t, seed)),
            )
            .child(
                Column::new()
                    .size(edge, edge)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .child(
                        Text::new(gacast_core::space_initials(name))
                            .size(text::body())
                            .bold()
                            .reactive_attr(Attribute::Color, move || ink),
                    ),
            ),
    )
}
