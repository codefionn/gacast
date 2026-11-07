//! The app lock: whether gacast hides itself behind a platform check or a lock passphrase.
//!
//! Core keeps the state the lock screen and the Security card read. The platform check, the
//! passphrase hash and the idle timer live in the app; they report back with events.

use zeroize::Zeroizing;

use crate::message::Message;
use crate::state::Command;

/// The idle choices, in minutes. 0 means never.
pub const IDLE_CHOICES: [u32; 5] = [0, 1, 5, 15, 60];

/// The idle time of a lock that was never configured.
pub const DEFAULT_IDLE_MINUTES: u32 = 15;

/// The words for an idle choice, as a message: `lock.idle_never`, `lock.idle_minutes` or
/// `lock.idle_hours` ("After 5 minutes", "After 1 hour" in English), the last two with a count.
#[must_use]
pub fn idle_message(minutes: u32) -> Message {
    match minutes {
        0 => Message::new("lock.idle_never"),
        m if m % MINUTES_PER_HOUR == 0 => {
            Message::new("lock.idle_hours").with("count", m / MINUTES_PER_HOUR)
        }
        m => Message::new("lock.idle_minutes").with("count", m),
    }
}

const MINUTES_PER_HOUR: u32 = 60;

/// The lock as the UI sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockState {
    /// The lock is turned on in Security.
    pub enabled: bool,
    /// Minutes without input before the app locks. 0 means never.
    pub idle_minutes: u32,
    /// What the platform offers, such as `lock.method.hello`. `None` when it offers nothing usable.
    pub method: Option<Message>,
    /// A lock passphrase is set.
    pub has_passphrase: bool,
    /// The lock screen is up and covers the window.
    pub locked: bool,
    /// The platform check or the passphrase check is running.
    pub checking: bool,
    /// Why the last unlock failed.
    pub error: Option<Message>,
}

impl Default for LockState {
    fn default() -> Self {
        Self {
            enabled: false,
            idle_minutes: DEFAULT_IDLE_MINUTES,
            method: None,
            has_passphrase: false,
            locked: false,
            checking: false,
            error: None,
        }
    }
}

/// The settings the app reports: what it read from the bootstrap store and from the platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockSettings {
    pub enabled: bool,
    pub idle_minutes: u32,
    pub method: Option<Message>,
    pub has_passphrase: bool,
}

impl LockState {
    /// Something can unlock the app: a platform method or a lock passphrase.
    #[must_use]
    pub fn can_unlock(&self) -> bool {
        self.method.is_some() || self.has_passphrase
    }

    /// Locks at once. Does nothing unless the lock is on and not already up, and nothing when
    /// no way to unlock is left (the reader was unplugged and no passphrase is set): a lock
    /// screen without Unlock would shut the user out.
    pub(crate) fn lock(&mut self, cmd: Command) -> Option<Command> {
        if !self.enabled || self.locked || !self.can_unlock() {
            return None;
        }
        self.locked = true;
        self.checking = false;
        self.error = None;
        Some(cmd)
    }

    /// Starts the platform check.
    pub(crate) fn unlock(&mut self, cmd: Command) -> Option<Command> {
        if !self.locked || self.checking || self.method.is_none() {
            return None;
        }
        self.checking = true;
        self.error = None;
        Some(cmd)
    }

    /// Starts the passphrase check. The app answers with `Unlocked` or `UnlockFailed`.
    pub(crate) fn unlock_with(
        &mut self,
        passphrase: &Zeroizing<String>,
        cmd: Command,
    ) -> Option<Command> {
        if !self.locked || self.checking || !self.has_passphrase || passphrase.is_empty() {
            return None;
        }
        self.checking = true;
        self.error = None;
        Some(cmd)
    }

    /// The switch and the idle choice. Needs a way to unlock, and waits while locked.
    pub(crate) fn set(&mut self, enabled: bool, idle_minutes: u32) -> Option<Command> {
        if self.locked || !IDLE_CHOICES.contains(&idle_minutes) {
            return None;
        }
        if enabled && !self.can_unlock() {
            return None;
        }
        if self.enabled == enabled && self.idle_minutes == idle_minutes {
            return None;
        }
        self.enabled = enabled;
        self.idle_minutes = idle_minutes;
        Some(Command::SetLock {
            enabled,
            idle_minutes,
        })
    }

    /// Sets, changes or removes the lock passphrase. The app hashes it and reports the result
    /// with `LockSettings`. Without a platform method, a lock that is on keeps its passphrase.
    pub(crate) fn set_passphrase(
        &mut self,
        passphrase: Option<&Zeroizing<String>>,
        cmd: Command,
    ) -> Option<Command> {
        if self.locked {
            return None;
        }
        match passphrase {
            Some(p) if p.is_empty() => None,
            Some(_) => Some(cmd),
            None if !self.has_passphrase => None,
            None if self.enabled && self.method.is_none() => None,
            None => Some(cmd),
        }
    }

    /// Takes the settings the app reports.
    pub(crate) fn settings(&mut self, s: LockSettings) -> bool {
        let before = self.clone();
        self.enabled = s.enabled;
        self.idle_minutes = s.idle_minutes;
        self.method = s.method;
        self.has_passphrase = s.has_passphrase;
        *self != before
    }

    /// The lock screen is up now. Returns whether anything changed.
    pub(crate) fn set_locked(&mut self) -> bool {
        let before = self.clone();
        self.locked = true;
        self.checking = false;
        self.error = None;
        *self != before
    }

    pub(crate) fn set_unlocked(&mut self) -> bool {
        let before = self.clone();
        self.locked = false;
        self.checking = false;
        self.error = None;
        *self != before
    }

    pub(crate) fn failed(&mut self, why: Message) -> bool {
        let before = self.clone();
        self.checking = false;
        self.error = Some(why);
        *self != before
    }
}
