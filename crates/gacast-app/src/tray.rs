//! The tray icon: a way back to the window, mute and deafen for the call, and the favourite
//! voice rooms to join with one click.
//!
//! The menu mirrors core state, so [`TrayMenu::refresh`] builds it again on every pump of
//! the window host. The tray controller only passes a menu that changed on to the system.

use std::cell::RefCell;
use std::rc::Rc;

use gacast_core::{AppState, Command, Membership, RoomId, RoomTag};
use gacast_ui::Ui;
use schnellui::platform::{TrayAction, TrayEvent, TrayIcon, TrayImage, TrayItem};
use schnellui::{App, RedrawSignal, TrayController, WindowRequest};

/// How many favourite voice rooms the menu lists. More make it a long list to read
/// through for a quick join.
pub(crate) const FAVOURITE_ROOMS: usize = 5;

/// The picture: the app icon, 64 pixels square.
const ICON_PNG: &[u8] = include_bytes!("../assets/tray-icon.png");

/// Menu entry ids.
const OPEN: &str = "open";
const MUTE: &str = "mute";
const DEAFEN: &str = "deafen";
const LEAVE: &str = "leave";
const QUIT: &str = "quit";
/// The heading over the favourites; never enabled.
const FAVOURITES: &str = "favourites";
/// A favourite voice room: `room.<index into the listed rooms>`.
const ROOM_PREFIX: &str = "room.";

/// What the tray menu needs from core state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrayState {
    /// The call the user is in: its room's name, muted, deafened.
    pub call: Option<(String, bool, bool)>,
    /// Up to [`FAVOURITE_ROOMS`] favourite voice rooms the user joined: id, name, and whether
    /// the user is in its call.
    pub favourites: Vec<(RoomId, String, bool)>,
}

impl TrayState {
    pub(crate) fn of(s: &AppState) -> Self {
        let name_of = |room: &RoomId| {
            s.rooms
                .iter()
                .find(|r| r.id == *room)
                .map_or_else(|| room.to_string(), |r| r.name.clone())
        };
        let active = s.active_call.as_ref();
        Self {
            call: active.map(|c| (name_of(&c.room), c.muted, c.deafened)),
            favourites: s
                .rooms
                .iter()
                .filter(|r| {
                    r.is_call
                        && r.membership == Membership::Joined
                        && s.room_tags.get(&r.id) == Some(&RoomTag::Favourite)
                })
                .take(FAVOURITE_ROOMS)
                .map(|r| {
                    let here = active.is_some_and(|c| c.room == r.id);
                    (r.id.clone(), r.name.clone(), here)
                })
                .collect(),
        }
    }
}

/// The tray icon of a running app.
pub(crate) struct TrayMenu {
    controller: TrayController,
    image: TrayImage,
    /// The rooms of the favourite entries, by their index in the ids.
    rooms: Rc<RefCell<Vec<RoomId>>>,
}

impl TrayMenu {
    /// Puts the icon up where the system has a tray, and wires its entries to `ui`. With
    /// `background` the window starts hidden in the tray and closing it hides it again.
    pub(crate) fn install(app: &mut App, ui: &Ui, background: bool) -> Option<Self> {
        if !App::tray_supported() {
            return None;
        }
        let Some(image) = TrayImage::from_png(ICON_PNG) else {
            tracing::warn!("the tray picture does not decode");
            return None;
        };
        let menu = Self {
            controller: app.tray(),
            image,
            rooms: Rc::default(),
        };
        app.set_start_hidden(background);
        app.set_close_to_tray(background);
        let (redraw, rooms) = (app.redraw_signal(), menu.rooms.clone());
        app.on_tray_event({
            let ui = ui.clone();
            move |event| on_event(&ui, &redraw, &rooms.borrow(), event)
        });
        menu.refresh(ui);
        Some(menu)
    }

    /// Builds the menu for what core says now and hands it to the system if it changed.
    pub(crate) fn refresh(&self, ui: &Ui) {
        let state = ui.with_state(TrayState::of);
        let words = Words::of(ui, state.call.as_ref().map(|c| c.0.as_str()));
        let (icon, rooms) = icon(&self.image, &state, &words);
        *self.rooms.borrow_mut() = rooms;
        self.controller.set(icon);
    }
}

/// The menu's words in the window's language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Words {
    /// "gacast", or "gacast · In a call in Lounge".
    pub tooltip: String,
    pub open: String,
    pub mute: String,
    pub deafen: String,
    pub leave: String,
    pub favourites: String,
    pub quit: String,
}

impl Words {
    /// The words, with the tooltip naming `call_room` while the user is in its call.
    pub(crate) fn of(ui: &Ui, call_room: Option<&str>) -> Self {
        Self {
            tooltip: match call_room {
                Some(room) => ui.f("tray.tooltip_call", &[("room", &room)]),
                None => ui.t("tray.tooltip"),
            },
            open: ui.t("tray.open"),
            mute: ui.t("tray.mute"),
            deafen: ui.t("tray.deafen"),
            leave: ui.t("call.leave"),
            favourites: ui.t("tray.favourites"),
            quit: ui.t("tray.quit"),
        }
    }

    #[cfg(test)]
    fn english(tooltip: &str) -> Self {
        Self {
            tooltip: tooltip.into(),
            open: "Open gacast".into(),
            mute: "Mute microphone".into(),
            deafen: "Deafen".into(),
            leave: "Leave call".into(),
            favourites: "Favourite voice rooms".into(),
            quit: "Quit gacast".into(),
        }
    }
}

/// The icon for `state`, and the rooms its favourite entries stand for.
pub(crate) fn icon(image: &TrayImage, state: &TrayState, words: &Words) -> (TrayIcon, Vec<RoomId>) {
    let (muted, deafened) = state.call.as_ref().map_or((false, false), |c| (c.1, c.2));
    let in_call = state.call.is_some();
    let mut menu = vec![
        TrayItem::from(TrayAction::new(OPEN, &words.open)),
        TrayItem::Separator,
        // Without a call there is nothing to mute; the entries stay so the menu keeps its shape.
        TrayAction::new(MUTE, &words.mute)
            .checked(muted)
            .enabled(in_call)
            .into(),
        TrayAction::new(DEAFEN, &words.deafen)
            .checked(deafened)
            .enabled(in_call)
            .into(),
    ];
    if in_call {
        menu.push(TrayAction::new(LEAVE, &words.leave).into());
    }
    let mut rooms = Vec::new();
    if !state.favourites.is_empty() {
        menu.push(TrayItem::Separator);
        menu.push(
            TrayAction::new(FAVOURITES, &words.favourites)
                .enabled(false)
                .into(),
        );
        for (index, (room, name, here)) in state.favourites.iter().enumerate() {
            menu.push(
                TrayAction::new(format!("{ROOM_PREFIX}{index}"), name)
                    .checked(*here)
                    .into(),
            );
            rooms.push(room.clone());
        }
    }
    menu.push(TrayItem::Separator);
    menu.push(TrayAction::new(QUIT, &words.quit).into());
    let icon = TrayIcon::new(crate::APP_ID, image.clone())
        .tooltip(&words.tooltip)
        .menu(menu);
    (icon, rooms)
}

/// What a click on the icon or an entry does.
fn on_event(ui: &Ui, redraw: &RedrawSignal, rooms: &[RoomId], event: TrayEvent) {
    let id = match event {
        TrayEvent::Activated => OPEN.to_owned(),
        TrayEvent::Item(id) => id,
        TrayEvent::Failed(error) => {
            tracing::info!("no tray icon: {error}");
            return;
        }
    };
    let call = ui.with_state(|s| {
        s.active_call
            .as_ref()
            .map(|c| (c.room.clone(), c.muted, c.deafened))
    });
    match id.as_str() {
        OPEN => redraw.request_window(WindowRequest::Show),
        QUIT => redraw.request_window(WindowRequest::Quit),
        MUTE => {
            if let Some((_, muted, _)) = call {
                ui.dispatch(Command::SetMuted(!muted));
            }
        }
        DEAFEN => {
            if let Some((_, _, deafened)) = call {
                ui.dispatch(Command::SetDeafened(!deafened));
            }
        }
        LEAVE => ui.dispatch(Command::LeaveCall),
        other => {
            let room = other
                .strip_prefix(ROOM_PREFIX)
                .and_then(|i| i.parse::<usize>().ok())
                .and_then(|i| rooms.get(i));
            let Some(room) = room else {
                return;
            };
            // The room's entry is checked while the user is in its call: choosing it leaves.
            if call.is_some_and(|(here, ..)| here == *room) {
                ui.dispatch(Command::LeaveCall);
            } else {
                ui.dispatch(Command::JoinCall { room: room.clone() });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> TrayImage {
        TrayImage::from_png(ICON_PNG).expect("the tray picture decodes")
    }

    fn room(id: &str) -> RoomId {
        gacast_ui::fixtures::room_id(id)
    }

    fn actions(icon: &TrayIcon) -> Vec<(String, bool, Option<bool>)> {
        icon.items()
            .iter()
            .filter_map(|item| match item {
                TrayItem::Action(a) => {
                    Some((a.label().to_owned(), a.is_enabled(), a.checked_state()))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_favourites_are_joined_favourite_voice_rooms_up_to_five() {
        use gacast_ui::fixtures::{room as chat_room, voice_room};
        let mut s = AppState::default();
        for i in 0..7 {
            s.rooms
                .push(voice_room(&format!("v{i}"), &format!("Voice {i}"), "space"));
        }
        s.rooms.push(chat_room("chat", "Chat", false, 0, &[]));
        // A favourite chat room and an unfavoured voice room stay out.
        s.room_tags.insert(room("chat"), RoomTag::Favourite);
        for i in [0, 2, 3, 4, 5, 6] {
            s.room_tags
                .insert(room(&format!("v{i}")), RoomTag::Favourite);
        }
        s.room_tags.insert(room("v1"), RoomTag::LowPriority);
        s.active_call = Some(gacast_core::ActiveCall {
            room: room("v3"),
            state: gacast_core::CallPhase::Connected,
            muted: true,
            deafened: false,
            camera_on: false,
            screen_sharing: false,
            participants: Vec::new(),
        });
        let state = TrayState::of(&s);
        assert_eq!(state.call, Some(("Voice 3".into(), true, false)));
        let names: Vec<_> = state
            .favourites
            .iter()
            .map(|f| (f.1.as_str(), f.2))
            .collect();
        assert_eq!(
            names,
            vec![
                ("Voice 0", false),
                ("Voice 2", false),
                ("Voice 3", true),
                ("Voice 4", false),
                ("Voice 5", false),
            ]
        );
    }

    #[test]
    fn the_picture_is_the_app_icon_at_64_pixels() {
        let image = image();
        assert_eq!((image.width(), image.height()), (64, 64));
    }

    #[test]
    fn without_a_call_mute_and_deafen_are_greyed_out() {
        let state = TrayState {
            call: None,
            favourites: Vec::new(),
        };
        let (icon, rooms) = icon(&image(), &state, &Words::english("gacast"));
        assert!(rooms.is_empty());
        assert_eq!(icon.tooltip_text(), "gacast");
        assert_eq!(
            actions(&icon),
            vec![
                ("Open gacast".into(), true, None),
                ("Mute microphone".into(), false, Some(false)),
                ("Deafen".into(), false, Some(false)),
                ("Quit gacast".into(), true, None),
            ]
        );
    }

    #[test]
    fn in_a_call_the_menu_mutes_leaves_and_checks_the_room() {
        let state = TrayState {
            call: Some(("Lounge".into(), true, false)),
            favourites: vec![
                (room("a"), "Lounge".into(), true),
                (room("b"), "Games".into(), false),
            ],
        };
        let (icon, rooms) = icon(
            &image(),
            &state,
            &Words::english("gacast · In a call in Lounge"),
        );
        assert_eq!(rooms, vec![room("a"), room("b")]);
        assert_eq!(icon.tooltip_text(), "gacast · In a call in Lounge");
        assert_eq!(
            actions(&icon),
            vec![
                ("Open gacast".into(), true, None),
                ("Mute microphone".into(), true, Some(true)),
                ("Deafen".into(), true, Some(false)),
                ("Leave call".into(), true, None),
                ("Favourite voice rooms".into(), false, None),
                ("Lounge".into(), true, Some(true)),
                ("Games".into(), true, Some(false)),
                ("Quit gacast".into(), true, None),
            ]
        );
        assert_eq!(icon.find_action("room.1").unwrap().label(), "Games");
    }
}
