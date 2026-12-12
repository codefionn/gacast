//! The left rail, in the order SOUL section 4 fixes: homeserver, Direct
//! messages, servers, Explore, Add, then the profile icon at the bottom. The homeserver part is
//! the home entry of the active account, then one entry per other signed-in account. The
//! servers start with the homeserver itself, which lists its spaces and the rooms that are in
//! no space. After it come the spaces the user pinned and the spaces of other homeservers,
//! which drag into another order.

use gacast_core::{Command, space_initials};
use schnellui::a11y::Role;
use schnellui::scene::ComponentRef;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Divider, Flex, Image, Justify, List, Pad,
    Panel, Row, Stack, Text, Theme, ThemeProvider, TooltipSide, View as _, VirtualList,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, row_gap, themed, with_value};
use crate::format::badge_narrow;
use crate::server::{Face, ServerIcon, Symbol};
use crate::theme::{GROW, round, size, space, spine, text};
use crate::ui::{AnyViewRef, HeadKey, TailKey, Ui};

/// The kept reference of the home entry, so the keyboard stays on it when the rail's head is
/// rebuilt for its new count.
pub(crate) const HOME_ENTRY: &str = "home-entry";
pub(crate) const DM_ENTRY: &str = "dm-entry";
pub(crate) const ROOMS_ENTRY: &str = "rooms-entry";

/// What the sidebar entries are called. The e2e tests click by these names.
pub mod names {
    pub const DIRECT_MESSAGES: &str = "Direct messages";
    pub const EXPLORE: &str = "Explore";
    pub const ADD: &str = "Add";
    pub const PROFILE: &str = "Profile";
    /// The homeserver entry is named `Homeserver <host>`.
    pub const HOMESERVER_PREFIX: &str = "Homeserver ";

    /// The home entry's name: the host, and the unread notices when there are some.
    pub fn homeserver(host: &str, unread: u32) -> String {
        match unread {
            0 => format!("{HOMESERVER_PREFIX}{host}"),
            1 => format!("{HOMESERVER_PREFIX}{host}, 1 new notification"),
            n => format!("{HOMESERVER_PREFIX}{host}, {n} new notifications"),
        }
    }

    /// The homeserver among the servers is named `Rooms on <host>`.
    pub const HOMESERVER_ROOMS_PREFIX: &str = "Rooms on ";

    /// The homeserver among the servers: the entry that lists the rooms in no space.
    pub fn homeserver_rooms(host: &str) -> String {
        format!("{HOMESERVER_ROOMS_PREFIX}{host}")
    }

    /// The entry of a signed-in account that is not the active one. A click switches to it.
    pub fn other_account(user: &str, host: &str) -> String {
        format!("Switch to {user} on {host}")
    }
}

/// The outline of a rail entry. A space is a rounded square, and a person, an account and
/// the entries that are neither are circles, so the two kinds are told apart at a glance.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Outline {
    Circle,
    Square,
}

impl Outline {
    fn radius(self) -> f32 {
        match self {
            Outline::Circle => size::icon_radius(),
            Outline::Square => crate::theme::space_radius(),
        }
    }
}

/// A sidebar button. The face decides what it paints, the name and
/// tooltip are always the same full text.
fn rail_button(
    app: &Theme,
    t: &Theme,
    icon: &ServerIcon,
    selected: bool,
    outline: Outline,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    rail_button_kept(app, t, icon, selected, outline, Extra::default(), on_click)
}

/// What makes a server's entry movable with the pointer: `start` runs when a drag of it begins,
/// `drop` when a dragged entry is let go on it.
#[derive(Clone)]
struct Drag {
    start: std::rc::Rc<dyn Fn()>,
    drop: std::rc::Rc<dyn Fn()>,
}

/// What only some rail buttons have: `keep` is the kept reference of the control, so the
/// keyboard stays on it when its region is replaced, and `drag` makes a server's entry movable.
#[derive(Default)]
struct Extra {
    keep: Option<ComponentRef>,
    drag: Option<Drag>,
}

impl Extra {
    fn kept(keep: ComponentRef) -> Self {
        Self {
            keep: Some(keep),
            drag: None,
        }
    }
}

thread_local! {
    /// The server whose entry is being dragged.
    static DRAGGED: std::cell::RefCell<Option<gacast_core::RoomId>> =
        const { std::cell::RefCell::new(None) };
}

/// The palette of the button that takes an entry's clicks. The button paints nothing but its
/// tooltip, the wash under the pointer and the focus ring. A tooltip is filled with the text
/// color, so with the window's text color the rail's tooltips look like every other one, not
/// like a light pill.
fn click_theme(app: &Theme, rail: &Theme, outline: Outline) -> Theme {
    let shaped = match outline {
        Outline::Circle => round(*rail),
        Outline::Square => crate::theme::squared(*rail),
    };
    let mut theme = Theme {
        text: app.text,
        surface: app.surface,
        // The entry's menu opens on the window's card too: its captions and rules take the
        // window's colors. The rail's pale muted ink was 3.5:1 on the light card.
        text_muted: app.text_muted,
        separator: app.separator,
        ..shaped
    };
    // The focus ring is the one every control wears: the rail's accent a gap outside the entry,
    // with its halo, or the layout's own ring color (high contrast's yellow).
    let ring = match app.interactions.focus.border {
        Some(color) if color != app.accent => schnellui::widgets::InteractionStyle::border(color),
        _ => schnellui::widgets::InteractionStyle::border(rail.accent),
    };
    theme.interactions.focus = ring;
    if let Some(button) = theme.component_interactions.button.as_mut() {
        button.focus = ring;
    }
    theme
}

/// The button over a painted face: it paints no face of its own.
fn click_button(
    app: &Theme,
    t: &Theme,
    icon: &ServerIcon,
    outline: Outline,
    selected: bool,
    drag: Option<Drag>,
    on_click: impl FnMut() + 'static,
) -> ThemeProvider {
    let mut button = crate::views::common::button(icon.name.clone());
    if let Some(Drag { start, drop }) = drag {
        button = button
            .on_drag_start(move || start())
            .on_drop(move || drop());
    }
    ThemeProvider::new(
        click_theme(app, t, outline),
        button
            .icon_only()
            .tooltip(icon.tooltip.clone())
            .tooltip_side(TooltipSide::After)
            // Right beside the rail, so the name reads as the icon's. Further out it landed
            // on the room names in the list and read as part of a row.
            .tooltip_gap(space::s())
            .appearance(ButtonAppearance::Ghost)
            .width(size::icon())
            .height(size::icon())
            // Tab enters the rail at the open place.
            .selected(selected)
            .on_click(on_click),
    )
}

/// A rail button whose control carries `keep`, so the keyboard stays on it when its region is
/// replaced by a background event.
fn rail_button_kept(
    app: &Theme,
    t: &Theme,
    icon: &ServerIcon,
    selected: bool,
    outline: Outline,
    extra: Extra,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    let Extra { keep, drag } = extra;
    let indicator = if selected { t.accent } else { t.surface_muted };
    let button: AnyView = match &icon.face {
        Face::Initials(initials) | Face::Person { initials, .. } => {
            // A plate with the letters and the button that takes the clicks on top. No entry
            // has a ring of its own: the plate's fill sets it apart from the strip, and a
            // ring is what the keyboard focus draws. An account has its person's color, so
            // it reads as a person and not as a place.
            let person = matches!(icon.face, Face::Person { .. });
            let (disc, ink) = match (&icon.face, selected) {
                // In the window's colors, as the person's avatar is everywhere else: the
                // rail's dark tint of it looked dim, like a disabled entry. Selected, it keeps
                // its person's color, so Alice is lilac on every screen.
                (Face::Person { seed, .. }, _) => (
                    crate::theme::avatar_tint(app, seed),
                    crate::theme::avatar_ink(app, seed),
                ),
                // Selected, letters lie on a plate in the rail's accent: with the bar at the
                // entry's left that is the mark of the open entry.
                _ if selected => crate::theme::rail_badge(),
                _ => (t.surface, t.text),
            };
            // No ring round the open entry: a ring is what the keyboard's focus draws, and an
            // accent ring for the open entry beside the light ring of focus looked alike. The
            // bar in the strip and the plate's tint mark the open entry.
            let plate = edged(
                t,
                // A person's disc has its own color, which stands off the strip, as does the
                // accent plate.
                person || selected,
                Panel::new()
                    .width(size::icon())
                    .height(size::icon())
                    .radius(outline.radius())
                    .surface(disc),
            );
            let button = with_value(
                click_button(app, t, icon, outline, selected, drag.clone(), on_click),
                initials.clone(),
            );
            boxed(
                Stack::new()
                    .size(size::icon(), size::icon())
                    .child(plate)
                    .child(
                        Column::new()
                            .size(size::icon(), size::icon())
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .child(
                                Text::new(initials.clone())
                                    .size(size::icon_text())
                                    .bold()
                                    .reactive_attr(Attribute::Color, move || ink),
                            ),
                    )
                    .child(match keep {
                        Some(reference) => boxed(AnyViewRef::new(reference, button)),
                        None => boxed(button),
                    }),
            )
        }
        Face::Avatar {
            width,
            height,
            rgba,
        } => {
            // A picture cannot take the selected tint: the bar at its left marks it open,
            // as it does on every entry. A ring round it looked like the keyboard's.
            let face: AnyView = boxed(
                Image::from_rgba(*width, *height, rgba.clone()).size(size::icon(), size::icon()),
            );
            boxed(
                Stack::new()
                    .size(size::icon(), size::icon())
                    .child(face)
                    .child(click_button(
                        app,
                        t,
                        icon,
                        outline,
                        selected,
                        drag.clone(),
                        on_click,
                    )),
            )
        }
        Face::Symbol(symbol) => symbol_face(app, t, icon, *symbol, selected, keep, on_click),
    };
    // The open entry has a pill in the strip at its left, a little shorter than the entry
    // and round at both ends. A space with unread messages has a small dot there instead,
    // so the two marks differ in shape and not only in length.
    boxed(
        Row::new()
            .gap(space::xs())
            .align(Align::Center)
            .child(
                Column::new()
                    .size(space::xs(), size::icon())
                    .justify(Justify::Center)
                    .child(
                        Panel::new()
                            .width(space::xs())
                            .height(crate::theme::rail_bar())
                            .padding(space::none())
                            .radius(space::xs())
                            .no_outline()
                            .surface(indicator),
                    ),
            )
            .child(button),
    )
}

/// A rail plate that is not the open one, with a hairline in the rail's outline color: the
/// plate's fill is a small step off the strip, and the hairline gives its edge 3:1. The
/// keyboard's ring is wider, lighter and stands off the entry, so the two are not alike.
fn edged(t: &Theme, selected: bool, plate: Panel) -> Panel {
    if selected {
        plate.no_outline()
    } else {
        plate.outline(t.outline)
    }
}

/// The Material icon for a rail symbol.
fn md_icon(symbol: Symbol) -> MdIcon {
    match symbol {
        Symbol::Home => MdIcon::outlined("home", outlined::ICON_HOME),
        Symbol::Chat => MdIcon::outlined("chat_bubble", outlined::ICON_CHAT_BUBBLE),
        Symbol::Explore => MdIcon::outlined("explore", outlined::ICON_EXPLORE),
        Symbol::Add => MdIcon::outlined("add", outlined::ICON_ADD),
        Symbol::Servers => MdIcon::outlined("more_horiz", outlined::ICON_MORE_HORIZ),
    }
}

/// A round Material icon: a painted disc, the icon centered on it, and an
/// icon-only ghost button on top that takes the clicks.
fn symbol_face(
    app: &Theme,
    t: &Theme,
    icon: &ServerIcon,
    symbol: Symbol,
    selected: bool,
    keep: Option<ComponentRef>,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    let button = click_button(app, t, icon, Outline::Circle, selected, None, on_click);
    symbol_plate(t, symbol, selected, keep, button)
}

/// A round Material icon like [`symbol_face`] whose click opens `menu` instead.
fn symbol_menu_face(
    app: &Theme,
    t: &Theme,
    icon: &ServerIcon,
    symbol: Symbol,
    selected: bool,
    menu: schnellui::widgets::ContextMenu,
) -> AnyView {
    let menu = menu
        .text_size(text::control())
        .row_height(crate::theme::menu_row());
    let button = ThemeProvider::new(
        click_theme(app, t, Outline::Circle),
        crate::views::common::button(icon.name.clone())
            .icon_only()
            .tooltip(icon.tooltip.clone())
            .tooltip_side(TooltipSide::After)
            .tooltip_gap(space::s())
            .appearance(ButtonAppearance::Ghost)
            .width(size::icon())
            .height(size::icon())
            .selected(selected)
            .menu(menu),
    );
    let face = symbol_plate(t, symbol, selected, None, button);
    // The same strip at its left as every entry, with the bar while a hidden server is open.
    let indicator = if selected { t.accent } else { t.surface_muted };
    boxed(
        Row::new()
            .gap(space::xs())
            .align(Align::Center)
            .child(
                Column::new()
                    .size(space::xs(), size::icon())
                    .justify(Justify::Center)
                    .child(
                        Panel::new()
                            .width(space::xs())
                            .height(crate::theme::rail_bar())
                            .padding(space::none())
                            .radius(space::xs())
                            .no_outline()
                            .surface(indicator),
                    ),
            )
            .child(face),
    )
}

/// The disc of a symbol entry with its glyph, under `button`, which takes the clicks.
fn symbol_plate(
    t: &Theme,
    symbol: Symbol,
    selected: bool,
    keep: Option<ComponentRef>,
    button: ThemeProvider,
) -> AnyView {
    // Home looks like every other entry; open, it has the accent plate and the bar every
    // open entry has.
    let (disc, ink) = if selected {
        crate::theme::rail_badge()
    } else {
        (t.surface, t.text)
    };
    let plate = edged(
        t,
        selected,
        Panel::new()
            .width(size::icon())
            .height(size::icon())
            .radius(size::icon_radius())
            .surface(disc),
    );
    boxed(
        Stack::new()
            .size(size::icon(), size::icon())
            .child(plate)
            .child(
                Pad::all(size::glyph_inset()).child(md_icon(symbol).size(size::glyph()).color(ink)),
            )
            .child(match keep {
                Some(reference) => boxed(crate::ui::AnyViewRef::new(reference, button)),
                None => boxed(button),
            }),
    )
}

fn symbol(name: &str, tooltip: String, symbol: Symbol) -> ServerIcon {
    ServerIcon {
        name: name.to_owned(),
        tooltip,
        face: Face::Symbol(symbol),
    }
}

fn glyph(name: String, face: &str) -> ServerIcon {
    ServerIcon {
        tooltip: name.clone(),
        name,
        face: Face::Initials(face.to_owned()),
    }
}

/// The unread count as a solid pill in the rail's unread red with a bold numeral, the same look as
/// the pill of a room row. It is `size::rail_badge()` high and at least as wide, so one digit
/// sits in a circle. With no count it has no size and no ring. The text keeps the status
/// role, so the count stays in the accessibility tree.
///
/// A ring in the strip's color keeps it apart from the disc it sits on. It looks the same on
/// the open entry, whose plate keeps its own color inside the frame.
fn unread_badge(unread: impl Fn() -> u32 + Clone + 'static) -> AnyView {
    let (fill, ink) = crate::theme::rail_unread();
    let strip = crate::theme::current(|l| l.rail.strip);
    let (count, pad) = (unread.clone(), unread.clone());
    let edge = move || {
        if unread() == 0 {
            space::none()
        } else {
            size::rail_badge()
        }
    };
    boxed(
        Panel::new()
            .padding(size::BADGE_RING)
            .no_outline()
            .radius(size::icon_radius())
            .surface(strip)
            .child(
                Panel::new()
                    .padding(space::none())
                    .no_outline()
                    .radius(size::icon_radius())
                    .surface(fill)
                    .child(
                        Column::new()
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .child(
                                Text::dynamic(move || badge_narrow(count()))
                                    .size(text::caption())
                                    .bold()
                                    .role(Role::Status)
                                    .reactive_attr(Attribute::Color, move || ink),
                            )
                            .reactive_attr(Attribute::MinWidth, edge.clone())
                            .reactive_attr(Attribute::MinHeight, edge),
                    ),
            )
            .reactive_attr(Attribute::Padding, move || {
                if pad() == 0 {
                    space::none()
                } else {
                    size::BADGE_RING
                }
            }),
    )
}

/// The unread dot of a server's entry while `shown` holds: a dot in the rail's badge fill,
/// [`crate::theme::rail_news_dot`] across, ringed in the strip's color, at the top right
/// corner of the entry. It sits on the rim of the entry's plate or picture and ends at the
/// entry's edge, so the server list, which cuts what reaches past it, shows it whole. Ring
/// and dot are pictures: a panel's fill is drawn under a space's picture. Hidden they have no
/// size.
fn news_dot(shown: impl Fn() -> bool + Clone + 'static) -> AnyView {
    let (fill, _) = crate::theme::rail_unread();
    let strip = crate::theme::current(|l| l.rail.strip);
    let dot = crate::theme::rail_news_dot();
    let ringed = crate::theme::rail_news_ringed();
    let picture = |color, edge: f32, shown: Box<dyn Fn() -> bool>| {
        let (rgba, width, height) = crate::pictures::disc(color, edge);
        let shown = std::rc::Rc::new(shown);
        let (wide, high) = (shown.clone(), shown);
        // Only drawn, as the dot it stands for was: a group with no name, not an image, to a
        // screen reader.
        super::common::with_role(
            Image::from_rgba(width, height, rgba)
                .size(edge, edge)
                .reactive_attr(
                    Attribute::Width,
                    move || {
                        if wide() { edge } else { space::none() }
                    },
                )
                .reactive_attr(
                    Attribute::Height,
                    move || {
                        if high() { edge } else { space::none() }
                    },
                ),
            Role::Group,
        )
    };
    boxed(
        Row::new()
            .size(crate::theme::rail_item(), size::icon())
            .justify(Justify::End)
            .align(Align::Start)
            .child(
                // Centred, each picture keeps its own size, which is nothing while hidden.
                Stack::new()
                    .size(ringed, ringed)
                    .justify(Justify::Center)
                    .align(Align::Center)
                    .child(picture(strip, ringed, Box::new(shown.clone())))
                    .child(picture(fill, dot, Box::new(shown))),
            ),
    )
}

/// Puts `badge` in the top right corner of an entry `crate::theme::rail_item_badged()` wide. The row is only a
/// container, so the entry under it still takes the pointer.
fn badge_corner(badge: AnyView) -> AnyView {
    boxed(
        Row::new()
            .size(crate::theme::rail_item_badged(), size::icon())
            .justify(Justify::End)
            .align(Align::Start)
            .child(badge),
    )
}

/// A small icon disc ringed in the rail strip's color at an entry's lower right rim: it hangs
/// a little below the entry so it rims the disc and does not sit on the initials or avatar.
fn rim_mark(t: &Theme, glyph: MdIcon, selected: bool) -> AnyView {
    let strip = crate::theme::current(|l| l.rail.strip);
    let (fill, ink) = if selected {
        crate::theme::rail_badge()
    } else {
        (t.surface, t.text)
    };
    boxed(
        Row::new()
            .size(crate::theme::rail_item_badged(), size::icon() + space::xs())
            .justify(Justify::End)
            .align(Align::End)
            .child(
                Panel::new()
                    .padding(size::BADGE_RING)
                    .no_outline()
                    .radius(size::icon_radius())
                    .surface(strip)
                    .child(
                        Panel::new()
                            .padding(size::HAIRLINE)
                            .no_outline()
                            .radius(size::icon_radius())
                            .surface(fill)
                            .child(glyph.size(size::glyph_small()).color(ink)),
                    ),
            ),
    )
}

/// The mark on another account's entry: a switch glyph on a small disc, ringed in the strip's
/// color like the unread badge, at the entry's lower right.
fn switch_mark(t: &Theme) -> AnyView {
    rim_mark(
        t,
        MdIcon::outlined("swap_horiz", outlined::ICON_SWAP_HORIZ),
        false,
    )
}

/// The mark on the profile entry at the bottom of the rail: a settings gear on a small disc,
/// ringed in the strip's color, so it is clear at a glance that the entry opens Settings.
fn settings_mark(t: &Theme, selected: bool) -> AnyView {
    rim_mark(
        t,
        MdIcon::outlined("settings", outlined::ICON_SETTINGS),
        selected,
    )
}

/// The home entry, Direct messages, and the homeserver as the first server.
pub(crate) fn sidebar_head(ui: &Ui, key: &HeadKey) -> AnyView {
    let ui = ui.clone();
    let key = key.clone();
    boxed(themed(move |app| {
        let t = &spine(*app);
        let host_name = if key.unread == 0 {
            ui.f("rail.homeserver", &[("host", &key.host)])
        } else {
            ui.n(
                "rail.homeserver_unread",
                u64::from(key.unread),
                &[("host", &key.host)],
            )
        };
        let homeserver = symbol(
            &host_name,
            ui.f("rail.tooltip", &[("host", &key.host), ("user", &key.user)]),
            Symbol::Home,
        );
        let dms_name = ui.t("rail.direct_messages");
        let home_ui = ui.clone();
        let dm_ui = ui.clone();
        let rooms_ui = ui.clone();
        // The homeserver is the first server: its rooms are the ones no space holds. With a
        // main space it has that space's name and picture. Without one it looks like a space
        // with no picture, by the first letters of the host.
        let rooms = match &key.main {
            Some(main) => ServerIcon::from_space(main),
            None => ServerIcon {
                name: ui.f("rail.rooms_on", &[("host", &key.host)]),
                tooltip: key.host.clone(),
                face: Face::Initials(space_initials(&key.host)),
            },
        };
        // The other accounts follow the home entry, by the first letters of the user, as the
        // Accounts card on Home shows them. The tooltip has the host and the user in full.
        let mut others = Column::new().gap(space::s()).align(Align::Start);
        for (id, host) in &key.others {
            let icon = ServerIcon {
                name: ui.f("rail.switch_to", &[("user", &id.as_str()), ("host", host)]),
                // The tooltip says what the entry does: the host and the user alone did not
                // tell an account to switch to from one more place.
                tooltip: ui.f("rail.switch_tip", &[("host", host), ("user", &id.as_str())]),
                face: Face::Person {
                    initials: space_initials(
                        id.as_str()
                            .trim_start_matches('@')
                            .split(':')
                            .next()
                            .unwrap_or_default(),
                    ),
                    seed: id.as_str().to_owned(),
                },
            };
            let (switch_ui, id) = (ui.clone(), id.clone());
            // A small switch mark on the entry's lower rim says it is an account to switch
            // to, not one more place.
            others = others.child(
                Stack::new()
                    .size(crate::theme::rail_item_badged(), size::icon())
                    .child(rail_button(
                        app,
                        t,
                        &icon,
                        false,
                        Outline::Circle,
                        move || {
                            switch_ui.dispatch(Command::SwitchAccount(id.clone()));
                        },
                    ))
                    .child(switch_mark(t)),
            );
        }
        // The other accounts stand between two rules, a group of their own between Home and
        // the places of this account: right under Home they read as one more space.
        let (others, accounts_rule): (AnyView, AnyView) = if key.others.is_empty() {
            (super::common::nothing(), super::common::nothing())
        } else {
            (boxed(others), boxed(Divider::new()))
        };
        // The provider hands the rail's palette to the divider.
        boxed(ThemeProvider::new(
            *t,
            Column::new()
                .gap(space::s())
                .align(Align::Start)
                .child(
                    // The badge sits on the rim of the entry's top right, like the DM badge.
                    Stack::new()
                        .size(crate::theme::rail_item_badged(), size::icon())
                        .child(rail_button_kept(
                            app,
                            t,
                            &homeserver,
                            key.home,
                            Outline::Circle,
                            Extra::kept(ui.kept_ref(HOME_ENTRY)),
                            move || home_ui.open_home(),
                        ))
                        .child(badge_corner(unread_badge({
                            let unread = ui.inner.sig.notices_unread;
                            move || unread.get()
                        }))),
                )
                .child(accounts_rule)
                .child(others)
                .child(Divider::new())
                .child(
                    // The badge sits on the rim of the button's top right.
                    Stack::new()
                        .size(crate::theme::rail_item_badged(), size::icon())
                        .child(rail_button_kept(
                            app,
                            t,
                            &symbol(&dms_name, dms_name.clone(), Symbol::Chat),
                            key.dms_selected,
                            Outline::Circle,
                            Extra::kept(ui.kept_ref(DM_ENTRY)),
                            move || dm_ui.open_dms(),
                        ))
                        .child(badge_corner(unread_badge({
                            let unread = ui.inner.sig.dm_unread;
                            move || unread.get()
                        }))),
                )
                .child(rail_button_kept(
                    app,
                    t,
                    &rooms,
                    key.rooms_selected,
                    // The homeserver is the first server, so it has the shape of a space.
                    Outline::Square,
                    Extra::kept(ui.kept_ref(ROOMS_ENTRY)),
                    move || rooms_ui.dispatch(Command::SelectHomeserver),
                )),
        ))
    }))
}

/// The hidden servers while there are some, Explore, Add and the profile icon.
pub(crate) fn sidebar_tail(ui: &Ui, key: &TailKey) -> AnyView {
    let ui = ui.clone();
    let key = key.clone();
    boxed(themed(move |app| {
        let t = &spine(*app);
        let (explore_ui, add_ui, profile_ui) = (ui.clone(), ui.clone(), ui.clone());
        let (explore_name, add_name) = (ui.t("rail.explore"), ui.t("rail.add"));
        // The name stays "Profile". The tooltip says where the button leads and whose it is.
        let mut profile = glyph(ui.t("rail.profile"), &space_initials(&key.initials_of));
        profile.tooltip = ui.f("rail.profile_tip", &[("account", &key.initials_of)]);
        if let Some(thumb) = &key.avatar {
            // The own picture, once the server confirmed one, in the circle of a person. Cut
            // at the rail's largest size, as a space's picture is, so the edge stays smooth.
            let edge = crate::server::RAIL_PICTURE;
            let (rgba, width, height) = crate::pictures::rounded(
                &thumb.rgba,
                (thumb.width, thumb.height),
                (edge, edge),
                edge * crate::server::PERSON_CORNER,
            );
            profile.face = Face::Avatar {
                width,
                height,
                rgba,
            };
        } else if !key.account.is_empty() {
            // The active account in its person's color, as the other accounts' entries are.
            profile.face = Face::Person {
                initials: space_initials(&key.initials_of),
                seed: key.account.clone(),
            };
        }
        // The servers left out as empty servers, in a menu above Explore. Only while there
        // are some.
        let hidden: AnyView = if key.hidden.is_empty() {
            super::common::nothing()
        } else {
            use schnellui::widgets::{ContextMenu, ContextMenuItem};
            let name = ui.n("rail.hidden_servers", key.hidden.len() as u64, &[]);
            let mut menu =
                ContextMenu::new().item(ContextMenuItem::heading(ui.t("rail.hidden_heading")));
            for (id, server) in &key.hidden {
                let (pick_ui, id) = (ui.clone(), id.clone());
                let open = key.hidden_open.as_ref() == Some(&id);
                menu = menu.item(
                    ContextMenuItem::new(server.clone())
                        .selected(open)
                        .on_select(move || pick_ui.dispatch(Command::SelectSpace(id.clone()))),
                );
            }
            symbol_menu_face(
                app,
                t,
                &symbol(&name, name.clone(), Symbol::Servers),
                Symbol::Servers,
                key.hidden_open.is_some(),
                menu,
            )
        };
        boxed(
            Column::new()
                .gap(space::s())
                .align(Align::Start)
                .child(hidden)
                .child(rail_button(
                    app,
                    t,
                    &symbol(&explore_name, explore_name.clone(), Symbol::Explore),
                    key.explore,
                    Outline::Circle,
                    move || explore_ui.dispatch(Command::OpenExplore),
                ))
                .child(rail_button(
                    app,
                    t,
                    &symbol(&add_name, add_name.clone(), Symbol::Add),
                    // The dialog it opens is no place, so "+" is never the selected entry:
                    // with it lit the rail showed two selections behind the dialog.
                    false,
                    Outline::Circle,
                    move || add_ui.open_add(),
                ))
                .child(
                    // A small settings gear on the entry's lower rim shows at first glance
                    // that the profile icon is where Settings live.
                    // A right click opens the quick settings. Its kept reference lets the open
                    // menu stay when a slider's move builds the tail again.
                    Stack::new()
                        .size(crate::theme::rail_item_badged(), size::icon())
                        .child(AnyViewRef::new(
                            ui.kept_ref(QUICK_MENU),
                            schnellui::widgets::DragSource::new(profile.name.clone())
                                .child(rail_button(
                                    app,
                                    t,
                                    &profile,
                                    key.profile,
                                    Outline::Circle,
                                    move || {
                                        profile_ui.dispatch(Command::OpenProfile);
                                    },
                                ))
                                .context_menu(quick_menu(&ui, &key.quick)),
                        ))
                        .child(settings_mark(t, key.profile)),
                ),
        )
    }))
}

/// The kept reference of the profile entry with its quick settings.
const QUICK_MENU: &str = "rail-quick-settings";

/// The quick settings of the profile entry: the status, the microphone and the speakers with
/// their volumes, the accounts, and the way to all settings.
fn quick_menu(ui: &Ui, q: &crate::ui::QuickKey) -> schnellui::widgets::ContextMenu {
    use gacast_core::AudioSettings;
    use gacast_core::PresenceKind;
    use schnellui::widgets::{ContextMenu, ContextMenuItem};
    let title = ui.t("quick.title");
    let mut menu = ContextMenu::new()
        .spaced(true)
        .min_width(crate::theme::volume_menu_w())
        .name(title)
        .text_size(text::control())
        .row_height(crate::theme::menu_row());
    if let Some(now) = q.presence {
        menu = menu.item(ContextMenuItem::heading(ui.t("account.status")));
        for kind in [
            PresenceKind::Online,
            PresenceKind::Unavailable,
            PresenceKind::Offline,
        ] {
            // As on the Account page: the choice only changes what others see.
            let label = if kind == PresenceKind::Offline {
                ui.t("account.status_offline")
            } else {
                ui.m(&kind.message())
            };
            let pick_ui = ui.clone();
            menu = menu.item(
                ContextMenuItem::new(label)
                    .selected(kind == now)
                    .on_select(move || pick_ui.dispatch(Command::SetPresence(kind))),
            );
        }
        menu = menu.item(ContextMenuItem::separator());
    }
    let end = |level: u16| {
        ui.f(
            "call.level_percent",
            &[("percent", &ui.number(f32::from(level)))],
        )
    };
    let level = |label: String, percent: u16, command: fn(u16) -> Command| {
        let set_ui = ui.clone();
        ContextMenuItem::slider(
            label,
            f32::from(percent),
            f32::from(AudioSettings::MIN_LEVEL),
            f32::from(AudioSettings::MAX_LEVEL),
        )
        .step(f32::from(AudioSettings::LEVEL_STEP))
        .ends(end(AudioSettings::MIN_LEVEL), end(AudioSettings::MAX_LEVEL))
        .on_change(move |v| set_ui.dispatch(command(v.round() as u16)))
    };
    let devices = |mut menu: ContextMenu,
                   list: &[String],
                   chosen: Option<&str>,
                   none: &str,
                   command: fn(String) -> Command| {
        if list.is_empty() {
            return menu.item(ContextMenuItem::new(ui.t(none)).enabled(false));
        }
        for device in list {
            let on = chosen == Some(device.as_str());
            let (pick_ui, pick) = (ui.clone(), device.clone());
            menu = menu.item(
                ContextMenuItem::new(super::calls::short(device))
                    .selected(on)
                    .on_select(move || {
                        if !on {
                            pick_ui.dispatch(command(pick.clone()));
                        }
                    }),
            );
        }
        menu
    };
    menu = menu.item(ContextMenuItem::heading(ui.t("call.microphone")));
    menu = devices(
        menu,
        &q.inputs,
        q.input.as_deref(),
        "call.no_microphone",
        Command::SelectAudioInput,
    );
    menu = menu
        .item(level(
            ui.t("call.mic_level"),
            q.input_level,
            Command::SetInputLevel,
        ))
        .item(ContextMenuItem::separator())
        .item(ContextMenuItem::heading(ui.t("call.speakers")));
    menu = devices(
        menu,
        &q.outputs,
        q.output.as_deref(),
        "call.no_speakers",
        Command::SelectAudioOutput,
    );
    menu = menu.item(level(
        ui.t("call.speakers_level"),
        q.output_level,
        Command::SetOutputLevel,
    ));
    if q.accounts.len() > 1 {
        menu = menu
            .item(ContextMenuItem::separator())
            .item(ContextMenuItem::heading(ui.t("home.accounts")));
        for (id, host, active) in &q.accounts {
            let (switch_ui, id) = (ui.clone(), id.clone());
            let active = *active;
            menu = menu.item(
                ContextMenuItem::new(
                    ui.f("quick.account", &[("user", &id.as_str()), ("host", host)]),
                )
                .selected(active)
                .on_select(move || {
                    if !active {
                        switch_ui.dispatch(Command::SwitchAccount(id.clone()));
                    }
                }),
            );
        }
    }
    let open_ui = ui.clone();
    menu.item(ContextMenuItem::separator()).item(
        ContextMenuItem::new(ui.t("quick.all_settings"))
            .on_select(move || open_ui.dispatch(Command::OpenProfile)),
    )
}

/// The whole rail: head, the patched server list, tail.
pub(super) fn sidebar(
    ui: &Ui,
    t: &Theme,
    head: (ComponentRef, HeadKey),
    tail: (ComponentRef, TailKey),
) -> AnyView {
    let app = *t;
    let t = &spine(*t);
    let rail = Panel::new()
        .width(size::sidebar())
        .padding(space::xs())
        .no_outline()
        .surface(t.surface_muted)
        .child(
            // One Tab stop for the whole rail: Tab enters at the open place, and the
            // arrow keys move between the entries.
            List::new()
                .fill()
                .gap(space::s())
                .align(Align::Start)
                // Room above the first entry, so its focus ring is inside the window.
                .child(Column::new().height(space::none()))
                .child(AnyViewRef::new(head.0, sidebar_head(ui, &head.1)))
                .child(
                    // In the rail's own colors, so the bar is a dark groove on the dark rail.
                    Flex::new()
                        .grow(GROW)
                        .child(schnellui::widgets::ThemeProvider::new(
                            *t,
                            // A short window cuts the list: it fades at the cut, as every scroll
                            // area does, so a half entry reads as more to scroll to and not as
                            // clipped. No bar: the rail has no strip for one, and its thumb
                            // stood on the seam between the rail and the list like a stray
                            // line. The wheel scrolls the rail as it does any list.
                            VirtualList::new(ui.inner.servers.controller(), server_row(ui))
                                .label(ui.t("rail.servers"))
                                .edge_fade(t.surface_muted, crate::theme::rail_fade()),
                        )),
                )
                // A rule over Explore, as under Home: the spaces between the two rules are
                // the part that scrolls, and a cut entry ends at a line, not at a button.
                .child(schnellui::widgets::ThemeProvider::new(*t, Divider::new()))
                .child(AnyViewRef::new(tail.0, sidebar_tail(ui, &tail.1)))
                // As much room under the last entry as over the first.
                .child(Column::new().height(space::none())),
        );
    // Where the rail is hardly a step off the room list beside it, as in a dark layout, a
    // rule at its right edge keeps the two apart, as the list has one where it meets the page.
    if schnellui::widgets::contrast_ratio(t.surface_muted, crate::theme::list_surface(&app))
        < crate::theme::RAIL_STEP
    {
        boxed(
            Row::new().align(Align::Stretch).child(rail).child(
                Panel::new()
                    .width(size::RULE)
                    .padding(space::none())
                    .radius(space::none())
                    .no_outline()
                    .surface(app.separator),
            ),
        )
    } else {
        boxed(rail)
    }
}

fn server_row(ui: &Ui) -> impl FnMut(&gacast_core::RoomId) -> AnyView + 'static {
    let ui = ui.clone();
    move |key| {
        let ui = ui.clone();
        let key = key.clone();
        boxed(themed(move |app| {
            let t = &spine(*app);
            match ui.inner.servers.get(&key) {
                Some(space) => {
                    let icon = ServerIcon::from_space(&space);
                    let selected = ui.selected_space().as_ref() == Some(&space.id);
                    let id = space.id.clone();
                    let click_ui = ui.clone();
                    // The entry moves with the pointer: dragged onto another server's entry it
                    // takes that one's place. Its menu does the same for the keyboard, and
                    // takes a pinned space off the sidebar.
                    let drag = {
                        let (from, to, drop_ui) = (space.id.clone(), space.id.clone(), ui.clone());
                        Drag {
                            start: std::rc::Rc::new(move || {
                                DRAGGED.with(|d| *d.borrow_mut() = Some(from.clone()));
                            }),
                            drop: std::rc::Rc::new(move || {
                                let dragged = DRAGGED.with(|d| d.borrow_mut().take());
                                if let Some(dragged) = dragged.filter(|d| *d != to) {
                                    drop_ui.dispatch(Command::MoveSpace {
                                        space: dragged,
                                        target: to.clone(),
                                        order: Vec::new(),
                                    });
                                }
                            }),
                        }
                    };
                    let menu = server_menu(&ui, &space, &icon.name);
                    // A space whose rooms have unread messages has a dot at its entry's top
                    // right corner, ringed in the strip's color as the count of Direct
                    // messages is, in the same fill: an unread mark, not a piece of the open
                    // entry's bar. A small light dot in the strip beside the entry was hard to
                    // see and stood in the bar's column. The open space has its bar instead;
                    // its rooms show their counts in the list beside it.
                    let (unread, space_id) = (ui.inner.sig.space_unread, space.id.clone());
                    let has_news = move || {
                        !selected && unread.with(|all| all.iter().any(|(id, _)| *id == space_id))
                    };
                    let dot = news_dot(has_news);
                    // The same gap the entries above and below the list keep.
                    boxed(
                        row_gap(space::s()).child(
                            Stack::new()
                                .size(crate::theme::rail_item(), size::icon())
                                .child(
                                    // A right click on the entry opens its menu, and so does
                                    // the menu key on the button inside.
                                    schnellui::widgets::DragSource::new(icon.name.clone())
                                        .child(rail_button_kept(
                                            app,
                                            t,
                                            &icon,
                                            selected,
                                            Outline::Square,
                                            Extra {
                                                keep: None,
                                                drag: Some(drag),
                                            },
                                            move || {
                                                click_ui.dispatch(Command::SelectSpace(id.clone()));
                                            },
                                        ))
                                        .context_menu(menu),
                                )
                                .child(dot),
                        ),
                    )
                }
                None => boxed(Column::new()),
            }
        }))
    }
}

/// The menu of a server's entry: what every space's menu has, with Move up and Move down in
/// its group about the sidebar, beside the pin. Only a space the user pinned can be taken off
/// the sidebar.
fn server_menu(ui: &Ui, space: &gacast_core::Space, name: &str) -> schnellui::widgets::ContextMenu {
    use schnellui::widgets::{ContextMenu, ContextMenuItem};
    // The neighbour is looked up when the entry is picked: the row is not built again when
    // another server moves.
    let step = |words: &str, by: isize| {
        let (move_ui, id) = (ui.clone(), space.id.clone());
        ContextMenuItem::new(ui.t(words)).on_select(move || {
            let servers = move_ui.inner.servers.values();
            let target = servers
                .iter()
                .position(|s| s.id == id)
                .and_then(|at| at.checked_add_signed(by))
                .and_then(|at| servers.get(at));
            if let Some(target) = target {
                move_ui.dispatch(Command::MoveSpace {
                    space: id.clone(),
                    target: target.id.clone(),
                    order: Vec::new(),
                });
            }
        })
    };
    let mut menu = ContextMenu::new()
        .text_size(text::control())
        .row_height(crate::theme::menu_row())
        .item(ContextMenuItem::heading(name.to_owned()));
    let pinned = ui
        .with_state(|s| gacast_core::is_pinned_space(s, &space.id))
        .then_some(true);
    let about = super::rooms::SpaceMenu {
        can_add: space.can_add_children,
        can_invite: space.can_invite,
        pinned,
        mode: ui.with_state(|s| gacast_core::space_mode(s, &space.id)),
    };
    // A sub-space goes where its parent goes: it has no place of its own to move to.
    let moves = if ui.with_state(|s| gacast_core::is_sub_space(s, &space.id)) {
        Vec::new()
    } else {
        vec![step("spaces.move_up", -1), step("spaces.move_down", 1)]
    };
    for item in super::rooms::space_items(ui, &space.id, name, about, moves) {
        menu = menu.item(item);
    }
    menu
}
