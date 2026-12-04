//! The room list column for DMs, the selected space, or the homeserver's rooms in no space.

use gacast_core::{Command, InviteAnswer, Membership, RoomSummary};
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, ContextMenuItem, Divider, Flex, Justify,
    ListRow, Pad, Panel, Row, Stack, Text, TextInput, Theme, ThemeProvider, View as _, VirtualList,
    WrapMode,
};

use super::common::{boxed, row_gap, themed};
use crate::format::badge;
use crate::theme::{GROW, size, space, text};
use crate::ui::{AnyViewRef, ListKey, Ui};
use schnellui_icons_md::{MdIcon, outlined};

/// Names of the invite buttons.
pub mod invite_names {
    pub const ACCEPT: &str = "Accept";
    pub const DECLINE: &str = "Decline";
}

/// The button at the start of a room's header that brings back the room list where it is off
/// screen. Back goes to the place before this one, which need not be the list, so the way to
/// the rooms has a button of its own with its own name. It goes to the list the room was
/// opened from, also where a call fills the window and the column shows no list at all.
pub(crate) fn show_list_button(ui: &Ui, t: &Theme) -> AnyView {
    let (label, go): (&str, Command) = match ui.with_state(crate::ui::list_context) {
        crate::ui::ListCtx::Dms => ("rooms.show_dms", Command::SelectDms),
        crate::ui::ListCtx::Space(id) => ("rooms.show_list", Command::SelectSpace(id)),
        _ => ("rooms.show_list", Command::SelectHomeserver),
    };
    // The header is built again when this changes (`HeaderKey::list_news`).
    let news = ui.with_state(|s| match &s.selection {
        gacast_core::Selection::Room(open) => crate::ui::list_news(s, open),
        _ => 0,
    });
    let ui = ui.clone();
    let button = super::common::header_icon_button(
        t,
        ui.t(label),
        MdIcon::outlined("menu", outlined::ICON_MENU),
        move || ui.dispatch(go.clone()),
    );
    if news == 0 {
        return button;
    }
    // With the list folded away, a count at the button's top right corner says how many other
    // rooms have something new, as a room row's pill does. It sets the button apart from Back
    // beside it, which has no count. Ringed in the header's ground, so it stands off the glyph.
    // The count keeps the status role, so a screen reader hears it.
    let (fill, ink) = crate::theme::strong_fill(t.accent);
    let pill = Panel::new()
        .padding(size::BADGE_RING)
        .no_outline()
        .radius(size::icon_radius())
        .surface(t.page)
        .child(
            Panel::new()
                .padding(space::none())
                .no_outline()
                .radius(size::icon_radius())
                .surface(fill)
                .child(
                    Column::new()
                        .min_width(size::rail_badge())
                        .min_height(size::rail_badge())
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .child(
                            Text::new(badge(news))
                                .size(text::caption())
                                .bold()
                                .role(schnellui::a11y::Role::Status)
                                .reactive_attr(Attribute::Color, move || ink),
                        ),
                ),
        );
    boxed(
        Stack::new()
            .size(size::ACTION, size::ACTION)
            .child(button)
            .child(
                Row::new()
                    .size(size::ACTION, size::ACTION)
                    .justify(Justify::End)
                    .align(Align::Start)
                    .child(pill),
            ),
    )
}

/// Words of the list column itself.
pub mod list_names {
    /// The room row's menu entry for a room that is not marked.
    pub const MARK_UNREAD: &str = "Mark as unread";
    /// The room row's menu entry for a marked room.
    pub const MARK_READ: &str = "Mark as read";
    /// The value of a marked room's row with no message line.
    pub const MARKED_UNREAD: &str = "Marked as unread";
    /// The room row's menu entry that makes a room a favourite, checked while it is one.
    pub const FAVOURITE: &str = "Favourite";
    /// The room row's menu entry that moves a room to the bottom, checked while it is there.
    pub const LOW_PRIORITY: &str = "Low priority";
    /// The room row's menu entries of its notification mode.
    pub const NOTIFY_DEFAULT: &str = "Default notifications";
    pub const NOTIFY_ALL: &str = "All messages";
    pub const NOTIFY_MENTIONS: &str = "Mentions and keywords";
    pub const MUTE: &str = "Mute";
    /// The word a muted room's row starts its value with, and its mark beside the time.
    pub const MUTED: &str = "Muted";
    /// The homeserver's list with no room in it.
    pub const NONE_OUTSIDE_SPACES: &str = "No rooms outside a space yet";
    /// The field above the rows that narrows them by name.
    pub const FILTER: &str = "Filter rooms";
    /// The button that empties the filter field.
    pub const CLEAR_FILTER: &str = "Clear filter";
    /// A filter that leaves no row.
    pub const NO_MATCH: &str = "No rooms match";
    /// The buttons beside the captions of the voice rooms and the rooms for chat that fold
    /// the group away and open it again.
    pub const COLLAPSE_VOICE: &str = "Collapse voice rooms";
    pub const EXPAND_VOICE: &str = "Expand voice rooms";
    pub const COLLAPSE_CHATS: &str = "Collapse chat rooms";
    pub const EXPAND_CHATS: &str = "Expand chat rooms";
}

pub(super) fn room_list(ui: &Ui, t: &Theme, key: &ListKey) -> AnyView {
    let title = match key {
        ListKey::Hidden { in_call: false } => return boxed(Column::new()),
        ListKey::Hidden { in_call: true } => return call_only(ui, t),
        ListKey::SettingsTabs => return settings_tabs(ui, t),
        ListKey::Dms => ui.t("rail.direct_messages"),
        // The main space is the homeserver's name.
        ListKey::Homeserver {
            main: Some(main), ..
        } if !main.name.trim().is_empty() => main.name.clone(),
        ListKey::Homeserver { host, .. } => host.clone(),
        ListKey::Space { name, .. } if name.trim().is_empty() => ui.t("rooms.unnamed_space"),
        ListKey::Space { name, .. } => name.clone(),
    };
    let shown = ui.inner.sig.rooms_shown;
    let filtered = ui.inner.sig.rooms_filtered;
    let no_match = ui.t("rooms.no_match");
    let is_dms = matches!(key, ListKey::Dms);
    let is_homeserver = matches!(key, ListKey::Homeserver { .. });
    let row_ui = ui.clone();
    let (no_dms, no_rooms, none_in_space) = (
        ui.t("rooms.no_dms"),
        ui.t("rooms.none_outside"),
        ui.t("rooms.none_in_space"),
    );
    let (no_match_help, none_help) = (ui.t("rooms.no_match_help"), ui.t("rooms.none_help"));
    // The column has no padding at its right: the list's scroll area runs into it, so the
    // list's scrollbar stands in that strip beside the rows and not over their ends, where it
    // covered the times, the counts and the call controls. The rest keeps the row's width,
    // as if the padding were there.
    let fit = |view: AnyView| {
        Column::new()
            .width(crate::theme::room_row())
            .align(Align::Start)
            .child(view)
    };
    with_edge(
        t,
        Panel::new()
            .width(size::room_list())
            .insets(EdgeInsets {
                right: space::none(),
                ..EdgeInsets::all(space::s())
            })
            .no_outline()
            .surface(crate::theme::list_surface(t))
            .child(
                Column::new()
                    .fill()
                    .gap(space::s())
                    .align(Align::Start)
                    // The title and the create button share one bar, as tall as the room
                    // pane's, so the rules under both bars are one line across the window.
                    .child(
                        Row::new()
                            .width(crate::theme::room_row())
                            .height(size::list_header())
                            .gap(space::s())
                            .align(Align::Center)
                            .child(back_button(ui, t, key))
                            .child(
                                Flex::new()
                                    .grow(GROW)
                                    .shrink(crate::theme::SHRINK)
                                    .basis(space::none())
                                    .min_width(space::none())
                                    .child(Text::new(title).size(text::lead()).bold()),
                            )
                            .child(browse_button(ui, t, key))
                            // In by the reach of its focus ring, so the ring ends where
                            // the rule under the bar does.
                            .child(
                                Pad::insets(EdgeInsets {
                                    right: crate::theme::focus_reach(),
                                    ..EdgeInsets::default()
                                })
                                .child(create_button(ui, t, key)),
                            ),
                    )
                    // The rule stays under the bar, on the line of the room header's rule.
                    // A request card comes under the filter, over the list it belongs to, so
                    // the filter does not move when a request arrives.
                    .child(fit(boxed(Divider::new())))
                    .child(filter_bar(ui, t))
                    .child(fit(dm_banner(ui, t, is_dms)))
                    .child(fit(space_rows(ui, t, key)))
                    .child(
                        // The list takes the height that is left and no more. Without the
                        // zero basis a call bar under it made the column too tall, and the
                        // title bar gave up some of its height.
                        Flex::new()
                            .grow(GROW)
                            .shrink(crate::theme::SHRINK)
                            .basis(space::none())
                            .min_height(space::none())
                            .child(
                                // The empty-state line sits over the list so that
                                // it leaves no gap when it has no words.
                                Stack::new()
                                    .fill()
                                    .child(
                                        VirtualList::new(ui.inner.rooms.controller(), move |id| {
                                            room_row(&row_ui, id)
                                        })
                                        .label(ui.t("rooms.list"))
                                        .scrollbar(true)
                                        // The bar's strip is always there, so the rows do not
                                        // change width when the list starts to scroll.
                                        .stable_gutter(true)
                                        // One Tab stop: Tab enters at the open room, the
                                        // arrow keys move between the rows.
                                        .roving(true),
                                    )
                                    .child(empty_state(
                                        t,
                                        move || shown.get() == 0,
                                        move || {
                                            if shown.get() > 0 {
                                                String::new()
                                            } else if filtered.get() {
                                                no_match.clone()
                                            } else if is_dms {
                                                no_dms.clone()
                                            } else if is_homeserver {
                                                no_rooms.clone()
                                            } else {
                                                none_in_space.clone()
                                            }
                                        },
                                        move || {
                                            if shown.get() > 0 {
                                                String::new()
                                            } else if filtered.get() {
                                                no_match_help.clone()
                                            } else if is_dms {
                                                // The pane beside the list has Start a
                                                // direct message as its button: a line here
                                                // pointing at the + said it a second time.
                                                String::new()
                                            } else {
                                                none_help.clone()
                                            }
                                        },
                                        clear_filter(ui, move || {
                                            shown.get() == 0 && filtered.get()
                                        }),
                                    )),
                            ),
                    )
                    .child(fit(call_bar(ui))),
            ),
    )
}

/// What the list says while it has no row: a line that says so and a line of help under it,
/// centered in the column with air above them. It lies over the list. While `empty` is false
/// it has no height, shows nothing and takes no press.
fn empty_state(
    t: &Theme,
    empty: impl Fn() -> bool + Copy + 'static,
    line: impl FnMut() -> String + 'static,
    help: impl FnMut() -> String + 'static,
    action: AnyView,
) -> AnyView {
    use schnellui::widgets::TextAlign;
    let muted = t.text_muted;
    // A wrapped line is as wide as the column with no words in it too, and would take the
    // press meant for the row under it. With rows in the list it has no height.
    let height = move || {
        if empty() {
            size::dialog()
        } else {
            space::none()
        }
    };
    boxed(
        Pad::insets(schnellui::layout::EdgeInsets {
            top: space::l(),
            ..schnellui::layout::EdgeInsets::default()
        })
        .child(
            Column::new()
                .width(crate::theme::room_row())
                .gap(space::xs())
                .align(Align::Stretch)
                .child(
                    Text::dynamic(line)
                        .size(text::body())
                        .wrap(WrapMode::Word)
                        .align(TextAlign::Center)
                        .role(schnellui::a11y::Role::Status)
                        .reactive_attr(Attribute::MaxHeight, height),
                )
                .child(
                    Text::dynamic(help)
                        .size(text::caption())
                        .wrap(WrapMode::Word)
                        .align(TextAlign::Center)
                        .reactive_attr(Attribute::Color, move || muted)
                        .reactive_attr(Attribute::MaxHeight, height),
                )
                .child(
                    Row::new()
                        .justify(Justify::Center)
                        .align(Align::Center)
                        .child(action),
                ),
        ),
    )
}

/// The empty list's way back to every row: a text button that empties the filter. It is there
/// while `shows`; else it has no size, paints nothing and takes no key or press.
pub(super) fn clear_filter(ui: &Ui, shows: impl Fn() -> bool + Copy + 'static) -> AnyView {
    let clear_ui = ui.clone();
    shown_while(
        crate::views::common::link_action(
            crate::views::common::button(ui.t("rooms.show_all")).on_click(move || {
                clear_ui.clear_room_filter();
            }),
        ),
        shows,
    )
}

/// The link `button` while `shows`, and else nothing that can be seen, pressed or reached
/// with Tab.
pub(super) fn shown_while(
    button: schnellui::widgets::Button,
    shows: impl Fn() -> bool + Clone + 'static,
) -> AnyView {
    let (off, tall, wide) = (shows.clone(), shows.clone(), shows);
    // A cap and not a size, so a shown button keeps the width of its words. The toolkit
    // still draws the words of a button capped to nothing, so they have no size until then,
    // and even then a speck of them stood at the window's corner on a dark page. Hidden, the
    // button is disabled, and a disabled bare label is the muted ink faded toward the
    // surface: with both clear it is no ink at all. A new font size writes the words in the
    // text color, which here is the link's accent, so a shown button reads as a link.
    boxed(themed(move |t| {
        boxed(ThemeProvider::new(
            Theme {
                text_muted: crate::theme::CLEAR,
                surface: crate::theme::CLEAR,
                text: t.accent,
                ..*t
            },
            button
                .reactive_attr(Attribute::MaxHeight, move || {
                    if tall() { size::field() } else { space::none() }
                })
                .reactive_attr(Attribute::MaxWidth, move || {
                    if wide() {
                        size::dialog()
                    } else {
                        space::none()
                    }
                })
                // Last, so it colors the words the font size wrote anew in the text color.
                .reactive_attr(Attribute::Disabled, move || !off()),
        ))
    }))
}

/// The filter above the rows: a field as wide as the rows and, while it holds text, the button
/// that empties it at the field's right end. Field and button are regions of their own, so
/// typing never builds the field again under the caret.
fn filter_bar(ui: &Ui, t: &Theme) -> AnyView {
    let regions = &ui.inner.regions;
    let field = regions.filter_field.begin(ui.room_filter_key());
    let filled = !ui.room_filter().is_empty();
    let clear = regions.filter_clear.begin(filled);
    // With no row and no filter there is nothing to filter: the field is not built and its
    // place has no height, so the list's empty state stands under the title bar.
    let (shown, filtered) = (ui.inner.sig.rooms_shown, ui.inner.sig.rooms_filtered);
    boxed(
        Stack::new()
            .size(crate::theme::room_row(), size::field())
            .child(AnyViewRef::new(field, filter_field(ui)))
            .child(
                // A container is transparent to the pointer, so a click beside the button
                // lands in the field.
                Row::new()
                    .size(crate::theme::room_row(), size::field())
                    .justify(Justify::End)
                    .align(Align::Center)
                    .child(AnyViewRef::new(clear, filter_clear(ui, t, filled)))
                    .child(Column::new().size(size::BADGE_RING, size::BADGE_RING)),
            )
            .reactive_attr(Attribute::MaxHeight, move || {
                if shown.get() == 0 && !filtered.get() {
                    space::none()
                } else {
                    size::field()
                }
            }),
    )
}

/// The filter field. Every key narrows the rows at once.
pub(super) fn filter_field(ui: &Ui) -> AnyView {
    if ui.room_filter_hidden() {
        return boxed(Row::new());
    }
    let (input_ui, submit_ui) = (ui.clone(), ui.clone());
    // In a row of its own: the region's reference and the kept one on one node left only
    // one of them, and the keyboard had no field to go back to after a clear.
    boxed(
        Row::new().child(AnyViewRef::new(
            ui.kept_ref(crate::ui::ROOM_FILTER_FOCUS),
            TextInput::new(ui.room_filter())
                // Direct messages are chats with people, so the field says so there.
                .hint(ui.t(if matches!(ui.list_key(), crate::ui::ListKey::Dms) {
                    "rooms.filter_chats"
                } else {
                    "rooms.filter"
                }))
                .text_size(text::body())
                .height(size::field())
                .width(crate::theme::room_filter())
                .on_input(move |typed| input_ui.set_room_filter(typed))
                .on_submit(move || submit_ui.open_first_filtered()),
        )),
    )
}

/// The button that empties the filter, or its empty place while there is nothing to empty.
pub(super) fn filter_clear(ui: &Ui, t: &Theme, filled: bool) -> AnyView {
    if !filled {
        return boxed(Column::new().size(size::ACTION, size::ACTION));
    }
    let ui = ui.clone();
    crate::views::common::icon_button(
        t,
        ui.t("rooms.filter_clear"),
        MdIcon::outlined("close", outlined::ICON_CLOSE),
        move || {
            ui.clear_room_filter();
        },
    )
}

/// The call bar at the bottom of the column, as its own region so a change of the call does not
/// rebuild the list.
fn call_bar(ui: &Ui) -> AnyView {
    let key = ui.call_bar_key();
    let reference = ui.inner.regions.call_bar.begin(key.clone());
    boxed(crate::ui::AnyViewRef::new(
        reference,
        super::calls::call_bar(ui, &key),
    ))
}

/// A column with nothing but the call bar, for the screens that have no list (Explore, Profile)
/// while the user is in a call.
fn call_only(ui: &Ui, t: &Theme) -> AnyView {
    with_edge(
        t,
        Panel::new()
            .width(size::room_list())
            .padding(space::s())
            .no_outline()
            .surface(crate::theme::list_surface(t))
            .child(
                Column::new()
                    .fill()
                    .align(Align::Start)
                    .child(Flex::new().grow(GROW).child(Column::new()))
                    .child(call_bar(ui)),
            ),
    )
}

/// Settings in a window wide enough for the list column and a room's whole column beside it, or
/// during a call: the settings tab list at the top of the column, where a server's rooms stand,
/// and the call bar at its foot during a call, so Settings has one sidebar and not the tab list
/// beside the call's column.
fn settings_tabs(ui: &Ui, t: &Theme) -> AnyView {
    let tab = ui.settings_tab();
    let tabs_ref = ui.inner.regions.settings_tabs.begin(tab);
    with_edge(
        t,
        Panel::new()
            .width(size::room_list())
            .padding(space::s())
            .no_outline()
            .surface(crate::theme::list_surface(t))
            .child(
                Column::new()
                    .fill()
                    .align(Align::Start)
                    // The tabs stand at the pane's inset, as they do in the pane of a
                    // narrower window, so they do not move as the window crosses
                    // `theme::page_beside_list`.
                    .child(
                        Pad::insets(EdgeInsets {
                            left: crate::theme::tabs_in_list_inset(),
                            top: crate::theme::tabs_in_list_inset(),
                            right: crate::theme::tabs_in_list_inset(),
                            bottom: space::none(),
                        })
                        .child(AnyViewRef::new(
                            tabs_ref,
                            super::settings::tabs(ui, tab, None),
                        )),
                    )
                    .child(Flex::new().grow(GROW).child(Column::new()))
                    .child(call_bar(ui)),
            ),
    )
}

/// The banners at the top of the list: a verification request on every list, the trust
/// banner on the DM list. Its own region, so a change of either does not rebuild the list.
fn dm_banner(ui: &Ui, t: &Theme, _is_dms: bool) -> AnyView {
    let reference = ui.inner.regions.list_banner.begin(ui.list_banner_key());
    boxed(crate::ui::AnyViewRef::new(
        reference,
        super::trust::list_banner(ui, t),
    ))
}

/// The way back to the homeserver's list, in front of the title of a space that has no entry
/// of its own in the sidebar: it was opened from that list.
fn back_button(ui: &Ui, t: &Theme, key: &ListKey) -> AnyView {
    let ListKey::Space {
        pinned: Some(false),
        ..
    } = key
    else {
        return boxed(Column::new());
    };
    let ui = ui.clone();
    crate::views::common::icon_button(
        t,
        ui.t("spaces.back"),
        MdIcon::outlined("arrow_back", outlined::ICON_ARROW_BACK),
        move || ui.dispatch(Command::SelectHomeserver),
    )
}

/// The message id of what the pin action does to a space that is `pinned`.
pub(super) fn pin_words(pinned: bool) -> &'static str {
    if pinned { "spaces.unpin" } else { "spaces.pin" }
}

/// The menu entry that pins `space` to the sidebar or takes it off.
pub(super) fn pin_item(ui: &Ui, space: &gacast_core::RoomId, pinned: bool) -> ContextMenuItem {
    let (pin_ui, id) = (ui.clone(), space.clone());
    ContextMenuItem::new(ui.t(pin_words(pinned))).on_select(move || {
        pin_ui.dispatch(Command::SetSpacePinned {
            space: id.clone(),
            pinned: !pinned,
            all: Vec::new(),
        });
    })
}

/// What a space's menu depends on besides the space itself.
#[derive(Debug, Clone, Copy)]
pub(super) struct SpaceMenu {
    /// The user may add rooms to the space.
    pub can_add: bool,
    /// The user may invite people to the space.
    pub can_invite: bool,
    /// The space can be pinned to the sidebar or taken off, and which of the two it is now.
    pub pinned: Option<bool>,
    /// The notification mode the space's rooms share.
    pub mode: gacast_core::SpaceMode,
}

/// The entries of a space's menu under its heading, the same wherever the space shows, in
/// groups split by rules: what the space holds and what the user may do with it (Invite where
/// the user may, Browse rooms, Add existing rooms where the user may, Copy link, Space
/// settings), then what
/// reaches the user from its rooms (Mark as read over their notifications, with the mode they
/// share checked), the space's place in the sidebar (the pin entry and `moves`, the rail's
/// Move up and Move down), and Leave space last behind a rule of its own. Sixteen entries in
/// one run, with Move up first and Leave set apart only by its color, were hard to scan.
pub(super) fn space_items(
    ui: &Ui,
    space: &gacast_core::RoomId,
    name: &str,
    menu: SpaceMenu,
    moves: Vec<ContextMenuItem>,
) -> Vec<ContextMenuItem> {
    use gacast_core::NotificationMode::{AllMessages, MentionsAndKeywords, Mute};
    let item = |words: &str, act: fn(&Ui, &gacast_core::RoomId)| {
        let (ui2, id) = (ui.clone(), space.clone());
        ContextMenuItem::new(ui.t(words)).on_select(move || act(&ui2, &id))
    };
    let (browse_ui, browse_id, browse_name) = (ui.clone(), space.clone(), name.to_owned());
    // What the space holds first, then what reaches the user from it, then its place in the
    // sidebar, then Leave. The first group is in the order of the buttons on the space's page
    // (Invite, Browse rooms, Add existing rooms), so the same actions are found at the same
    // place in both.
    let mut items = Vec::new();
    if menu.can_invite {
        items.push(item("invite.button", Ui::open_space_invite));
    }
    items.push(
        ContextMenuItem::new(ui.t("hierarchy.browse")).on_select(move || {
            browse_ui.dispatch(Command::BrowseSpace {
                space: browse_id.clone(),
                name: browse_name.clone(),
            });
        }),
    );
    if menu.can_add {
        items.push(item("space_children.add_title", Ui::open_add_to_space));
    }
    // What the space holds, then the space itself: its link and its settings. The toolkit's
    // menu has no submenus, so rules part the groups of this long menu.
    items.push(ContextMenuItem::separator());
    items.push(item("spaces.copy_link", Ui::copy_space_link));
    items.push(item("spaces.settings", Ui::open_space_settings));
    // A space with none of its rooms joined has nothing to read and no notifications to set.
    // Mark as read stood beside Browse rooms, as if it were about what the space holds.
    if menu.mode != gacast_core::SpaceMode::NoRooms {
        items.push(ContextMenuItem::separator());
        items.push(item("rooms.mark_read", Ui::mark_space_read));
        // A rule under it too: right over the heading, Mark as read read as one of the
        // notification choices.
        items.push(ContextMenuItem::separator());
        items.push(ContextMenuItem::heading(ui.t("spaces.notify_heading")));
        for (own, key) in [
            (None, "rooms.notify.default"),
            (Some(AllMessages), "rooms.notify.all"),
            (Some(MentionsAndKeywords), "rooms.notify.mentions"),
            (Some(Mute), "rooms.notify.mute"),
        ] {
            let (ui2, id) = (ui.clone(), space.clone());
            items.push(
                ContextMenuItem::new(ui.t(key))
                    .selected(menu.mode == gacast_core::SpaceMode::All(own))
                    .on_select(move || ui2.set_space_mode(&id, own)),
            );
        }
    }
    let mut place: Vec<ContextMenuItem> = menu
        .pinned
        .map(|pinned| pin_item(ui, space, pinned))
        .into_iter()
        .collect();
    place.extend(moves);
    if !place.is_empty() {
        items.push(ContextMenuItem::separator());
        items.extend(place);
    }
    items.push(ContextMenuItem::separator());
    let (leave_ui, id) = (ui.clone(), space.clone());
    items.push(
        ContextMenuItem::new(ui.t("spaces.leave"))
            .danger(true)
            .on_select(move || leave_ui.ask_leave_room(&id)),
    );
    items
}

/// The spaces of the homeserver, over its rooms: one row each under a caption. A click opens
/// the space's rooms in this column. The row's menu is the space's: see [`space_items`].
fn space_rows(ui: &Ui, t: &Theme, key: &ListKey) -> AnyView {
    let ListKey::Homeserver { spaces, .. } = key else {
        return boxed(Column::new());
    };
    if spaces.is_empty() {
        return boxed(Column::new());
    }
    let ground = list_theme(t);
    let muted = t.text_muted;
    let caption = |words: String| {
        Pad::all(space::s()).child(
            Text::new(words)
                .size(text::caption())
                .bold()
                .reactive_attr(Attribute::Color, move || muted),
        )
    };
    let mut rows = Column::new()
        .width(crate::theme::room_list_row())
        .align(Align::Stretch)
        .child(caption(ui.t("spaces.heading")));
    // Where any space has a count or a pin, every space row keeps the room for both.
    let marks = spaces.iter().any(|home| home.unread > 0 || home.pinned);
    for home in spaces {
        let name = if home.name.trim().is_empty() {
            ui.t("rooms.unnamed_space")
        } else {
            home.name.clone()
        };
        let (click_ui, target) = (ui.clone(), home.id.clone());
        let mut row = ListRow::new(name.clone())
            .width(crate::theme::room_list_row())
            .height(size::row())
            .title_size(text::body())
            .title_bold(home.unread > 0)
            .meta_size(text::caption())
            .padding(space::s())
            .leading_mark(
                gacast_core::space_initials(&name),
                crate::theme::avatar_tint(&ground, home.id.as_str()),
                crate::theme::avatar_ink(&ground, home.id.as_str()),
                size::row_mark(),
            )
            .leading_mark_text(text::body())
            .selected_radius(size::ROW_RADIUS)
            .on_click(move || click_ui.dispatch(Command::SelectSpace(target.clone())))
            .context_menu(
                schnellui::widgets::ContextMenu::new()
                    .text_size(crate::theme::text::control())
                    .row_height(crate::theme::menu_row()),
            )
            .context_menu_item(ContextMenuItem::heading(name.clone()));
        let about = SpaceMenu {
            can_add: home.can_add,
            can_invite: home.can_invite,
            pinned: Some(home.pinned),
            mode: home.mode,
        };
        for item in space_items(ui, &home.id, &name, about, Vec::new()) {
            row = row.context_menu_item(item);
        }
        if let Some(thumb) = &home.avatar {
            let (rgba, width, height) = crate::ui::avatars::round_face(thumb, size::row_mark());
            row = row.leading_mark_picture(width, height, rgba);
        }
        // The count and the pin stand in two fixed columns at the rows' end: the count in
        // the column of the rooms' counts below, the pin before it. As the row's own pill,
        // the count of a pinned space stood left of the pin, and a count sat in another
        // column in every row that had no pin.
        let value = match (home.unread > 0, home.pinned) {
            (true, true) => Some(ui.f(
                "overview.facts",
                &[
                    ("first", &ui.t("spaces.pinned_value")),
                    (
                        "rest",
                        &ui.f("spaces.unread_value", &[("count", &home.unread)]),
                    ),
                ],
            )),
            (true, false) => Some(ui.f("spaces.unread_value", &[("count", &home.unread)])),
            (false, true) => Some(ui.t("spaces.pinned_value")),
            (false, false) => None,
        };
        if home.pinned {
            // The pin says the space has an entry in the sidebar too. The row says it in
            // words to a screen reader and under the pointer.
            row = row.tooltip(ui.t("spaces.pinned_value"));
        }
        if let Some(value) = value {
            row = row.value(value);
        }
        if marks {
            row = row.end_room(crate::theme::space_marks());
        }
        let row = row_gap(space::xs()).child(ThemeProvider::new(
            crate::theme::menu_on_raised(crate::theme::list_rows(ground), t),
            row,
        ));
        rows = if marks {
            // A stack has no size of its own: the row's, with the gap under it.
            rows.child(
                Stack::new()
                    .size(crate::theme::room_list_row(), size::row() + space::xs())
                    .child(row)
                    .child(space_marks(t, home.unread, home.pinned)),
            )
        } else {
            rows.child(row)
        };
    }
    // The rooms under the spaces have a caption of their own, so they do not read as spaces.
    // It has no air of its own under it: the column's gap to the list is that air, so the
    // first room stands as far under it as the first space under "Spaces".
    boxed(
        rows.child(
            Pad::insets(EdgeInsets {
                bottom: space::none(),
                ..EdgeInsets::all(space::s())
            })
            .child(
                Text::new(ui.t("spaces.rooms_heading"))
                    .size(text::caption())
                    .bold()
                    .reactive_attr(Attribute::Color, move || muted),
            ),
        ),
    )
}

/// Browse rooms of the space beside its title: the rooms of its hierarchy, joined or not.
fn browse_button(ui: &Ui, t: &Theme, key: &ListKey) -> AnyView {
    let ListKey::Space { id, name, .. } = key else {
        return boxed(Column::new());
    };
    let (ui, id, name) = (ui.clone(), id.clone(), name.clone());
    // On while the browser shows, as Members and Threads are while their panel is open.
    crate::views::common::icon_button_on(
        t,
        ui.t("hierarchy.browse"),
        // The tree of the space's rooms: the compass is the rail's Explore, which searches
        // the whole server.
        MdIcon::outlined("account_tree", outlined::ICON_ACCOUNT_TREE),
        None,
        ui.inner.sig.browse_open,
        move || {
            ui.dispatch(Command::BrowseSpace {
                space: id.clone(),
                name: name.clone(),
            });
        },
    )
}

/// New message in the DM list, New room in a space or on the homeserver's list, as a plus
/// beside the title. A room made from the homeserver's list belongs to no space.
fn create_button(ui: &Ui, t: &Theme, key: &ListKey) -> AnyView {
    let ui = ui.clone();
    let plus = || MdIcon::outlined("add", outlined::ICON_ADD);
    match key {
        ListKey::Dms => {
            crate::views::common::icon_button(t, ui.t("create.dm.title"), plus(), move || {
                ui.open_new_dm();
            })
        }
        ListKey::Homeserver { .. } | ListKey::Space { can_add: false, .. } => {
            crate::views::common::icon_button(t, ui.t("create.room.title"), plus(), move || {
                ui.open_new_room();
            })
        }
        // A space the user may change also takes rooms they are already in. Both ways in
        // are entries of one plus's menu: two icons side by side, a list taking a line and a
        // plus, were told apart by their tooltips alone.
        ListKey::Space {
            id, can_add: true, ..
        } => {
            let (new_ui, add_ui, id) = (ui.clone(), ui.clone(), id.clone());
            let menu = schnellui::widgets::ContextMenu::new()
                .text_size(text::control())
                .row_height(crate::theme::menu_row())
                .item(
                    ContextMenuItem::new(ui.t("create.room.title"))
                        .on_select(move || new_ui.open_new_room()),
                )
                .item(
                    ContextMenuItem::new(ui.t("space_children.add_title"))
                        .on_select(move || add_ui.open_add_to_space(&id)),
                );
            let name = ui.t("rooms.add_menu");
            boxed(
                Stack::new()
                    .size(size::ACTION, size::ACTION)
                    .child(
                        Pad::all(size::action_inset())
                            .child(plus().size(size::glyph()).color(t.text)),
                    )
                    .child(
                        crate::views::common::button(name.clone())
                            .icon_only()
                            .tooltip(name)
                            .appearance(ButtonAppearance::Ghost)
                            .width(size::ACTION)
                            .height(size::ACTION)
                            .menu(menu),
                    ),
            )
        }
        ListKey::Hidden { .. } | ListKey::SettingsTabs => boxed(Column::new()),
    }
}

/// The first rooms of the preview window, as rows of the room list.
pub(super) fn preview_rows(ui: &Ui) -> AnyView {
    let mut column = Column::new().align(Align::Start);
    for room in ui
        .inner
        .rooms
        .values()
        .into_iter()
        .filter(|r| !r.is_dm)
        .take(size::PREVIEW_ROOMS)
    {
        column = column.child(room_row(ui, &room.id));
    }
    boxed(column)
}

fn room_row(ui: &Ui, id: &gacast_core::RoomId) -> AnyView {
    let ui = ui.clone();
    let id = id.clone();
    boxed(themed(move |t| {
        let Some(room) = ui.inner.rooms.get(&id) else {
            return boxed(Column::new());
        };
        if let Membership::Invited { inviter } = &room.membership {
            let answer = ui.with_state(|s| s.answering.get(&room.id).cloned());
            // The first invite of the list carries the caption of them all.
            let first = ui
                .inner
                .rooms
                .values()
                .into_iter()
                .find(|r| matches!(r.membership, Membership::Invited { .. }))
                .is_some_and(|r| r.id == room.id);
            return invite_row(&ui, t, &room, inviter, answer, first);
        }
        // The first room of a group carries the group's caption. The voice rooms have theirs,
        // above the rooms for chat or below them as the user chose, and with them in the list
        // the rooms for chat have one too. Both captions have a button that folds the group
        // away: a folded group keeps its first row, which shows only the caption. Under a
        // group of invites, the first joined room has a caption so the rooms below do not
        // read as more invites. Favourites lead the rooms for chat under a caption of their
        // own and low priority rooms end them under theirs, so the list says why a room sits
        // where it does: a star squeezed in beside the time said it too quietly. With
        // favourites above them, the untagged rooms have a caption as well.
        let tag = ui.with_state(|s| gacast_core::tag_of(s, &room.id));
        let rooms = ui.inner.rooms.values();
        let head = crate::ui::group_head(&rooms, &room.id);
        let folded = head.is_some_and(|g| ui.group_folded(g));
        let caption = {
            use gacast_core::RoomTag::{Favourite, LowPriority};
            let invited = |r: &RoomSummary| matches!(r.membership, Membership::Invited { .. });
            let first = |call: bool| {
                rooms
                    .iter()
                    .find(|r| !invited(r) && r.is_call == call)
                    .is_some_and(|r| r.id == room.id)
            };
            // The tag of each room for chat, `None` for an invite and a room for calls.
            let chats: Vec<Option<Option<gacast_core::RoomTag>>> = ui.with_state(|s| {
                rooms
                    .iter()
                    .map(|r| (!invited(r) && !r.is_call).then(|| gacast_core::tag_of(s, &r.id)))
                    .collect()
            });
            let first_tagged = |own: Option<gacast_core::RoomTag>| {
                chats
                    .iter()
                    .position(|t| *t == Some(own))
                    .is_some_and(|at| rooms[at].id == room.id)
            };
            let favourites = chats.contains(&Some(Some(Favourite)));
            let calls = rooms.iter().any(|r| !invited(r) && r.is_call);
            let dms = matches!(ui.list_key(), crate::ui::ListKey::Dms);
            if room.is_call || folded {
                // The voice rooms' caption is the group's head.
                None
            } else if tag == Some(Favourite) && first_tagged(tag) {
                Some("rooms.favourites")
            } else if tag == Some(LowPriority) && first_tagged(tag) {
                Some("rooms.low_priority_heading")
            } else if tag.is_none() && favourites && first_tagged(None) {
                Some(if dms {
                    "rooms.joined_chats"
                } else {
                    "spaces.rooms_heading"
                })
            } else if !first(false) || calls {
                // With voice rooms in the list, the first room for chat has the group's head.
                None
            } else if !rooms.iter().any(&invited) {
                None
            } else if dms {
                Some("rooms.joined_chats")
            } else {
                Some("rooms.joined")
            }
        };
        let selected = ui.selected_room().as_ref() == Some(&room.id);
        // The open room is being read: its row shows no unread count and no bold name.
        let unread = if selected { 0 } else { room.unread };
        let click_ui = ui.clone();
        let target = room.id.clone();
        // The rows sit on the list's ground, so the discs are mixed into it.
        let ground = list_theme(t);
        // The mark in front of the name: a person's initial for a direct message, the room's
        // for a room, on a disc of their color.
        let seed = room
            .dm_peer
            .as_ref()
            .map_or(room.id.as_str(), |peer| peer.as_str());
        let initial = gacast_core::space_initials(&display_name(&room));
        let mode = ui.with_state(|s| gacast_core::room_mode(s, &room.id));
        let muted = mode == Some(gacast_core::NotificationMode::Mute);
        let mut row = ListRow::new(display_name(&room))
            .width(crate::theme::room_list_row())
            .title_size(text::body())
            // A room with something new stands out by its name, not only by the pill. A muted
            // room stays quiet: its title is never bold.
            .title_bold(stands_out(unread, room.marked_unread, muted))
            .meta_size(text::caption())
            .padding(space::s())
            .leading_mark(
                initial,
                crate::theme::avatar_tint(&ground, seed),
                crate::theme::avatar_ink(&ground, seed),
                size::row_mark(),
            )
            .leading_mark_text(text::body())
            .selected(selected)
            .selected_radius(size::ROW_RADIUS)
            .on_click(move || click_ui.dispatch(Command::SelectRoom(target.clone())));
        // The room's picture, or its person's, once loaded, in place of the initials.
        if let Some(thumb) = ui.avatar_pixels(room.avatar.as_deref()) {
            let (rgba, width, height) = crate::ui::avatars::round_face(&thumb, size::row_mark());
            row = row.leading_mark_picture(width, height, rgba);
        }
        // The room's menu, the same one its header's Room options opens: see [`room_items`].
        // The type and rows of that menu, so the two look alike too.
        row = row.context_menu(
            schnellui::widgets::ContextMenu::new()
                .text_size(crate::theme::text::control())
                .row_height(crate::theme::menu_row()),
        );
        let about = RoomMenu {
            room: &room.id,
            name: &room.name,
            marked_unread: room.marked_unread,
            tag,
            mode,
            joined: room.membership == gacast_core::Membership::Joined,
        };
        let mut items = room_items(&ui, &about);
        // A joined room for calls opens its menu on what its call control does.
        let call_control = room.is_call && room.membership == Membership::Joined;
        if call_control && let Some(item) = super::calls::row_call_item(&ui, &room.id) {
            items.splice(1..1, [item, ContextMenuItem::separator()]);
        }
        for item in items {
            row = row.context_menu_item(item);
        }
        // A direct message shows its person's dot when the server reports presence.
        let presence = room
            .dm_peer
            .as_ref()
            .and_then(|peer| ui.with_state(|s| gacast_core::presence_of(s, peer).copied()));
        // The dot's words show on hover, and the accessible value ends with them.
        let presence_words = presence
            .as_ref()
            .map(|p| super::people::presence_words(&ui, p));
        if let (Some(p), Some(words)) = (&presence, &presence_words) {
            row = row
                .dot(crate::theme::presence_dot(t, p.kind))
                .dot_shape(crate::theme::presence_shape(p.kind))
                .tooltip(words.clone());
        } else if ui.with_state(|s| {
            ui.inner.rooms.any(|r| {
                r.dm_peer
                    .as_ref()
                    .is_some_and(|peer| gacast_core::presence_of(s, peer).is_some())
            })
        }) {
            // Another row of the list has a dot: this one keeps an unseen dot's room, so
            // the avatars start at one x.
            row = row.dot(crate::theme::no_presence_dot());
        }
        let with_presence = |value: String| match &presence_words {
            Some(words) => format!("{value}, {words}"),
            None => value,
        };
        let members = ui.with_state(|s| {
            s.calls
                .iter()
                .find(|c| c.room == room.id)
                .map_or(0, |c| c.members.len())
        });
        // The line under the name: who is in the call, else what was said last. A row with
        // neither keeps one line.
        let preview = ui.preview_line(&room).zip(
            room.preview
                .as_deref()
                .map(|preview| ui.preview_time(preview.timestamp_ms)),
        );
        let height = if members > 0 || preview.is_some() {
            crate::theme::row_title()
        } else {
            size::row()
        };
        row = row.height(height);
        // A room for chat sits under its tag's caption. The rooms for calls have one caption
        // for them all, so a tagged one there carries a small mark beside its time.
        let mark = match tag {
            Some(gacast_core::RoomTag::Favourite) if room.is_call => FAVOURITE_MARK,
            Some(gacast_core::RoomTag::LowPriority) if room.is_call => LOW_PRIORITY_MARK,
            _ => "",
        };
        // A muted room has a bell with a stroke through it on its second line, where the
        // count stands, so a quiet row is not mistaken for a read one. The word "Muted"
        // beside the time read as part of the date. The bell keeps its room in that line
        // only: room kept at the end of the whole row moved the time off the column of the
        // other rows' times and cut every line short.
        let with_muted = |value: String| {
            if muted {
                ui.f("rooms.notify.muted_row", &[("value", &value)])
            } else {
                value
            }
        };
        match (&preview, mark.is_empty()) {
            (Some((_, time)), true) => row = row.meta(time.clone()),
            // A dot between them, so "Muted" does not read as part of the date.
            (Some((_, time)), false) => row = row.meta(format!("{mark}{MARK_GAP}{time}")),
            (None, false) => row = row.meta(mark.to_owned()),
            (None, true) => {}
        }
        if members > 0 {
            // A room for calls names who is in it, so friends show at a glance. Any other
            // room says how many are.
            let marker = Some(&room)
                .filter(|room| room.is_call)
                .and_then(|room| super::calls::row_people(&ui, &room.id))
                .unwrap_or_else(|| super::calls::row_marker(&ui, members));
            // The subtitle is only drawn, so the accessible value carries the marker too.
            let value = if unread > 0 {
                let inline = super::calls::row_marker_inline(&ui, members);
                ui.f(
                    "rooms.unread_value",
                    &[("count", &unread), ("marker", &inline)],
                )
            } else {
                marker.clone()
            };
            // On the open room's fill the green alone is about 3:1.
            let ink = if selected {
                crate::theme::readable_on(t, t.positive, t.selection)
            } else {
                t.positive
            };
            row = row
                .subtitle(marker)
                .subtitle_color(ink)
                .value(with_muted(tagged_value(&ui, tag, with_presence(value))));
        } else if let Some((line, time)) = &preview {
            // The line is only drawn, so the accessible value says it, with the count that
            // the pill shows.
            let value = if unread > 0 {
                ui.f(
                    "rooms.preview_value_unread",
                    &[("count", &unread), ("preview", line), ("time", time)],
                )
            } else {
                ui.f("rooms.preview_value", &[("preview", line), ("time", time)])
            };
            row = row.subtitle(line.clone()).value(with_muted(tagged_value(
                &ui,
                tag,
                with_presence(marked_value(&ui, &room, value)),
            )));
        } else if room.marked_unread && unread == 0 {
            row = row.value(with_muted(tagged_value(
                &ui,
                tag,
                with_presence(ui.t("rooms.marked_unread")),
            )));
        } else if let Some(tag) = tag {
            row = row.value(with_muted(with_presence(tag_words(&ui, tag))));
        } else if muted {
            row = row.value(with_presence(ui.t("rooms.notify.muted_value")));
        } else if let Some(words) = &presence_words {
            row = row.value(words.clone());
        }
        if muted && room.marked_unread && unread == 0 && preview.is_some() {
            row = row.meta_dot(marked_dot(&ground));
        }
        if muted {
            // A muted room still counts, but in a quiet tint that does not ask for attention,
            // with the bell in the same pill after the count. Without a count the pill is
            // clear and only keeps the bell's room.
            let (color, ink) = if unread > 0 {
                crate::theme::mark_tint(&ground, ground.text_muted, ground.surface)
            } else {
                (crate::theme::CLEAR, crate::theme::CLEAR)
            };
            let count = if unread > 0 {
                badge(unread)
            } else {
                String::new()
            };
            row = row
                .trailing(format!("{count}{BELL_ROOM}"))
                .trailing_pill_ink(color, ink);
        } else if unread > 0 {
            let (color, ink) = crate::theme::strong_fill(if room.highlight > 0 {
                t.attention
            } else {
                t.accent
            });
            row = row.trailing(badge(unread)).trailing_pill_ink(color, ink);
        } else if room.marked_unread {
            // No count to show: a dot in the accent just before the time says the user set
            // the room aside, and the time stays. A pill in the count's place under the time
            // read as if it stood for the time. A row with no time has the pill. The row's
            // tooltip says it in full, after the presence words of a direct message when it
            // has them.
            let marked = ui.t("rooms.marked_unread");
            let tip = match &presence_words {
                Some(words) => format!("{words}{MARK_GAP}{marked}"),
                None => marked,
            };
            row = if preview.is_some() || !mark.is_empty() {
                row.meta_dot(marked_dot(&ground))
            } else {
                let (fill, ink) = marked_pill(&ground);
                row.trailing(ui.t("rooms.unread_mark"))
                    .trailing_pill_ink(fill, ink)
            }
            .tooltip(tip);
        }
        // A joined room for calls has its call glyph at the end, so one click joins the call
        // without opening the room. The row keeps room for it, and its time and pill end before.
        if call_control {
            row = row.end_room(crate::theme::row_call_room());
        }
        // The list has no gap of its own, so each row brings the space under it.
        // The open room has the accent bar at its left edge, as the rail's and the settings
        // tabs' selection has.
        if selected {
            row = row.accent_bar(t.accent);
        }
        // The keyboard's ring stands a gap outside the row: on the row's edge it ran into the
        // open room's fill and its bar, and focus and selection read as one frame.
        row = row.focus_outset(true);
        // Where the selection is hardly a step off the list, as in high contrast, the open
        // room's fill is lifted toward the accent.
        let edge = crate::theme::selected_row_edge(t).filter(|_| selected);
        if edge.is_some() {
            // With an edge, a plate under the row paints the fill inside it.
            row = row.selected_background(crate::theme::CLEAR);
        } else if let Some(fill) = crate::theme::selected_row_fill(t) {
            row = row.selected_background(fill);
        }
        // A muted room says so with the struck bell at its end. Its name keeps the list's ink:
        // the row's theme also paints its context menu, and a dimmed one made every item of
        // the menu look disabled.
        let rows = if selected {
            crate::theme::selected_list_rows(ground)
        } else {
            crate::theme::list_rows(ground)
        };
        // The row's menu opens on the window's raised surface, not on the list's ground: on
        // a dark list it was darker than the page and read as a hole. A row whose dot needs
        // the list's ground for the ring that parts it from the avatar keeps that ground.
        let rows = if presence.is_some() {
            rows
        } else {
            crate::theme::menu_on_raised(rows, t)
        };
        let row = ThemeProvider::new(rows, row);
        let row: AnyView = match edge {
            // The plate is as large as the row it holds; its edge lies under the row's
            // outer pixels, which the row leaves clear.
            Some(edge) => boxed(
                Panel::new()
                    .padding(space::none())
                    .radius(size::ROW_RADIUS)
                    .outline(edge)
                    .frame(crate::theme::selected_edge_width(t))
                    .surface(crate::theme::selected_nav_fill(t))
                    .child(row),
            ),
            None => boxed(row),
        };
        // The control hangs back over the room the row keeps at its end, in the middle of the
        // row's height, as the Invite dialog's word does.
        let row: AnyView = if call_control {
            boxed(
                Row::new().align(Align::Stretch).child(row).child(
                    Column::new()
                        .width(space::none())
                        .align(Align::End)
                        .justify(Justify::Center)
                        .child(
                            Row::new()
                                .align(Align::Center)
                                .child(super::calls::row_call_control(
                                    &ui,
                                    t,
                                    &room.id,
                                    &display_name(&room),
                                    selected,
                                ))
                                .child(Column::new().width(space::s())),
                        ),
                ),
            )
        } else {
            row
        };
        let row = row_gap(space::xs()).child(row);
        let row: AnyView = if muted {
            // On the open room's fill the muted ink alone is under 3:1.
            let ink = if selected {
                crate::theme::readable_on(t, t.text_muted, t.selection)
            } else {
                t.text_muted
            };
            // The mark hangs back over the room the row keeps at its end: a column with no
            // width of its own, as high as the row, ends its mark at its own edge. A stack
            // would need the row's height, which its second line sets.
            boxed(
                Row::new().align(Align::Stretch).child(row).child(
                    Column::new()
                        .width(space::none())
                        .align(Align::End)
                        .justify(Justify::End)
                        .child(bell_mark(
                            ink,
                            if call_control {
                                crate::theme::row_call_room()
                            } else {
                                space::none()
                            },
                        )),
                ),
            )
        } else {
            boxed(row)
        };
        if head.is_none() && caption.is_none() {
            return boxed(row);
        }
        let mut column = Column::new()
            .width(crate::theme::room_list_row())
            .align(Align::Stretch);
        if let Some(group) = head {
            column = column.child(group_caption(&ui, t, group, folded));
        }
        // A folded group shows its caption alone.
        if folded {
            return boxed(column);
        }
        if let Some(caption) = caption {
            column = column.child(caption_line(t, ui.t(caption)));
        }
        boxed(column.child(row))
    }))
}

/// A caption over a group of rows, in the muted ink.
fn caption_line(t: &Theme, words: String) -> AnyView {
    let muted = t.text_muted;
    boxed(
        Pad::all(space::s()).child(
            Text::new(words)
                .size(text::caption())
                .bold()
                .reactive_attr(Attribute::Color, move || muted),
        ),
    )
}

/// The caption of the voice rooms or the rooms for chat, with the button at its right that
/// folds the group away or opens it again. The chevron points where the rows go.
fn group_caption(ui: &Ui, t: &Theme, group: crate::ui::RoomGroup, folded: bool) -> AnyView {
    use crate::ui::RoomGroup;
    let name = match (group, folded) {
        (RoomGroup::Voice, false) => "rooms.collapse_voice",
        (RoomGroup::Voice, true) => "rooms.expand_voice",
        (RoomGroup::Chats, false) => "rooms.collapse_chats",
        (RoomGroup::Chats, true) => "rooms.expand_chats",
    };
    let glyph = if folded {
        MdIcon::outlined("expand_more", outlined::ICON_EXPAND_MORE)
    } else {
        MdIcon::outlined("expand_less", outlined::ICON_EXPAND_LESS)
    };
    let click = ui.clone();
    boxed(
        Row::new()
            .align(Align::Center)
            .child(
                Flex::new()
                    .grow(GROW)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(caption_line(t, ui.t(group.caption()))),
            )
            .child(super::common::icon_button(
                t,
                ui.t(name),
                glyph,
                move || {
                    click.fold_room_group(group, !folded);
                },
            )),
    )
}

/// Whether a row asks for attention with a bold title and an accent pill: it has something
/// new and is not muted. A muted room still shows its count, in a quiet pill.
fn stands_out(unread: u32, marked_unread: bool, muted: bool) -> bool {
    (unread > 0 || marked_unread) && !muted
}

/// The fill and ink of what a room the user marked as unread and has no count shows where
/// the count would be: the word "Unread" in a tint of the accent, quieter than a count's
/// strong pill. A small dot there was a speck of a few pixels next to a count's badge and
/// said nothing of what it meant; an empty pill read as a badge whose number was missing.
pub(super) fn marked_pill(ground: &Theme) -> (schnellui::scene::Color, schnellui::scene::Color) {
    crate::theme::mark_tint(ground, ground.accent, ground.surface)
}

/// The dot before the time of a room the user marked as unread: the accent, as the count
/// that would stand there is.
pub(super) fn marked_dot(ground: &Theme) -> schnellui::scene::Color {
    ground.accent
}

/// Between a row's marks and its time.
const MARK_GAP: &str = " \u{b7} ";

/// The mark of a favourite's row.
const FAVOURITE_MARK: &str = "★";
/// The room a muted row's pill keeps after its count for the bell drawn over it: two em
/// spaces, a little wider than the bell.
const BELL_ROOM: &str = "\u{2003}\u{2003}";
/// The struck bell of a muted row, drawn over the room `BELL_ROOM` keeps at the end of the
/// row's pill on its second line. Only drawn: the row's value says "Muted". `end_room` is the
/// room the row keeps at its end for a control, which moves the pill left by as much.
fn bell_mark(ink: schnellui::scene::Color, end_room: f32) -> AnyView {
    boxed(
        Pad::insets(EdgeInsets {
            right: crate::theme::bell_inset() + end_room,
            bottom: crate::theme::bell_drop(),
            ..EdgeInsets::default()
        })
        .child(
            MdIcon::outlined("notifications_off", outlined::ICON_NOTIFICATIONS_OFF)
                .size(size::glyph_small())
                .color(ink),
        ),
    )
}

/// The pin and the count at the end of a space's row, each in its fixed column, over the
/// room the row keeps with `theme::space_marks`, as high as the row without its gap. Only
/// drawn: the row's value says both.
fn space_marks(t: &Theme, unread: u32, pinned: bool) -> AnyView {
    let pin: AnyView = if pinned {
        boxed(
            MdIcon::outlined_filled("push_pin", outlined::filled::ICON_PUSH_PIN)
                .size(size::glyph_small())
                .color(t.text),
        )
    } else {
        super::common::nothing()
    };
    let count: AnyView = if unread > 0 {
        let (fill, ink) = crate::theme::strong_fill(t.accent);
        boxed(
            Panel::new()
                .padding(space::none())
                .radius(size::ROUND)
                .surface(fill)
                .child(
                    Pad::insets(EdgeInsets {
                        left: crate::theme::pill_pad(),
                        right: crate::theme::pill_pad(),
                        top: crate::theme::pill_pad_v(),
                        bottom: crate::theme::pill_pad_v(),
                    })
                    .child(
                        Text::new(badge(unread))
                            .size(text::caption())
                            .bold()
                            .reactive_attr(Attribute::Color, move || ink),
                    ),
                ),
        )
    } else {
        super::common::nothing()
    };
    boxed(
        Pad::insets(EdgeInsets {
            right: space::s(),
            bottom: space::xs(),
            ..EdgeInsets::default()
        })
        .child(
            Row::new()
                .height(size::row())
                .align(Align::Center)
                .justify(Justify::End)
                .gap(space::s())
                .child(
                    Row::new()
                        .width(size::glyph_small())
                        .justify(Justify::Center)
                        .child(pin),
                )
                .child(
                    Row::new()
                        .width(crate::theme::count_column())
                        .justify(Justify::End)
                        .child(count),
                ),
        ),
    )
}

/// The mark of a low priority room's row.
const LOW_PRIORITY_MARK: &str = "↓";

/// What a tag is called, for a row's accessible value.
fn tag_words(ui: &Ui, tag: gacast_core::RoomTag) -> String {
    match tag {
        gacast_core::RoomTag::Favourite => ui.t("rooms.tag.favourite_value"),
        gacast_core::RoomTag::LowPriority => ui.t("rooms.tag.low_priority_value"),
    }
}

/// The row's accessible value with the tag in front, since its mark is only a glyph.
fn tagged_value(ui: &Ui, tag: Option<gacast_core::RoomTag>, value: String) -> String {
    match tag {
        Some(tag) => ui.f(
            "rooms.tagged_value",
            &[("tag", &tag_words(ui, tag)), ("value", &value)],
        ),
        None => value,
    }
}

/// The room row's tag entries: "Favourite" and "Low priority", the room's tag checked as its
/// notification mode is, so the menu shows state one way. A click on the checked one takes the
/// tag away. Setting one takes the other away.
pub(super) fn tag_items(
    ui: &Ui,
    room: &gacast_core::RoomId,
    tag: Option<gacast_core::RoomTag>,
) -> Vec<ContextMenuItem> {
    use gacast_core::RoomTag::{Favourite, LowPriority};
    let item = |own: gacast_core::RoomTag, words: &str| {
        let on = tag == Some(own);
        let (ui2, id) = (ui.clone(), room.clone());
        ContextMenuItem::new(ui.t(words))
            .selected(on)
            .on_select(move || {
                ui2.dispatch(Command::SetRoomTag {
                    room: id.clone(),
                    tag: (!on).then_some(own),
                });
            })
    };
    vec![
        item(Favourite, "rooms.tag.favourite"),
        item(LowPriority, "rooms.tag.low_priority"),
    ]
}

/// The room row's notification entries: the account default, All messages, Mentions and
/// keywords, Mute. The room's current mode is the selected one.
pub(super) fn mode_items(
    ui: &Ui,
    room: &gacast_core::RoomId,
    mode: Option<gacast_core::NotificationMode>,
) -> Vec<ContextMenuItem> {
    use gacast_core::NotificationMode::{AllMessages, MentionsAndKeywords, Mute};
    [
        (None, "rooms.notify.default"),
        (Some(AllMessages), "rooms.notify.all"),
        (Some(MentionsAndKeywords), "rooms.notify.mentions"),
        (Some(Mute), "rooms.notify.mute"),
    ]
    .into_iter()
    .map(|(own, key)| {
        let (ui2, id) = (ui.clone(), room.clone());
        ContextMenuItem::new(ui.t(key))
            .selected(mode == own)
            .on_select(move || {
                ui2.dispatch(Command::SetRoomNotificationMode {
                    room: id.clone(),
                    mode: own,
                });
            })
    })
    .collect()
}

/// What a room's menu is about, wherever it opens.
pub(super) struct RoomMenu<'a> {
    pub room: &'a gacast_core::RoomId,
    pub name: &'a str,
    pub marked_unread: bool,
    pub tag: Option<gacast_core::RoomTag>,
    pub mode: Option<gacast_core::NotificationMode>,
    /// The user is in the room: it has settings to open, and can be reported and left.
    pub joined: bool,
}

/// The entries of a room's menu, the same in the room list and behind the header's Room
/// options, so one room never has two menus. In groups: the room's name over what it is to the
/// user (read, favourite, low priority), then its notifications under a caption with the
/// current one checked, then Room settings and Report room, then the ways out (out of the
/// space, out of the room) last, with Leave the one red row.
pub(super) fn room_items(ui: &Ui, menu: &RoomMenu) -> Vec<ContextMenuItem> {
    let room = menu.room;
    // The room's name heads the menu: it covers the rows under it, so the menu says which
    // room it acts on.
    let mut items = vec![
        ContextMenuItem::heading(menu.name.to_owned()),
        mark_unread_item(ui, room, menu.marked_unread),
    ];
    items.extend(tag_items(ui, room, menu.tag));
    items.push(ContextMenuItem::separator());
    items.push(ContextMenuItem::heading(ui.t("rooms.notify.heading")));
    items.extend(mode_items(ui, room, menu.mode));
    if menu.joined {
        let (settings_ui, report_ui) = (ui.clone(), ui.clone());
        let (settings_id, report_id) = (room.clone(), room.clone());
        items.push(ContextMenuItem::separator());
        items.push(
            ContextMenuItem::new(ui.t("room_settings.open"))
                .on_select(move || settings_ui.open_room_settings_of(&settings_id)),
        );
        items.push(
            ContextMenuItem::new(ui.t("report.room"))
                .on_select(move || report_ui.open_report_of(report_id.clone())),
        );
    }
    let mut ways_out = Vec::new();
    // In the list of a space the user may change, the room can leave the space.
    let space = ui.with_state(|s| {
        s.space_context.clone().filter(|space| {
            s.rooms
                .iter()
                .any(|r| r.id == *room && r.parent_spaces.contains(space))
        })
    });
    if let Some(space) = space.filter(|space| ui.can_edit_space(space)) {
        let (remove_ui, target) = (ui.clone(), room.clone());
        ways_out.push(
            // The room stays and can go back in: plain, so Leave room is the one red row.
            ContextMenuItem::new(ui.t("space_children.remove"))
                .on_select(move || remove_ui.open_remove_from_space(&space, &target)),
        );
    }
    if menu.joined {
        let (leave_ui, id) = (ui.clone(), room.clone());
        ways_out.push(
            ContextMenuItem::new(ui.t("leave.menu"))
                .danger(true)
                .on_select(move || leave_ui.ask_leave_room(&id)),
        );
    }
    if !ways_out.is_empty() {
        items.push(ContextMenuItem::separator());
        items.extend(ways_out);
    }
    items
}

/// The room's menu entry: "Mark as unread", or "Mark as read" for a room marked unread.
fn mark_unread_item(ui: &Ui, room: &gacast_core::RoomId, marked: bool) -> ContextMenuItem {
    let (key, unread) = if marked {
        ("rooms.mark_read", false)
    } else {
        ("rooms.mark_unread", true)
    };
    let (ui2, id) = (ui.clone(), room.clone());
    ContextMenuItem::new(ui.t(key)).on_select(move || {
        ui2.dispatch(Command::SetMarkedUnread {
            room: id.clone(),
            unread,
        });
    })
}

/// The row's accessible value, with "marked as unread" in front when the pill shows the dot.
fn marked_value(ui: &Ui, room: &RoomSummary, value: String) -> String {
    if room.marked_unread && room.unread == 0 {
        ui.f("rooms.marked_unread_value", &[("value", &value)])
    } else {
        value
    }
}

/// `t` for what sits on the room list: its surface is the list's ground.
fn list_theme(t: &Theme) -> Theme {
    Theme {
        surface: crate::theme::list_surface(t),
        ..*t
    }
}

fn display_name(room: &RoomSummary) -> String {
    if room.name.trim().is_empty() {
        room.id.as_str().to_owned()
    } else {
        room.name.clone()
    }
}

/// A labelled button of an invite row, as tall as every other control, as the answers to the
/// same invite on Home are: filled for the answer that joins. Its tooltip says who invited
/// the user in full, since the line above the buttons may be cut short.
fn answer_button(
    label: String,
    tooltip: String,
    filled: bool,
    disabled: bool,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    boxed(
        crate::views::common::button(label)
            .tooltip(tooltip)
            .appearance(if filled {
                ButtonAppearance::Solid
            } else {
                ButtonAppearance::Outline
            })
            .disabled(disabled)
            .on_click(on_click),
    )
}

/// An invite: the mark, the room and who invited the user on one line each, cut short where
/// they do not fit, then Accept and Decline as labelled buttons under them. The first
/// invite has the caption of the group above it.
fn invite_row(
    ui: &Ui,
    t: &Theme,
    room: &RoomSummary,
    inviter: &str,
    answer: Option<InviteAnswer>,
    first: bool,
) -> AnyView {
    let in_flight = matches!(&answer, Some(a) if a.error.is_none());
    let status = match &answer {
        Some(a) if a.error.is_none() && a.accept => Some(ui.t("notice.invite.joining")),
        Some(a) if a.error.is_none() => Some(ui.t("notice.invite.declining")),
        Some(a) => a.error.as_ref().map(|m| ui.m(m)),
        None => None,
    };
    let (accept_ui, decline_ui) = (ui.clone(), ui.clone());
    let (accept_room, decline_room) = (room.id.clone(), room.id.clone());
    let seed = room
        .dm_peer
        .as_ref()
        .map_or(room.id.as_str(), |peer| peer.as_str());
    let muted = t.text_muted;
    // The invite to a direct message comes from the person it is with, whose name is the
    // row's title already. Their user id says who they are: a display name is anyone's to
    // pick, and "Erin" invited by "Erin Example" said nothing new.
    // The line under the name is then the id alone: "Erin, Invited by @erin" named the same
    // person twice. The buttons' tooltip still says who invited.
    let (inviter, line) = match &room.dm_peer {
        Some(peer) if room.is_dm => (peer.as_str(), Some(peer.as_str().to_owned())),
        _ => (inviter, None),
    };
    let by = ui.f("notice.invite.by", &[("inviter", &inviter)]);
    let line = line.unwrap_or_else(|| by.clone());
    let mut words = Column::new()
        .gap(space::none())
        .align(Align::Stretch)
        .child(
            Text::new(display_name(room))
                .size(text::body())
                .bold()
                .ellipsis(),
        )
        .child(
            Text::new(line)
                .size(text::caption())
                .ellipsis()
                .reactive_attr(Attribute::Color, move || muted),
        );
    if let Some(m) = status {
        words = words.child(
            Text::new(m)
                .size(text::caption())
                .wrap(WrapMode::Word)
                .role(schnellui::a11y::Role::Status)
                .reactive_attr(Attribute::Color, move || muted),
        );
    }
    words = words.child(Column::new().height(space::xs())).child(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(answer_button(
                ui.t("home.accept"),
                by.clone(),
                true,
                in_flight,
                move || {
                    accept_ui.dispatch(Command::AcceptInvite {
                        room: accept_room.clone(),
                    });
                },
            ))
            .child(answer_button(
                ui.t("home.decline"),
                by,
                false,
                in_flight,
                move || {
                    decline_ui.dispatch(Command::DeclineInvite {
                        room: decline_room.clone(),
                    });
                },
            )),
    );
    let row = Row::new()
        .gap(space::s())
        .align(Align::Start)
        .child(super::common::face(
            &list_theme(t),
            ui.avatar_pixels(room.avatar.as_deref()).as_ref(),
            seed,
            &display_name(room),
            size::row_mark(),
        ))
        .child(
            Flex::new()
                .grow(GROW)
                .shrink(crate::theme::SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(words),
        );
    let mut column = Column::new()
        .width(crate::theme::room_list_row())
        .align(Align::Stretch);
    if first {
        column = column.child(
            Pad::all(space::s()).child(
                Text::new(ui.t("rooms.invites"))
                    .size(text::caption())
                    .bold()
                    .reactive_attr(Attribute::Color, move || muted),
            ),
        );
    }
    // The list has no gap of its own, so each row brings the space under it.
    boxed(row_gap(space::xs()).child(column.child(Pad::all(space::s()).child(row))))
}

/// The room list's column with, where its ground is the page's own as in high contrast, a
/// rule at its right edge that keeps the two panes apart.
fn with_edge(t: &Theme, list: Panel) -> AnyView {
    if schnellui::widgets::contrast_ratio(crate::theme::list_surface(t), t.page)
        < crate::theme::PANE_STEP
    {
        boxed(
            Row::new().align(Align::Stretch).child(list).child(
                Panel::new()
                    .width(size::RULE)
                    .padding(space::none())
                    .radius(space::none())
                    .no_outline()
                    .surface(t.separator),
            ),
        )
    } else {
        boxed(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_muted_room_with_unread_messages_does_not_stand_out() {
        assert!(stands_out(1, false, false));
        assert!(!stands_out(1, false, true));
        assert!(!stands_out(0, false, false));
        assert!(stands_out(0, true, false));
        assert!(!stands_out(0, true, true));
    }
}
