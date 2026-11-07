//! The app-wide storage passphrase as the screens see it.
//!
//! With no secret store, one storage passphrase protects the keys of every account (or none,
//! when the user skipped it). The app keeps the key material and does the work. This holds what
//! the Settings card shows, and refuses commands that cannot work, with no event sent.

use zeroize::Zeroizing;

use crate::{message::Message, state::Command};

/// What the app reports about the storage passphrase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageSettings {
    /// The app keeps account keys under its own storage key. False with a secret store.
    pub used: bool,
    /// A storage passphrase is set. False after Skip.
    pub has_passphrase: bool,
}

/// The storage passphrase as the UI sees it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StorageState {
    /// The app keeps account keys under its own storage key, so Settings shows the Storage card.
    pub used: bool,
    /// A storage passphrase is set.
    pub has_passphrase: bool,
    /// Why the last change did not happen.
    pub error: Option<Message>,
}

impl StorageState {
    /// Sets a passphrase where there is none.
    pub(crate) fn set(&mut self, new: &Zeroizing<String>, cmd: Command) -> Option<Command> {
        if !self.used || self.has_passphrase || new.is_empty() {
            return None;
        }
        self.error = None;
        Some(cmd)
    }

    /// Changes the passphrase. Both must be non-empty.
    pub(crate) fn change(
        &mut self,
        current: &Zeroizing<String>,
        new: &Zeroizing<String>,
        cmd: Command,
    ) -> Option<Command> {
        if !self.used || !self.has_passphrase || current.is_empty() || new.is_empty() {
            return None;
        }
        self.error = None;
        Some(cmd)
    }

    /// Removes the passphrase, which needs the current one.
    pub(crate) fn remove(&mut self, current: &Zeroizing<String>, cmd: Command) -> Option<Command> {
        if !self.used || !self.has_passphrase || current.is_empty() {
            return None;
        }
        self.error = None;
        Some(cmd)
    }

    /// Takes what the app reports. A report also ends an earlier refusal.
    pub(crate) fn settings(&mut self, s: StorageSettings) -> bool {
        let before = self.clone();
        self.used = s.used;
        self.has_passphrase = s.has_passphrase;
        self.error = None;
        *self != before
    }

    pub(crate) fn failed(&mut self, why: Message) -> bool {
        let before = self.clone();
        self.error = Some(why);
        *self != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Change, Core, Event};

    fn pass(s: &str) -> Zeroizing<String> {
        Zeroizing::new(s.to_owned())
    }

    fn core(used: bool, has_passphrase: bool) -> Core {
        let mut c = Core::new();
        c.apply(Event::StorageSettings(StorageSettings {
            used,
            has_passphrase,
        }));
        c
    }

    #[test]
    fn set_needs_the_storage_in_use_no_passphrase_yet_and_a_non_empty_one() {
        let set = Command::SetStoragePassphrase(pass("a long phrase"));
        assert_eq!(core(true, false).dispatch(set.clone()), Some(set.clone()));
        assert_eq!(core(false, false).dispatch(set.clone()), None);
        assert_eq!(core(true, true).dispatch(set), None);
        assert_eq!(
            core(true, false).dispatch(Command::SetStoragePassphrase(pass(""))),
            None
        );
    }

    #[test]
    fn change_and_remove_need_a_passphrase_and_the_current_one() {
        let change = Command::ChangeStoragePassphrase {
            current: pass("old phrase"),
            new: pass("new phrase"),
        };
        assert_eq!(
            core(true, true).dispatch(change.clone()),
            Some(change.clone())
        );
        assert_eq!(core(true, false).dispatch(change), None);
        let empty_current = Command::ChangeStoragePassphrase {
            current: pass(""),
            new: pass("new phrase"),
        };
        assert_eq!(core(true, true).dispatch(empty_current), None);
        let remove = Command::RemoveStoragePassphrase {
            current: pass("old phrase"),
        };
        assert_eq!(
            core(true, true).dispatch(remove.clone()),
            Some(remove.clone())
        );
        assert_eq!(core(true, false).dispatch(remove), None);
        assert_eq!(
            core(true, true).dispatch(Command::RemoveStoragePassphrase { current: pass("") }),
            None
        );
    }

    #[test]
    fn a_failure_shows_until_the_next_command_or_report() {
        let mut c = core(true, true);
        let changes = c.apply(Event::StorageFailed(Message::new("storage.wrong_current")));
        assert!(changes.contains(&Change::Storage));
        assert!(c.state().storage.error.is_some());
        c.dispatch(Command::RemoveStoragePassphrase {
            current: pass("old phrase"),
        });
        assert!(c.state().storage.error.is_none());
    }
}
