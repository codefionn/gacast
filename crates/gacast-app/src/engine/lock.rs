//! The app lock: it hides gacast and releases no key. With the lock on, start shows the lock
//! screen and reads no account key and opens no account store until an unlock succeeds.
//!
//! Core keeps the lock state the screens read. This side runs the platform check and the
//! passphrase check on blocking threads, counts wrong passphrases, stores the settings in the
//! bootstrap database and reports back with events.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gacast_core::{Command, DEFAULT_IDLE_MINUTES, Event, IDLE_CHOICES, LockSettings, Message};
use gacast_platform::{UserVerifier, VerifyError, hash_lock_passphrase, verify_lock_passphrase};
use tokio::sync::watch;
use zeroize::Zeroizing;

use super::{Engine, blocking, lock as mutex};
use crate::{bridge::Item, guard::assert_off_ui_thread};

/// Wrong lock passphrases in a row before the wait.
pub(crate) const WRONG_TRIES: u32 = 5;

/// How long the next try waits after [`WRONG_TRIES`] wrong ones.
pub(crate) const DEFAULT_WAIT: Duration = Duration::from_secs(30);

/// What the platform check asks the user, where the OS has a place for it: the message id.
const REASON: &str = "lock.os_reason";

/// The lock's state on the runtime side.
pub(crate) struct LockCtl {
    verifier: Arc<dyn UserVerifier>,
    wait: Duration,
    /// The Argon2id PHC string of the lock passphrase, as last stored.
    hash: Mutex<Option<String>>,
    tries: Mutex<Tries>,
    /// False while the start waits behind the lock screen.
    unlocked: watch::Sender<bool>,
    /// The last settings change. Each change waits for the one before it, so they land in
    /// the order sent, without the command loop waiting for any of them.
    tail: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

#[derive(Default)]
struct Tries {
    wrong: u32,
    blocked_until: Option<Instant>,
}

impl LockCtl {
    pub(crate) fn new(verifier: Arc<dyn UserVerifier>, wait: Duration) -> Self {
        Self {
            verifier,
            wait,
            hash: Mutex::new(None),
            tries: Mutex::new(Tries::default()),
            unlocked: watch::channel(true).0,
            tail: Mutex::new(None),
        }
    }
}

/// A stored idle time outside the choices reads as the default.
fn idle_or_default(minutes: u32) -> u32 {
    if IDLE_CHOICES.contains(&minutes) {
        minutes
    } else {
        DEFAULT_IDLE_MINUTES
    }
}

/// Whole seconds, rounded up, so a wait never reads "0 s".
fn seconds(d: Duration) -> u64 {
    d.as_secs() + u64::from(d.subsec_nanos() > 0)
}

/// The reason a platform check failed, in words that name the method.
fn failure_text(method: Message, e: VerifyError) -> Message {
    match e {
        VerifyError::NoMatch => Message::new("lock.mismatch").with("method", method),
        VerifyError::Cancelled => Message::new("lock.cancelled").with("method", method),
        VerifyError::Unavailable(why) | VerifyError::Failed(why) => why,
    }
}

impl Engine {
    /// The start: reads the lock settings before any account key, and with the lock on waits
    /// behind the lock screen until an unlock succeeds. Then restores the accounts.
    pub(crate) async fn start(self: &Arc<Self>) {
        let settings = match self.with_bootstrap(|b| b.lock_settings()).await {
            Ok(s) => s,
            Err(msg) => {
                // The lock may be on: with no way to tell, nothing opens. Reading on as if it
                // were off would show the accounts unlocked.
                tracing::warn!("could not read the lock settings: {}", msg.describe());
                self.emit_failure(Message::new("lock.settings_unreadable").with("error", msg));
                return;
            }
        };
        *mutex(&self.app_lock.hash) = settings.passphrase_hash.clone();
        if !settings.enabled {
            // With the lock off the platform check only fills the Lock card. Asking for it
            // (fprintd may have to start first) does not hold up the accounts.
            let report = async {
                let method = self.lock_method().await;
                self.send_lock_settings(false, settings.idle_minutes, method);
            };
            tokio::join!(report, self.restore_all());
            return;
        }
        let method = self.lock_method().await;
        let can_unlock = method.is_some() || settings.passphrase_hash.is_some();
        self.send_lock_settings(settings.enabled, settings.idle_minutes, method.clone());
        if settings.enabled && !can_unlock {
            // Core refuses a lock with no way out, and so does the start.
            tracing::warn!(
                "the lock is on but nothing can unlock it (no platform check and no lock \
                 passphrase): starting unlocked"
            );
        } else if settings.enabled {
            self.app_lock.unlocked.send_replace(false);
            let _ = self.queue.send(Item::Event(Event::Locked));
            if method.is_some() {
                // The check starts at once. Core takes the command once it shows the lock.
                let _ = self.queue.send(Item::Command(Command::Unlock));
            }
            let mut unlocked = self.app_lock.unlocked.subscribe();
            let _ = unlocked.wait_for(|open| *open).await;
        }
        self.restore_all().await;
    }

    /// Runs a settings change after the ones sent before it. Call it from the command loop,
    /// which sees commands in order. It returns at once: a slow platform (a hung fprintd
    /// answers only after its method timeout) delays the next settings change, never the
    /// commands behind it.
    pub(crate) fn after_settings(
        &self,
        change: impl std::future::Future<Output = ()> + Send + 'static,
    ) {
        let mut tail = mutex(&self.app_lock.tail);
        let before = tail.take();
        *tail = Some(tokio::spawn(async move {
            if let Some(before) = before {
                let _ = before.await;
            }
            change.await;
        }));
    }

    /// The platform's check, off the UI thread.
    async fn lock_method(&self) -> Option<Message> {
        let verifier = self.app_lock.verifier.clone();
        blocking(move || {
            assert_off_ui_thread("platform verify");
            verifier.method().map(|m| m.name)
        })
        .await
        .ok()
        .flatten()
    }

    fn send_lock_settings(&self, enabled: bool, idle_minutes: u32, method: Option<Message>) {
        let has_passphrase = mutex(&self.app_lock.hash).is_some();
        let _ = self
            .queue
            .send(Item::Event(Event::LockSettings(LockSettings {
                enabled,
                idle_minutes: idle_or_default(idle_minutes),
                method,
                has_passphrase,
            })));
    }

    /// Reads the stored settings back and tells core, so it shows what is stored.
    async fn report_lock_settings(&self) {
        match self.with_bootstrap(|b| b.lock_settings()).await {
            Ok(s) => {
                *mutex(&self.app_lock.hash) = s.passphrase_hash;
                let method = self.lock_method().await;
                self.send_lock_settings(s.enabled, s.idle_minutes, method);
            }
            Err(msg) => tracing::warn!("could not read the lock settings: {}", msg.describe()),
        }
    }

    fn unlocked(&self) {
        let mut tries = mutex(&self.app_lock.tries);
        *tries = Tries::default();
        drop(tries);
        let _ = self.queue.send(Item::Event(Event::Unlocked));
        self.app_lock.unlocked.send_replace(true);
    }

    fn unlock_failed(&self, why: Message) {
        let _ = self.queue.send(Item::Event(Event::UnlockFailed(why)));
    }

    /// The platform check.
    pub(crate) async fn unlock(&self) {
        let verifier = self.app_lock.verifier.clone();
        let reason = self.say(&Message::new(REASON));
        let result = blocking(move || {
            assert_off_ui_thread("platform verify");
            match verifier.verify(&reason) {
                Ok(()) => Ok(()),
                Err(e) => {
                    let method = verifier
                        .method()
                        .map_or_else(|| Message::new("lock.check"), |m| m.name);
                    Err(failure_text(method, e))
                }
            }
        })
        .await;
        match result {
            Ok(Ok(())) => self.unlocked(),
            Ok(Err(why)) | Err(why) => self.unlock_failed(why),
        }
    }

    /// The lock passphrase. Five wrong ones in a row add a wait before the next try.
    pub(crate) async fn unlock_with_passphrase(&self, passphrase: Zeroizing<String>) {
        let remaining = {
            let mut tries = mutex(&self.app_lock.tries);
            match tries.blocked_until {
                Some(until) if until > Instant::now() => {
                    Some(until.saturating_duration_since(Instant::now()))
                }
                Some(_) => {
                    tries.blocked_until = None;
                    None
                }
                None => None,
            }
        };
        if let Some(left) = remaining {
            self.unlock_failed(Message::new("lock.too_many").with("seconds", seconds(left)));
            return;
        }
        let Some(hash) = mutex(&self.app_lock.hash).clone() else {
            self.unlock_failed(Message::new("lock.no_passphrase"));
            return;
        };
        let result = blocking(move || {
            assert_off_ui_thread("lock passphrase check");
            verify_lock_passphrase(&passphrase, &hash)
        })
        .await;
        match result {
            Ok(Ok(())) => self.unlocked(),
            Ok(Err(VerifyError::NoMatch)) => {
                let wait = {
                    let mut tries = mutex(&self.app_lock.tries);
                    tries.wrong += 1;
                    if tries.wrong >= WRONG_TRIES {
                        tries.wrong = 0;
                        tries.blocked_until = Some(Instant::now() + self.app_lock.wait);
                        Some(self.app_lock.wait)
                    } else {
                        None
                    }
                };
                self.unlock_failed(match wait {
                    Some(wait) => Message::new("lock.wrong_wait").with("seconds", seconds(wait)),
                    None => Message::new("lock.wrong_passphrase"),
                });
            }
            Ok(Err(e)) => self.unlock_failed(e.message()),
            Err(why) => self.unlock_failed(why),
        }
    }

    /// The switch and the idle choice. Core has checked them.
    pub(crate) async fn set_lock(&self, enabled: bool, idle_minutes: u32) {
        let saved = self
            .with_bootstrap(move |b| {
                let mut s = b.lock_settings()?;
                s.enabled = enabled;
                s.idle_minutes = idle_minutes;
                b.set_lock_settings(&s)
            })
            .await;
        if let Err(msg) = saved {
            tracing::warn!("could not store the lock settings: {}", msg.describe());
        }
        self.report_lock_settings().await;
    }

    /// Sets, changes or removes the lock passphrase. Only its Argon2id hash is stored.
    pub(crate) async fn set_lock_passphrase(&self, passphrase: Option<Zeroizing<String>>) {
        let hash = match passphrase {
            None => None,
            Some(p) => {
                let hashed = blocking(move || {
                    assert_off_ui_thread("lock passphrase hash");
                    hash_lock_passphrase(p)
                })
                .await;
                match hashed {
                    Ok(Ok(hash)) => Some(hash),
                    Ok(Err(e)) => {
                        tracing::warn!("{e}");
                        return;
                    }
                    Err(msg) => {
                        tracing::warn!("{}", msg.describe());
                        return;
                    }
                }
            }
        };
        let saved = self
            .with_bootstrap(move |b| {
                let mut s = b.lock_settings()?;
                s.passphrase_hash = hash;
                b.set_lock_settings(&s)
            })
            .await;
        if let Err(msg) = saved {
            tracing::warn!("could not store the lock passphrase: {}", msg.describe());
        }
        self.report_lock_settings().await;
    }
}
