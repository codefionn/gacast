//! Where the user is and where they were: unified Back and Forward navigation across chats,
//! rooms, spaces, Home, Explore and Settings, plus the breadcrumb above Settings pages.

use gacast_core::{AppState, Command, RoomId, Selection};

use super::{ListCtx, RootKey, SettingsTab, Ui, list_context};

/// Which room list was beside an open room, so stepping back to that room restores its list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomListContext {
    Dms,
    Homeserver,
    Space(RoomId),
}

/// A place in Settings that Back and Forward can return to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsPlace {
    Tab(SettingsTab),
    /// The panel of an extension, by the extension's id.
    Panel(String),
    /// The page of the echo setup, under Audio and calls.
    EchoSetup,
}

/// Any place in the shell that Back and Forward step through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavPlace {
    /// Direct messages with no chat open.
    Dms,
    /// The homeserver's list with no room open.
    Homeserver,
    /// A space with no room open.
    Space(RoomId),
    /// An open chat or room, with the list it was opened from.
    Room {
        id: RoomId,
        context: RoomListContext,
    },
    /// Explore public rooms.
    Explore,
    /// Browse rooms of a space.
    Browse(RoomId),
    /// The home page (notifications and accounts).
    Home,
    /// A tab or sub-page of Settings.
    Settings(SettingsPlace),
}

/// What the library list of Licenses is built from: the filter typed over it and the groups
/// the user opened, by their place in the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LicensesKey {
    /// The filter, trimmed and in lower case. Empty shows every group, closed.
    pub filter: String,
    pub open: Vec<usize>,
}

/// The places visited in the shell, oldest first, and the one that shows.
#[derive(Debug)]
pub(crate) struct NavHistory {
    places: Vec<NavPlace>,
    at: usize,
    /// The last non-Settings place shown before Settings opened: Close and Escape return there.
    from: Option<NavPlace>,
}

impl NavHistory {
    /// More places than this and the oldest is forgotten.
    const KEPT: usize = 64;

    pub(crate) fn new(start: NavPlace) -> Self {
        Self {
            places: vec![start],
            at: 0,
            from: None,
        }
    }

    fn current(&self) -> &NavPlace {
        &self.places[self.at]
    }

    /// Goes to `place` as a new step: the places Forward led to are dropped. Going to the
    /// place that shows is no step.
    pub(crate) fn visit(&mut self, place: NavPlace) {
        if *self.current() == place {
            return;
        }
        // Remember what showed outside Settings before stepping into Settings, so Close and
        // Escape leave Settings in one step even after visiting several tabs.
        if matches!(place, NavPlace::Settings(_))
            && !matches!(self.current(), NavPlace::Settings(_))
        {
            self.from = Some(self.current().clone());
        }
        self.places.truncate(self.at + 1);
        self.places.push(place);
        if self.places.len() > Self::KEPT {
            self.places.remove(0);
        }
        self.at = self.places.len() - 1;
    }

    /// Removes the place at `index`, which cannot be shown any more. Two equal places that
    /// become neighbors are one step.
    fn forget(&mut self, index: usize) {
        self.places.remove(index);
        if index < self.at {
            self.at -= 1;
        }
        let mut i = 1;
        while i < self.places.len() {
            if self.places[i] == self.places[i - 1] {
                self.places.remove(i);
                if i <= self.at {
                    self.at -= 1;
                }
            } else {
                i += 1;
            }
        }
    }
}

/// One part of the breadcrumb. A crumb with a `target` is a button that goes there, the last
/// crumb names the page that shows and has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    pub target: Option<SettingsPlace>,
}

/// What the Back, Forward and breadcrumb bar shows. A change replaces the bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NavKey {
    pub crumbs: Vec<Crumb>,
    pub back: bool,
    pub forward: bool,
}

/// The control of the bar that was used last. It keeps the keyboard when the bar is replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NavUsed {
    Back,
    Forward,
    Crumb,
}

/// The keys of the bar's kept controls.
pub(crate) const NAV_BACK: &str = "settings/nav/back";
pub(crate) const NAV_FORWARD: &str = "settings/nav/forward";

/// Derives the room list context for an open room from `s`.
pub(super) fn room_list_context(s: &AppState, room: &RoomId) -> RoomListContext {
    match list_context(s) {
        ListCtx::Space(id) => RoomListContext::Space(id),
        ListCtx::Homeserver => RoomListContext::Homeserver,
        ListCtx::Dms | ListCtx::Hidden => {
            if s.rooms.iter().any(|r| r.id == *room && r.is_dm) {
                RoomListContext::Dms
            } else {
                RoomListContext::Homeserver
            }
        }
    }
}

/// Derives the starting navigation place from `s` and the default settings tab.
pub(super) fn initial_nav_place(s: &AppState, tab: SettingsTab) -> NavPlace {
    match &s.selection {
        Selection::Dms => NavPlace::Dms,
        Selection::Homeserver => NavPlace::Homeserver,
        Selection::Space(id) => NavPlace::Space(id.clone()),
        Selection::Room(id) => NavPlace::Room {
            id: id.clone(),
            context: room_list_context(s, id),
        },
        Selection::Explore => NavPlace::Explore,
        Selection::Browse(id) => NavPlace::Browse(id.clone()),
        Selection::Profile => NavPlace::Settings(SettingsPlace::Tab(tab)),
    }
}

impl Ui {
    /// The place in Settings that shows now or opens next.
    #[must_use]
    pub fn settings_place(&self) -> SettingsPlace {
        match self.inner.open_panel.borrow().as_ref() {
            Some(id) => SettingsPlace::Panel(id.clone()),
            None if self.echo_page() => SettingsPlace::EchoSetup,
            None => SettingsPlace::Tab(self.settings_tab()),
        }
    }

    /// The place in the shell that shows right now.
    #[must_use]
    pub fn nav_place(&self) -> NavPlace {
        if self.inner.home_open.get() {
            return NavPlace::Home;
        }
        self.with_state(|s| match &s.selection {
            Selection::Dms => NavPlace::Dms,
            Selection::Homeserver => NavPlace::Homeserver,
            Selection::Space(id) => NavPlace::Space(id.clone()),
            Selection::Room(id) => NavPlace::Room {
                id: id.clone(),
                context: room_list_context(s, id),
            },
            Selection::Explore => NavPlace::Explore,
            Selection::Browse(id) => NavPlace::Browse(id.clone()),
            Selection::Profile => NavPlace::Settings(self.settings_place()),
        })
    }

    /// The layout editor covers the General page that shows. Back and the crumbs leave it
    /// before they go anywhere else.
    fn editor_covers(&self) -> bool {
        self.settings_showing()
            && self.editing()
            && self.inner.open_panel.borrow().is_none()
            && self.settings_tab() == SettingsTab::General
    }

    /// Whether `place` can still be navigated to (its room, space or extension panel exists).
    fn nav_place_available(&self, place: &NavPlace) -> bool {
        match place {
            NavPlace::Room { id, .. } => self.with_state(|s| s.rooms.iter().any(|r| r.id == *id)),
            NavPlace::Space(id) | NavPlace::Browse(id) => {
                self.with_state(|s| s.spaces.iter().any(|sp| sp.id == *id))
            }
            NavPlace::Settings(SettingsPlace::Panel(id)) => {
                self.with_state(|s| s.panels.iter().any(|p| p.extension == *id))
            }
            NavPlace::Dms
            | NavPlace::Homeserver
            | NavPlace::Explore
            | NavPlace::Home
            | NavPlace::Settings(SettingsPlace::Tab(_) | SettingsPlace::EchoSetup) => true,
        }
    }

    /// Whether Back has somewhere to go.
    #[must_use]
    pub fn can_back(&self) -> bool {
        if self.editor_covers() {
            return true;
        }
        let history = self.inner.nav_history.borrow();
        history.places[..history.at]
            .iter()
            .any(|p| self.nav_place_available(p))
    }

    /// Whether Forward has somewhere to go.
    #[must_use]
    pub fn can_forward(&self) -> bool {
        let history = self.inner.nav_history.borrow();
        history
            .places
            .get(history.at + 1..)
            .is_some_and(|rest| rest.iter().any(|p| self.nav_place_available(p)))
    }

    /// Whether Back has somewhere to go (alias kept for settings tests).
    #[must_use]
    pub fn can_settings_back(&self) -> bool {
        self.can_back()
    }

    /// Whether Forward has somewhere to go (alias kept for settings tests).
    #[must_use]
    pub fn can_settings_forward(&self) -> bool {
        self.can_forward()
    }

    /// Records `place` as the step that shows now, unless an internal history step is running.
    pub(super) fn visit_nav(&self, place: NavPlace) {
        if self.inner.navigating.get() {
            return;
        }
        self.inner.nav_history.borrow_mut().visit(place);
    }

    /// Records a Settings place when Settings is currently on screen.
    pub(super) fn visit_settings(&self, place: SettingsPlace) {
        if self.settings_showing() {
            self.visit_nav(NavPlace::Settings(place));
        }
    }

    /// Starts the navigation history over at the current place (on account switch or reset).
    pub(super) fn reset_nav_history(&self) {
        self.inner.echo_page.set(false);
        let place = self.nav_place();
        *self.inner.nav_history.borrow_mut() = NavHistory::new(place);
    }

    /// Whether Settings (a tab's page or an extension's panel) fills the main pane.
    pub(super) fn settings_showing(&self) -> bool {
        !self.inner.home_open.get() && self.with_state(|s| s.selection == Selection::Profile)
    }

    /// Leaves Settings for what showed before it opened: the room, the list or the home page.
    /// A room or space that is gone by now, or nothing remembered, leads to the direct
    /// messages.
    pub fn close_settings(&self) {
        let from = self.inner.nav_history.borrow_mut().from.take();
        let target = from
            .filter(|place| {
                !matches!(place, NavPlace::Settings(_)) && self.nav_place_available(place)
            })
            .unwrap_or(NavPlace::Dms);
        if self.show_nav_place(&target) {
            self.visit_nav(self.nav_place());
        }
    }

    /// The filter and the open groups of the library list of Licenses.
    pub(crate) fn licenses_key(&self) -> LicensesKey {
        self.inner.licenses_view.borrow().clone()
    }

    /// Narrows the library list of Licenses to the libraries and licenses whose name
    /// contains `text`, whatever the case. The list follows at once.
    pub(crate) fn set_licenses_filter(&self, text: &str) {
        self.inner.licenses_view.borrow_mut().filter = text.trim().to_lowercase();
    }

    /// Opens or closes the group `index` of the library list of Licenses. The row that was
    /// clicked keeps the keyboard: `focus` is its kept reference.
    pub(crate) fn toggle_license_group(&self, index: usize, focus: &str) {
        {
            let mut view = self.inner.licenses_view.borrow_mut();
            match view.open.iter().position(|at| *at == index) {
                Some(at) => {
                    view.open.remove(at);
                }
                None => view.open.push(index),
            }
        }
        *self.inner.focus_key.borrow_mut() = Some(focus.to_owned());
    }

    /// Puts `text` on the clipboard and says how it went in the copy note: a sign-in link, a
    /// sign-in code, an account page's address.
    pub(crate) fn copy_text(&self, text: &str) {
        let note = match self.inner.clipboard.borrow().write_text(text) {
            Ok(()) => gacast_core::Message::new("copy.done"),
            Err(e) => gacast_core::Message::with_error("copy.failed", e),
        };
        self.inner.sig.copy_note.set(Some(note));
    }

    /// Escape in Settings, when nothing else took it: leaves like the Close button. The layout
    /// editor keeps its page, so unsaved changes are not lost to a stray key.
    pub(super) fn escape_settings(&self) -> bool {
        if !self.settings_showing() || self.editing() {
            return false;
        }
        // An open side panel hands Escape back to where the keyboard was first.
        let dock = self
            .inner
            .regions
            .dock
            .key
            .borrow()
            .as_ref()
            .is_some_and(super::DockKey::is_open);
        if dock {
            return false;
        }
        self.close_settings();
        true
    }

    /// Runs `f` with `navigating` set so internal dispatches do not push onto history.
    pub(super) fn while_navigating<R>(&self, f: impl FnOnce() -> R) -> R {
        let prev = self.inner.navigating.replace(true);
        let out = f();
        self.inner.navigating.set(prev);
        out
    }

    /// Shows `place` without recording a step. False when the place is gone: a room or space
    /// the user left, or an extension that has no panel now.
    fn show_nav_place(&self, place: &NavPlace) -> bool {
        if !self.nav_place_available(place) {
            return false;
        }
        self.while_navigating(|| match place {
            NavPlace::Dms => {
                self.dispatch(Command::SelectDms);
                true
            }
            NavPlace::Homeserver => {
                self.dispatch(Command::SelectHomeserver);
                true
            }
            NavPlace::Space(id) => {
                self.dispatch(Command::SelectSpace(id.clone()));
                true
            }
            NavPlace::Room { id, context } => {
                let is_dm = self.with_state(|s| s.rooms.iter().any(|r| r.id == *id && r.is_dm));
                match context {
                    RoomListContext::Space(space_id)
                        if self.with_state(|s| s.spaces.iter().any(|sp| sp.id == *space_id)) =>
                    {
                        self.dispatch(Command::SelectSpace(space_id.clone()));
                    }
                    RoomListContext::Homeserver if !is_dm => {
                        self.dispatch(Command::SelectHomeserver);
                    }
                    RoomListContext::Dms => {
                        self.dispatch(Command::SelectDms);
                    }
                    _ if is_dm => {
                        self.dispatch(Command::SelectDms);
                    }
                    _ => {
                        self.dispatch(Command::SelectHomeserver);
                    }
                }
                self.dispatch(Command::SelectRoom(id.clone()));
                true
            }
            NavPlace::Explore => {
                self.dispatch(Command::OpenExplore);
                true
            }
            NavPlace::Browse(id) => {
                let name = self.with_state(|s| {
                    s.spaces
                        .iter()
                        .find(|sp| sp.id == *id)
                        .map(|sp| sp.name.clone())
                        .unwrap_or_default()
                });
                self.dispatch(Command::BrowseSpace {
                    space: id.clone(),
                    name,
                });
                true
            }
            NavPlace::Home => {
                self.inner.home_open.set(true);
                self.dispatch(Command::OpenNotices);
                self.end_preview_off_profile();
                true
            }
            NavPlace::Settings(settings_place) => {
                if !self.settings_showing() {
                    self.dispatch(Command::OpenProfile);
                }
                self.show_settings_place(settings_place)
            }
        })
    }

    /// Shows `place` inside Settings without recording a step. False when the place is gone: an
    /// extension that has no panel now.
    fn show_settings_place(&self, place: &SettingsPlace) -> bool {
        match place {
            SettingsPlace::Tab(tab) => {
                *self.inner.open_panel.borrow_mut() = None;
                self.inner.settings_tab.set(*tab);
                self.inner.echo_page.set(false);
                self.inner.device_open.set(None);
                self.end_preview_off_profile();
                true
            }
            SettingsPlace::EchoSetup => {
                *self.inner.open_panel.borrow_mut() = None;
                self.inner.settings_tab.set(SettingsTab::Audio);
                self.inner.echo_page.set(true);
                self.inner.device_open.set(None);
                self.end_preview_off_profile();
                true
            }
            SettingsPlace::Panel(id) => {
                if !self.with_state(|s| s.panels.iter().any(|p| p.extension == *id)) {
                    return false;
                }
                self.inner.settings_tab.set(SettingsTab::Extensions);
                self.inner.echo_page.set(false);
                *self.inner.open_panel.borrow_mut() = Some(id.clone());
                true
            }
        }
    }

    /// Goes to `place` as a new step, as a crumb does. With the layout editor open on the
    /// page, the crumbs of Settings and General leave the editor, which asks first when it
    /// has changes.
    pub fn go_to_settings_place(&self, place: SettingsPlace) {
        if self.with_state(|s| s.selection != Selection::Profile) {
            return;
        }
        if self.editor_covers() && place == SettingsPlace::Tab(SettingsTab::General) {
            self.editor_cancel();
        } else if self.show_settings_place(&place) {
            self.visit_settings(place);
        }
        self.inner.nav_used.set(Some(NavUsed::Crumb));
    }

    /// One step from the mouse's back or forward button, browser keys, or keyboard shortcut.
    /// Returns whether the shell shows and had somewhere to go.
    pub fn navigate(&self, navigation: schnellui::Navigation) -> bool {
        if self.root_key() != RootKey::Shell {
            return false;
        }
        match navigation {
            schnellui::Navigation::Back if self.can_back() => {
                self.go_back();
                true
            }
            schnellui::Navigation::Forward if self.can_forward() => {
                self.go_forward();
                true
            }
            _ => false,
        }
    }

    /// Back from a UI button: steps back and keeps keyboard focus on the nav buttons.
    pub(crate) fn go_back_from_button(&self) {
        self.inner.nav_used.set(Some(NavUsed::Back));
        self.go_back();
    }

    /// Forward from a UI button: steps forward and keeps keyboard focus on the nav buttons.
    pub(crate) fn go_forward_from_button(&self) {
        self.inner.nav_used.set(Some(NavUsed::Forward));
        self.go_forward();
    }

    /// Back: leaves the layout editor when it covers the page, else shows the place before
    /// this one across rooms, chats, spaces, Home, Explore and Settings. A place that is gone
    /// is skipped and forgotten.
    pub fn go_back(&self) {
        if self.editor_covers() {
            self.editor_cancel();
            return;
        }
        loop {
            let (index, place) = {
                let history = self.inner.nav_history.borrow();
                if history.at == 0 {
                    return;
                }
                (history.at - 1, history.places[history.at - 1].clone())
            };
            if self.show_nav_place(&place) {
                self.inner.nav_history.borrow_mut().at = index;
                return;
            }
            self.inner.nav_history.borrow_mut().forget(index);
        }
    }

    /// Forward: shows the place Back came from.
    pub fn go_forward(&self) {
        loop {
            let (index, place) = {
                let history = self.inner.nav_history.borrow();
                if history.at + 1 >= history.places.len() {
                    return;
                }
                (history.at + 1, history.places[history.at + 1].clone())
            };
            if self.show_nav_place(&place) {
                self.inner.nav_history.borrow_mut().at = index;
                return;
            }
            self.inner.nav_history.borrow_mut().forget(index);
        }
    }

    /// Back (alias kept for settings callers and tests).
    pub fn settings_back(&self) {
        self.go_back_from_button();
    }

    /// Forward (alias kept for settings callers and tests).
    pub fn settings_forward(&self) {
        self.go_forward_from_button();
    }

    /// The breadcrumb of the place that shows: Settings, the tab, and the page under the tab
    /// when one is open. Settings leads to the first tab.
    #[must_use]
    pub fn settings_crumbs(&self) -> Vec<Crumb> {
        let first = SettingsTab::ALL[0];
        let tab = self.settings_tab();
        let go = |tab: SettingsTab| Some(SettingsPlace::Tab(tab));
        let root = |target| Crumb {
            label: self.t("settings.tabs"),
            target,
        };
        let panel = self.inner.open_panel.borrow().clone();
        if let Some(id) = panel {
            let name = self.with_state(|s| {
                s.extensions
                    .iter()
                    .find(|e| e.id == id)
                    .map_or_else(|| id.clone(), |e| e.name.clone())
            });
            return vec![
                root(go(first)),
                Crumb {
                    label: self.tab_label(tab),
                    target: go(tab),
                },
                Crumb {
                    label: name,
                    target: None,
                },
            ];
        }
        let under = if self.editor_covers() {
            Some(self.t("layout.editor.title"))
        } else if self.echo_page() {
            Some(self.t("echo.title"))
        } else {
            None
        };
        if let Some(label) = under {
            return vec![
                root(go(first)),
                Crumb {
                    label: self.tab_label(tab),
                    target: go(tab),
                },
                Crumb {
                    label,
                    target: None,
                },
            ];
        }
        // Settings is a link on every page, the first tab's too, so the bar has one look
        // wherever it is. There it leads to where the user already is.
        vec![
            root(go(first)),
            Crumb {
                label: self.tab_label(tab),
                target: None,
            },
        ]
    }

    pub(crate) fn settings_nav_key(&self) -> NavKey {
        NavKey {
            crumbs: self.settings_crumbs(),
            back: self.can_back(),
            forward: self.can_forward(),
        }
    }

    /// The key of the kept control that takes the keyboard after `used` replaced the bar:
    /// the button that was used while it still leads somewhere, else the other one. A crumb
    /// is gone after its click, so Back, which undoes it, takes over.
    pub(crate) fn nav_focus_key(&self, used: NavUsed) -> Option<&'static str> {
        let (back, forward) = (self.can_back(), self.can_forward());
        match used {
            NavUsed::Back | NavUsed::Crumb if back => Some(NAV_BACK),
            NavUsed::Back | NavUsed::Crumb => forward.then_some(NAV_FORWARD),
            NavUsed::Forward if forward => Some(NAV_FORWARD),
            NavUsed::Forward => back.then_some(NAV_BACK),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(tab: SettingsTab) -> NavPlace {
        NavPlace::Settings(SettingsPlace::Tab(tab))
    }

    fn room(id: &str) -> NavPlace {
        NavPlace::Room {
            id: RoomId::new(id).expect("id"),
            context: RoomListContext::Dms,
        }
    }

    #[test]
    fn a_visit_after_going_back_drops_the_forward_places() {
        let mut history = NavHistory::new(tab(SettingsTab::Account));
        history.visit(tab(SettingsTab::Security));
        history.visit(tab(SettingsTab::Audio));
        history.at = 1;
        history.visit(tab(SettingsTab::General));
        assert_eq!(
            history.places,
            [
                tab(SettingsTab::Account),
                tab(SettingsTab::Security),
                tab(SettingsTab::General)
            ]
        );
        assert_eq!(history.at, 2);
    }

    #[test]
    fn visiting_the_place_that_shows_is_no_step() {
        let mut history = NavHistory::new(tab(SettingsTab::Account));
        history.visit(tab(SettingsTab::Account));
        assert_eq!(history.places.len(), 1);
    }

    #[test]
    fn forgetting_a_place_joins_equal_neighbors() {
        let mut history = NavHistory::new(tab(SettingsTab::Extensions));
        history.visit(NavPlace::Settings(SettingsPlace::Panel("x".into())));
        history.visit(tab(SettingsTab::Extensions));
        history.forget(1);
        assert_eq!(history.places, [tab(SettingsTab::Extensions)]);
        assert_eq!(history.at, 0);
    }

    #[test]
    fn the_oldest_place_is_forgotten_past_the_limit() {
        let mut history = NavHistory::new(tab(SettingsTab::Account));
        for i in 0..NavHistory::KEPT * 2 {
            history.visit(tab(SettingsTab::ALL[i % SettingsTab::ALL.len()]));
        }
        assert_eq!(history.places.len(), NavHistory::KEPT);
        assert_eq!(history.at, NavHistory::KEPT - 1);
    }

    #[test]
    fn entering_settings_remembers_the_room_before_it_across_tabs() {
        let mut history = NavHistory::new(NavPlace::Dms);
        history.visit(room("!a:x"));
        history.visit(tab(SettingsTab::Account));
        assert_eq!(history.from, Some(room("!a:x")));
        history.visit(tab(SettingsTab::Security));
        assert_eq!(history.from, Some(room("!a:x")));
    }
}
