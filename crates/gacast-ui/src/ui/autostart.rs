//! The Autostart card of Settings > General: whether gacast starts in the tray when the user
//! signs in to the desktop. The app hands in what writes the setting; without it the card is
//! not shown.

use std::rc::Rc;

use super::Ui;

/// Where the "start when I sign in" setting lives on this system: an XDG autostart entry on
/// Linux. The app sets one with [`Ui::set_autostart`] where it can write it.
pub trait Autostart {
    /// Whether gacast starts when the user signs in.
    fn enabled(&self) -> bool;
    /// Turns starting at sign-in on or off. The error is shown under the switch.
    ///
    /// # Errors
    ///
    /// If the setting could not be written.
    fn set_enabled(&self, enabled: bool) -> Result<(), String>;
}

impl Ui {
    /// Shows the Autostart card, run by `autostart`, or hides it with `None`.
    pub fn set_autostart(&self, autostart: Option<Rc<dyn Autostart>>) {
        *self.inner.autostart.borrow_mut() = autostart;
        *self.inner.autostart_error.borrow_mut() = None;
        self.inner.regions.settings_page.mark_stale();
    }

    /// Whether gacast starts at sign-in, or `None` when this system has no such setting.
    pub(crate) fn autostart_enabled(&self) -> Option<bool> {
        self.inner.autostart.borrow().as_ref().map(|a| a.enabled())
    }

    /// Why the last change failed, until the next change.
    pub(crate) fn autostart_error(&self) -> Option<String> {
        self.inner.autostart_error.borrow().clone()
    }

    /// The switch of the card.
    pub(crate) fn toggle_autostart(&self, enabled: bool) {
        let Some(autostart) = self.inner.autostart.borrow().clone() else {
            return;
        };
        let error = autostart.set_enabled(enabled).err();
        *self.inner.autostart_error.borrow_mut() = error;
        self.inner.regions.settings_page.mark_stale();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;
    use crate::{RecordingSink, fixtures};

    struct Fake {
        on: Cell<bool>,
        fail: RefCell<Option<String>>,
    }

    impl Autostart for Fake {
        fn enabled(&self) -> bool {
            self.on.get()
        }

        fn set_enabled(&self, enabled: bool) -> Result<(), String> {
            if let Some(why) = self.fail.borrow().clone() {
                return Err(why);
            }
            self.on.set(enabled);
            Ok(())
        }
    }

    #[test]
    fn the_switch_writes_through_and_keeps_a_failure() {
        let ui = Ui::new(fixtures::signed_in_with_spaces(), RecordingSink::new());
        assert_eq!(ui.autostart_enabled(), None);
        let fake = Rc::new(Fake {
            on: Cell::new(false),
            fail: RefCell::new(None),
        });
        ui.set_autostart(Some(fake.clone()));
        assert_eq!(ui.autostart_enabled(), Some(false));
        ui.toggle_autostart(true);
        assert_eq!(ui.autostart_enabled(), Some(true));
        assert_eq!(ui.autostart_error(), None);
        *fake.fail.borrow_mut() = Some("read-only".into());
        ui.toggle_autostart(false);
        assert_eq!(ui.autostart_enabled(), Some(true));
        assert_eq!(ui.autostart_error().as_deref(), Some("read-only"));
    }
}
