//! The app-wide storage passphrase. With no secret store, one storage key protects every account:
//! Argon2id over the storage passphrase, or over the empty one after Skip. Each account keeps its
//! own random key, wrapped with the storage key in its bootstrap row.
//!
//! The key lives in memory from the first unlock. Start asks for it once (never after Skip), a
//! later sign-in reuses it, and Settings sets, changes and removes the passphrase by re-wrapping
//! every account key in one bootstrap transaction. No account database is re-encrypted.

use std::sync::Arc;

use gacast_core::{Event, Message};
use gacast_platform::{KdfParams, PromptReason, PromptReply, derive_key, new_salt};
use gacast_store::{
    AccountRecord, Key, Protection as StoredProtection, StorageMode, StorageSettings, StoreError,
    check_matches, seal_check, unwrap_key, wrap_key,
};
use zeroize::Zeroizing;

use super::{Engine, KeyBytes, Res, UNLOCK_TRIES, blocking, lock, open_db, open_failed};
use crate::bridge::Item;

/// The storage settings cannot be used. `why` is a message of its own or the raw text of an
/// error from a library.
fn unreadable(why: impl Into<gacast_core::Arg>) -> Message {
    Message::new("storage.unreadable").with("error", why)
}

fn empty() -> Zeroizing<String> {
    Zeroizing::new(String::new())
}

/// A key that opened, with the user it belongs to.
type Opened = Vec<(String, KeyBytes)>;

impl Engine {
    /// The unlocked storage key, if there is one.
    pub(super) fn storage_key(&self) -> Option<KeyBytes> {
        lock(&self.storage).clone()
    }

    async fn read_storage(&self) -> Res<Option<StorageSettings>> {
        self.with_bootstrap(|b| b.storage_settings())
            .await
            .map_err(|m| Message::new("storage.unreadable").with("error", m))
    }

    /// Derives the storage key `settings` describe from `pass`. `None` if the check value does
    /// not open: the passphrase is wrong.
    async fn derive_storage(
        &self,
        settings: &StorageSettings,
        pass: Zeroizing<String>,
    ) -> Res<Option<KeyBytes>> {
        let salt: [u8; 16] = settings
            .salt
            .as_slice()
            .try_into()
            .map_err(|_| unreadable(Message::new("storage.reason.salt")))?;
        let params: KdfParams = settings
            .params
            .parse()
            .map_err(|e: gacast_platform::KdfParamsParseError| unreadable(e.to_string()))?;
        let check = settings.check.clone();
        blocking(move || {
            let key = derive_key(&pass, &salt, &params);
            check_matches(&Key::from_bytes(*key), &check).then_some(key)
        })
        .await
    }

    /// A new storage key from `pass` under a fresh salt, and the settings that describe it.
    async fn new_storage(
        &self,
        pass: Zeroizing<String>,
        mode: StorageMode,
    ) -> Res<(KeyBytes, StorageSettings)> {
        blocking(move || {
            let salt = new_salt();
            let params = KdfParams::default();
            let key = derive_key(&pass, &salt, &params);
            let check = seal_check(&Key::from_bytes(*key))?;
            Ok::<_, StoreError>((
                key,
                StorageSettings {
                    mode,
                    salt: salt.to_vec(),
                    params: params.to_string(),
                    check,
                },
            ))
        })
        .await?
        .map_err(|e| Message::with_error("storage.failed", e))
    }

    /// Opens the storage key `settings` describe. The empty passphrase after Skip, silently.
    /// Otherwise one Unlock prompt, with Retry after a wrong one, up to the try limit. Gives the
    /// passphrase too, for legacy accounts that may share it. With `start_over` the prompt also
    /// offers to forget the old passphrase, which is only right when no account uses it.
    async fn unlock_storage(&self, settings: &StorageSettings, start_over: bool) -> Res<Unlocked> {
        if settings.mode == StorageMode::None {
            return match self.derive_storage(settings, empty()).await? {
                Some(key) => Ok(Unlocked::Key(key, None)),
                None => Err(unreadable(Message::new("storage.reason.no_key"))),
            };
        }
        let (mut reason, retry) = if start_over {
            (PromptReason::UnlockStartOver, PromptReason::RetryStartOver)
        } else {
            (PromptReason::Unlock, PromptReason::Retry)
        };
        for _ in 0..UNLOCK_TRIES {
            match self.ask(reason.clone()).await {
                PromptReply::Passphrase(pass) => {
                    if let Some(key) = self.derive_storage(settings, pass.clone()).await? {
                        return Ok(Unlocked::Key(key, Some(pass)));
                    }
                }
                PromptReply::StartOver => return Ok(Unlocked::StartOver),
                _ => return Err(Message::new("storage.unlock_cancelled")),
            }
            reason = retry.clone();
        }
        Err(Message::new("storage.wrong_passphrase"))
    }

    /// Whether any stored account keeps its key under the storage passphrase.
    async fn storage_in_use(&self) -> Res<bool> {
        let records = self.with_bootstrap(|b| b.list()).await?;
        Ok(records
            .iter()
            .any(|r| r.protection == StoredProtection::Passphrase))
    }

    /// The storage key for a new account's key. The first sign-in with none set up asks to create
    /// the passphrase, with Skip. Later ones reuse the key in memory and never ask.
    pub(super) async fn ensure_storage(&self) -> Res<KeyBytes> {
        if let Some(key) = self.storage_key() {
            return Ok(key);
        }
        let existing = self.read_storage().await?;
        // A forgotten passphrase that no account needs may be replaced: there is nothing it
        // could still open. The new settings overwrite the old ones.
        let unlocked = match &existing {
            Some(settings) => {
                let start_over = !self.storage_in_use().await?;
                self.unlock_storage(settings, start_over).await?
            }
            None => Unlocked::StartOver,
        };
        let key = match unlocked {
            Unlocked::Key(key, _) => key,
            Unlocked::StartOver => {
                let (key, settings) = match self.ask(PromptReason::Create).await {
                    PromptReply::Passphrase(pass) => {
                        self.new_storage(pass, StorageMode::Passphrase).await?
                    }
                    PromptReply::Skip => self.new_storage(empty(), StorageMode::None).await?,
                    _ => return Err(Message::new("app.no_secret_store")),
                };
                self.with_bootstrap(move |b| b.store_wraps(Some(&settings), &[]))
                    .await?;
                key
            }
        };
        *lock(&self.storage) = Some(key.clone());
        self.report_storage().await;
        Ok(key)
    }

    /// Tells core what protects the keys now.
    pub(super) async fn report_storage(&self) {
        let used = self.secret_store().await.is_none();
        let has_passphrase = match self.read_storage().await {
            Ok(settings) => settings.is_some_and(|s| s.mode == StorageMode::Passphrase),
            Err(msg) => {
                tracing::warn!("{}", msg.describe());
                false
            }
        };
        let _ = self.queue.send(Item::Event(Event::StorageSettings(
            gacast_core::StorageSettings {
                used,
                has_passphrase,
            },
        )));
    }

    // --- start ---

    /// Unlocks the storage key for the passphrase accounts of `records`, asking at most once for
    /// all of them, and migrates the legacy rows the passphrase opens. An error leaves every
    /// passphrase account closed.
    pub(super) async fn unlock_for_start(&self, records: &[AccountRecord]) -> Res<()> {
        let rows: Vec<&AccountRecord> = records
            .iter()
            .filter(|r| r.protection == StoredProtection::Passphrase)
            .collect();
        if rows.is_empty() {
            return Ok(());
        }
        let legacy: Vec<AccountRecord> = rows
            .iter()
            .filter(|r| r.wrapped_key.is_none())
            .map(|r| (*r).clone())
            .collect();
        match self.read_storage().await? {
            Some(settings) => {
                // Accounts are about to open with it, so there is no starting over.
                let Unlocked::Key(key, pass) = self.unlock_storage(&settings, false).await? else {
                    return Err(Message::new("storage.unlock_cancelled"));
                };
                *lock(&self.storage) = Some(key.clone());
                if let Some(pass) = pass.filter(|_| !legacy.is_empty()) {
                    let opened = self.open_legacy_with(&pass, &legacy).await?;
                    self.store_legacy(&key, None, opened).await?;
                }
                Ok(())
            }
            None if rows.len() > legacy.len() => {
                Err(unreadable(Message::new("storage.reason.missing")))
            }
            None => self.migrate_first_start(&legacy).await,
        }
    }

    /// Legacy accounts and no storage key yet: one prompt, tried on every legacy account. The
    /// storage key is set up from the passphrase that opens at least one of them.
    async fn migrate_first_start(&self, legacy: &[AccountRecord]) -> Res<()> {
        let mut reason = PromptReason::Unlock;
        for _ in 0..UNLOCK_TRIES {
            let PromptReply::Passphrase(pass) = self.ask(reason).await else {
                return Err(Message::new("storage.unlock_cancelled"));
            };
            let opened = self.open_legacy_with(&pass, legacy).await?;
            if !opened.is_empty() {
                let (key, settings) = self.new_storage(pass, StorageMode::Passphrase).await?;
                self.store_legacy(&key, Some(settings), opened).await?;
                *lock(&self.storage) = Some(key);
                return Ok(());
            }
            reason = PromptReason::Retry;
        }
        Err(Message::new("storage.wrong_passphrase"))
    }

    /// The legacy accounts whose own salt and parameters turn `pass` into the key that opens
    /// them.
    async fn open_legacy_with(
        &self,
        pass: &Zeroizing<String>,
        legacy: &[AccountRecord],
    ) -> Res<Opened> {
        let mut opened = Opened::new();
        for rec in legacy {
            if !super::safe_relative(&rec.db_dir) {
                continue;
            }
            let dir = self.data_dir.join(&rec.db_dir);
            // A damaged account fails by itself when it is opened. It must not close the
            // others, so it is left as it is, still legacy.
            let (salt, params) = match legacy_kdf(rec) {
                Ok(kdf) => kdf,
                Err(msg) => {
                    tracing::warn!("legacy account {}: {}", rec.user_id, msg.describe());
                    continue;
                }
            };
            let pass = pass.clone();
            let key = blocking(move || derive_key(&pass, &salt, &params)).await?;
            match open_db(self.account_files.clone(), dir, key.clone()).await? {
                Ok(_) => opened.push((rec.user_id.clone(), key)),
                Err(StoreError::WrongKey) => {}
                Err(e) => {
                    let msg = open_failed(&rec.user_id, e);
                    tracing::warn!("legacy account {}: {}", rec.user_id, msg.describe());
                }
            }
        }
        Ok(opened)
    }

    /// Wraps the keys of migrated legacy accounts under `storage` and writes them, with the new
    /// storage settings if there are any, in one transaction.
    async fn store_legacy(
        &self,
        storage: &KeyBytes,
        settings: Option<StorageSettings>,
        opened: Opened,
    ) -> Res<()> {
        if opened.is_empty() && settings.is_none() {
            return Ok(());
        }
        let storage = storage.clone();
        let wraps = blocking(move || -> Result<Vec<(String, Vec<u8>)>, StoreError> {
            opened
                .iter()
                .map(|(user, key)| {
                    wrap_key(&Key::from_bytes(*storage), user, &Key::from_bytes(**key))
                        .map(|w| (user.clone(), w))
                })
                .collect()
        })
        .await?
        .map_err(|e| Message::with_error("storage.failed", e))?;
        self.with_bootstrap(move |b| b.store_wraps(settings.as_ref(), &wraps))
            .await
    }

    /// A legacy account the shared passphrase did not open: asks for its own old passphrase, then
    /// migrates it. Gives its key and session.
    pub(super) async fn migrate_own(
        &self,
        rec: &AccountRecord,
    ) -> Res<(KeyBytes, Option<Vec<u8>>)> {
        let user = rec.user_id.clone();
        let dir = self.data_dir.join(&rec.db_dir);
        let (salt, params) = legacy_kdf(rec)?;
        let account = Message::new("passphrase.legacy").with("user", &user);
        let mut reason = PromptReason::LegacyUnlock {
            account: account.clone(),
        };
        for _ in 0..UNLOCK_TRIES {
            let PromptReply::Passphrase(pass) = self.ask(reason).await else {
                return Err(Message::new("app.unlock_cancelled").with("user", &user));
            };
            let again = pass.clone();
            let key = blocking(move || derive_key(&pass, &salt, &params)).await?;
            match open_db(self.account_files.clone(), dir.clone(), key.clone()).await? {
                Ok(session) => {
                    self.migrate_with(again, &user, &key).await?;
                    return Ok((key, session));
                }
                Err(StoreError::WrongKey) => {
                    reason = PromptReason::LegacyRetry {
                        account: account.clone(),
                    };
                }
                Err(e) => return Err(open_failed(&user, e)),
            }
        }
        Err(Message::new("app.wrong_passphrase").with("user", &user))
    }

    /// Wraps one legacy account's key. Without a storage key yet, its passphrase becomes the
    /// storage passphrase.
    async fn migrate_with(&self, pass: Zeroizing<String>, user: &str, key: &KeyBytes) -> Res<()> {
        let opened = vec![(user.to_owned(), key.clone())];
        match self.storage_key() {
            Some(storage) => self.store_legacy(&storage, None, opened).await,
            None => {
                let (storage, settings) = self.new_storage(pass, StorageMode::Passphrase).await?;
                self.store_legacy(&storage, Some(settings), opened).await?;
                *lock(&self.storage) = Some(storage);
                Ok(())
            }
        }
    }

    // --- settings ---

    /// Sets the storage passphrase where the user skipped it.
    pub(crate) async fn set_storage_passphrase(self: &Arc<Self>, new: Zeroizing<String>) {
        self.rekey(None, new, StorageMode::Passphrase).await;
    }

    /// Changes the storage passphrase, after checking the current one.
    pub(crate) async fn change_storage_passphrase(
        self: &Arc<Self>,
        current: Zeroizing<String>,
        new: Zeroizing<String>,
    ) {
        self.rekey(Some(current), new, StorageMode::Passphrase)
            .await;
    }

    /// Removes the storage passphrase, after checking the current one: the keys go under the
    /// empty passphrase.
    pub(crate) async fn remove_storage_passphrase(self: &Arc<Self>, current: Zeroizing<String>) {
        self.rekey(Some(current), empty(), StorageMode::None).await;
    }

    fn storage_failed(&self, why: Message) {
        let _ = self.queue.send(Item::Event(Event::StorageFailed(why)));
    }

    /// Moves every account key from the current storage key to one made from `new`, under a new
    /// salt, in one bootstrap transaction. `current` is checked against the stored check value.
    /// Without it (Set), the old key is the empty passphrase's.
    async fn rekey(
        &self,
        current: Option<Zeroizing<String>>,
        new: Zeroizing<String>,
        mode: StorageMode,
    ) {
        let result = {
            let _storage = self.storage_change.lock().await;
            self.rekey_inner(current, new, mode).await
        };
        // The report ends an earlier refusal in core, so the failure comes after it.
        self.report_storage().await;
        if let Err(msg) = result {
            tracing::warn!("storage passphrase change: {}", msg.describe());
            self.storage_failed(msg);
        }
    }

    async fn rekey_inner(
        &self,
        current: Option<Zeroizing<String>>,
        new: Zeroizing<String>,
        mode: StorageMode,
    ) -> Res<()> {
        if self.secret_store().await.is_some() {
            return Ok(());
        }
        let settings = self.read_storage().await?;
        let old = match (&settings, current) {
            (Some(s), Some(current)) => Some(
                self.derive_storage(s, current)
                    .await?
                    .ok_or_else(|| Message::new("storage.wrong_current"))?,
            ),
            // Set: the keys sit under the empty passphrase's key, or there are none yet.
            (Some(s), None) if s.mode == StorageMode::None => Some(
                self.derive_storage(s, empty())
                    .await?
                    .ok_or_else(|| unreadable(Message::new("storage.reason.no_key")))?,
            ),
            (Some(_), None) => return Ok(()),
            (None, _) => None,
        };
        let (key, new_settings) = self.new_storage(new, mode).await?;
        let records = self.with_bootstrap(|b| b.list()).await?;
        let (old_for_wrap, new_for_wrap) = (old, key.clone());
        let wraps = blocking(move || -> Result<Vec<(String, Vec<u8>)>, StoreError> {
            let mut out = Vec::new();
            for rec in &records {
                let (Some(wrapped), Some(old)) = (&rec.wrapped_key, &old_for_wrap) else {
                    continue;
                };
                let account = unwrap_key(&Key::from_bytes(**old), &rec.user_id, wrapped)?;
                let wrapped = wrap_key(&Key::from_bytes(*new_for_wrap), &rec.user_id, &account)?;
                out.push((rec.user_id.clone(), wrapped));
            }
            Ok(out)
        })
        .await?
        .map_err(|e| Message::with_error("storage.failed", e))?;
        self.with_bootstrap(move |b| b.store_wraps(Some(&new_settings), &wraps))
            .await
            .map_err(|m| Message::new("storage.failed").with("error", m))?;
        *lock(&self.storage) = Some(key);
        Ok(())
    }
}

/// What opening the storage key came to.
enum Unlocked {
    /// The key, and the passphrase that made it (none after Skip).
    Key(KeyBytes, Option<Zeroizing<String>>),
    /// The user chose to forget the old passphrase.
    StartOver,
}

/// The salt and parameters of a legacy row.
fn legacy_kdf(rec: &AccountRecord) -> Res<([u8; 16], KdfParams)> {
    let salt: [u8; 16] = rec
        .argon2_salt
        .as_deref()
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| Message::new("app.salt_missing").with("user", &rec.user_id))?;
    let params: KdfParams = rec
        .argon2_params
        .as_deref()
        .ok_or_else(|| Message::new("app.kdf_missing").with("user", &rec.user_id))?
        .parse()
        .map_err(|e: gacast_platform::KdfParamsParseError| super::ext(e))?;
    Ok((salt, params))
}
