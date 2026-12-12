//! Settings: a vertical tab list on the left and the page of the selected tab on the right.
//! Only the page scrolls. Under `theme::settings_tabs_fold()` each entry is its icon over a
//! small label.

use gacast_core::{Account, Command, SyncMode, UpdateState, UpdateStatus};
use schnellui::a11y::Role;
use schnellui::layout::EdgeInsets;
use schnellui::scene::ComponentRef;
use schnellui::widgets::{
    Align, AnyView, Attribute, Button, ButtonAppearance, Column, Divider, Flex, Justify, Pad,
    Panel, Responsive, ResponsiveQuery, Row, Scroll, Spacer, Stack, Tab, TabAppearance, Text,
    Theme, ThemeProvider, View, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    Choice, boxed, error_line, muted, muted_wrapped, radio_list_keyed, settings_card, status_line,
    themed, titled, with_label, with_role,
};
use super::{calls, changelog, extensions, licenses, profile};
use crate::i18n::{self, Language};
use crate::theme::{GROW, Layout, LayoutId, SHRINK, SizeId, dark, size, space, tab_inset, text};
use crate::ui::{
    AnyViewRef, LayoutAsk, LayoutChoice, LayoutNote, LogNote, NAV_BACK, NAV_FORWARD, NavKey,
    SettingsTab, Ui,
};
use strum::IntoEnumIterator as _;

/// Names the tests click and read.
pub mod names {
    /// The tab list's accessible name.
    pub const TABS: &str = "Settings";
    /// The switch of "Send typing notifications".
    pub const SEND_TYPING: &str = "Send typing notifications";
    /// The switch of "Show link previews".
    pub const LINK_PREVIEWS: &str = "Show link previews";
    pub const VOICE_FIRST: &str = "Voice rooms above chat rooms";
    pub const SUB_SPACES: &str = "Show sub-spaces";
    pub const EMPTY_SERVERS: &str = "Show empty servers";
    pub const PEER_VERIFICATION: &str = "Verify with other people";
    pub const ROOM_CHANGES: &str = "Show other room changes";
    /// The switch of the Autostart card.
    pub const AUTOSTART: &str = "Start gacast when I sign in";
    /// The switch of "Show notifications".
    pub const NOTIFICATIONS: &str = "Show notifications";
    /// The switch of "Show message content" in notifications.
    pub const NOTIFICATION_CONTENT: &str = "Show message content";
    /// The switch of "Call notifications": the ring and notification of a call.
    pub const CALL_NOTIFICATIONS: &str = "Call notifications";
    /// The page's scroll area.
    pub const PAGE: &str = "Settings details";
    /// The button of the Setup card in General.
    pub const RUN_SETUP: &str = "Run setup again";
    /// The buttons and switches of the Updates card in General.
    pub const CHECK_UPDATES: &str = "Check for updates now";
    pub const INSTALL_UPDATE: &str = "Install the update";
    pub const RELEASE_PAGE: &str = "Open the release page";
    pub const UPDATE_CHECK: &str = "Check for updates automatically";
    pub const UPDATE_AUTO: &str = "Install updates automatically";
    /// The buttons in front of the breadcrumb.
    pub const BACK: &str = "Go back";
    pub const FORWARD: &str = "Go forward";
    /// The first crumb of the breadcrumb.
    pub const ROOT: &str = "Settings";
    /// The button at the right end of the breadcrumb bar that leaves Settings.
    pub const CLOSE: &str = "Close settings";
}

impl SettingsTab {
    /// The page title.
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            SettingsTab::General => "General",
            SettingsTab::Account => profile::names::TITLE,
            SettingsTab::Security => "Security",
            SettingsTab::Lock => "App lock",
            SettingsTab::Notifications => super::notifications::names::PAGE,
            SettingsTab::Audio => calls::names::PAGE,
            SettingsTab::Extensions => extensions::names::TITLE,
            SettingsTab::Logs => "Logs",
            SettingsTab::Changelog => changelog::names::TITLE,
            SettingsTab::Licenses => licenses::names::TITLE,
        }
    }

    fn icon(self) -> MdIcon {
        match self {
            SettingsTab::General => MdIcon::outlined("tune", outlined::ICON_TUNE),
            SettingsTab::Account => MdIcon::outlined("person", outlined::ICON_PERSON),
            SettingsTab::Security => MdIcon::outlined("shield", outlined::ICON_SHIELD),
            SettingsTab::Lock => MdIcon::outlined("lock", outlined::ICON_LOCK),
            SettingsTab::Notifications => {
                MdIcon::outlined("notifications", outlined::ICON_NOTIFICATIONS)
            }
            SettingsTab::Audio => MdIcon::outlined("graphic_eq", outlined::ICON_GRAPHIC_EQ),
            SettingsTab::Extensions => MdIcon::outlined("extension", outlined::ICON_EXTENSION),
            SettingsTab::Logs => MdIcon::outlined("article", outlined::ICON_ARTICLE),
            SettingsTab::Changelog => MdIcon::outlined("history", outlined::ICON_HISTORY),
            SettingsTab::Licenses => MdIcon::outlined("gavel", outlined::ICON_GAVEL),
        }
    }
}

/// A spacer that gives the entry the width of the window's mode: the wide list or the icons.
fn width_of(width: f32, query: ResponsiveQuery) -> AnyView {
    boxed(
        Responsive::new(query).child(Panel::new().width(width).height(space::none()).no_outline()),
    )
}

/// One entry of the list. It is one real tab in both modes, so the keyboard, the roving focus
/// and the focus ref always meet the tab that shows. Two spacers give it the width of the mode
/// that applies and the other takes no room. The icon and, when wide, the label lie over the
/// tab, which paints nothing of its own. Narrow, the tab's accessible name is its label.
fn entry(
    ui: &Ui,
    t: &Theme,
    tab: SettingsTab,
    selected: SettingsTab,
    focus: Option<ComponentRef>,
    in_list: bool,
) -> AnyView {
    let pick = ui.clone();
    let on = tab == selected;
    // The text color, selected or not, as a selected room row has it: the fill and the bar
    // mark the selection.
    let ink = t.text;
    // In the list column the tab is as wide as a room row at every window width, so it is
    // always the wide one.
    let wide = if in_list {
        ResponsiveQuery::viewport()
    } else {
        ResponsiveQuery::viewport().min_width(crate::theme::settings_tabs_fold())
    };
    let narrow = ResponsiveQuery::viewport().max_width(crate::theme::settings_tabs_folded());
    let label = ui.tab_label(tab);
    // The narrow strip shows the tab's own label where it fits on one line: a shorter word
    // there ("Alerts" for Notifications) named the page otherwise than the bar over it. A
    // label too long for one line ("Audio and calls", German compounds) uses the short form
    // in the catalog, so every entry of the strip is one line high and the icons keep one
    // rhythm.
    let fits = |words: &str| words.chars().count() <= crate::theme::NAV_WORD;
    let short = match tab {
        _ if fits(&label) => label.clone(),
        SettingsTab::Audio => ui.t("settings.tab_short.audio"),
        SettingsTab::Notifications => ui.t("settings.tab_short.notifications"),
        SettingsTab::Extensions => ui.t("settings.tab_short.extensions"),
        SettingsTab::Changelog => ui.t("settings.tab_short.changelog"),
        _ => label.clone(),
    };
    // The narrow strip may show a short form of the label ("Audio" for Audio and calls), so
    // there the tooltip names the page in full.
    let view = Tab::new(label.clone())
        .tooltip(label.clone())
        .tooltip_when(narrow)
        .display("")
        .appearance(TabAppearance::Navigation)
        // The selection fill lies under the icon and label, so the tab paints none of its own.
        .selected_fill(crate::theme::CLEAR)
        .selected(on)
        .min_height(size::tab())
        .padding_h(tab_inset())
        .on_select(move || pick.select_settings_tab(tab));
    let view: AnyView = match focus {
        Some(reference) if on => boxed(AnyViewRef::new(reference, view)),
        _ => boxed(view),
    };
    boxed(
        Column::new()
            .align(Align::Stretch)
            .child(if in_list {
                Row::new().child(width_of(crate::theme::tab_in_list(), wide))
            } else {
                Row::new()
                    .child(width_of(size::settings_tabs(), wide))
                    .child(width_of(crate::theme::settings_tabs_words(), narrow))
            })
            .child({
                // The selected entry has the fill of a selected room row, so the two lists
                // show one selection; a dark one lifted until it reads on the tabs' ground.
                let mut stack = Stack::new().min_height(size::tab());
                if on {
                    let ground = if in_list {
                        crate::theme::list_surface(t)
                    } else {
                        t.page
                    };
                    let plate = Panel::new()
                        .radius(size::ROW_RADIUS)
                        .surface(crate::theme::nav_plate(t, ground));
                    // Where the fill is hardly a step off the list, an accent edge holds
                    // the selection, as on the room list.
                    let plate = match crate::theme::selected_row_edge(t) {
                        Some(edge) => plate
                            .outline(edge)
                            .frame(crate::theme::selected_edge_width(t)),
                        None => plate.no_outline(),
                    };
                    stack = stack.child(plate);
                }
                let marks = Row::new().align(Align::Center).child(
                    Responsive::new(wide).child(
                        Pad::all(tab_inset()).child(
                            Row::new()
                                .gap(space::s())
                                .align(Align::Center)
                                .child(tab.icon().size(size::glyph()).color(ink))
                                .child(
                                    Text::new(label.clone())
                                        .size(text::body())
                                        .reactive_attr(Attribute::Color, move || ink),
                                ),
                        ),
                    ),
                );
                // The narrow strip, under `theme::settings_tabs_fold()`: the icon over its
                // label in small letters, wrapped at its spaces. A label that wraps makes the
                // entry taller.
                let marks = if in_list {
                    marks
                } else {
                    marks.child(
                        Responsive::new(narrow).child(
                            Column::new()
                                .width(crate::theme::settings_tabs_words())
                                .min_height(size::tab())
                                .align(Align::Center)
                                .justify(Justify::Center)
                                // A little air over the icon and under the words, so a
                                // label on two lines does not touch the pill's edges.
                                .child(Column::new().height(crate::theme::settings_tab_air()))
                                .child(tab.icon().size(size::glyph_nav()).color(ink))
                                .child(
                                    // Each line is centred under the icon.
                                    // The words keep clear of the pill's edges
                                    // and of the selected tab's bar at its left:
                                    // a little room on each side, and the bar's
                                    // width once more, so no letter touches it.
                                    Column::new()
                                        .width(
                                            crate::theme::settings_tabs_words()
                                                - space::xs()
                                                - space::xs()
                                                - space::xs(),
                                        )
                                        .align(Align::Center)
                                        .child(
                                            Text::new(short)
                                                .size(text::caption())
                                                .wrap(WrapMode::Word)
                                                .align(schnellui::widgets::TextAlign::Center)
                                                .reactive_attr(Attribute::Color, move || ink),
                                        ),
                                )
                                .child(Column::new().height(crate::theme::settings_tab_air())),
                        ),
                    )
                };
                // The icon and label lie under the tab, so the pointer reaches the tab
                // whatever it meets. The tab's own wash is translucent.
                stack.child(marks).child(view)
            }),
    )
}

/// The tab list, with the tab that is selected now. `focus` names the selected tab's entry, so a
/// replacement of the list can hand the keyboard back to that tab.
pub(crate) fn tabs(ui: &Ui, selected: SettingsTab, focus: Option<ComponentRef>) -> AnyView {
    let ui = ui.clone();
    let in_list = ui.settings_tabs_in_list();
    boxed(themed(move |t| {
        let mut column = Column::new().gap(space::xs()).align(Align::Start);
        for id in SettingsTab::ALL {
            if id == SettingsTab::Extensions && !ui.extensions_available() {
                continue;
            }
            column = column.child(entry(&ui, t, id, selected, focus, in_list));
        }
        boxed(with_label(
            with_role(column, Role::TabList),
            ui.t("settings.tabs"),
        ))
    }))
}

/// The group key of the Language radio list. It is the same in every language, so the radio of
/// the chosen language keeps the keyboard when the window is rebuilt in it.
pub(super) const LANGUAGE_GROUP: &str = "language";

/// What each radio of the Language list is called, which is what it shows. Each language is
/// written in that language. System names the language the system resolves to.
pub(crate) fn language_choices(ui: &Ui) -> Vec<(Language, String)> {
    let system = i18n::resolve(Language::System, ui.inner.system_locale.borrow().as_deref());
    let system_name = i18n::text(&system, &format!("language.{}", system.language()));
    Language::ALL
        .into_iter()
        .map(|language| {
            let name = match language {
                Language::System => ui.f("language.system", &[("language", &system_name)]),
                Language::En => ui.t("language.en"),
                Language::De => ui.t("language.de"),
            };
            (language, name)
        })
        .collect()
}

/// The kept reference of the radio of `language`.
pub(crate) fn language_focus(ui: &Ui, language: Language) -> String {
    let name = language_choices(ui)
        .into_iter()
        .find_map(|(choice, name)| (choice == language).then_some(name))
        .unwrap_or_default();
    format!("{LANGUAGE_GROUP}/{name}")
}

/// The Language card of General: one radio per choice.
fn language_card(ui: &Ui, t: &Theme) -> AnyView {
    let chosen = ui.language();
    let choices = language_choices(ui)
        .into_iter()
        .map(|(language, name)| {
            let pick_ui = ui.clone();
            Choice {
                swatch: None,
                split: false,
                label: name.clone(),
                name,
                detail: (language == crate::i18n::Language::System)
                    .then(|| ui.t("language.system_hint")),
                on: language == chosen,
                pick: Box::new(move || pick_ui.choose_language(language)),
            }
        })
        .collect();
    let title = ui.t("settings.language.title");
    settings_card(
        t,
        title.clone(),
        ui.t("settings.language.about"),
        radio_list_keyed(ui, t, LANGUAGE_GROUP, &title, true, choices),
    )
}

/// The Typing card of General: whether the composer tells others the user is typing.
fn typing_card(ui: &Ui, t: &Theme) -> AnyView {
    let on = ui.with_state(|s| s.send_typing);
    let name = ui.t("settings.typing.send");
    let toggle_ui = ui.clone();
    let switch = AnyViewRef::new(
        ui.kept_ref(names::SEND_TYPING),
        with_label(
            schnellui::widgets::Switch::new(on)
                .on_toggle(move |v| toggle_ui.dispatch(Command::SetSendTyping(v))),
            name.clone(),
        ),
    );
    let body = Row::new()
        .gap(space::m())
        .align(Align::Center)
        .child(switch)
        .child(Text::new(name).size(text::body()).bold());
    settings_card(
        t,
        ui.t("settings.typing.title"),
        ui.t("settings.typing.about"),
        boxed(body),
    )
}

/// The Link previews card of General: whether messages in unencrypted rooms show a card for
/// their first link. Off by default, since the homeserver fetches the page.
fn link_previews_card(ui: &Ui, t: &Theme) -> AnyView {
    let on = ui.with_state(|s| s.link_previews);
    let name = ui.t("settings.link_previews.show");
    let toggle_ui = ui.clone();
    let switch = AnyViewRef::new(
        ui.kept_ref(names::LINK_PREVIEWS),
        with_label(
            schnellui::widgets::Switch::new(on)
                .on_toggle(move |v| toggle_ui.dispatch(Command::SetLinkPreviews(v))),
            name.clone(),
        ),
    );
    let body = Row::new()
        .gap(space::m())
        .align(Align::Center)
        .child(switch)
        .child(Text::new(name).size(text::body()).bold());
    settings_card(
        t,
        ui.t("settings.link_previews.title"),
        ui.t("settings.link_previews.about"),
        boxed(body),
    )
}

/// The Room list card of General: whether the voice rooms come before the rooms for chat.
fn room_list_card(ui: &Ui, t: &Theme) -> AnyView {
    let groups = ui.with_state(|s| s.room_groups);
    let name = ui.t("settings.room_list.voice_first");
    let toggle_ui = ui.clone();
    let switch = AnyViewRef::new(
        ui.kept_ref(names::VOICE_FIRST),
        with_label(
            schnellui::widgets::Switch::new(groups.voice_first).on_toggle(move |v| {
                let groups = toggle_ui.with_state(|s| s.room_groups);
                toggle_ui.set_room_groups(gacast_core::RoomGroups {
                    voice_first: v,
                    ..groups
                });
            }),
            name.clone(),
        ),
    );
    let body = Row::new()
        .gap(space::m())
        .align(Align::Center)
        .child(switch)
        .child(Text::new(name).size(text::body()).bold());
    settings_card(
        t,
        ui.t("settings.room_list.title"),
        ui.t("settings.room_list.about"),
        boxed(body),
    )
}

/// One switch of the Sidebar card, with its hint under the bold name. `set` makes the new
/// settings from the old ones and the switch's new value.
fn rail_switch(
    ui: &Ui,
    key: &'static str,
    name: String,
    hint: String,
    on: bool,
    set: fn(gacast_core::RailSettings, bool) -> gacast_core::RailSettings,
) -> AnyView {
    let toggle_ui = ui.clone();
    let switch = AnyViewRef::new(
        ui.kept_ref(key),
        with_label(
            schnellui::widgets::Switch::new(on).on_toggle(move |v| {
                let rail = toggle_ui.with_state(|s| s.rail);
                toggle_ui.dispatch(Command::SetRailSettings(set(rail, v)));
            }),
            name.clone(),
        ),
    );
    boxed(
        Row::new()
            .gap(space::m())
            .align(Align::Start)
            .child(switch)
            .child(super::common::themed(move |t| {
                let ink = t.text;
                boxed(
                    Column::new()
                        .gap(space::xs())
                        .align(Align::Stretch)
                        .child(
                            Text::new(name.clone())
                                .size(text::body())
                                .bold()
                                .reactive_attr(Attribute::Color, move || ink),
                        )
                        .child(super::common::muted_wrapped(t, hint.clone())),
                )
            })),
    )
}

/// The Sidebar card of General: whether joined sub-spaces get entries of their own, and
/// whether servers that hold only spaces keep theirs.
fn sidebar_card(ui: &Ui, t: &Theme) -> AnyView {
    let rail = ui.with_state(|s| s.rail);
    let body = Column::new()
        .gap(space::m())
        .align(Align::Stretch)
        .child(rail_switch(
            ui,
            names::SUB_SPACES,
            ui.t("settings.sidebar.sub_spaces"),
            ui.t("settings.sidebar.sub_spaces_hint"),
            rail.sub_spaces,
            |rail, on| gacast_core::RailSettings {
                sub_spaces: on,
                ..rail
            },
        ))
        .child(rail_switch(
            ui,
            names::EMPTY_SERVERS,
            ui.t("settings.sidebar.empty_servers"),
            ui.t("settings.sidebar.empty_servers_hint"),
            rail.empty_servers,
            |rail, on| gacast_core::RailSettings {
                empty_servers: on,
                ..rail
            },
        ));
    settings_card(
        t,
        ui.t("settings.sidebar.title"),
        ui.t("settings.sidebar.about"),
        boxed(body),
    )
}

/// The Verification card of General: whether the user verifies with other people. Off by
/// default. The own sessions verify each other either way.
fn peer_verification_card(ui: &Ui, t: &Theme) -> AnyView {
    let on = ui.with_state(|s| s.peer_verification);
    settings_card(
        t,
        ui.t("settings.peer_verification.title"),
        ui.t("settings.peer_verification.about"),
        labelled_switch_if(
            ui,
            names::PEER_VERIFICATION,
            ui.t("settings.peer_verification.on"),
            on,
            true,
            Command::SetPeerVerification,
            Some(ui.t("settings.peer_verification.hint")),
        ),
    )
}

/// The Room changes card of General: whether the timeline shows the changes to a room the
/// app has no words for, as "Alice changed the room". Off by default.
fn room_changes_card(ui: &Ui, t: &Theme) -> AnyView {
    let on = ui.with_state(|s| s.room_changes);
    settings_card(
        t,
        ui.t("settings.room_changes.title"),
        ui.t("settings.room_changes.about"),
        labelled_switch_if(
            ui,
            names::ROOM_CHANGES,
            ui.t("settings.room_changes.on"),
            on,
            true,
            Command::SetRoomChanges,
            Some(ui.t("settings.room_changes.hint")),
        ),
    )
}

/// The Autostart card of General: whether gacast starts in the tray when the user signs in.
/// Shown only where the app can write that setting (an AppImage on Linux).
fn autostart_card(ui: &Ui, t: &Theme) -> Option<AnyView> {
    let enabled = ui.autostart_enabled()?;
    let name = ui.t("settings.autostart.on");
    let toggle_ui = ui.clone();
    let switch = AnyViewRef::new(
        ui.kept_ref(names::AUTOSTART),
        with_label(
            schnellui::widgets::Switch::new(enabled)
                .on_toggle(move |v| toggle_ui.toggle_autostart(v)),
            name.clone(),
        ),
    );
    let mut body = Column::new().gap(space::m()).align(Align::Stretch).child(
        Row::new()
            .gap(space::m())
            .align(Align::Center)
            .child(switch)
            .child(Text::new(name).size(text::body()).bold()),
    );
    if let Some(error) = ui.autostart_error() {
        body = body.child(error_line(
            t,
            &ui.f("settings.autostart.failed", &[("error", &error)]),
        ));
    }
    Some(settings_card(
        t,
        ui.t("settings.autostart.title"),
        ui.t("settings.autostart.about"),
        boxed(body),
    ))
}

/// The keys of the everyday steps, each with what it does, so the keyboard's ways are found
/// without guessing. The words of each key come from the catalog: "Strg" in German.
const SHORTCUTS: &[(&str, &str)] = &[
    ("settings.shortcuts.go_to_keys", "settings.shortcuts.go_to"),
    ("settings.shortcuts.step_keys", "settings.shortcuts.step"),
    ("settings.shortcuts.news_keys", "settings.shortcuts.news"),
    ("settings.shortcuts.edit_keys", "settings.shortcuts.edit"),
    (
        "settings.shortcuts.search_keys",
        "settings.shortcuts.search",
    ),
    ("settings.shortcuts.mute_keys", "settings.shortcuts.mute"),
    ("settings.shortcuts.paste_keys", "settings.shortcuts.paste"),
    ("settings.shortcuts.back_keys", "settings.shortcuts.back"),
    ("settings.shortcuts.lock_keys", "settings.shortcuts.lock"),
    ("settings.shortcuts.close_keys", "settings.shortcuts.close"),
];

/// The Keyboard shortcuts card of General: one line per key, the keys in bold over what they
/// do.
fn shortcuts_card(ui: &Ui, t: &Theme) -> AnyView {
    let muted = t.text_muted;
    let mut body = Column::new().gap(space::s()).align(Align::Stretch);
    for (keys, does) in SHORTCUTS {
        body = body.child(
            Row::new()
                .gap(space::m())
                .align(Align::Start)
                .child(
                    Column::new()
                        .width(crate::theme::shortcut_keys())
                        .align(Align::Start)
                        .child(Text::new(ui.t(keys)).size(text::body()).bold()),
                )
                .child(
                    Flex::new()
                        .grow(crate::theme::GROW)
                        .shrink(crate::theme::SHRINK)
                        .basis(space::none())
                        .child(
                            Text::new(ui.t(does))
                                .size(text::body())
                                .wrap(WrapMode::Word)
                                .reactive_attr(Attribute::Color, move || muted),
                        ),
                ),
        );
    }
    settings_card(
        t,
        ui.t("settings.shortcuts.title"),
        ui.t("settings.shortcuts.about"),
        boxed(body),
    )
}

/// One switch with its label in bold, as the General cards show it.
fn labelled_switch(
    ui: &Ui,
    key: &'static str,
    name: String,
    on: bool,
    command: fn(bool) -> Command,
) -> AnyView {
    labelled_switch_if(ui, key, name, on, true, command, None)
}

/// [`labelled_switch`] that is off and muted unless `enabled`: a setting that depends on
/// another one that is off. A `hint` stands under the label, beside the switch it explains,
/// as the help of every other described switch does.
fn labelled_switch_if(
    ui: &Ui,
    key: &'static str,
    name: String,
    on: bool,
    enabled: bool,
    command: fn(bool) -> Command,
    hint: Option<String>,
) -> AnyView {
    let toggle_ui = ui.clone();
    let switch = AnyViewRef::new(
        ui.kept_ref(key),
        with_label(
            schnellui::widgets::Switch::new(on)
                .disabled(!enabled)
                .on_toggle(move |v| toggle_ui.dispatch(command(v)))
                .reactive_attr(Attribute::Disabled, move || !enabled),
            name.clone(),
        ),
    );
    let words = name;
    // With a hint the switch stands beside the bold name, however many lines follow.
    let align = if hint.is_some() {
        Align::Start
    } else {
        Align::Center
    };
    boxed(
        Row::new()
            .gap(space::m())
            .align(align)
            .child(switch)
            .child(super::common::themed(move |t| {
                // Off, the label is of normal weight, as the faded switch is, but in the text
                // color: a muted label under a faded switch fell short of readable.
                let ink = t.text;
                let label = Text::new(words.clone()).size(text::body());
                let label = if enabled { label.bold() } else { label };
                let label = boxed(label.reactive_attr(Attribute::Color, move || ink));
                match &hint {
                    Some(hint) => boxed(
                        Column::new()
                            .gap(space::xs())
                            .align(Align::Stretch)
                            .child(label)
                            .child(super::common::muted_wrapped(t, hint.clone())),
                    ),
                    None => label,
                }
            })),
    )
}

/// The OS notifications card at the top of the Notifications tab: whether new messages show as OS notifications, and
/// whether those show what the message says. The lock screen hides both whatever is set. The
/// third switch rings for a call someone else starts, and shows it as a notification.
fn notifications_card(ui: &Ui, t: &Theme) -> AnyView {
    let settings = ui.with_state(|s| s.notifications);
    let body = Column::new()
        .gap(space::m())
        .align(Align::Stretch)
        // Each switch has its line under its name, so the two rows have one shape and the
        // first does not sit tight on the second.
        .child(labelled_switch_if(
            ui,
            names::NOTIFICATIONS,
            ui.t("settings.notifications.show"),
            settings.enabled,
            true,
            Command::SetNotifications,
            Some(ui.t("settings.notifications.show_hint")),
        ))
        // What a notification shows matters only while notifications show. The switch says
        // under its name why it is off, or, on, what turning it off hides.
        .child(labelled_switch_if(
            ui,
            names::NOTIFICATION_CONTENT,
            ui.t("settings.notifications.content"),
            settings.show_content,
            settings.enabled,
            Command::SetNotificationContent,
            Some(ui.t(if settings.enabled {
                "settings.notifications.content_hint"
            } else {
                "settings.notifications.content_off"
            })),
        ))
        // The ring plays with notifications off too, so this switch stays live.
        .child(labelled_switch_if(
            ui,
            names::CALL_NOTIFICATIONS,
            ui.t("settings.notifications.calls"),
            settings.calls,
            true,
            Command::SetCallNotifications,
            Some(ui.t("settings.notifications.calls_hint")),
        ));
    settings_card(
        t,
        ui.t("settings.notifications.title"),
        ui.t("settings.notifications.about"),
        boxed(body),
    )
}

/// The Setup card of General: the button that runs the first-run wizard again.
fn setup_card(ui: &Ui, t: &Theme) -> AnyView {
    let run_ui = ui.clone();
    settings_card(
        t,
        ui.t("settings.setup.title"),
        ui.t("settings.setup.about"),
        // In a row, so the button keeps its own width and does not span the card.
        Row::new().child(
            crate::views::common::button(ui.t("settings.setup.run"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || {
                    run_ui.dispatch(Command::StartSetup {
                        step: gacast_core::SetupStep::Language,
                        again: true,
                    });
                }),
        ),
    )
}

/// The group key of the Logs radio list, the same in every language.
pub(super) const LOG_GROUP: &str = "logs";

/// The Logs card of General: how far back, then Show, Copy and Save file. Show opens the log
/// viewer on the chosen span. The app keeps a week of
/// what it logged on this device, and nothing of it leaves the device unless the user sends
/// what these buttons hand out.
fn logs_card(ui: &Ui, t: &Theme) -> AnyView {
    let chosen = ui.log_span();
    let choices = crate::ui::LOG_SPANS
        .into_iter()
        .map(|minutes| {
            let pick_ui = ui.clone();
            let name = ui.t(crate::ui::log_span_name(minutes));
            Choice {
                swatch: None,
                split: false,
                label: name.clone(),
                name,
                detail: None,
                on: minutes == chosen,
                pick: Box::new(move || pick_ui.choose_log_span(minutes)),
            }
        })
        .collect();
    let note = ui.log_note();
    let working = note == LogNote::Working;
    let (show_ui, copy_ui, save_ui) = (ui.clone(), ui.clone(), ui.clone());
    let mut body = Column::new()
        .gap(space::m())
        .align(Align::Stretch)
        .child(radio_list_keyed(
            ui,
            t,
            LOG_GROUP,
            &ui.t("settings.logs.span"),
            true,
            choices,
        ))
        .child(
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(
                    crate::views::common::button(ui.t("settings.logs.show"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || show_ui.open_log_viewer()),
                )
                .child(
                    crate::views::common::button(ui.t("settings.logs.copy"))
                        .appearance(ButtonAppearance::Outline)
                        .disabled(working)
                        .on_click(move || copy_ui.export_logs(false)),
                )
                .child(
                    crate::views::common::button(ui.t("settings.logs.save"))
                        .appearance(ButtonAppearance::Outline)
                        .disabled(working)
                        .on_click(move || save_ui.export_logs(true)),
                ),
        );
    body = match note {
        LogNote::None | LogNote::Working => body,
        LogNote::Copied => body.child(status_line(t, &ui.t("settings.logs.copied"))),
        LogNote::Failed(message) => body.child(error_line(t, &ui.why(&message))),
        LogNote::Saved(path) => body
            .child(status_line(t, &ui.t("settings.logs.saved")))
            .child(
                Text::new(path)
                    .size(text::body())
                    .bold()
                    .wrap(WrapMode::Anywhere),
            ),
    };
    settings_card(
        t,
        ui.t("settings.logs.title"),
        ui.t("settings.logs.about"),
        body,
    )
}

/// The version this build is: the workspace's, which the app's is too.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What the status line of the Updates card says, or the error of the last step.
fn update_status(ui: &Ui, u: &UpdateState) -> Result<String, String> {
    Ok(match &u.status {
        UpdateStatus::Idle => ui.t("settings.updates.idle"),
        UpdateStatus::Checking => ui.t("settings.updates.checking"),
        UpdateStatus::UpToDate => ui.t("settings.updates.up_to_date"),
        UpdateStatus::Available {
            version,
            installs: true,
        } => ui.f("settings.updates.available", &[("version", version)]),
        UpdateStatus::Available { version, .. } => ui.f(
            "settings.updates.available_by_hand",
            &[("version", version)],
        ),
        UpdateStatus::Installing { version } => {
            ui.f("settings.updates.installing", &[("version", version)])
        }
        UpdateStatus::Installed { version } => {
            ui.f("settings.updates.installed", &[("version", version)])
        }
        UpdateStatus::Failed { error } => return Err(ui.why(error)),
    })
}

/// The Updates card of General: the version, where the last check got to, Check now, the
/// action of a found release, and the two switches. "Install updates automatically" works only
/// together with automatic checks, so it is muted while those are off; then a found release
/// waits for Install. A build that does not look for releases shows its version and says so,
/// with no controls.
pub(crate) fn update_card(ui: &Ui, t: &Theme, u: &UpdateState) -> AnyView {
    let title = ui.t("settings.updates.title");
    // The installed version is a fact under the card's title, muted and in regular weight, so
    // a found release under it is the line that stands out.
    let version = muted(
        t,
        ui.f("settings.updates.version", &[("version", &VERSION)]),
    );
    let mut body = Column::new()
        .gap(space::m())
        .align(Align::Stretch)
        .child(version);
    if !u.supported {
        body = body.child(muted_wrapped(t, ui.t("settings.updates.unsupported")));
        return settings_card(t, title, ui.t("settings.updates.about"), body);
    }
    // A release that waits is the news of the card: bold, in the body's ink, after the
    // accent's mark of a new release, under the muted installed version.
    let news = matches!(u.status, UpdateStatus::Available { .. });
    body = body.child(match update_status(ui, u) {
        Ok(line) if news => boxed(
            Row::new()
                .gap(space::s())
                .align(Align::Start)
                .child(
                    // An arrow into a tray, as the update notice on Home has: something to
                    // download and install. The badge of new_releases read as a verified mark.
                    MdIcon::outlined("system_update_alt", outlined::ICON_SYSTEM_UPDATE_ALT)
                        .size(size::glyph_small())
                        .color(t.accent),
                )
                .child(
                    Flex::new()
                        .grow(GROW)
                        .shrink(SHRINK)
                        .basis(space::none())
                        .min_width(space::none())
                        .child(
                            Text::new(line)
                                .size(text::body())
                                .bold()
                                .wrap(WrapMode::Word),
                        ),
                ),
        ),
        Ok(line) => status_line(t, &line),
        Err(why) => error_line(t, &why),
    });
    let check_ui = ui.clone();
    let mut buttons = Row::new().gap(space::s()).align(Align::Center).child(
        crate::views::common::button(ui.t("settings.updates.check_name"))
            .display(ui.t("settings.updates.check"))
            .appearance(ButtonAppearance::Outline)
            .disabled(u.busy())
            .on_click(move || check_ui.dispatch(Command::CheckForUpdates)),
    );
    if let UpdateStatus::Available { installs, version } = &u.status {
        if *installs {
            let install_ui = ui.clone();
            buttons = buttons.child(
                // The button names the version it puts on, so Install says what it does.
                crate::views::common::button(ui.t("settings.updates.install_name"))
                    .display(ui.f("settings.updates.install_version", &[("version", version)]))
                    .on_click(move || install_ui.dispatch(Command::InstallUpdate)),
            );
            // What the release brings, before it goes on: its page has the release notes.
            if let Some(page) = u.page.clone() {
                let open_ui = ui.clone();
                buttons = buttons.child(
                    crate::views::common::link_action(
                        crate::views::common::button(ui.t("settings.updates.notes_name"))
                            .display(ui.t("settings.updates.notes")),
                    )
                    .on_click(move || (open_ui.inner.opener.borrow())(&page)),
                );
            }
        } else if let Some(page) = u.page.clone() {
            let open_ui = ui.clone();
            buttons = buttons.child(
                crate::views::common::button(ui.t("settings.updates.page_name"))
                    .display(ui.t("settings.updates.page"))
                    .on_click(move || (open_ui.inner.opener.borrow())(&page)),
            );
        }
    }
    body = body
        .child(buttons)
        .child(Divider::new())
        .child(labelled_switch(
            ui,
            names::UPDATE_CHECK,
            ui.t("settings.updates.auto_check"),
            u.check,
            Command::SetUpdateCheck,
        ))
        .child(labelled_switch_if(
            ui,
            names::UPDATE_AUTO,
            ui.t("settings.updates.auto_install"),
            u.auto,
            u.check,
            Command::SetAutoUpdate,
            None,
        ));
    settings_card(t, title, ui.t("settings.updates.about"), body)
}

/// The group key of the Appearance radio list, the same in every language.
pub(super) const LAYOUT_GROUP: &str = "appearance";

/// The name of a layout's radio, which is what it shows. Follow the system also names what it
/// shows now, like System names its language: "Follow the system (Light)".
pub(crate) fn layout_name(ui: &Ui, id: LayoutId) -> String {
    let plain = |id: LayoutId| ui.t(&format!("appearance.layout.{}", id.key()));
    match (id, ui.inner.platform_dark.get()) {
        (LayoutId::System, Some(dark)) => {
            let shown = if dark {
                LayoutId::Dark
            } else {
                LayoutId::Light
            };
            ui.f("appearance.system_now", &[("layout", &plain(shown))])
        }
        _ => plain(id),
    }
}

/// The kept reference of the radio of the layout `choice` names.
pub(crate) fn layout_focus(ui: &Ui, choice: &LayoutChoice) -> String {
    format!("{LAYOUT_GROUP}/{}", layout_choice_name(ui, choice))
}

/// The kept reference of the radio of `size`.
pub(crate) fn size_focus(ui: &Ui, size: SizeId) -> String {
    format!("{LAYOUT_GROUP}/{}", size_name(ui, size))
}

/// The name the radio of the layout `choice` names carries.
pub(super) fn layout_choice_name(ui: &Ui, choice: &LayoutChoice) -> String {
    match choice {
        LayoutChoice::Builtin(id) => layout_name(ui, *id),
        LayoutChoice::Custom(id) => ui
            .custom_layouts()
            .into_iter()
            .find(|c| c.id == *id)
            .map(|c| c.name)
            .unwrap_or_default(),
    }
}

/// The name of a size's radio: Standard, Compact, Large.
pub(crate) fn size_name(ui: &Ui, size: SizeId) -> String {
    match size {
        SizeId::Standard => ui.t("appearance.size.standard"),
        SizeId::Compact => ui.t("appearance.layout.compact"),
        SizeId::Large => ui.t("appearance.layout.large"),
    }
}

/// A size's key in the catalog: `appearance.detail.<key>`.
pub(crate) const fn size_key(size: SizeId) -> &'static str {
    match size {
        SizeId::Standard => "standard",
        SizeId::Compact => LayoutId::Compact.key(),
        SizeId::Large => LayoutId::Large.key(),
    }
}

/// The custom layout in use, if the choice is one: it has sizes of its own, so the Size
/// choice does not apply to it.
pub(super) fn own_sizes(ui: &Ui) -> Option<String> {
    match ui.layout_choice() {
        LayoutChoice::Custom(id) => ui
            .custom_layouts()
            .into_iter()
            .find(|c| c.id == id)
            .map(|c| c.name),
        LayoutChoice::Builtin(_) => None,
    }
}

/// A button that reads `shown` and is named `name`.
fn named(name: String, shown: String) -> Button {
    crate::views::common::button(name)
        .display(shown)
        .appearance(ButtonAppearance::Outline)
}

/// The Appearance card of General: one radio per layout, the user's own layouts with their
/// buttons, and what the last export or import said. The colors come first, each with a swatch,
/// then the three sizes, each with a word on what it changes. A size goes with any of the
/// built-in colors; a layout of the user's has its own sizes, so while one is in use a line
/// says so in place of the sizes. The first row says which of the two the system shows. While the window follows the system, that is
/// the theme it shows now; otherwise it is what it showed when it last followed.
fn appearance_card(ui: &Ui, t: &Theme) -> AnyView {
    let chosen = ui.layout_choice();
    let dark_now = *t == dark();
    let choice = |id: LayoutId| {
        let pick_ui = ui.clone();
        let layout = Layout::of(id);
        let theme = layout.theme(false);
        let name = layout_name(ui, id);
        // The system's row shows Light's page and accent, then Dark's: it is one or the
        // other, so its squares do not repeat the Light row under it.
        let swatch = if id == LayoutId::System {
            let (light, dark) = (
                Layout::of(LayoutId::Light).theme(false),
                Layout::of(LayoutId::Dark).theme(false),
            );
            [light.page, light.accent, dark.page, dark.accent]
        } else {
            [theme.page, theme.surface, theme.text, theme.accent]
        };
        Choice {
            swatch: Some(swatch),
            // The system's squares are two pairs, Light's and Dark's, a gap apart: it is one
            // of the two, not a fifth palette.
            split: id == LayoutId::System,
            label: name.clone(),
            name,
            detail: None,
            on: chosen == LayoutChoice::Builtin(id),
            pick: Box::new(move || pick_ui.choose_layout(id)),
        }
    };
    let mut choices: Vec<Choice> = LayoutId::iter()
        .filter(|id| id.is_colors())
        .map(choice)
        .collect();
    let sizes: Vec<Choice> = SizeId::iter()
        .map(|size| {
            let pick_ui = ui.clone();
            let name = size_name(ui, size);
            Choice {
                swatch: None,
                split: false,
                label: name.clone(),
                name,
                detail: Some(ui.t(&format!("appearance.detail.{}", size_key(size)))),
                on: ui.size() == size,
                pick: Box::new(move || pick_ui.choose_size(size)),
            }
        })
        .collect();
    let customs = ui.custom_layouts();
    for custom in &customs {
        let (pick_ui, id) = (ui.clone(), custom.id.clone());
        let theme = custom.layout.theme(false);
        choices.push(Choice {
            swatch: Some([theme.page, theme.surface, theme.text, theme.accent]),
            split: false,
            label: custom.name.clone(),
            name: custom.name.clone(),
            detail: None,
            on: chosen == LayoutChoice::Custom(custom.id.clone()),
            pick: Box::new(move || pick_ui.choose_custom(&id)),
        });
    }
    let title = ui.t("settings.appearance.title");
    let group = |caption: String, list: AnyView| {
        Column::new()
            .gap(space::xs())
            .align(Align::Stretch)
            .child(Text::new(caption).size(text::body()).bold())
            .child(list)
    };
    let colors = ui.t("appearance.group.colors");
    let size_caption = ui.t("appearance.group.size");
    // Two lists with one key group: the names differ, so each radio keeps its own reference.
    let size_list = match own_sizes(ui) {
        // The user's layout sets its own sizes. Radios that did nothing would mislead.
        Some(name) => muted_wrapped(t, ui.f("appearance.size_own", &[("name", &name)])),
        None => radio_list_keyed(ui, t, LAYOUT_GROUP, &size_caption, true, sizes),
    };
    let mut body = Column::new()
        .gap(space::m())
        .align(Align::Stretch)
        .child(group(
            colors.clone(),
            radio_list_keyed(ui, t, LAYOUT_GROUP, &colors, true, choices),
        ))
        .child(group(size_caption.clone(), size_list));
    for custom in &customs {
        let (edit_ui, export_ui, delete_ui) = (ui.clone(), ui.clone(), ui.clone());
        let (edit_id, export_id, delete_id) =
            (custom.id.clone(), custom.id.clone(), custom.id.clone());
        body = body.child(
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(Text::new(custom.name.clone()).size(text::body()).bold())
                .child(Spacer::new())
                .child(
                    named(
                        ui.f("layout.edit_named", &[("name", &custom.name)]),
                        ui.t("layout.edit"),
                    )
                    .on_click(move || edit_ui.edit_custom(&edit_id)),
                )
                .child(
                    named(
                        ui.f("layout.export_named", &[("name", &custom.name)]),
                        ui.t("layout.export"),
                    )
                    .on_click(move || export_ui.export_custom(&export_id)),
                )
                .child(
                    named(
                        ui.f("layout.delete_named", &[("name", &custom.name)]),
                        ui.t("layout.delete"),
                    )
                    .on_click(move || delete_ui.ask_delete(&delete_id)),
                ),
        );
    }
    let (customize_ui, import_ui) = (ui.clone(), ui.clone());
    let actions = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .child(
            // Outlined like Import layout: the card has no one main action, and a filled
            // button drew the eye from the choices above it.
            crate::views::common::button(ui.t("layout.customize"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || customize_ui.customize(dark_now)),
        )
        .child(
            named(ui.t("layout.import_button"), ui.t("layout.import_button"))
                .on_click(move || import_ui.import_layout()),
        );
    // What an export or import said has a line of its own under the buttons, across the
    // card: squeezed beside them, a refusal wrapped into the room the buttons left and ran
    // into them.
    body = body.child(actions);
    if let Some(note) = layout_note(ui, t) {
        body = body.child(note);
    }
    settings_card(t, title, ui.t("settings.appearance.about"), body)
}

/// What the last export or import said, if anything.
fn layout_note(ui: &Ui, t: &Theme) -> Option<AnyView> {
    Some(match ui.layout_note() {
        LayoutNote::None => return None,
        LayoutNote::Imported(name) => status_line(t, &ui.f("layout.imported", &[("name", &name)])),
        // A layout from a newer gacast: the way out is an update, so the line offers the check
        // right beside it instead of leaving the user to find the Updates card further down.
        LayoutNote::Refused(error @ crate::layouts::LayoutError::Version(_))
            if ui.update_key().supported =>
        {
            let check_ui = ui.clone();
            refusal_with(
                ui,
                t,
                &ui.layout_error_text(&error),
                crate::views::common::link_action(crate::views::common::button(
                    ui.t("layout.error.check_updates"),
                ))
                .on_click(move || check_ui.dispatch(Command::CheckForUpdates)),
            )
        }
        // Any other refusal: the way on is another file, offered beside the line.
        LayoutNote::Refused(error) => {
            let again_ui = ui.clone();
            refusal_with(
                ui,
                t,
                &ui.layout_error_text(&error),
                crate::views::common::link_action(crate::views::common::button(
                    ui.t("layout.error.other_file"),
                ))
                .on_click(move || again_ui.import_layout()),
            )
        }
        LayoutNote::Failed(message) => error_line(t, &ui.why(&message)),
        LayoutNote::Exported { path, copied } => {
            let copy_ui = ui.clone();
            let mut column = Column::new()
                .gap(space::s())
                .align(Align::Stretch)
                .child(status_line(t, &ui.t("layout.exported")))
                .child(
                    Text::new(path)
                        .size(text::body())
                        .bold()
                        .wrap(WrapMode::Anywhere),
                );
            column = match copied {
                Some(true) => column.child(status_line(t, &ui.t("layout.copied"))),
                Some(false) => column.child(error_line(t, &ui.t("layout.copy_failed"))),
                None => column,
            };
            boxed(
                column.child(
                    Row::new().child(
                        named(ui.t("layout.copy_path"), ui.t("layout.copy_path"))
                            .on_click(move || copy_ui.copy_layout_path()),
                    ),
                ),
            )
        }
    })
}

/// The kept control of a refused import's line. The page puts the keyboard on it when the
/// refusal arrives, which scrolls the line into view: under the fold below Import layout, a
/// refused file looked like no answer at all.
pub(crate) const LAYOUT_NOTE_FOCUS: &str = "settings/layout-note";

/// A refused import: the error and, beside it, the one way on.
fn refusal_with(ui: &Ui, t: &Theme, words: &str, way_on: Button) -> AnyView {
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .wrap()
            .child(
                Flex::new()
                    .shrink(SHRINK)
                    .min_width(space::none())
                    .child(error_line(t, words)),
            )
            .child(AnyViewRef::new(ui.kept_ref(LAYOUT_NOTE_FOCUS), way_on)),
    )
}

/// The question the layout page asks: drop the unsaved changes, or delete a layout.
pub(super) fn layout_dialog(ui: &Ui, t: &Theme, ask: &LayoutAsk) -> AnyView {
    let (yes_ui, no_ui, dismiss_ui) = (ui.clone(), ui.clone(), ui.clone());
    let (title, question, yes, no) = match ask {
        LayoutAsk::Discard => (
            ui.t("layout.discard.title"),
            ui.t("layout.discard.ask"),
            ui.t("layout.discard.yes"),
            ui.t("layout.discard.no"),
        ),
        LayoutAsk::Delete(id) => {
            let name = ui
                .custom_layouts()
                .into_iter()
                .find(|c| c.id == *id)
                .map(|c| c.name)
                .unwrap_or_default();
            (
                ui.t("layout.delete_title"),
                ui.f("layout.delete_ask", &[("name", &name)]),
                ui.t("layout.delete_yes"),
                ui.t("layout.delete_no"),
            )
        }
    };
    let body = Column::new()
        .gap(space::m())
        .width(crate::theme::dialog_body())
        .child(Text::new(question).size(text::lead()).wrap(WrapMode::Word))
        .child(crate::views::common::dialog_footer(
            crate::theme::dialog_body(),
            None,
            vec![
                boxed(
                    crate::views::common::cancel_button(no)
                        .on_click(move || no_ui.layout_ask_dismiss()),
                ),
                boxed(
                    crate::views::common::button(yes).on_click(move || yes_ui.layout_ask_confirm()),
                ),
            ],
        ));
    let _ = t;
    boxed(
        crate::views::common::dialog_shell(ui, t, title.clone())
            .persistent()
            .child(titled(title, body))
            .on_dismiss(move || dismiss_ui.layout_ask_dismiss()),
    )
}

/// The page of `tab`: its title, then its cards, in the scroll area.
pub(crate) fn page(ui: &Ui, tab: SettingsTab) -> AnyView {
    let ui = ui.clone();
    boxed(themed(move |t| {
        let regions = &ui.inner.regions;
        ui.start_settings_page(tab);
        let (start, track) = (ui.scroll_start(&ui.inner.page_scroll), ui.clone());
        // The breadcrumb above the page names it, so the page starts with its cards.
        let mut body = Column::new().gap(space::m()).align(Align::Stretch);
        if tab == SettingsTab::General && ui.editing() {
            // The page of the layout editor takes the place of the cards.
            body = Column::new()
                .gap(space::m())
                .align(Align::Stretch)
                .child(super::editor::page(&ui, t));
        }
        body = match tab {
            SettingsTab::General if ui.editing() => body,
            SettingsTab::General => {
                let page = body
                    .child(language_card(&ui, t))
                    .child(appearance_card(&ui, t))
                    .child(typing_card(&ui, t))
                    .child(link_previews_card(&ui, t))
                    .child(room_changes_card(&ui, t))
                    .child(room_list_card(&ui, t))
                    .child(sidebar_card(&ui, t))
                    .child(peer_verification_card(&ui, t));
                // Only where the app can write the setting.
                let page = match autostart_card(&ui, t) {
                    Some(card) => page.child(card),
                    None => page,
                };
                page.child(shortcuts_card(&ui, t))
                    .child(setup_card(&ui, t))
                    .child({
                        let key = ui.update_key();
                        AnyViewRef::new(
                            regions.settings_update.begin(key.clone()),
                            super::settings_update(&ui, &key),
                        )
                    })
            }
            SettingsTab::Logs => body.child(logs_card(&ui, t)),
            SettingsTab::Changelog => body.child(changelog::card(&ui, t)),
            SettingsTab::Licenses => body.child(licenses::card(&ui, t)),
            SettingsTab::Account => {
                let account = ui.with_state(|s| {
                    crate::ui::active_account(s)
                        .cloned()
                        .map(|a| (a, s.sync_mode))
                });
                match (&account, ui.password_key(), ui.threepid_key()) {
                    (Some((account, sync)), Some(password_key), Some(threepid_key)) => {
                        let password_ref = regions.profile_password.begin(password_key.clone());
                        let threepid_ref = regions.profile_threepids.begin(threepid_key.clone());
                        let export_key = ui.export_key();
                        let export_ref = regions.profile_export.begin(export_key.clone());
                        let identity = ui.identity_key().map(|key| {
                            let reference = regions.profile_identity.begin(key.clone());
                            AnyViewRef::new(reference, super::profile_identity(&ui, &key))
                        });
                        let mut body = body
                            .child(profile::who_card(&ui, t, account, *sync))
                            .child(profile::status_card(&ui, t));
                        if let Some(identity) = identity {
                            body = body.child(identity);
                        }
                        body.child(AnyViewRef::new(
                            password_ref,
                            super::profile_password(&ui, &password_key),
                        ))
                        .child(AnyViewRef::new(
                            threepid_ref,
                            super::profile_threepids(&ui, &threepid_key),
                        ))
                        .child(profile::storage_card(&ui, t, account))
                        .child(profile::privacy_card(&ui, t))
                        .child({
                            let ignored = ui.with_state(|s| s.ignored_users.clone());
                            AnyViewRef::new(
                                regions.profile_ignored.begin(ignored.clone()),
                                super::ignored_region(&ui, &ignored),
                            )
                        })
                        .child(AnyViewRef::new(
                            export_ref,
                            super::profile_export(&ui, &export_key),
                        ))
                        .child(profile::session_card(&ui, t))
                        .child(super::account::deactivate_card(&ui, t))
                    }
                    _ => body.child(muted(t, ui.t("settings.no_account"))),
                }
            }
            SettingsTab::Security => {
                let card_key = ui.card_key();
                let card_ref = regions.profile_card.begin(card_key.clone());
                let sessions_key = ui.sessions_key();
                let sessions_ref = regions.profile_sessions.begin(sessions_key.clone());
                let link_key = ui.link_key();
                let link_ref = regions.profile_link.begin(link_key.clone());
                let recovery_key = ui.recovery_key();
                let recovery_ref = regions.profile_recovery.begin(recovery_key.clone());
                body.child(AnyViewRef::new(
                    card_ref,
                    super::profile_card(&ui, &card_key),
                ))
                .child(AnyViewRef::new(
                    sessions_ref,
                    super::profile_sessions(&ui, &sessions_key),
                ))
                .child(AnyViewRef::new(
                    link_ref,
                    super::profile_link(&ui, &link_key),
                ))
                .child(AnyViewRef::new(
                    recovery_ref,
                    super::profile_recovery(&ui, &recovery_key),
                ))
                .child(super::key_export::card(&ui, t))
            }
            SettingsTab::Lock => {
                let lock_key = ui.lock_key();
                let lock_ref = regions.profile_lock.begin(lock_key.clone());
                let storage_key = ui.storage_key();
                let storage_ref = regions.profile_storage.begin(storage_key.clone());
                body.child(AnyViewRef::new(
                    lock_ref,
                    super::profile_lock(&ui, &lock_key),
                ))
                .child(AnyViewRef::new(
                    storage_ref,
                    super::profile_storage(&ui, &storage_key),
                ))
            }
            SettingsTab::Notifications => {
                let key = ui.notifications_key();
                let reference = regions.profile_notifications.begin(key.clone());
                body.child(notifications_card(&ui, t))
                    .child(AnyViewRef::new(
                        reference,
                        super::notifications::page(&ui, &key),
                    ))
            }
            SettingsTab::Audio if ui.echo_page() => {
                let key = ui.echo_key();
                let reference = regions.echo_setup.begin(key.clone());
                body.child(AnyViewRef::new(reference, super::echo_setup(&ui, &key)))
            }
            SettingsTab::Audio => {
                let key = ui.audio_key();
                let reference = regions.profile_audio.begin(key.clone());
                body.child(AnyViewRef::new(reference, super::profile_audio(&ui, &key)))
            }
            SettingsTab::Extensions => {
                let key = ui.extensions_key();
                let reference = regions.profile_extensions.begin(key.clone());
                body.child(AnyViewRef::new(
                    reference,
                    super::profile_extensions(&ui, &key),
                ))
            }
        };
        // Cancel and Save of the layout editor stand under the scroll area, always in sight.
        // In the column of the page's cards and its bar, so the rule and the buttons end
        // where the cards end and not at the far side of a wide pane.
        let footer = (tab == SettingsTab::General && ui.editing()).then(|| {
            boxed(super::common::centered(
                size::reading() + size::SCROLLBAR + size::GUTTER,
                super::editor::footer(&ui, size::GUTTER + size::SCROLLBAR),
            ))
        });
        // The viewport takes the pane's height, so the page scrolls and the list does not.
        let page = Column::new().fill().align(Align::Stretch).child(
            Flex::new()
                .grow(GROW)
                .basis(space::none())
                // The page takes the viewport's width, so its cards line up and rows that
                // wrap have a width to wrap at. It ends before the scrollbar.
                // A card that scrolls out goes under a soft shadow at the edge and is not cut
                // through. A shadow and not a fade, so a toggle or radio half under it still
                // reads as on or off and not as disabled.
                .child(boxed(
                    Scroll::new()
                        .edge_fade(crate::theme::edge_shadow(t.page), crate::theme::edge_fade())
                        .label(ui.t("settings.page"))
                        .scrollbar(true)
                        // The strip for the bar is always there, so the cards keep their right edge
                        // on a page that fits and on one that scrolls.
                        .stable_gutter(true)
                        .fit_width()
                        .initial_offset(start)
                        .on_scroll(move |y| track.inner.page_scroll.set(y))
                        .child(
                            // Air over the first card and under the last. More under it, so
                            // the last row of buttons clears the window's edge and the fade
                            // when the page is scrolled to its end.
                            Pad::insets(EdgeInsets {
                                top: space::m(),
                                right: size::SCROLLBAR,
                                bottom: crate::theme::settings_page_end(),
                                ..EdgeInsets::default()
                            })
                            // In a wide pane the cards keep a width that reads, in the
                            // middle of the page as the room's messages are.
                            .child(super::common::centered(size::reading(), body)),
                        ),
                )),
        );
        match footer {
            Some(footer) => boxed(page.child(footer)),
            None => boxed(page),
        }
    }))
}

/// The Settings pane: the tab list and the page. The list stays where it is while the page
/// scrolls.
pub(super) fn settings(
    ui: &Ui,
    t: &Theme,
    account: Option<(&Account, Option<SyncMode>)>,
) -> AnyView {
    if account.is_none() {
        return muted(t, ui.t("settings.no_account"));
    }
    let tab = ui.settings_tab();
    let regions = &ui.inner.regions;
    // In a window with room for the list column, and during a call, the tab list stands in
    // that column (`Ui::settings_tabs_in_list`) and the page alone is the pane, as a room is.
    let tabs = (!ui.settings_tabs_in_list()).then(|| {
        let tabs_ref = regions.settings_tabs.begin(tab);
        Flex::new()
            .shrink(space::none())
            .child(AnyViewRef::new(tabs_ref, tabs(ui, tab, None)))
    });
    let page_ref = regions.settings_page.begin(ui.settings_page_key());
    let nav_key = ui.settings_nav_key();
    let nav_ref = regions.settings_nav.begin(nav_key.clone());
    let alone = tabs.is_none();
    let most = if alone {
        crate::theme::settings_page_alone()
    } else {
        crate::theme::settings_group()
    };
    let mut row = Row::new().fill().gap(space::l()).align(Align::Stretch);
    if let Some(tabs) = tabs {
        row = row.child(tabs);
    }
    // In a wide pane the tab list and the page stand together in its middle: with the list
    // at the pane's left edge and the page centred on its own, a gap of hundreds of pixels
    // parted them and they read as two unrelated things. The footer of the layout editor
    // ends where the page does.
    // With the tab list in the list column the page alone stands in the pane, as wide as
    // its column (`most`), so its scrollbar runs beside the cards and not at the pane's far
    // edge. It has a strip as wide as the scrollbar's at its left too: the cards then stand
    // in the middle of the pane, where a room's column does, and not half a bar left of it.
    let group = |row: Row| {
        let row: AnyView = if alone {
            boxed(
                Pad::insets(EdgeInsets {
                    left: size::SCROLLBAR,
                    ..EdgeInsets::default()
                })
                .child(row),
            )
        } else {
            boxed(row)
        };
        Row::new()
            .fill()
            .justify(Justify::Center)
            .align(Align::Stretch)
            .child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .max_width(most)
                    .child(row),
            )
    };
    boxed(group(
        row.child(
            // No least width of its own: a page whose rows are wider than a narrow pane wraps
            // them or scrolls, and does not push its cards and Close past the window's edge.
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(
                    Column::new()
                        .fill()
                        .gap(space::m())
                        .align(Align::Stretch)
                        // The bar keeps the strips of the page's scrollbar inside itself, so its
                        // column is that much wider and Close ends where the cards end.
                        .child(super::common::centered(
                            size::reading() + size::SCROLLBAR + size::GUTTER,
                            nav_bar(AnyViewRef::new(nav_ref, nav(ui, &nav_key))),
                        ))
                        .child(
                            Flex::new()
                                .grow(GROW)
                                .basis(space::none())
                                .min_width(space::none())
                                .child(AnyViewRef::new(page_ref, page(ui, tab))),
                        ),
                ),
        ),
    ))
}

/// The bar over a page and the rule the page scrolls under. Both end where the cards end,
/// before the strip of the scrollbar, so Close lines up with the cards' right edge.
pub(crate) fn nav_bar(bar: impl schnellui::widgets::View + 'static) -> AnyView {
    boxed(
        Pad::insets(EdgeInsets {
            right: size::SCROLLBAR + size::GUTTER,
            ..EdgeInsets::default()
        })
        .child(
            Column::new()
                .gap(space::m())
                .align(Align::Stretch)
                .child(bar)
                // What is cut off at the top of the page is cut by a rule and not by nothing.
                .child(Divider::new()),
        ),
    )
}

/// Back and Forward buttons shared by Settings, rooms and every page in the shell.
pub(crate) fn nav_buttons(ui: &Ui, t: &Theme, back: bool, forward: bool) -> AnyView {
    let (back_ui, forward_ui) = (ui.clone(), ui.clone());
    boxed(
        Row::new()
            .gap(space::xs())
            .align(Align::Center)
            .child(nav_button(
                ui,
                t,
                (ui.t("settings.nav.back"), NAV_BACK),
                MdIcon::outlined("arrow_back", outlined::ICON_ARROW_BACK),
                back,
                move || back_ui.go_back_from_button(),
            ))
            .child(nav_button(
                ui,
                t,
                (ui.t("settings.nav.forward"), NAV_FORWARD),
                MdIcon::outlined("arrow_forward", outlined::ICON_ARROW_FORWARD),
                forward,
                move || forward_ui.go_forward_from_button(),
            )),
    )
}

/// Back alone, for the room's header with a panel open beside it, where Forward gave way.
pub(crate) fn back_button(ui: &Ui, t: &Theme, back: bool) -> AnyView {
    let back_ui = ui.clone();
    nav_button(
        ui,
        t,
        (ui.t("settings.nav.back"), NAV_BACK),
        MdIcon::outlined("arrow_back", outlined::ICON_ARROW_BACK),
        back,
        move || back_ui.go_back_from_button(),
    )
}

/// Back, Forward and the breadcrumb, above a settings page or an extension's panel. The last
/// crumb is the page's title. Each crumb before it is a button that goes there.
pub(crate) fn nav(ui: &Ui, key: &NavKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| {
        let named_by_extension = ui.inner.open_panel.borrow().is_some();
        let mut row = Row::new()
            .gap(space::xs())
            .align(Align::Center)
            .child(nav_buttons(&ui, t, key.back, key.forward))
            .child(Column::new().width(space::xs()));
        let last = key.crumbs.len().saturating_sub(1);
        // In a narrow window only the page and the one above it stand beside Back: the whole
        // trail ran up to Close. Back goes further up.
        let trail = || Responsive::new(ResponsiveQuery::viewport().min_width(size::NARROW));
        let far = |index: usize| index + 1 < last;
        for (index, crumb) in key.crumbs.iter().enumerate() {
            if index > 0 {
                // Air at both sides of the chevron, so a crumb's focus ring does not touch it.
                let chevron = Row::new()
                    .gap(space::xs())
                    .align(Align::Center)
                    .child(Column::new().width(space::xs()))
                    .child(
                        MdIcon::outlined("chevron_right", outlined::ICON_CHEVRON_RIGHT)
                            .size(size::glyph())
                            .color(t.text_muted),
                    )
                    .child(Column::new().width(space::xs()));
                row = row.child(if far(index - 1) {
                    boxed(trail().child(chevron))
                } else {
                    boxed(chevron)
                });
            }
            let crumb_view: AnyView = match &crumb.target {
                Some(place) => {
                    let (go_ui, place) = (ui.clone(), place.clone());
                    // A link in the accent, so a crumb that goes somewhere looks like one at
                    // rest and not like the plain words around it; regular, so the bold last
                    // crumb stays the page's name. Its ring is the height of a small button,
                    // not of the bar.
                    boxed(
                        Button::new(crumb.label.clone())
                            .text_size(text::lead())
                            .height(size::SMALL)
                            .side_pad(space::s())
                            .appearance(ButtonAppearance::Link)
                            .on_click(move || go_ui.go_to_settings_place(place.clone())),
                    )
                }
                // An extension picks its own name, and a long one must not push the bar
                // wider than the window: it is cut to the length of a device name, takes the
                // room that is left and wraps there. It is the page's title, so it is bold
                // like every last crumb. schnellui draws a text that ends in an ellipsis of
                // its own in the regular face.
                None if index + 1 == key.crumbs.len() && named_by_extension => boxed(
                    Flex::new().grow(GROW).basis(space::none()).child(
                        Text::new(calls::short(&crumb.label))
                            .size(text::lead())
                            .bold()
                            .wrap(WrapMode::Word),
                    ),
                ),
                None if index + 1 == key.crumbs.len() => {
                    boxed(Text::new(crumb.label.clone()).size(text::lead()).bold())
                }
                // A crumb with no place to go that is not the last: none today, kept plain.
                None => boxed(Text::new(crumb.label.clone()).size(text::lead())),
            };
            row = row.child(if far(index) {
                boxed(trail().child(crumb_view))
            } else {
                crumb_view
            });
        }
        // The way back to the chat, at the right end of the bar. An extension's name already
        // takes the room that is left.
        if !named_by_extension {
            row = row.child(Spacer::new());
        }
        let close_ui = ui.clone();
        row = row.child(super::common::icon_button(
            t,
            ui.t("settings.nav.close"),
            MdIcon::outlined("close", outlined::ICON_CLOSE),
            move || close_ui.close_settings(),
        ));
        boxed(row)
    }))
}

/// Back or Forward: a square button that shows only its arrow. With nowhere to go it is
/// disabled and its arrow is paler than any text on the page. It keeps the keyboard when the bar is replaced.
fn nav_button(
    ui: &Ui,
    t: &Theme,
    (name, kept): (String, &str),
    glyph: MdIcon,
    enabled: bool,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    let ink = if enabled {
        t.text
    } else {
        crate::theme::pale_ink(t)
    };
    boxed(
        Stack::new()
            .size(size::ACTION, size::ACTION)
            .child(Pad::all(size::action_inset()).child(glyph.size(size::glyph()).color(ink)))
            .child(ThemeProvider::new(
                Theme {
                    disabled: crate::theme::CLEAR,
                    ..*t
                },
                AnyViewRef::new(
                    ui.kept_ref(kept),
                    super::common::button(name.clone())
                        .icon_only()
                        .tooltip(name)
                        .appearance(ButtonAppearance::Ghost)
                        .width(size::ACTION)
                        .height(size::ACTION)
                        .disabled(!enabled)
                        .on_click(on_click),
                ),
            )),
    )
}
