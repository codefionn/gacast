//! Where the user is in Settings and where they were: the places Back and Forward step
//! through, and the breadcrumb above the page.

use gacast_core::{Command, RoomId, Selection};

use super::{MainKey, SettingsTab, Ui};

/// A place in Settings that Back and Forward can return to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsPlace {
    Tab(SettingsTab),
    /// The panel of an extension, by the extension's id.
    Panel(String),
    /// The page of the echo setup, under Audio and calls.
    EchoSetup,
}

/// What the library list of Licenses is built from: the filter typed over it and the groups
/// the user opened, by their place in the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LicensesKey {
    /// The filter, trimmed and in lower case. Empty shows every group, closed.
    pub filter: String,
    pub open: Vec<usize>,
}

/// The places visited in Settings, oldest first, and the one that shows.
#[derive(Debug)]
pub(crate) struct SettingsHistory {
    places: Vec<SettingsPlace>,
    at: usize,
    /// What showed before Settings opened: Close goes back there.
    from: Option<CameFrom>,
}

/// What showed before Settings opened: the selection, and whether the home page lay over it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CameFrom {
    selection: Selection,
    home: bool,
}

impl SettingsHistory {
    /// More places than this and the oldest is forgotten.
    const KEPT: usize = 64;

    pub(crate) fn new(start: SettingsTab) -> Self {
        Self {
            places: vec![SettingsPlace::Tab(start)],
            at: 0,
            from: None,
        }
    }

    fn current(&self) -> &SettingsPlace {
        &self.places[self.at]
    }

    /// Goes to `place` as a new step: the places Forward led to are dropped. Going to the
    /// place that shows is no step.
    fn visit(&mut self, place: SettingsPlace) {
        if *self.current() == place {
            return;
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

    /// The layout editor covers the General page that shows. Back and the crumbs leave it
    /// before they go anywhere else.
    fn editor_covers(&self) -> bool {
        self.editing()
            && self.inner.open_panel.borrow().is_none()
            && self.settings_tab() == SettingsTab::General
    }

    /// Whether Back has somewhere to go.
    #[must_use]
    pub fn can_settings_back(&self) -> bool {
        self.editor_covers() || self.inner.settings_history.borrow().at > 0
    }

    /// Whether Forward has somewhere to go.
    #[must_use]
    pub fn can_settings_forward(&self) -> bool {
        let history = self.inner.settings_history.borrow();
        history.at + 1 < history.places.len()
    }

    /// Records `place` as the step that shows now.
    pub(super) fn visit_settings(&self, place: SettingsPlace) {
        self.inner.settings_history.borrow_mut().visit(place);
    }

    /// Settings were left, or opened from elsewhere: the steps start over at the tab that
    /// shows.
    ///
    /// This runs before the command that leaves or opens Settings reaches core, so the
    /// selection read here is the one Settings opens over. From inside Settings the place
    /// remembered before stays.
    pub(super) fn reset_settings_history(&self) {
        let selection = self.with_state(|s| s.selection.clone());
        let home = self.inner.home_open.get();
        let mut history = self.inner.settings_history.borrow_mut();
        let from = match selection {
            Selection::Profile if !home => history.from.take(),
            selection => Some(CameFrom { selection, home }),
        };
        // A page under a tab is a step from the tab: a fresh start shows the tab.
        self.inner.echo_page.set(false);
        *history = SettingsHistory::new(self.settings_tab());
        history.from = from;
    }

    /// Whether Settings (a tab's page or an extension's panel) fills the main pane.
    fn settings_showing(&self) -> bool {
        !self.inner.home_open.get() && self.with_state(|s| s.selection == Selection::Profile)
    }

    /// Leaves Settings for what showed before it opened: the room, the list or the home page.
    /// A room or space that is gone by now, or nothing remembered, leads to the direct
    /// messages.
    pub fn close_settings(&self) {
        let from = self.inner.settings_history.borrow_mut().from.take();
        let room = |id: &RoomId| self.with_state(|s| s.rooms.iter().any(|r| r.id == *id));
        let space = |id: &RoomId| self.with_state(|s| s.spaces.iter().any(|r| r.id == *id));
        let home = from.as_ref().is_some_and(|f| f.home);
        self.dispatch(match from.map(|f| f.selection) {
            Some(Selection::Room(id)) if room(&id) => Command::SelectRoom(id),
            Some(Selection::Space(id)) if space(&id) => Command::SelectSpace(id),
            Some(Selection::Homeserver) => Command::SelectHomeserver,
            Some(Selection::Explore) => Command::OpenExplore,
            Some(Selection::Browse(id)) if space(&id) => Command::BrowseSpace {
                name: self.with_state(|s| {
                    s.spaces
                        .iter()
                        .find(|sp| sp.id == id)
                        .map(|sp| sp.name.clone())
                        .unwrap_or_default()
                }),
                space: id,
            },
            _ => Command::SelectDms,
        });
        if home {
            self.open_home();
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

    /// Shows `place` without recording a step. False when the place is gone: an extension
    /// that has no panel now.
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

    /// One step from the mouse's back or forward button. Returns whether Settings shows and
    /// had somewhere to go.
    pub fn navigate(&self, navigation: schnellui::Navigation) -> bool {
        let shows = matches!(
            self.main_key(),
            MainKey::Profile(..) | MainKey::ExtensionPanel { .. }
        );
        match navigation {
            schnellui::Navigation::Back if shows && self.can_settings_back() => {
                self.settings_back();
                true
            }
            schnellui::Navigation::Forward if shows && self.can_settings_forward() => {
                self.settings_forward();
                true
            }
            _ => false,
        }
    }

    /// Back: leaves the layout editor when it covers the page, else shows the place before
    /// this one. A place that is gone is skipped and forgotten.
    pub fn settings_back(&self) {
        self.inner.nav_used.set(Some(NavUsed::Back));
        if self.editor_covers() {
            self.editor_cancel();
            return;
        }
        loop {
            let (index, place) = {
                let history = self.inner.settings_history.borrow();
                if history.at == 0 {
                    return;
                }
                (history.at - 1, history.places[history.at - 1].clone())
            };
            if self.show_settings_place(&place) {
                self.inner.settings_history.borrow_mut().at = index;
                return;
            }
            self.inner.settings_history.borrow_mut().forget(index);
        }
    }

    /// Forward: shows the place Back came from.
    pub fn settings_forward(&self) {
        self.inner.nav_used.set(Some(NavUsed::Forward));
        loop {
            let (index, place) = {
                let history = self.inner.settings_history.borrow();
                if history.at + 1 >= history.places.len() {
                    return;
                }
                (history.at + 1, history.places[history.at + 1].clone())
            };
            if self.show_settings_place(&place) {
                self.inner.settings_history.borrow_mut().at = index;
                return;
            }
            self.inner.settings_history.borrow_mut().forget(index);
        }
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
            back: self.can_settings_back(),
            forward: self.can_settings_forward(),
        }
    }

    /// The key of the kept control that takes the keyboard after `used` replaced the bar:
    /// the button that was used while it still leads somewhere, else the other one. A crumb
    /// is gone after its click, so Back, which undoes it, takes over.
    pub(crate) fn nav_focus_key(&self, used: NavUsed) -> Option<&'static str> {
        let (back, forward) = (self.can_settings_back(), self.can_settings_forward());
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

    fn tab(tab: SettingsTab) -> SettingsPlace {
        SettingsPlace::Tab(tab)
    }

    #[test]
    fn a_visit_after_going_back_drops_the_forward_places() {
        let mut history = SettingsHistory::new(SettingsTab::Account);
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
        let mut history = SettingsHistory::new(SettingsTab::Account);
        history.visit(tab(SettingsTab::Account));
        assert_eq!(history.places.len(), 1);
    }

    #[test]
    fn forgetting_a_place_joins_equal_neighbors() {
        let mut history = SettingsHistory::new(SettingsTab::Extensions);
        history.visit(SettingsPlace::Panel("x".into()));
        history.visit(tab(SettingsTab::Extensions));
        history.forget(1);
        assert_eq!(history.places, [tab(SettingsTab::Extensions)]);
        assert_eq!(history.at, 0);
    }

    #[test]
    fn the_oldest_place_is_forgotten_past_the_limit() {
        let mut history = SettingsHistory::new(SettingsTab::Account);
        for i in 0..SettingsHistory::KEPT * 2 {
            history.visit(tab(SettingsTab::ALL[i % SettingsTab::ALL.len()]));
        }
        assert_eq!(history.places.len(), SettingsHistory::KEPT);
        assert_eq!(history.at, SettingsHistory::KEPT - 1);
    }
}
