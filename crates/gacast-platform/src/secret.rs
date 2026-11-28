use std::fmt;

use zeroize::Zeroize;
#[cfg(any(test, feature = "testing"))]
use zeroize::Zeroizing;

use crate::harden::{SealedBytes, SealedString};

/// Service name used for every keyring entry.
pub const SERVICE_NAME: &str = "gacast";

/// Error from a secret store.
#[derive(Debug)]
pub struct SecretError(String);

impl SecretError {
    pub fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SecretError {}

impl From<keyring::Error> for SecretError {
    fn from(e: keyring::Error) -> Self {
        Self(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, SecretError>;

/// A place to keep small named secrets.
pub trait SecretStore: Send + Sync {
    /// Returns the secret in sealed memory (guard pages, locked, excluded from core dumps on
    /// Linux, zeroized on drop), or `None` if no secret has this name.
    fn get(&self, name: &str) -> Result<Option<SealedBytes>>;
    /// Stores the secret, replacing any existing one.
    fn put(&self, name: &str, secret: &[u8]) -> Result<()>;
    /// Removes the secret. Deleting a missing secret is not an error.
    fn delete(&self, name: &str) -> Result<()>;
    /// Short name of the backend, for logs and UI.
    fn backend(&self) -> &str;
}

/// The OS credential store (Keychain, Credential Manager, Secret Service).
#[derive(Debug)]
pub struct KeyringSecretStore {
    _private: (),
}

impl KeyringSecretStore {
    /// The store without the probe, for reading entries a probed store wrote before. An
    /// unusable store shows as an error on the first call.
    #[must_use]
    pub fn unprobed() -> Self {
        Self { _private: () }
    }

    /// Writes, reads back and deletes a probe entry. Returns `None` if the
    /// store is unusable, for example on a bare Linux session. Never panics.
    pub fn probe() -> Option<Self> {
        let store = Self { _private: () };
        match store.probe_roundtrip() {
            Ok(()) => Some(store),
            Err(e) => {
                log::warn!("no usable OS secret store: {e}");
                None
            }
        }
    }

    fn probe_roundtrip(&self) -> Result<()> {
        // A random suffix keeps concurrent probes from deleting each other's entry.
        let name: String = std::iter::once("gacast-probe/".to_owned())
            .chain(crate::new_salt().iter().map(|b| format!("{b:02x}")))
            .collect();
        let value = b"probe";
        self.put(&name, value)?;
        let got = self.get(&name);
        // Clean up even if the read failed.
        let del = self.delete(&name);
        match got? {
            Some(v) if v.as_slice() == value => {}
            _ => return Err(SecretError::new("probe value did not read back")),
        }
        del
    }

    fn entry(name: &str) -> Result<keyring::Entry> {
        Ok(keyring::Entry::new(SERVICE_NAME, name)?)
    }
}

impl SecretStore for KeyringSecretStore {
    fn get(&self, name: &str) -> Result<Option<SealedBytes>> {
        match Self::entry(name)?.get_secret() {
            Ok(mut v) => {
                // Copy into sealed memory, then wipe the keyring's plain copy.
                let sealed = SealedBytes::from_slice(&v);
                v.zeroize();
                Ok(Some(sealed))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn put(&self, name: &str, secret: &[u8]) -> Result<()> {
        Ok(Self::entry(name)?.set_secret(secret)?)
    }

    fn delete(&self, name: &str) -> Result<()> {
        match Self::entry(name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    fn backend(&self) -> &str {
        // The name the profile screen shows. Only this crate may branch on the OS (SOUL rule 7).
        if cfg!(target_os = "macos") {
            "macOS Keychain"
        } else if cfg!(target_os = "windows") {
            "Windows Credential Manager"
        } else {
            "Secret Service"
        }
    }
}

/// Why the app is asking for a passphrase.
#[derive(Debug, Clone, PartialEq)]
pub enum PromptReason {
    /// The app has no storage passphrase yet and the user may skip it. Ask twice.
    Create,
    /// The storage passphrase is needed to open the accounts.
    Unlock,
    /// The previous storage passphrase was wrong.
    Retry,
    /// Like `Unlock`, and no account uses the storage passphrase any more, so the user who
    /// forgot it may start over with a new one.
    UnlockStartOver,
    /// Like `Retry`, with the way to start over.
    RetryStartOver,
    /// An account from before the app-wide passphrase still has its own. `account` names it.
    LegacyUnlock { account: gacast_core::Message },
    /// The previous passphrase of that account was wrong.
    LegacyRetry { account: gacast_core::Message },
}

/// What the user answered.
pub enum PromptReply {
    /// The passphrase typed, in sealed memory.
    Passphrase(SealedString),
    /// Use no passphrase: the storage key comes from the empty one and the app never asks.
    /// Only a [`PromptReason::Create`] prompt may answer this.
    Skip,
    /// Forget the old storage passphrase and set up a new one. Only the `…StartOver` prompts
    /// may answer this.
    StartOver,
    /// The user closed the dialog.
    Cancel,
}

impl std::fmt::Debug for PromptReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The passphrase never reaches a log.
        match self {
            PromptReply::Passphrase(_) => f.write_str("Passphrase(<redacted>)"),
            PromptReply::Skip => f.write_str("Skip"),
            PromptReply::StartOver => f.write_str("StartOver"),
            PromptReply::Cancel => f.write_str("Cancel"),
        }
    }
}

/// Asks the user for a passphrase. The UI implements this, so there is no UI here.
pub trait PassphrasePrompt: Send + Sync {
    fn passphrase(&self, reason: PromptReason) -> PromptReply;
}

/// In-memory store for tests.
#[cfg(any(test, feature = "testing"))]
#[derive(Debug, Default)]
pub struct MemorySecretStore {
    map: std::sync::Mutex<std::collections::HashMap<String, Zeroizing<Vec<u8>>>>,
}

#[cfg(any(test, feature = "testing"))]
impl MemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(
        &self,
    ) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, Zeroizing<Vec<u8>>>> {
        self.map.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[cfg(any(test, feature = "testing"))]
impl SecretStore for MemorySecretStore {
    fn get(&self, name: &str) -> Result<Option<SealedBytes>> {
        Ok(self
            .lock()
            .get(name)
            .map(|v| SealedBytes::from_slice(v.as_slice())))
    }

    fn put(&self, name: &str, secret: &[u8]) -> Result<()> {
        self.lock()
            .insert(name.to_owned(), Zeroizing::new(secret.to_vec()));
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<()> {
        self.lock().remove(name);
        Ok(())
    }

    fn backend(&self) -> &str {
        "memory"
    }
}
