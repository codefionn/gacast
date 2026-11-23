//! Public rooms and spaces of the homeserver directory.

use gacast_core::{Command, PublicRoom, RoomId};
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, Column, Divider, Flex, Justify, Pad, Panel, Row, Stack, Text,
    TextInput, Theme, View as _, VirtualList, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, error_dynamic, muted_dynamic, themed, with_label};
use crate::theme::{GROW, SHRINK, size, space, text};
use crate::ui::{AnyViewRef, Ui};

/// Names the tests type into and click.
pub mod names {
    /// The field that takes the search.
    pub const SEARCH: &str = "Search public rooms";
    /// The field that takes the server whose directory to search.
    pub const SERVER: &str = "Server";
    /// The button that sends the search.
    pub const GO: &str = "Search";
    /// The button that drops the search and lists the whole directory again.
    pub const CLEAR: &str = "Clear search";
}

/// The search above the list: the term, the server whose directory to search, Search, and
/// while a search is on the button that drops it. Enter in a field searches too. The fields
/// start with what core last searched for.
pub(super) fn search_bar(ui: &Ui, t: &Theme) -> AnyView {
    let (term, server, home) = ui.with_state(|s| {
        (
            s.explore.term.clone(),
            s.explore.server.clone().unwrap_or_default(),
            crate::ui::active_account(s)
                .map(|a| crate::format::host(&a.homeserver).to_owned())
                .unwrap_or_default(),
        )
    });
    {
        let mut forms = ui.inner.forms.borrow_mut();
        forms.explore_term.clone_from(&term);
        forms.explore_server.clone_from(&server);
    }
    let searching = ui.explore_searching();
    let pending = ui.inner.sig.explore_pending;
    let (term_ui, server_ui) = (ui.clone(), ui.clone());
    let (enter_term, enter_server, go_ui, clear_ui) =
        (ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let home_shown = home.clone();
    let name_width = ui.explore_name_width() as f32;
    // An empty Server field searches the homeserver, so its host is the hint.
    let server_hint = if home.is_empty() {
        ui.t("explore.server")
    } else {
        home
    };
    let row = Row::new()
        .gap(space::s())
        .align(Align::End)
        .wrap()
        // The field starts at the page's left edge, under the title and over the list. Each
        // field has its caption over it, as every field of the app has, so the second one
        // reads as the server to search and not as a second search box.
        .child(super::common::captioned(
            ui.t("explore.search_caption"),
            Stack::new()
                .size(name_width, size::field())
                .child(AnyViewRef::new(
                    ui.kept_ref(crate::ui::EXPLORE_SEARCH_FOCUS),
                    TextInput::new(term)
                        .hint(ui.t("explore.search"))
                        .text_size(text::body())
                        .height(size::field())
                        .width(name_width)
                        .on_input(move |typed| {
                            typed.clone_into(&mut term_ui.inner.forms.borrow_mut().explore_term);
                        })
                        .on_submit(move || enter_term.search_explore()),
                ))
                // The button that drops the search sits inside the field's right end. A
                // container is transparent to the pointer, so a click beside it lands in
                // the field.
                .child(
                    Row::new()
                        .size(name_width, size::field())
                        .justify(Justify::End)
                        .align(Align::Center)
                        .child(if searching {
                            clear_button(t, ui.t("explore.search_clear"), move || {
                                clear_ui.clear_explore_search();
                            })
                        } else {
                            // Until a search is on, the field's end shows what it is for, as
                            // the emoji picker's search does.
                            boxed(
                                Row::new()
                                    .size(size::ACTION, size::field())
                                    .justify(Justify::Center)
                                    .align(Align::Center)
                                    .child(
                                        // Small and muted, as in the emoji picker: at the
                                        // icon size of a button it read as one.
                                        MdIcon::outlined("search", outlined::ICON_SEARCH)
                                            .size(size::glyph_small())
                                            .color(t.text_muted),
                                    ),
                            )
                        })
                        .child(Column::new().width(size::BADGE_RING)),
                ),
        ))
        // An empty field shows the homeserver as its value, not as a grey hint: in the
        // hint's grey it was unclear whether a server was set. The form keeps the field
        // empty until the user types, so a search still goes to the homeserver.
        .child(super::common::named_caption(
            ui.t("explore.server"),
            TextInput::new(if server.is_empty() && !home_shown.is_empty() {
                home_shown
            } else {
                server
            })
            .hint(server_hint)
            .text_size(text::body())
            .height(size::field())
            .width(crate::theme::explore_server())
            .on_input(move |typed| {
                typed.clone_into(&mut server_ui.inner.forms.borrow_mut().explore_server);
            })
            .on_submit(move || enter_server.search_explore()),
        ))
        // Search stands at the row's right end, over the Join buttons of the list, on the
        // fields' line. The three parts fill the page column, so every gap of the row is the
        // same small one.
        .child(
            crate::views::common::button(ui.t("explore.search_go"))
                .width(crate::theme::button_min())
                .on_click(move || go_ui.search_explore())
                .reactive_attr(Attribute::Disabled, move || pending.get()),
        );
    boxed(row)
}

/// The spinner line while Explore loads, searches or joins; nothing otherwise.
pub(super) fn loading(t: &Theme, words: Option<String>) -> AnyView {
    match words {
        Some(words) => super::common::loading_line(t, words),
        None => boxed(Column::new()),
    }
}

fn loading_view(t: &Theme, words: Option<String>) -> AnyView {
    loading(t, words)
}

pub(super) fn explore(ui: &Ui, t: &Theme, back: bool, forward: bool) -> AnyView {
    let loaded = ui.inner.sig.explore_loaded;
    let searching = ui.inner.sig.explore_pending;
    let search_error = ui.inner.sig.explore_error;
    let last_error = ui.inner.sig.last_error;
    let search = ui
        .inner
        .regions
        .explore_search
        .begin(ui.explore_search_key());
    let joining = ui.inner.sig.join_pending;
    let ui_rows = ui.clone();
    let (count_ui, count_empty) = (ui.clone(), ui.clone());
    // The page keeps a readable width in a wide window: the name and its Join stay in one
    // glance.
    boxed(
        // The column sits in the middle of a wide pane, as the home page does. Where a room's
        // column would stand right of the room list at its full width, the list's width is
        // kept free at the left, so the column stands where a room's does and switching from
        // a room to Explore does not move the page sideways.
        Row::new()
            .fill()
            .justify(Justify::Center)
            .child(
                schnellui::widgets::Responsive::new(
                    schnellui::widgets::ResponsiveQuery::viewport()
                        .min_width(crate::theme::page_beside_list()),
                )
                .child(Column::new().width(size::room_list())),
            )
            .child(
                Flex::new()
                    .grow(GROW)
                    .basis(space::none())
                    .max_width(crate::theme::explore_page())
                    .child(
                        Column::new()
                            .fill()
                            .gap(space::s())
                            .align(Align::Stretch)
                            // The head, the search row and the list share one right edge: the
                            // list keeps a strip free for its scrollbar, so the rest ends there
                            // too.
                            .child(beside_gutter(super::common::page_header(
                                super::settings::nav_buttons(ui, t, back, forward),
                                ui.t("rail.explore"),
                            )))
                            // Air under the head's rule, as much as the pages of Settings have.
                            .child(Column::new().height(space::none()))
                            .child(beside_gutter(AnyViewRef::new(search, search_bar(ui, t))))
                            // More air over the count than under it: it heads the list, it is
                            // not a caption of the search field.
                            .child(Column::new().height(space::s()))
                            // While something is on its way, the spinner line every loading
                            // state has.
                            .child({
                                let key = ui.explore_loading_key();
                                let reference = ui.inner.regions.explore_loading.begin(key.clone());
                                AnyViewRef::new(reference, loading_view(t, key))
                            })
                            // No count, no line: an empty one left a blank band over the rows.
                            .child(super::create::collapsing(
                                muted_dynamic(t, move || {
                                    if joining.get() || searching.get() || !loaded.get() {
                                        String::new()
                                    } else if count_ui.inner.explore.is_empty() {
                                        // The empty list says it at its top.
                                        String::new()
                                    } else {
                                        count_ui.n(
                                            "explore.count",
                                            count_ui.inner.explore.len() as u64,
                                            &[],
                                        )
                                    }
                                }),
                                move || {
                                    joining.get()
                                        || searching.get()
                                        || !loaded.get()
                                        || count_empty.inner.explore.is_empty()
                                },
                            ))
                            // No error, no line: an empty one pushes the first room down.
                            .child({
                                let words = move || {
                                    let search = search_error.get();
                                    if search.is_empty() {
                                        last_error.get()
                                    } else {
                                        search
                                    }
                                };
                                super::create::collapsing(error_dynamic(t, words), move || {
                                    words().is_empty()
                                })
                            })
                            .child(
                                Flex::new().grow(GROW).child(
                                    Stack::new()
                                        .fill()
                                        .child(
                                            VirtualList::new(
                                                ui.inner.explore.controller(),
                                                move |id| public_row(&ui_rows, id),
                                            )
                                            .label(ui.t("explore.list"))
                                            .scrollbar(true)
                                            .stable_gutter(true),
                                        )
                                        // While a search runs, the rows of the last one are
                                        // veiled and take no click: they are not its answer.
                                        .child(super::create::collapsing(
                                            boxed(
                                                // As tall as any list gets; the page ends under it.
                                                Panel::new()
                                                    .height(size::dialog())
                                                    .no_outline()
                                                    .radius(space::none())
                                                    .surface(crate::theme::stale_veil(t))
                                                    .child(Column::new()),
                                            ),
                                            move || !searching.get(),
                                        ))
                                        .child(empty_state(ui, t)),
                                ),
                            ),
                    ),
            ),
    )
}

/// What an empty directory says, at the top of the list: what found nothing in the text
/// color, and under it what to try. Nothing while the list has rooms or is still loading.
fn empty_state(ui: &Ui, t: &Theme) -> AnyView {
    let (loaded, searching, joining) = (
        ui.inner.sig.explore_loaded,
        ui.inner.sig.explore_pending,
        ui.inner.sig.join_pending,
    );
    let shows = {
        let ui = ui.clone();
        move || loaded.get() && !searching.get() && !joining.get() && ui.inner.explore.is_empty()
    };
    let (head_ui, hint_ui, head_shows, hint_shows) =
        (ui.clone(), ui.clone(), shows.clone(), shows.clone());
    // A search that found nothing can be taken back in one click, to the whole directory.
    let (clear_ui, term_ui) = (ui.clone(), ui.clone());
    let searched =
        std::rc::Rc::new(move || shows() && !term_ui.with_state(|s| s.explore.term.is_empty()))
            as std::rc::Rc<dyn Fn() -> bool>;
    let hint_ink = t.text_muted;
    // A container is transparent to the pointer, so the words cover only themselves. They
    // stand where the first room would, under the search: in the middle of a tall list they
    // were far from the words that found nothing.
    boxed(
        Column::new()
            .fill()
            .gap(space::xs())
            .align(Align::Center)
            .justify(Justify::Start)
            .child(Column::new().height(space::l()))
            .child(
                Text::dynamic(move || {
                    if !head_shows() {
                        return String::new();
                    }
                    let term = head_ui.with_state(|s| s.explore.term.clone());
                    if term.is_empty() {
                        head_ui.t("explore.none")
                    } else {
                        head_ui.f("explore.none_for", &[("term", &term)])
                    }
                })
                .size(text::body())
                // Wrapped, as the toolkit draws a one-line dynamic text in the regular face
                // and the line that says what found nothing is the head of the state.
                .wrap(WrapMode::Word)
                .align(schnellui::widgets::TextAlign::Center)
                .bold(),
            )
            .child(
                Text::dynamic(move || {
                    if hint_shows() {
                        hint_ui.t("explore.none_hint")
                    } else {
                        String::new()
                    }
                })
                .size(text::body())
                .wrap(WrapMode::Word)
                .align(schnellui::widgets::TextAlign::Center)
                .reactive_attr(Attribute::Color, move || hint_ink),
            )
            .child(clear_search(clear_ui, searched)),
    )
}

/// The button that drops the search, at the field's end where the search glyph was: as small
/// and as grey as that glyph, so the field's end does not change weight when a search starts.
/// The pointer still has the whole square to hit.
fn clear_button(t: &Theme, name: String, on_click: impl FnMut() + 'static) -> AnyView {
    boxed(
        Stack::new()
            .size(size::ACTION, size::field())
            .child(
                Row::new()
                    .size(size::ACTION, size::field())
                    .justify(Justify::Center)
                    .align(Align::Center)
                    .child(
                        MdIcon::outlined("close", outlined::ICON_CLOSE)
                            .size(size::glyph_small())
                            .color(t.text_muted),
                    ),
            )
            .child(
                super::common::button(name.clone())
                    .icon_only()
                    .tooltip(name)
                    .appearance(schnellui::widgets::ButtonAppearance::Ghost)
                    .width(size::ACTION)
                    .height(size::field())
                    .on_click(on_click),
            ),
    )
}

/// The empty directory's Clear search, while a search found nothing.
fn clear_search(ui: Ui, searched: std::rc::Rc<dyn Fn() -> bool>) -> AnyView {
    let label = ui.t("explore.show_all");
    super::rooms::shown_while(
        super::common::link_action(super::common::button(label))
            .on_click(move || ui.clear_explore_search()),
        move || searched(),
    )
}

/// The disc of a room with no name: the avatar's colors from its id, with the room mark where
/// the initials would be.
fn unnamed_mark(t: &Theme, seed: &str) -> AnyView {
    let edge = size::message_avatar();
    let ink = crate::theme::avatar_ink(t, seed);
    boxed(
        schnellui::widgets::Stack::new()
            .size(edge, edge)
            .child(
                schnellui::widgets::Panel::new()
                    .width(edge)
                    .height(edge)
                    .no_outline()
                    .radius(size::ROUND)
                    .surface(crate::theme::avatar_tint(t, seed)),
            )
            .child(
                Column::new()
                    .size(edge, edge)
                    .align(Align::Center)
                    .justify(schnellui::widgets::Justify::Center)
                    .child(
                        schnellui_icons_md::MdIcon::outlined(
                            "tag",
                            schnellui_icons_md::outlined::ICON_TAG,
                        )
                        .size(size::glyph())
                        .color(ink),
                    ),
            ),
    )
}

fn title(room: &PublicRoom) -> String {
    room.name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .or_else(|| room.alias.clone())
        .unwrap_or_else(|| room.id.as_str().to_owned())
}

fn public_row(ui: &Ui, id: &RoomId) -> AnyView {
    let ui = ui.clone();
    let id = id.clone();
    boxed(themed(move |t| {
        let Some(room) = ui.inner.explore.get(&id) else {
            return boxed(Column::new());
        };
        let name = title(&room);
        // A room with no name and no alias has only its id, which is no title. The Join
        // button keeps the id in its name, so the room stays tellable from the others.
        let shown =
            if room.name.as_deref().is_some_and(|n| !n.trim().is_empty()) || room.alias.is_some() {
                name.clone()
            } else {
                ui.t("explore.unnamed")
            };
        let address = room
            .alias
            .clone()
            .unwrap_or_else(|| room.id.as_str().to_owned());
        let join_ui = ui.clone();
        let joining = ui.inner.sig.join_pending;
        let joined =
            ui.with_state(|s| {
                if s.spaces.iter().any(|x| x.id == room.id) {
                    Some(Command::SelectSpace(room.id.clone()))
                } else if s.rooms.iter().any(|r| {
                    r.id == room.id && matches!(r.membership, gacast_core::Membership::Joined)
                }) {
                    Some(Command::SelectRoom(room.id.clone()))
                } else {
                    None
                }
            });
        let color = t.text_muted;
        // A space and a joined room say so in pills beside the name: the small line under it
        // is easy to miss.
        let mut name_row = Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(Text::new(shown.clone()).size(text::body()).bold());
        if room.is_space {
            name_row = name_row.child(pill(t, t.accent, ui.t("explore.space")));
        }
        if joined.is_some() {
            name_row = name_row.child(pill(t, t.positive, ui.t("explore.joined")));
        } else if ui.with_state(|s| s.rooms.iter().any(|r| r.id == room.id && r.is_invited())) {
            // An invite answers with Accept: the pill says why the button is not Join.
            name_row = name_row.child(pill(t, crate::theme::caution(t), ui.t("explore.invited")));
        } else if room.knock && ui.with_state(|s| s.knocked.contains(&room.id)) {
            // A request that waits is a state, as Joined and Invited are, so it is a pill
            // too. The button at the row's end opens what was sent.
            name_row = name_row.child(pill(t, t.text_muted, ui.t("knock.requested")));
        }
        let mut details = Column::new()
            .gap(space::xs())
            .align(Align::Stretch)
            .child(name_row);
        let kind = ui.t(if room.is_space {
            "explore.space"
        } else {
            "explore.room"
        });
        let members = ui.n("explore.members", room.members, &[]);
        // The pill already says Space, so the line shows the count only. A screen reader
        // gets the kind with it, as the pill is not read.
        details = details.child(with_label(
            Text::new(members.clone())
                .size(text::caption())
                .reactive_attr(Attribute::Color, move || color),
            ui.f("explore.kind", &[("kind", &kind), ("members", &members)]),
        ));
        // A room with no name and no alias: its id is all that says which room it is, so it
        // shows where a topic would, after the count that every row has second.
        if shown != name {
            details = details.child(
                Text::new(name.clone())
                    .size(text::caption())
                    .wrap(WrapMode::Anywhere)
                    .reactive_attr(Attribute::Color, move || color),
            );
        }
        // A room without a topic has no topic line: words there read as a topic of their
        // own, and an empty line left the name off the avatar's middle.
        if let Some(topic) = room.topic.clone().filter(|s| !s.trim().is_empty()) {
            details = details.child(
                Text::new(topic)
                    .size(text::body())
                    .wrap(WrapMode::Word)
                    .reactive_attr(Attribute::Color, move || color),
            );
        }
        let row = Column::new()
            .gap(space::m())
            .align(Align::Stretch)
            // Air above the row, as much as the gap to the rule under it.
            .child(Column::new().height(space::none()))
            .child(
                Row::new()
                    .gap(space::m())
                    .align(Align::Center)
                    // Initials of "Unnamed room" would name nothing: such a room gets the
                    // room mark in its disc instead.
                    .child(if shown == name {
                        super::common::avatar(t, room.id.as_str(), &shown, size::message_avatar())
                    } else {
                        unnamed_mark(t, room.id.as_str())
                    })
                    .child(
                        Flex::new()
                            .grow(GROW)
                            .shrink(SHRINK)
                            .basis(space::none())
                            .min_width(space::none())
                            .child(details),
                    )
                    .child(if let Some(open) = joined {
                        // A room or space the account is in already opens: Join would only
                        // say so. Outlined, a step under Join, so the rows the user is not in
                        // yet stand out.
                        let open_ui = ui.clone();
                        boxed(
                            crate::views::common::button(
                                ui.f("explore.open_named", &[("room", &name)]),
                            )
                            .display(ui.t("explore.open"))
                            .width(crate::theme::button_min())
                            .appearance(schnellui::widgets::ButtonAppearance::Outline)
                            .on_click(move || open_ui.dispatch(open.clone())),
                        )
                    } else if room.knock {
                        knock_button(&ui, &room, &name)
                    } else {
                        boxed(
                            crate::views::common::button(
                                ui.f("home.join_named", &[("room", &name)]),
                            )
                            .display(ui.t("home.join"))
                            .width(crate::theme::button_min())
                            // Outlined, as Join is in a space's list of rooms: a filled Join
                            // on every row competed with Search, the page's one filled
                            // button. The Joined pill tells an Open row from a Join row.
                            .appearance(schnellui::widgets::ButtonAppearance::Outline)
                            .on_click(move || {
                                join_ui.dispatch(Command::Join {
                                    address: address.clone(),
                                });
                            })
                            .reactive_attr(Attribute::Disabled, move || joining.get()),
                        )
                    }),
            )
            .child(Divider::new());
        // The list keeps a strip free for its scrollbar, so the row and the rule under it end
        // before it: Join ends where the rule ends. Air before that strip too: at 628 pixels
        // Join and Open ran up to the bar, which then read as part of the button.
        boxed(
            Pad::insets(EdgeInsets {
                right: space::s(),
                ..EdgeInsets::default()
            })
            .child(row),
        )
    }))
}

/// Ask to join for a room whose join rule is `knock`, Requested once the user asked (the
/// button opens the preview, which says the request waits), or Accept once a member let the
/// user in and the invite waits.
fn knock_button(ui: &Ui, room: &PublicRoom, name: &str) -> AnyView {
    let (asked, invited) = ui.with_state(|s| {
        (
            s.knocked.contains(&room.id),
            s.rooms.iter().any(|r| r.id == room.id && r.is_invited()),
        )
    });
    if invited {
        let (accept_ui, id) = (ui.clone(), room.id.clone());
        let (decline_ui, decline_id) = (ui.clone(), room.id.clone());
        let answering =
            ui.with_state(|s| matches!(s.answering.get(&room.id), Some(a) if a.error.is_none()));
        // Both answers, as the invite has them on Home: Decline outlined, then Accept filled,
        // as Join is.
        return boxed(
            schnellui::widgets::Row::new()
                .gap(space::s())
                .child(
                    crate::views::common::button(ui.f("home.decline_invite", &[("room", &name)]))
                        .display(ui.t("home.decline"))
                        .appearance(schnellui::widgets::ButtonAppearance::Outline)
                        .on_click(move || {
                            decline_ui.dispatch(Command::DeclineInvite {
                                room: decline_id.clone(),
                            });
                        })
                        .reactive_attr(Attribute::Disabled, move || answering),
                )
                .child(
                    crate::views::common::button(ui.f("knock.accept_named", &[("room", &name)]))
                        .display(ui.t("home.accept"))
                        .width(crate::theme::button_min())
                        .on_click(move || {
                            accept_ui.dispatch(Command::AcceptInvite { room: id.clone() });
                        })
                        .reactive_attr(Attribute::Disabled, move || answering),
                ),
        );
    }
    let (label, shown) = if asked {
        (
            ui.f("knock.requested_named", &[("room", &name)]),
            ui.t("knock.view_request"),
        )
    } else {
        (
            ui.f("knock.ask_named", &[("room", &name)]),
            ui.t("knock.ask"),
        )
    };
    let (open_ui, room) = (ui.clone(), room.clone());
    // Ask to join is this room's Join, outlined as Join is. Once asked, the pill beside the
    // name says the request waits, and the button opens what was sent. As plain words in
    // the button's place, "Requested" read as a disabled label.
    boxed(
        crate::views::common::button(label)
            .display(shown)
            .width(crate::theme::button_min())
            .appearance(schnellui::widgets::ButtonAppearance::Outline)
            .on_click(move || open_ui.open_knock(room.clone())),
    )
}

/// `view` ending where the rows of the list end: short of the strip the list keeps free for
/// its scrollbar and the air the rows keep before it (`Ui::explore_name_width` takes both off).
fn beside_gutter(view: impl schnellui::widgets::View) -> AnyView {
    boxed(
        Pad::insets(EdgeInsets {
            right: size::GUTTER + space::s(),
            ..EdgeInsets::default()
        })
        .child(view),
    )
}

/// A small pill of words in a thin tint of `color`, as a member's mark is: the selection's
/// fill made it read as a chosen chip.
pub(super) fn pill(t: &Theme, color: schnellui::scene::Color, words: String) -> AnyView {
    let (fill, ink) = crate::theme::mark_tint(t, color, t.surface);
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
