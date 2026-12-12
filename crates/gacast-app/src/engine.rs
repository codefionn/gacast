//! The runtime side: account keys, secret stores, the bootstrap database and
//! the per-account databases. Everything here runs on runtime threads. Store
//! and secret-store calls go through `spawn_blocking`, and each one asserts it
//! is not on the UI thread.

use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use gacast_core::{AccountId, Command, Event, Message, PendingOp, Protection};
use gacast_matrix::{Discovery, MatrixHandle, SdkSecrets, SessionBlob};
use gacast_platform::{
    Browser, KeyringSecretStore, PassphrasePrompt, PromptReason, PromptReply, SealedBox,
    SealedBytes, SecretStore, new_account_key,
};
use gacast_store::{
    AccountDb, AccountRecord, Bootstrap, Key, Protection as StoredProtection, StoreError,
    sdk_store_passphrase, unwrap_key, wrap_key,
};
use tokio::{
    sync::{
        OnceCell,
        mpsc::{UnboundedReceiver, UnboundedSender},
    },
    task::spawn_blocking,
};
use zeroize::Zeroizing;

mod export;
mod keys;
mod lock;
mod logs;
mod storage;

pub(crate) use lock::DEFAULT_WAIT as LOCK_WAIT;

use crate::{
    SecretStoreChoice,
    bridge::{Item, UiMsg, Wake},
    guard::assert_off_ui_thread,
};

/// User-facing error text.
type Res<T> = Result<T, Message>;

pub(crate) const SETTING_CALL_SERVER: &str = "call_server";
pub(crate) const SETTING_AUDIO_INPUT: &str = "audio_input";
pub(crate) const SETTING_AUDIO_OUTPUT: &str = "audio_output";
pub(crate) const SETTING_NOISE_SUPPRESSION: &str = "noise_suppression";
pub(crate) const SETTING_ECHO_CANCELLATION: &str = "echo_cancellation";
pub(crate) const SETTING_GAIN_CONTROL: &str = "gain_control";
pub(crate) const SETTING_VOICE_GATE: &str = "voice_gate";
pub(crate) const SETTING_INPUT_LEVEL: &str = "input_level";
pub(crate) const SETTING_OUTPUT_LEVEL: &str = "output_level";
pub(crate) const SETTING_DENOISE_DEVICE: &str = "denoise_device";
pub(crate) const SETTING_CAMERA: &str = "camera";
pub(crate) const SETTING_SEND_READ_RECEIPTS: &str = "send_read_receipts";
pub(crate) const SETTING_SEND_TYPING: &str = "send_typing";
/// The spaces pinned to the sidebar, one room id a line. Absent when none is pinned.
pub(crate) const SETTING_PINNED_SPACES: &str = "pinned_spaces";
pub(crate) const SETTING_LINK_PREVIEWS: &str = "link_previews";
/// The order and folds of the room list's groups, as `RoomGroups::encode` writes them.
pub(crate) const SETTING_ROOM_GROUPS: &str = "room_groups";
/// Whether the sidebar lists joined sub-spaces. Stored only when on.
pub(crate) const SETTING_RAIL_SUB_SPACES: &str = "rail_sub_spaces";
/// Whether the sidebar keeps servers that hold only sub-spaces. Stored only when on.
pub(crate) const SETTING_RAIL_EMPTY_SERVERS: &str = "rail_empty_servers";
/// Whether verification with other people is on. Stored only when on.
pub(crate) const SETTING_PEER_VERIFICATION: &str = "peer_verification";
/// "Show other room changes". Off by default, so only "true" is stored.
pub(crate) const SETTING_ROOM_CHANGES: &str = "room_changes";
pub(crate) const SETTING_PRESENCE: &str = "presence";
pub(crate) const SETTING_NOTIFICATIONS: &str = "notifications";
pub(crate) const SETTING_NOTIFICATION_CONTENT: &str = "notification_content";
/// "Call notifications". On by default, so only "false" is stored.
pub(crate) const SETTING_CALL_NOTIFICATIONS: &str = "call_notifications";

/// Wrong passphrases allowed per unlock before the restore gives up.
const UNLOCK_TRIES: usize = 3;

/// The raw 32 bytes of an account or storage key, in sealed memory (guard pages, locked into
/// RAM, zeroized on drop). See `gacast_platform::harden`.
type KeyBytes = SealedBox<[u8; 32]>;

/// Held while the account database is open, by the engine's session writes and by the
/// extension thread.
pub(crate) type AccountFiles = Arc<Mutex<()>>;

/// What a sign-in in flight needs once the session (and with it the user id)
/// is known.
struct PendingSignIn {
    key: KeyBytes,
    protection: Protection,
}

/// Where the app keeps and writes files.
pub(crate) struct Dirs {
    /// Accounts, keys' databases and caches.
    pub(crate) data: PathBuf,
    /// Where a data download goes.
    pub(crate) export: PathBuf,
}

pub(crate) struct Engine {
    data_dir: PathBuf,
    export_dir: PathBuf,
    /// The open-file dialog of Import layout.
    file_picker: Arc<dyn gacast_platform::FilePicker>,
    /// What the app logged, for Settings to copy or save. `None` where nothing is kept.
    logbook: Option<Arc<crate::logbook::LogBook>>,
    matrix: MatrixHandle,
    queue: UnboundedSender<Item>,
    choice: SecretStoreChoice,
    prompt: Arc<dyn PassphrasePrompt>,
    secrets: OnceCell<Option<Arc<dyn SecretStore>>>,
    bootstrap: OnceCell<Res<Arc<Mutex<Bootstrap>>>>,
    pending: Mutex<Option<PendingSignIn>>,
    /// Counts cancelled sign-ins, so one cancelled while its key is still
    /// being prepared never reaches the adapter.
    cancels: std::sync::atomic::AtomicU64,
    /// The id core gave the browser or device flow handed to the adapter last
    /// (0 for none). A failure of an older flow does not end the sign-in now
    /// waiting.
    flow: std::sync::atomic::AtomicU64,
    /// SDK store directory of each signed-in account, to delete on sign-out.
    stores: Mutex<HashMap<AccountId, String>>,
    /// Keys of passphrase-protected accounts, kept so rotated tokens can be
    /// written to the sealed account database without asking again.
    keys: Mutex<HashMap<AccountId, KeyBytes>>,
    /// The app-wide storage key, once unlocked (or derived after Skip). It wraps the key of each
    /// passphrase account, so it stays in memory for later sign-ins and for changing the
    /// passphrase.
    storage: Mutex<Option<KeyBytes>>,
    /// Held while an account key is wrapped under the storage key and while the storage key
    /// changes, so a sign-in that finishes during a change cannot wrap under the old key.
    storage_change: tokio::sync::Mutex<()>,
    /// The newest session blob stored for each account, by its generation.
    /// An older blob that arrives late is dropped.
    generations: Mutex<HashMap<AccountId, u64>>,
    browser: Arc<dyn Browser>,
    /// Keys of every signed-in account, for the extension databases. Secret-store accounts keep
    /// theirs in the secret store, so this is a copy in memory like the one in `keys`.
    ext_keys: Mutex<HashMap<AccountId, KeyBytes>>,
    /// The account the adapter's room list belongs to.
    active: Mutex<Option<AccountId>>,
    /// Held while `account.redb` is open here or in the extension thread.
    account_files: AccountFiles,
    extensions: crate::extensions::Extensions,
    /// The one call the user can be in.
    pub(crate) calls: Arc<crate::calls::Calls>,
    /// The audio clip of the timeline that plays.
    pub(crate) player: crate::player::Player,
    /// The voice message the composer records.
    pub(crate) recorder: crate::recorder::Recorder,
    app_lock: lock::LockCtl,
    /// The language of the window, for the few texts the OS shows itself (the check prompt of
    /// the app lock). Everything else is a typed message that the UI says.
    language: Mutex<(gacast_ui::i18n::Language, Option<String>)>,
    /// True while the avatar's open-file dialog shows, so a second click opens no second one.
    avatar_pick: std::sync::atomic::AtomicBool,
}

/// Secret-store calls blocked on the UI thread are bugs.
struct Guarded(Arc<dyn SecretStore>);

impl SecretStore for Guarded {
    fn get(&self, name: &str) -> gacast_platform::Result<Option<SealedBytes>> {
        assert_off_ui_thread("secret store get");
        self.0.get(name)
    }

    fn put(&self, name: &str, secret: &[u8]) -> gacast_platform::Result<()> {
        assert_off_ui_thread("secret store put");
        self.0.put(name, secret)
    }

    fn delete(&self, name: &str) -> gacast_platform::Result<()> {
        assert_off_ui_thread("secret store delete");
        self.0.delete(name)
    }

    fn backend(&self) -> &str {
        self.0.backend()
    }
}

fn key_name(user: &str) -> String {
    format!("account-key/{user}")
}

fn session_name(user: &str) -> String {
    format!("session/{user}")
}

/// The account directory below the data dir. The hash keeps ids that differ
/// only in characters the slug drops apart.
fn account_dir_name(user: &str) -> String {
    let slug: String = user
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in user.bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("accounts/{slug}-{hash:016x}")
}

fn safe_relative(path: &str) -> bool {
    let path = Path::new(path);
    path.components().count() > 0 && path.components().all(|c| matches!(c, Component::Normal(_)))
}

/// Returns true when `name` is a single safe directory name without separators, traversal, or
/// drive prefixes.
fn safe_single_dir(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', ':', '\0']) {
        return false;
    }
    let mut comps = Path::new(name).components();
    matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
}

async fn blocking<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> Res<R> {
    spawn_blocking(f)
        .await
        .map_err(|e| Message::with_error("app.task_failed", e))
}

/// The raw text of an external error as a message.
fn ext(e: impl std::fmt::Display) -> Message {
    Message::with_error("err.external", e)
}

/// Opening the account's data failed for a reason other than the wrong key.
fn open_failed(user: &str, e: impl std::fmt::Display) -> Message {
    Message::new("app.open_failed")
        .with("user", user)
        .with("error", e.to_string())
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn remove_dir(path: &Path) {
    match std::fs::remove_dir_all(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!("could not remove {}: {e}", path.display()),
    }
}

impl Engine {
    /// Opens the system's open-file dialog for the avatar and sends the picked file on as
    /// `SetAvatar`, which checks that it is a picture. A closed dialog says nothing; a dialog
    /// that cannot open shows as the error of the avatar change. While a dialog shows, another
    /// pick does nothing.
    pub(crate) async fn pick_avatar(self: &Arc<Self>, title: String, filter: String) {
        use std::sync::atomic::Ordering;
        if self.avatar_pick.swap(true, Ordering::AcqRel) {
            return;
        }
        let picker = self.file_picker.clone();
        let request = gacast_platform::PickRequest {
            title,
            filter,
            extensions: ["png", "jpg", "jpeg", "webp"].map(str::to_owned).to_vec(),
        };
        let picked = blocking(move || {
            picker
                .pick_file(&request)
                .map_err(|e| Message::new("app.avatar_pick").with("error", e.to_string()))
        })
        .await;
        self.avatar_pick.store(false, Ordering::Release);
        match picked {
            Ok(Ok(Some(path))) => {
                let _ = self.queue.send(Item::Command(Command::SetAvatar { path }));
            }
            Ok(Ok(None)) => {}
            Ok(Err(error)) | Err(error) => {
                let _ = self.queue.send(Item::Event(Event::OpFinished {
                    op: PendingOp::SetAvatar,
                    error: Some(error),
                }));
            }
        }
    }
}

/// The devices calls and the scanner use, and the platform's user check for the lock.
pub(crate) struct Media {
    pub(crate) audio: Arc<dyn crate::calls::AudioBackend>,
    pub(crate) video: Arc<dyn crate::video::VideoBackend>,
    pub(crate) verifier: Arc<dyn gacast_platform::UserVerifier>,
    /// The open-file dialog of Import layout.
    pub(crate) file_picker: Arc<dyn gacast_platform::FilePicker>,
    /// How long the next lock passphrase try waits after five wrong ones.
    pub(crate) lock_wait: Duration,
    /// What the app logged, if it is kept.
    pub(crate) logbook: Option<Arc<crate::logbook::LogBook>>,
}

impl Engine {
    pub(crate) fn new(
        dirs: Dirs,
        matrix: MatrixHandle,
        queue: UnboundedSender<Item>,
        choice: SecretStoreChoice,
        prompt: Arc<dyn PassphrasePrompt>,
        browser: Arc<dyn Browser>,
        media: Media,
    ) -> Arc<Self> {
        // Every FFmpeg gacast starts, also the adapter's for audio and attachments, opens
        // no console window.
        gacast_media::film::set_spawn(gacast_platform::background_command);
        let app_lock = lock::LockCtl::new(media.verifier, media.lock_wait);
        let video = crate::video::Video::new(media.video, queue.clone());
        let player =
            crate::player::Player::new(media.audio.clone(), queue.clone(), video.frames().clone());
        let recorder = crate::recorder::Recorder::new(media.audio.clone(), queue.clone());
        let calls = crate::calls::Calls::new(matrix.clone(), queue.clone(), media.audio, video);
        let file_picker = media.file_picker;
        let logbook = media.logbook;
        let Dirs {
            data: data_dir,
            export: export_dir,
        } = dirs;
        let account_files = AccountFiles::default();
        let extensions = crate::extensions::Extensions::start(
            &data_dir,
            queue.clone(),
            matrix.clone(),
            account_files.clone(),
        );
        Arc::new(Self {
            data_dir,
            export_dir,
            file_picker,
            logbook,
            matrix,
            queue,
            choice,
            prompt,
            secrets: OnceCell::new(),
            bootstrap: OnceCell::new(),
            pending: Mutex::new(None),
            cancels: std::sync::atomic::AtomicU64::new(0),
            flow: std::sync::atomic::AtomicU64::new(0),
            stores: Mutex::new(HashMap::new()),
            keys: Mutex::new(HashMap::new()),
            storage: Mutex::new(None),
            storage_change: tokio::sync::Mutex::new(()),
            generations: Mutex::new(HashMap::new()),
            browser,
            ext_keys: Mutex::new(HashMap::new()),
            active: Mutex::new(None),
            account_files,
            extensions,
            calls,
            player,
            recorder,
            app_lock,
            language: Mutex::new((gacast_ui::i18n::Language::En, None)),
            avatar_pick: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// Tells the engine which language the window is in.
    pub(crate) fn set_language(&self, language: gacast_ui::i18n::Language, system: Option<String>) {
        *lock(&self.language) = (language, system);
    }

    /// The OS language the window follows for `System`.
    pub(crate) fn language_system(&self) -> Option<String> {
        lock(&self.language).1.clone()
    }

    /// A typed message in the language of the window, for text the OS shows.
    pub(crate) fn say(&self, message: &Message) -> String {
        let (language, system) = lock(&self.language).clone();
        gacast_ui::i18n::render_in(language, system.as_deref(), message)
    }

    /// Reports a failure that does not end a sign-in in flight.
    fn emit_failure(&self, msg: Message) {
        let _ = self.queue.send(Item::Failure(msg));
    }

    /// The secret store, probed once. `None` means the passphrase path.
    async fn secret_store(&self) -> Option<Arc<dyn SecretStore>> {
        self.secrets
            .get_or_init(|| async {
                match &self.choice {
                    SecretStoreChoice::Fixed(store) => {
                        Some(Arc::new(Guarded(store.clone())) as Arc<dyn SecretStore>)
                    }
                    SecretStoreChoice::None => None,
                    SecretStoreChoice::Probe => spawn_blocking(|| {
                        assert_off_ui_thread("secret store probe");
                        KeyringSecretStore::probe()
                            .map(|s| Arc::new(Guarded(Arc::new(s))) as Arc<dyn SecretStore>)
                    })
                    .await
                    .ok()
                    .flatten(),
                }
            })
            .await
            .clone()
    }

    /// The secret store that reads the keys of stored accounts. The probe writes, reads back
    /// and deletes an entry, three keyring round trips a start does without: a keyring that is
    /// gone fails the read just as well. Once the probe ran, its answer.
    fn secret_store_for_restore(&self) -> Option<Arc<dyn SecretStore>> {
        if let Some(probed) = self.secrets.get() {
            return probed.clone();
        }
        match &self.choice {
            SecretStoreChoice::Fixed(store) => {
                Some(Arc::new(Guarded(store.clone())) as Arc<dyn SecretStore>)
            }
            SecretStoreChoice::None => None,
            SecretStoreChoice::Probe => {
                Some(Arc::new(Guarded(Arc::new(KeyringSecretStore::unprobed())))
                    as Arc<dyn SecretStore>)
            }
        }
    }

    /// Takes the bootstrap database the start already opened, before anything asks for it.
    pub(crate) fn adopt_bootstrap(&self, boot: Bootstrap) {
        let _ = self.bootstrap.set(Ok(Arc::new(Mutex::new(boot))));
    }

    /// Runs `f` on a blocking thread with the bootstrap database.
    async fn with_bootstrap<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Bootstrap) -> gacast_store::Result<R> + Send + 'static,
    ) -> Res<R> {
        let boot = self
            .bootstrap
            .get_or_init(|| async {
                let dir = self.data_dir.clone();
                let opened = blocking(move || {
                    assert_off_ui_thread("GlueSQL");
                    Bootstrap::open(&dir)
                })
                .await?;
                opened.map(|b| Arc::new(Mutex::new(b))).map_err(|e| {
                    Message::new("app.open_data")
                        .with("dir", self.data_dir.display().to_string())
                        .with("error", e.to_string())
                })
            })
            .await
            .clone()?;
        blocking(move || {
            assert_off_ui_thread("GlueSQL");
            f(&mut lock(&boot))
        })
        .await?
        .map_err(ext)
    }

    /// Asks the prompt on a blocking thread, since it waits for the user.
    async fn ask(&self, reason: PromptReason) -> PromptReply {
        let prompt = self.prompt.clone();
        // Only the dialog that creates the passphrase has Skip.
        let skip_allowed = reason == PromptReason::Create;
        // And only the dialogs that offer it have Start over.
        let over_allowed = matches!(
            reason,
            PromptReason::UnlockStartOver | PromptReason::RetryStartOver
        );
        match spawn_blocking(move || prompt.passphrase(reason)).await {
            Ok(PromptReply::Skip) if !skip_allowed => PromptReply::Cancel,
            Ok(PromptReply::StartOver) if !over_allowed => PromptReply::Cancel,
            Ok(reply) => reply,
            Err(_) => PromptReply::Cancel,
        }
    }

    // --- start ---

    /// Restores every stored account. The most recently created one is
    /// restored last, so it becomes the active account.
    pub(crate) async fn restore_all(self: &Arc<Self>) {
        let records = match self.with_bootstrap(|b| b.list()).await {
            Ok(r) => r,
            Err(msg) => {
                tracing::warn!("{}", msg.describe());
                self.emit_failure(msg);
                return;
            }
        };
        // One prompt for the storage passphrase opens every passphrase account, and migrates
        // the legacy rows it opens. On an error they all stay closed.
        let storage = self.unlock_for_start(&records).await;
        let records = if storage.is_ok() {
            self.with_bootstrap(|b| b.list()).await.unwrap_or(records)
        } else {
            records
        };
        let mut restored = 0usize;
        let mut failures = Vec::new();
        for rec in records {
            let user = rec.user_id.clone();
            match self.restore_one(rec, &storage).await {
                Ok(()) => restored += 1,
                Err(msg) => {
                    tracing::warn!("restoring {user} failed: {}", msg.describe());
                    failures.push(msg);
                }
            }
        }
        // Core shows an auth error by returning to the login screen. Do that
        // only when no account is coming back.
        if restored == 0 {
            match failures.into_iter().next() {
                Some(msg) => self.emit_failure(msg),
                // No account is coming back after all: the sign-in shows.
                None => {
                    let _ = self.queue.send(Item::Event(Event::Restoring(false)));
                }
            }
        }
        self.report_storage().await;
    }

    async fn restore_one(self: &Arc<Self>, rec: AccountRecord, storage: &Res<()>) -> Res<()> {
        if !safe_relative(&rec.db_dir) {
            return Err(Message::new("app.account_damaged").with("user", &rec.user_id));
        }
        let dir = self.data_dir.join(&rec.db_dir);
        let user = rec.user_id.clone();
        let (key, session, protection) = match rec.protection {
            StoredProtection::SecretStore => {
                let backend = rec.backend.clone().unwrap_or_default();
                let store = self.secret_store_for_restore().ok_or_else(|| {
                    Message::new("app.store_unavailable")
                        .with("user", &user)
                        .with("backend", &backend)
                })?;
                // The key and the session are two keyring round trips: they run side by side.
                let read = |name: String| {
                    let store = store.clone();
                    blocking(move || store.get(&name))
                };
                let (key, blob) = tokio::join!(read(key_name(&user)), read(session_name(&user)));
                // The store was not probed: a keyring that is gone shows here, on the read.
                let unavailable = |e: gacast_platform::SecretError| {
                    tracing::warn!("reading the keys of {user} failed: {e}");
                    Message::new("app.store_unavailable")
                        .with("user", &user)
                        .with("backend", &backend)
                };
                let key = key?.map_err(unavailable)?;
                let blob = blob?.map_err(unavailable)?;
                let key = key.ok_or_else(|| {
                    Message::new("app.key_missing")
                        .with("user", &user)
                        .with("backend", &backend)
                })?;
                let key: [u8; 32] = key.as_slice().try_into().map_err(|_| {
                    Message::new("app.key_damaged")
                        .with("user", &user)
                        .with("backend", &backend)
                })?;
                // The account key lives in sealed memory for as long as the session is open.
                let key = SealedBox::new(key);
                // Opening the database proves the key is the right one.
                match open_db(self.account_files.clone(), dir, key.clone()).await? {
                    Ok(_) => {}
                    Err(StoreError::WrongKey) => {
                        return Err(Message::new("app.key_wrong")
                            .with("user", &user)
                            .with("backend", &backend));
                    }
                    Err(e) => return Err(open_failed(&user, e)),
                }
                let blob =
                    blob.ok_or_else(|| Message::new("app.session_missing").with("user", &user))?;
                (
                    key,
                    Zeroizing::new(blob.to_vec()),
                    Protection::SecretStore { backend },
                )
            }
            StoredProtection::Passphrase => {
                if let Err(msg) = storage {
                    return Err(msg.clone());
                }
                let (key, session) = match &rec.wrapped_key {
                    Some(wrapped) => {
                        let storage_key = self
                            .storage_key()
                            .ok_or_else(|| Message::new("app.passphrase_lost"))?;
                        let (id, wrapped) = (user.clone(), wrapped.clone());
                        let key = blocking(move || {
                            unwrap_key(&Key::from_bytes(*storage_key), &id, &wrapped)
                                .map(|k| SealedBox::new(*k.as_bytes()))
                        })
                        .await?
                        .map_err(|e| match e {
                            StoreError::WrongKey => {
                                Message::new("app.wrong_passphrase").with("user", &user)
                            }
                            other => open_failed(&user, other),
                        })?;
                        match open_db(self.account_files.clone(), dir, key.clone()).await? {
                            Ok(session) => (key, session),
                            Err(StoreError::WrongKey) => {
                                return Err(
                                    Message::new("app.wrong_passphrase").with("user", &user)
                                );
                            }
                            Err(e) => return Err(open_failed(&user, e)),
                        }
                    }
                    // From before the app-wide passphrase: its own passphrase, once.
                    None => self.migrate_own(&rec).await?,
                };
                let session = session
                    .ok_or_else(|| Message::new("app.session_missing").with("user", &user))?;
                (key, Zeroizing::new(session), Protection::Passphrase)
            }
        };
        let blob = std::str::from_utf8(&session)
            .map(|s| SessionBlob::from_string(s.to_owned()))
            .map_err(|_| Message::new("app.session_damaged").with("user", &user))?;
        if let Ok(id) = AccountId::new(user.clone())
            && let Some(store) = blob.store_name()
        {
            lock(&self.stores).insert(id, store);
        }
        if let Ok(id) = AccountId::new(user.clone()) {
            lock(&self.ext_keys).insert(id.clone(), key.clone());
            if matches!(protection, Protection::Passphrase) {
                lock(&self.keys).insert(id, key.clone());
            }
        }
        let secrets = SdkSecrets {
            passphrase: sdk_store_passphrase(&Key::from_bytes(*key)),
            protection,
            browser_done: String::new(),
        };
        self.matrix.restore(blob, secrets);
        Ok(())
    }

    // --- sign in ---

    /// Chooses the protection for a new account and hands the sign-in to the
    /// adapter. The key exists before the user id does, so it waits in
    /// `pending` until the adapter reports the session.
    pub(crate) async fn sign_in(self: &Arc<Self>, cmd: Command) {
        if !matches!(
            cmd,
            Command::Login { .. }
                | Command::Register { .. }
                | Command::LoginOAuth { .. }
                | Command::LoginSso { .. }
                | Command::LoginDeviceGrant { .. }
                | Command::LoginQr { .. }
                | Command::LoginQrScanned { .. }
        ) {
            return;
        }
        let started = self.cancels.load(std::sync::atomic::Ordering::SeqCst);
        match self.prepare().await {
            Ok((pending, secrets)) => {
                let mut slot = lock(&self.pending);
                // Checked and handed over under the lock `cancel_sign_in` takes,
                // so the adapter sees the sign-in before any cancel of it.
                if self.cancels.load(std::sync::atomic::Ordering::SeqCst) != started {
                    return;
                }
                *slot = Some(pending);
                let flow = match &cmd {
                    Command::LoginOAuth { flow, .. }
                    | Command::LoginSso { flow, .. }
                    | Command::LoginDeviceGrant { flow, .. }
                    | Command::LoginQr { flow, .. }
                    | Command::LoginQrScanned { flow, .. }
                    | Command::Register { flow, .. } => *flow,
                    _ => 0,
                };
                self.flow.store(flow, std::sync::atomic::Ordering::SeqCst);
                self.matrix.sign_in(cmd, secrets);
            }
            // Nothing reached the adapter, so an earlier sign-in keeps its key.
            Err(msg) => self.emit_failure(msg),
        }
    }

    async fn prepare(&self) -> Res<(PendingSignIn, SdkSecrets)> {
        let (key, protection) = match self.secret_store().await {
            Some(store) => (
                blocking(new_account_key).await?,
                Protection::SecretStore {
                    backend: store.backend().to_owned(),
                },
            ),
            None => {
                // The account key is random. The storage key wraps it once the user id is known.
                // The first sign-in creates the storage passphrase (or skips it), the later ones
                // reuse it.
                self.ensure_storage().await?;
                (blocking(new_account_key).await?, Protection::Passphrase)
            }
        };
        let secrets = SdkSecrets {
            passphrase: sdk_store_passphrase(&Key::from_bytes(*key)),
            protection: protection.clone(),
            browser_done: self.say(&Message::new("login.browser_done")),
        };
        Ok((PendingSignIn { key, protection }, secrets))
    }

    /// Stores a new session and its key. Runs before the `SignedIn` that
    /// follows the session, so a restart right after sign-in finds both.
    async fn persist_session(&self, id: &AccountId, blob: SessionBlob) -> Res<()> {
        let pending = lock(&self.pending)
            .take()
            .ok_or_else(|| Message::new("app.no_signin_in_progress"))?;
        let user = id.as_str().to_owned();
        // Signing in again replaces the earlier key and session.
        self.forget_records(&user).await?;
        let kept =
            matches!(pending.protection, Protection::Passphrase).then(|| pending.key.clone());
        let ext_key = pending.key.clone();
        let result = self.write_account(&user, &blob, pending).await;
        if result.is_err() {
            let _ = self.forget_records(&user).await;
        } else {
            if let Some(store) = blob.store_name() {
                lock(&self.stores).insert(id.clone(), store);
            }
            lock(&self.generations).insert(id.clone(), blob.generation());
            lock(&self.ext_keys).insert(id.clone(), ext_key);
            match kept {
                Some(key) => lock(&self.keys).insert(id.clone(), key),
                None => lock(&self.keys).remove(id),
            };
        }
        result
    }

    /// True if `blob` is the current session of a signed-in account with new
    /// tokens, not the start of another sign-in. A sign-in always makes a new
    /// SDK store, so the store name tells them apart.
    fn is_rotation(&self, id: &AccountId, blob: &SessionBlob) -> bool {
        match (lock(&self.stores).get(id), blob.store_name()) {
            (Some(known), Some(store)) => *known == store,
            _ => false,
        }
    }

    /// Writes the refreshed tokens of a signed-in account over its stored
    /// session. Nothing is written for an account whose records are gone.
    async fn update_session(&self, id: &AccountId, blob: SessionBlob) -> Res<()> {
        // The adapter numbers its blobs. One built before a token refresh can
        // arrive after the refreshed one and must not replace it.
        {
            let mut known = lock(&self.generations);
            let newest = known.entry(id.clone()).or_insert(0);
            if blob.generation() < *newest {
                tracing::info!("dropping an older session blob of {id:?}");
                return Ok(());
            }
            *newest = blob.generation();
        }
        let user = id.as_str().to_owned();
        let bytes = Zeroizing::new(blob.as_bytes().to_vec());
        let key = lock(&self.keys).get(id).cloned();
        if let Some(key) = key {
            let dir = self.data_dir.join(account_dir_name(&user));
            let files = self.account_files.clone();
            return blocking(move || -> Res<()> {
                assert_off_ui_thread("account write");
                // The extension thread opens the same file for grants.
                let _held = lock(&files);
                let mut db = AccountDb::open(&dir, &Key::from_bytes(*key))
                    .map_err(|e| Message::with_error("app.open_account_db", e))?;
                db.set_session_blob(&bytes)
                    .map_err(|e| Message::with_error("app.save_refreshed", e))
            })
            .await?;
        }
        let Some(store) = self.secret_store().await else {
            return Err(Message::new("app.refresh_no_store"));
        };
        blocking(move || {
            let name = session_name(&user);
            // A missing entry means the account was signed out meanwhile.
            if store.get(&name).map_err(ext)?.is_none() {
                return Ok(());
            }
            store
                .put(&name, &bytes)
                .map_err(|e| Message::with_error("app.save_refreshed", e))
        })
        .await?
    }

    // --- OAuth client ids ---

    /// The client id kept for `issuer`. Called from the adapter's tasks.
    pub(crate) async fn oauth_client(&self, issuer: &str) -> Option<String> {
        let issuer = issuer.to_owned();
        self.with_bootstrap(move |b| b.oauth_client(&issuer))
            .await
            .ok()
            .flatten()
    }

    pub(crate) async fn set_oauth_client(&self, issuer: &str, client_id: &str) {
        let (issuer, client_id) = (issuer.to_owned(), client_id.to_owned());
        if let Err(e) = self
            .with_bootstrap(move |b| b.set_oauth_client(&issuer, &client_id))
            .await
        {
            tracing::warn!("could not keep the OAuth client id: {}", e.describe());
        }
    }

    pub(crate) async fn forget_oauth_client(&self, issuer: &str) {
        let issuer = issuer.to_owned();
        if let Err(e) = self
            .with_bootstrap(move |b| b.remove_oauth_client(&issuer))
            .await
        {
            tracing::warn!("could not drop the OAuth client id: {}", e.describe());
        }
    }

    /// Opens a page the user asked for outside a sign-in, off the runtime's own threads. A
    /// failure is not fatal: the page's address is on screen for the user to open.
    fn open_page(&self, url: &str) {
        // A server's page is a web page: a mail link from it opens nothing.
        let Some(url) = url::Url::parse(url)
            .ok()
            .filter(gacast_platform::is_web_page)
        else {
            tracing::warn!("the server sent an address that is not a web page");
            return;
        };
        let browser = self.browser.clone();
        drop(spawn_blocking(move || {
            if let Err(e) = browser.open(&url) {
                tracing::warn!("could not open the browser: {e}");
            }
        }));
    }

    /// Opens a sign-in page in the browser, off the runtime's own threads.
    fn open_browser(&self, url: &str) {
        let Some(url) = url::Url::parse(url)
            .ok()
            .filter(gacast_platform::is_web_page)
        else {
            // The flow cannot go on, so stop it with the failure.
            self.cancel_sign_in();
            self.matrix.send(Command::CancelLogin);
            self.emit_failure(Message::new("app.bad_signin_address"));
            return;
        };
        let browser = self.browser.clone();
        drop(spawn_blocking(move || {
            if let Err(e) = browser.open(&url) {
                // Not fatal: the flow keeps waiting and the wait screen shows
                // the address for the user to open.
                tracing::warn!("could not open the browser: {e}");
            }
        }));
    }

    /// Drops the key of a sign-in the user cancelled.
    pub(crate) fn cancel_sign_in(&self) {
        let mut slot = lock(&self.pending);
        self.cancels
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        slot.take();
    }

    async fn write_account(&self, user: &str, blob: &SessionBlob, p: PendingSignIn) -> Res<()> {
        let _storage = self.storage_change.lock().await;
        let db_dir = account_dir_name(user);
        let dir = self.data_dir.join(&db_dir);
        let secret_store = self.secret_store().await;
        let (backend, wrapped_key) = match &p.protection {
            Protection::SecretStore { backend } => (Some(backend.clone()), None),
            Protection::Passphrase => {
                let storage = self
                    .storage_key()
                    .ok_or_else(|| Message::new("app.passphrase_lost"))?;
                #[cfg(feature = "testing")]
                crate::testing::account_write_point().await;
                let (id, key) = (user.to_owned(), p.key.clone());
                let wrapped = blocking(move || {
                    wrap_key(&Key::from_bytes(*storage), &id, &Key::from_bytes(*key))
                })
                .await?
                .map_err(|e| Message::with_error("storage.failed", e))?;
                (None, Some(wrapped))
            }
        };
        let on_secret_store = backend.is_some();
        {
            let (user, key, bytes) = (
                user.to_owned(),
                p.key.clone(),
                Zeroizing::new(blob.as_bytes().to_vec()),
            );
            let files = self.account_files.clone();
            blocking(move || -> Res<()> {
                assert_off_ui_thread("account write");
                if let Some(store) = secret_store.filter(|_| on_secret_store) {
                    store
                        .put(&key_name(&user), key.as_slice())
                        .map_err(|e| Message::with_error("app.save_key", e))?;
                    store
                        .put(&session_name(&user), &bytes)
                        .map_err(|e| Message::with_error("app.save_session_secret", e))?;
                }
                let _held = lock(&files);
                let mut db = AccountDb::open(&dir, &Key::from_bytes(*key))
                    .map_err(|e| Message::with_error("app.create_account_db", e))?;
                if !on_secret_store {
                    db.set_session_blob(&bytes)
                        .map_err(|e| Message::with_error("app.save_session", e))?;
                }
                Ok(())
            })
            .await??;
        }
        let record = AccountRecord {
            user_id: user.to_owned(),
            homeserver: blob.homeserver().unwrap_or_default(),
            db_dir,
            protection: if on_secret_store {
                StoredProtection::SecretStore
            } else {
                StoredProtection::Passphrase
            },
            backend,
            argon2_salt: None,
            argon2_params: None,
            wrapped_key,
            created_at: now_secs(),
        };
        // The row goes in last: a row means the rest is complete.
        self.with_bootstrap(move |b| b.insert(&record)).await
    }

    // --- extensions ---

    /// Runs the extensions of `id`, once the account is signed in.
    pub(crate) fn activate_extensions(&self, id: &AccountId) {
        *lock(&self.active) = Some(id.clone());
        self.open_account_log(id);
        let Some(key) = lock(&self.ext_keys).get(id).cloned() else {
            return;
        };
        let dir = self.data_dir.join(account_dir_name(id.as_str()));
        self.extensions.activate(id.clone(), dir, key);
    }

    /// Opens the sealed log of `id`, which takes the lines the plain log may not hold. It
    /// runs on a background thread: the database is opened with blocking calls.
    fn open_account_log(&self, id: &AccountId) {
        let Some(book) = self.logbook.clone() else {
            return;
        };
        // `ext_keys` holds the account key for every unlocked account (both SecretStore and
        // Passphrase), whereas `keys` only holds Passphrase accounts.
        let Some(key) = lock(&self.ext_keys).get(id).cloned() else {
            return;
        };
        let dir = self.data_dir.join(account_dir_name(id.as_str()));
        let _ = std::thread::Builder::new()
            .name("gacast-log-open".into())
            .spawn(move || {
                if let Err(e) = book.open_account(&dir, &Key::from_bytes(*key)) {
                    tracing::warn!("the account's log could not be opened: {e}");
                }
            });
    }

    // --- call settings ---

    /// Asks the homeserver whether it advertises a call server, and tells core. The Join call
    /// button is disabled with a reason when it does not and the account has set none. Only a
    /// clear answer is sent. The session may not be up yet when the account signs in, and the
    /// server may be unreachable or failing, so the question is asked again with a growing wait
    /// (at most 30 s) until it gets an answer or the account is no longer the active one.
    fn check_call_server(self: &Arc<Self>, id: &AccountId) {
        let engine = self.clone();
        let id = id.clone();
        tokio::spawn(async move {
            let mut wait = Duration::from_secs(1);
            loop {
                if engine.active_account().as_ref() != Some(&id) {
                    return;
                }
                if let Ok(rtc) = engine.matrix.rtc().await {
                    let advertised = match rtc.discover().await {
                        Discovery::Advertised(_) => Some(true),
                        Discovery::NotAdvertised => Some(false),
                        Discovery::Unknown(_) => None,
                    };
                    if let Some(advertised) = advertised {
                        if engine.active_account().as_ref() == Some(&id) {
                            let _ = engine
                                .queue
                                .send(Item::Event(Event::CallServerAdvertised(Some(advertised))));
                        }
                        return;
                    }
                }
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(Duration::from_secs(30));
            }
        });
    }

    /// Reads the account's call server and audio choice, lists the audio devices, and tells
    /// core and the call manager. Off the caller's thread.
    pub(crate) fn load_call_settings(self: &Arc<Self>, id: &AccountId) {
        self.load_presence(id);
        self.load_call_volumes(id);
        self.load_echo_profiles(id);
        let engine = self.clone();
        let id = id.clone();
        engine.check_call_server(&id);
        tokio::spawn(async move {
            let key = lock(&engine.ext_keys).get(&id).cloned();
            let dir = engine.data_dir.join(account_dir_name(id.as_str()));
            let files = engine.account_files.clone();
            let stored = match key {
                Some(key) => blocking(move || -> Option<[Option<String>; 23]> {
                    assert_off_ui_thread("GlueSQL");
                    let _held = lock(&files);
                    // A sign-out deletes the directory under this lock; do not make it again.
                    if !dir.is_dir() {
                        return None;
                    }
                    let mut db = AccountDb::open(&dir, &Key::from_bytes(*key)).ok()?;
                    Some([
                        db.get_setting(SETTING_CALL_SERVER).ok().flatten(),
                        db.get_setting(SETTING_AUDIO_INPUT).ok().flatten(),
                        db.get_setting(SETTING_AUDIO_OUTPUT).ok().flatten(),
                        db.get_setting(SETTING_CAMERA).ok().flatten(),
                        db.get_setting(SETTING_NOISE_SUPPRESSION).ok().flatten(),
                        db.get_setting(SETTING_ECHO_CANCELLATION).ok().flatten(),
                        db.get_setting(SETTING_GAIN_CONTROL).ok().flatten(),
                        db.get_setting(SETTING_DENOISE_DEVICE).ok().flatten(),
                        db.get_setting(SETTING_SEND_READ_RECEIPTS).ok().flatten(),
                        db.get_setting(SETTING_SEND_TYPING).ok().flatten(),
                        db.get_setting(SETTING_LINK_PREVIEWS).ok().flatten(),
                        db.get_setting(SETTING_NOTIFICATIONS).ok().flatten(),
                        db.get_setting(SETTING_NOTIFICATION_CONTENT).ok().flatten(),
                        db.get_setting(SETTING_VOICE_GATE).ok().flatten(),
                        db.get_setting(SETTING_INPUT_LEVEL).ok().flatten(),
                        db.get_setting(SETTING_OUTPUT_LEVEL).ok().flatten(),
                        db.get_setting(SETTING_PINNED_SPACES).ok().flatten(),
                        db.get_setting(SETTING_ROOM_GROUPS).ok().flatten(),
                        db.get_setting(SETTING_RAIL_SUB_SPACES).ok().flatten(),
                        db.get_setting(SETTING_RAIL_EMPTY_SERVERS).ok().flatten(),
                        db.get_setting(SETTING_PEER_VERIFICATION).ok().flatten(),
                        db.get_setting(SETTING_CALL_NOTIFICATIONS).ok().flatten(),
                        db.get_setting(SETTING_ROOM_CHANGES).ok().flatten(),
                    ])
                })
                .await
                .ok()
                .flatten(),
                None => None,
            };
            let [
                server,
                input,
                output,
                camera,
                noise,
                echo,
                gain,
                device,
                receipts,
                typing,
                previews,
                notifications,
                notification_content,
                gate,
                input_level,
                output_level,
                pinned_spaces,
                room_groups,
                rail_sub_spaces,
                rail_empty_servers,
                peer_verification,
                call_notifications,
                room_changes,
            ] = stored.unwrap_or_default();
            let voice_gate = crate::calls::decode_gate(gate.as_deref());
            // Absent or unreadable means 100 %. One out of range is clamped.
            let level = |v: Option<String>| {
                v.and_then(|v| v.parse().ok()).map_or(
                    gacast_core::AudioSettings::DEFAULT_LEVEL,
                    gacast_core::AudioSettings::clamp_level,
                )
            };
            let (input_level, output_level) = (level(input_level), level(output_level));
            let denoise_device = crate::denoise::decode(device.as_deref());
            // Absent means on. Only a stored "false" turns a stage off.
            let on = |v: Option<String>| v.as_deref() != Some("false");
            let (noise_suppression, echo_cancellation, gain_control) =
                (on(noise), on(echo), on(gain));
            // Core holds read receipts back until this arrives, so it and the notification
            // switches go out now and do not wait for the slow device listing below. The lock
            // keeps a switch out.
            {
                let active = lock(&engine.active);
                if active.as_ref() == Some(&id) {
                    let _ = engine
                        .queue
                        .send(Item::Event(Event::SendReadReceipts(on(receipts))));
                    let _ = engine.queue.send(Item::Event(Event::PinnedSpaces(
                        pinned_spaces
                            .as_deref()
                            .unwrap_or_default()
                            .lines()
                            .filter_map(|id| gacast_core::RoomId::new(id).ok())
                            .collect(),
                    )));
                    // The sidebar and incoming requests from other people follow these from
                    // the first sync on.
                    let _ = engine.queue.send(Item::Event(Event::RailSettingsLoaded(
                        gacast_core::RailSettings {
                            sub_spaces: rail_sub_spaces.as_deref() == Some("true"),
                            empty_servers: rail_empty_servers.as_deref() == Some("true"),
                        },
                    )));
                    let _ = engine.queue.send(Item::Event(Event::PeerVerificationLoaded(
                        peer_verification.as_deref() == Some("true"),
                    )));
                    let _ = engine.queue.send(Item::Event(Event::RoomChangesLoaded(
                        room_changes.as_deref() == Some("true"),
                    )));
                    // Notifications for the first sync must already obey the stored switches.
                    let _ = engine
                        .queue
                        .send(Item::Event(Event::NotificationSettingsLoaded(
                            gacast_core::NotifySettings {
                                enabled: on(notifications),
                                show_content: on(notification_content),
                                calls: on(call_notifications),
                            },
                        )));
                }
            }
            let audio = engine.calls.audio().clone();
            let (inputs, outputs, (default_input, default_output), aliases) = blocking(move || {
                (
                    audio.inputs(),
                    audio.outputs(),
                    audio.defaults(),
                    audio.default_aliases(),
                )
            })
            .await
            .unwrap_or_default();
            // A device that is gone falls back to the default.
            let input = input.filter(|n| inputs.contains(n));
            let output = output.filter(|n| outputs.contains(n));
            // The cameras are not listed here: the camera listing waits for Profile's video
            // section, a camera turned on or a scan. A choice that is gone falls back to the
            // first camera when the camera opens.
            // The account may have changed while the database and the devices were read. The
            // newer account's own load wins, so this result is dropped. The lock on the active
            // account is held from the check to the last send, so a switch cannot slip in
            // between: it waits for the lock, and its own load comes after.
            {
                let active = lock(&engine.active);
                if active.as_ref() != Some(&id) {
                    tracing::debug!(
                        "dropping call settings of {id:?}: no longer the active account"
                    );
                    return;
                }
                let _ = engine
                    .queue
                    .send(Item::Event(Event::SendTypingLoaded(on(typing))));
                // Link previews are off unless the user turned them on.
                let _ = engine.queue.send(Item::Event(Event::LinkPreviewsLoaded(
                    previews.as_deref() == Some("true"),
                )));
                let _ = engine.queue.send(Item::Event(Event::RoomGroupsLoaded(
                    gacast_core::RoomGroups::decode(room_groups.as_deref()),
                )));
                engine.calls.set_call_server(server.clone());
                engine.calls.set_input(input.clone());
                engine.calls.set_output(output.clone());
                engine
                    .calls
                    .set_processing(noise_suppression, echo_cancellation, gain_control);
                engine.calls.set_voice_gate_choice(voice_gate);
                engine.calls.set_input_level_choice(input_level);
                engine.recorder.set_level(input_level);
                engine.calls.set_output_level(output_level);
                engine.player.set_level(output_level);
                engine.calls.video().set_camera_choice(camera);
                // The choice and the events that tell core the new settings change as one
                // step: no report of a probe for the old choice follows them.
                let choice = crate::denoise::to_choice(&denoise_device);
                engine.calls.denoise().set_choice_then(choice, || {
                    let _ = engine
                        .queue
                        .send(Item::Event(Event::CallServerChanged(server)));
                    let _ = engine.queue.send(Item::Event(Event::DefaultAudioDevices {
                        input: default_input,
                        output: default_output,
                        aliases,
                    }));
                    let _ = engine.queue.send(Item::Event(Event::AudioDevices(
                        gacast_core::AudioSettings {
                            inputs,
                            outputs,
                            input,
                            output,
                            noise_suppression,
                            echo_cancellation,
                            gain_control,
                            voice_gate,
                            input_level,
                            output_level,
                            denoise_backend: None,
                            denoise_device,
                            denoise_devices: Vec::new(),
                            denoise_fallback: None,
                        },
                    )));
                });
                drop(active);
            }
            // A camera list that is on screen already shows the old account's choice.
            engine.calls.video().refresh_if_listed();
            // What runs the noise suppression, found off every thread that matters.
            engine.calls.denoise().probe_in_background();
        });
    }

    /// Stops the Matrix adapter's sync and tasks and waits for it, at most `wait`.
    pub(crate) fn stop_matrix(&self, wait: Duration) -> bool {
        self.matrix.shutdown(wait)
    }

    /// Reads the account's presence choice and tells core and the adapter. Absent means
    /// online. Off the caller's thread.
    pub(crate) fn load_presence(self: &Arc<Self>, id: &AccountId) {
        let engine = self.clone();
        let id = id.clone();
        tokio::spawn(async move {
            let key = lock(&engine.ext_keys).get(&id).cloned();
            let dir = engine.data_dir.join(account_dir_name(id.as_str()));
            let files = engine.account_files.clone();
            // Without a key nothing was stored: the default goes out, as for the call settings.
            let stored = match key {
                Some(key) => blocking(move || -> Option<String> {
                    assert_off_ui_thread("GlueSQL");
                    let _held = lock(&files);
                    if !dir.is_dir() {
                        return None;
                    }
                    let mut db = AccountDb::open(&dir, &Key::from_bytes(*key)).ok()?;
                    db.get_setting(SETTING_PRESENCE).ok().flatten()
                })
                .await
                .ok()
                .flatten(),
                None => None,
            };
            let kind = stored
                .as_deref()
                .and_then(gacast_core::PresenceKind::parse)
                .unwrap_or_default();
            let active = lock(&engine.active);
            if active.as_ref() != Some(&id) {
                return;
            }
            let _ = engine
                .queue
                .send(Item::Event(Event::OwnPresenceLoaded(kind)));
            engine.matrix.send(Command::SetPresence(kind));
        });
    }

    /// Reads the account's call volumes and tells core and the calls. Rows that do not
    /// parse are skipped. Off the caller's thread.
    pub(crate) fn load_call_volumes(self: &Arc<Self>, id: &AccountId) {
        let engine = self.clone();
        let id = id.clone();
        tokio::spawn(async move {
            let key = lock(&engine.ext_keys).get(&id).cloned();
            let dir = engine.data_dir.join(account_dir_name(id.as_str()));
            let files = engine.account_files.clone();
            let stored = match key {
                Some(key) => blocking(move || -> Vec<gacast_store::StoredVolume> {
                    assert_off_ui_thread("GlueSQL");
                    let _held = lock(&files);
                    if !dir.is_dir() {
                        return Vec::new();
                    }
                    AccountDb::open(&dir, &Key::from_bytes(*key))
                        .and_then(|mut db| db.call_volumes())
                        .unwrap_or_else(|e| {
                            tracing::warn!("could not read the call volumes: {e}");
                            Vec::new()
                        })
                })
                .await
                .unwrap_or_default(),
                None => Vec::new(),
            };
            let volumes: Vec<_> = stored
                .into_iter()
                .filter_map(|row| {
                    let user = gacast_core::UserId::new(&row.user).ok()?;
                    let audio = crate::calls::decode_audio(&row.audio)?;
                    let volume = gacast_core::Volume {
                        percent: row.percent,
                        muted: row.muted,
                    };
                    Some((user, audio, volume.clamped()))
                })
                .collect();
            {
                let active = lock(&engine.active);
                if active.as_ref() != Some(&id) {
                    return;
                }
                let _ = engine
                    .queue
                    .send(Item::Event(Event::CallVolumesLoaded(volumes.clone())));
            }
            engine.calls.set_volumes(&volumes).await;
        });
    }

    /// Reads the account's echo profiles and tells core and the calls. Rows that do not
    /// parse are skipped. Off the caller's thread.
    pub(crate) fn load_echo_profiles(self: &Arc<Self>, id: &AccountId) {
        let engine = self.clone();
        let id = id.clone();
        tokio::spawn(async move {
            let key = lock(&engine.ext_keys).get(&id).cloned();
            let dir = engine.data_dir.join(account_dir_name(id.as_str()));
            let files = engine.account_files.clone();
            let stored = match key {
                Some(key) => blocking(move || -> Vec<gacast_store::StoredEchoProfile> {
                    assert_off_ui_thread("GlueSQL");
                    let _held = lock(&files);
                    if !dir.is_dir() {
                        return Vec::new();
                    }
                    AccountDb::open(&dir, &Key::from_bytes(*key))
                        .and_then(|mut db| db.echo_profiles())
                        .unwrap_or_else(|e| {
                            tracing::warn!("could not read the echo profiles: {e}");
                            Vec::new()
                        })
                })
                .await
                .unwrap_or_default(),
                None => Vec::new(),
            };
            let profiles: Vec<_> = stored
                .into_iter()
                .filter_map(|row| crate::echo::decode(row.input, row.output, &row.data))
                .collect();
            {
                let active = lock(&engine.active);
                if active.as_ref() != Some(&id) {
                    return;
                }
                let _ = engine
                    .queue
                    .send(Item::Event(Event::EchoProfilesLoaded(profiles.clone())));
            }
            engine.calls.set_echo_profiles(&profiles);
        });
    }

    /// Runs the echo setup on the devices the user chose, `open_input` and `open_output`
    /// (`None` for the default), keeps its profile for the active account under the names
    /// of the devices behind them, `input` and `output`, and tells core and the calls.
    pub(crate) async fn run_echo_setup(
        self: &Arc<Self>,
        (input, output): (String, String),
        (open_input, open_output): (Option<String>, Option<String>),
    ) {
        let Some(id) = self.active_account() else {
            return;
        };
        let ran = self.calls.run_echo_setup(open_input, open_output).await;
        let outcome = match ran {
            // Stopped: core knows already.
            None => return,
            Some(Err(why)) => {
                let _ = self.queue.send(Item::Event(Event::EchoSetupFailed(why)));
                return;
            }
            Some(Ok(outcome)) => outcome,
        };
        let profile = crate::echo::profile(input, output, &outcome);
        if self.active_account().as_ref() != Some(&id) {
            return;
        }
        self.save_echo_profile(Some(&profile), &profile.input, &profile.output)
            .await;
        self.calls.set_echo_profile(&profile);
        let _ = self.queue.send(Item::Event(Event::EchoSetupDone(profile)));
    }

    /// Tells core of the system's default devices whenever they change, and has a running
    /// call take on the new ones and their echo profile. Runs as long as the app.
    pub(crate) async fn watch_audio_defaults(self: Arc<Self>) {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let audio = self.calls.audio().clone();
        let Some(_watch) = audio.watch_defaults(Box::new(move |input, output| {
            let _ = tx.send((input, output));
        })) else {
            return;
        };
        let aliases = audio.default_aliases();
        // The first report only says what the defaults are; nothing moved yet.
        let mut last: Option<(Option<String>, Option<String>)> = None;
        while let Some((input, output)) = rx.recv().await {
            tracing::debug!("default audio devices: {input:?}, {output:?}");
            let (input_moved, output_moved) = last
                .as_ref()
                .map_or((false, false), |(i, o)| (*i != input, *o != output));
            last = Some((input.clone(), output.clone()));
            let _ = self.queue.send(Item::Event(Event::DefaultAudioDevices {
                input,
                output,
                aliases: aliases.clone(),
            }));
            self.calls.defaults_changed(input_moved, output_moved);
        }
    }

    /// Keeps `profile` for the active account in place of the one of `input` and `output`,
    /// or with `None` forgets that one.
    pub(crate) async fn save_echo_profile(
        &self,
        profile: Option<&gacast_core::EchoProfile>,
        input: &str,
        output: &str,
    ) {
        let Some(id) = self.active_account() else {
            return;
        };
        let Some(key) = lock(&self.ext_keys).get(&id).cloned() else {
            return;
        };
        let dir = self.data_dir.join(account_dir_name(id.as_str()));
        let files = self.account_files.clone();
        let row = profile.map(|p| gacast_store::StoredEchoProfile {
            input: p.input.clone(),
            output: p.output.clone(),
            data: crate::echo::encode(p),
        });
        let (input, output) = (input.to_owned(), output.to_owned());
        let r = blocking(move || -> gacast_store::Result<()> {
            assert_off_ui_thread("GlueSQL");
            let _held = lock(&files);
            // A sign-out deletes the directory under this lock; do not make it again.
            if !dir.is_dir() {
                return Ok(());
            }
            let mut db = AccountDb::open(&dir, &Key::from_bytes(*key))?;
            match row {
                Some(row) => db.set_echo_profile(&row),
                None => db.remove_echo_profile(&input, &output),
            }
        })
        .await;
        match r {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!("could not save an echo profile: {e}"),
            Err(msg) => tracing::warn!("could not save an echo profile: {}", msg.describe()),
        }
    }

    /// Keeps the volume of `audio` of `user` for the active account, or forgets it when it
    /// is the default.
    pub(crate) async fn save_call_volume(
        &self,
        user: gacast_core::UserId,
        audio: gacast_core::CallAudio,
        volume: gacast_core::Volume,
    ) {
        let Some(id) = self.active_account() else {
            return;
        };
        let Some(key) = lock(&self.ext_keys).get(&id).cloned() else {
            return;
        };
        let dir = self.data_dir.join(account_dir_name(id.as_str()));
        let files = self.account_files.clone();
        let r = blocking(move || -> gacast_store::Result<()> {
            assert_off_ui_thread("GlueSQL");
            let _held = lock(&files);
            // A sign-out deletes the directory under this lock; do not make it again.
            if !dir.is_dir() {
                return Ok(());
            }
            let mut db = AccountDb::open(&dir, &Key::from_bytes(*key))?;
            let audio = crate::calls::encode_audio(audio);
            if volume.is_default() {
                db.remove_call_volume(user.as_str(), audio)
            } else {
                db.set_call_volume(&gacast_store::StoredVolume {
                    user: user.as_str().to_owned(),
                    audio: audio.to_owned(),
                    percent: volume.percent,
                    muted: volume.muted,
                })
            }
        })
        .await;
        match r {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!("could not save a call volume: {e}"),
            Err(msg) => tracing::warn!("could not save a call volume: {}", msg.describe()),
        }
    }

    /// Keeps (or with `None` removes) one of the active account's settings.
    pub(crate) async fn save_setting(&self, name: &'static str, value: Option<String>) {
        let Some(id) = self.active_account() else {
            return;
        };
        let Some(key) = lock(&self.ext_keys).get(&id).cloned() else {
            return;
        };
        let dir = self.data_dir.join(account_dir_name(id.as_str()));
        let files = self.account_files.clone();
        let r = blocking(move || -> Res<()> {
            assert_off_ui_thread("GlueSQL");
            let _held = lock(&files);
            // A sign-out deletes the directory under this lock; do not make it again.
            if !dir.is_dir() {
                return Ok(());
            }
            let mut db = AccountDb::open(&dir, &Key::from_bytes(*key))
                .map_err(|e| Message::with_error("app.open_account_db", e))?;
            match value {
                Some(v) => db.set_setting(name, &v),
                None => db.remove_setting(name),
            }
            .map_err(|e| {
                Message::new("app.save_setting")
                    .with("name", name)
                    .with("error", e.to_string())
            })
        })
        .await;
        if let Err(msg) | Ok(Err(msg)) = r {
            tracing::warn!("{}", msg.describe());
        }
    }

    /// Keeps one of the settings of this device, which belong to no account.
    pub(crate) async fn save_app_setting(&self, key: &'static str, value: String) {
        if let Err(msg) = self
            .with_bootstrap(move |b| b.set_app_setting(key, &value))
            .await
        {
            tracing::warn!("Could not save {key}: {}", msg.describe());
        }
    }

    /// Keeps one of the on/off settings of this device that are on by default: off is stored,
    /// on removes the key.
    pub(crate) async fn save_app_switch(&self, key: &'static str, on: bool) {
        if let Err(msg) = self
            .with_bootstrap(move |b| crate::update::store_switch(b, key, on))
            .await
        {
            tracing::warn!("Could not save {key}: {}", msg.describe());
        }
    }

    /// Removes one of the settings of this device.
    pub(crate) async fn forget_app_setting(&self, key: &'static str) {
        if let Err(msg) = self
            .with_bootstrap(move |b| b.remove_app_setting(key))
            .await
        {
            tracing::warn!("Could not remove {key}: {}", msg.describe());
        }
    }

    /// What the store holds for one of the settings of this device, read through the store the
    /// app keeps open.
    #[cfg(feature = "testing")]
    pub(crate) async fn app_setting(&self, key: &'static str) -> Option<String> {
        let key = key.to_owned();
        self.with_bootstrap(move |b| b.app_setting(&key))
            .await
            .ok()
            .flatten()
    }

    /// The account that signed in or was switched to last, which the room list belongs to.
    pub(crate) fn active_account(&self) -> Option<AccountId> {
        lock(&self.active).clone()
    }

    /// Stops the extensions of `id`. Waits, so the databases are closed before they are deleted.
    pub(crate) async fn deactivate_extensions(&self, id: &AccountId) {
        self.extensions.deactivate(id.clone()).await;
    }

    pub(crate) fn extension_command(&self, cmd: Command) {
        self.extensions.command(cmd);
    }

    #[cfg(feature = "extensions")]
    pub(crate) fn extension_message(&self, msg: gacast_ext::IncomingMessage) {
        self.extensions.message(msg);
    }

    #[cfg(feature = "extensions")]
    pub(crate) fn extension_call(&self, call: gacast_ext::IncomingCall) {
        self.extensions.call(call);
    }

    pub(crate) fn extension_rooms(&self, names: Vec<(gacast_core::RoomId, String)>) {
        self.extensions.rooms(names);
    }

    // --- sign out ---

    /// Removes the account's keys, databases and bootstrap row.
    async fn forget_records(&self, user: &str) -> Res<()> {
        if let Some(store) = self.secret_store().await {
            let user = user.to_owned();
            blocking(move || {
                for name in [key_name(&user), session_name(&user)] {
                    if let Err(e) = store.delete(&name) {
                        tracing::warn!("could not delete secret {name}: {e}");
                    }
                }
            })
            .await?;
        }
        let data_dir = self.data_dir.clone();
        let user = user.to_owned();
        let files = self.account_files.clone();
        self.with_bootstrap(move |b| {
            // Settings readers and writers open the account database under this lock.
            let _held = lock(&files);
            b.delete_account_data(&data_dir, &user)?;
            // Also a half-written account that never got its row.
            remove_dir(&data_dir.join(account_dir_name(&user)));
            Ok(())
        })
        .await
    }

    /// Sign-out cleanup for `id`: records and keys, then any SDK store the
    /// adapter left behind.
    async fn forget(&self, id: &AccountId) {
        if let Some(store) = self.forget_local(id).await {
            if !safe_single_dir(&store) {
                tracing::warn!("refusing to remove unsafe session store path {store:?}");
                return;
            }
            let dir = self.data_dir.join(store);
            let _ = blocking(move || remove_dir(&dir)).await;
        }
    }

    /// Drops the records and keys of `id` but leaves its SDK store alone,
    /// and gives back the store's name. For a session the server ended.
    async fn forget_local(&self, id: &AccountId) -> Option<String> {
        // The account's log closes before its files and key go.
        if lock(&self.active).as_ref() == Some(id)
            && let Some(book) = self.logbook.clone()
        {
            let _ = blocking(move || book.close_account()).await;
        }
        if let Err(msg) = self.forget_records(id.as_str()).await {
            tracing::warn!("sign-out cleanup for {id:?}: {}", msg.describe());
        }
        lock(&self.keys).remove(id);
        lock(&self.ext_keys).remove(id);
        lock(&self.generations).remove(id);
        lock(&self.stores).remove(id)
    }
}

/// Opens (creating if needed) the account database and reads its session.
/// The outer error is a failed background task. The inner one is the store's.
async fn open_db(
    files: AccountFiles,
    dir: PathBuf,
    key: KeyBytes,
) -> Res<gacast_store::Result<Option<Vec<u8>>>> {
    blocking(move || {
        assert_off_ui_thread("GlueSQL");
        let _held = lock(&files);
        let mut db = AccountDb::open(&dir, &Key::from_bytes(*key))?;
        db.session_blob()
    })
    .await
}

/// Reads what the adapter says, in order, and passes it to the UI thread.
pub(crate) async fn pump(engine: Arc<Engine>, mut rx: UnboundedReceiver<Item>, wake: Wake) {
    // Accounts whose session could not be stored. They never reach the UI.
    let mut failed: HashSet<AccountId> = HashSet::new();
    // The room names extensions show through `messages.rooms()`.
    let mut room_names = crate::extensions::RoomNames::default();
    while let Some(item) = rx.recv().await {
        // Extensions read messages but core does not keep them: they never reach the UI.
        let item = match item {
            #[cfg(not(feature = "extensions"))]
            Item::Event(Event::RoomMessage { .. }) => continue,
            #[cfg(feature = "extensions")]
            Item::Event(Event::RoomMessage {
                room,
                sender,
                sender_name,
                body,
                event_id,
                ts,
            }) => {
                engine.extension_message(gacast_ext::IncomingMessage {
                    room,
                    sender,
                    sender_name,
                    body,
                    event_id,
                    ts,
                });
                continue;
            }
            other => other,
        };
        match &item {
            // The player keeps the decoded clip and starts it if it is still wanted.
            Item::Event(Event::AudioLoaded { media, result }) => match result {
                Ok(clip) => {
                    let output = engine.calls.output();
                    engine
                        .player
                        .loaded(media.clone(), clip.clone(), output.as_deref());
                }
                Err(_) => engine.player.failed(media),
            },
            // FFmpeg reads the video on a blocking thread, then it plays if still wanted.
            Item::Event(Event::VideoLoaded { media, result }) => match result {
                Ok(file) => {
                    let output = engine.calls.output();
                    engine
                        .player
                        .loaded_video(media.clone(), file.clone(), output);
                }
                Err(_) => engine.player.failed(media),
            },
            Item::Event(Event::SignedIn(a)) if !failed.contains(&a.id) => {
                engine.activate_extensions(&a.id);
                engine.load_call_settings(&a.id);
            }
            // Before the databases are deleted below.
            Item::Event(Event::SignedOut(id)) => {
                engine.deactivate_extensions(id).await;
                if let Some(names) = room_names.clear(id) {
                    engine.extension_rooms(names);
                }
            }
            Item::Event(Event::SessionEnded { account, .. }) => {
                engine.deactivate_extensions(account).await;
                if let Some(names) = room_names.clear(account) {
                    engine.extension_rooms(names);
                }
            }
            // Core keeps the members for the UI. The extensions that may read the room's
            // calls get them too.
            #[cfg(feature = "extensions")]
            Item::Event(Event::RoomCallsChanged { room, members }) => {
                engine.extension_call(gacast_ext::IncomingCall {
                    room: room.clone(),
                    members: members.clone(),
                });
            }
            Item::Event(Event::RoomsChanged(diff)) => {
                if let Some(names) = room_names.apply(engine.active_account().as_ref(), diff) {
                    engine.extension_rooms(names);
                }
            }
            _ => {}
        }
        let event = match item {
            Item::Session(id, blob) if engine.is_rotation(&id, &blob) => {
                if let Err(msg) = engine.update_session(&id, blob).await {
                    tracing::warn!(
                        "keeping the refreshed session of {id:?} failed: {}",
                        msg.describe()
                    );
                }
                continue;
            }
            Item::Session(id, blob) => {
                // A re-login deletes the account's files: the old VMs must let go first.
                engine.deactivate_extensions(&id).await;
                if let Err(msg) = engine.persist_session(&id, blob).await {
                    tracing::warn!("storing the session of {id:?} failed: {}", msg.describe());
                    // Core may already show this account (a re-login), and
                    // the stored records are gone, so core must drop it.
                    // Unknown ids are a no-op there.
                    if !wake.send(UiMsg::Event(Event::SignedOut(id.clone()))) {
                        break;
                    }
                    failed.insert(id);
                    engine.matrix.send(Command::SignOut);
                    Event::AuthFailed(msg)
                } else {
                    continue;
                }
            }
            Item::Event(Event::SignedIn(a)) if failed.contains(&a.id) => continue,
            Item::Event(Event::OpFinished {
                op: PendingOp::Login | PendingOp::Register,
                error: None,
            }) if !failed.is_empty() => continue,
            Item::Event(Event::SignedOut(id)) => {
                engine.forget(&id).await;
                if failed.remove(&id) {
                    continue;
                }
                Event::SignedOut(id)
            }
            Item::Event(Event::SessionEnded { account, message }) => {
                // The server ended the session. The SDK store stays.
                engine.forget_local(&account).await;
                failed.remove(&account);
                Event::SessionEnded { account, message }
            }
            Item::Scanned(code) => {
                if !wake.send(UiMsg::Scanned(code)) {
                    break;
                }
                continue;
            }
            Item::Command(cmd) => {
                if !wake.send(UiMsg::Command(cmd)) {
                    break;
                }
                continue;
            }
            Item::Failure(msg) => Event::AuthFailed(msg),
            Item::Event(Event::AuthFailed(msg)) => {
                // The sign-in is over, so its key is not needed any more.
                lock(&engine.pending).take();
                Event::AuthFailed(msg)
            }
            Item::Event(Event::LoginFailed { flow, message }) => {
                // The flow is over, so its key is not needed any more. A
                // failure of an older flow leaves the newer flow's key alone.
                if flow == engine.flow.load(std::sync::atomic::Ordering::SeqCst) {
                    lock(&engine.pending).take();
                }
                Event::LoginFailed { flow, message }
            }
            Item::Event(Event::PasswordBrowserUrl { url }) => {
                engine.open_page(&url);
                Event::PasswordBrowserUrl { url }
            }
            Item::Event(Event::OpFinished {
                op: PendingOp::DeactivateAccount,
                error: None,
            }) => {
                // The server accepted the deactivation: only now does the call end. A refused
                // password leaves the call running. The account's token is gone, so the leave
                // closes the media and the membership expires on the server.
                engine.calls.leave_within_timeout().await;
                Event::OpFinished {
                    op: PendingOp::DeactivateAccount,
                    error: None,
                }
            }
            Item::Event(Event::AccountPageUrl { op, url }) => {
                engine.open_page(&url);
                Event::AccountPageUrl { op, url }
            }
            Item::Event(e) => {
                // Only for a sign-in still under way: a cancelled flow has
                // no key waiting and must not open a page.
                // A URL of an older flow is dropped as well.
                if let Event::LoginBrowserUrl { flow, url, .. } = &e
                    && *flow == engine.flow.load(std::sync::atomic::Ordering::SeqCst)
                    && lock(&engine.pending).is_some()
                {
                    engine.open_browser(url);
                }
                e
            }
        };
        if !wake.send(UiMsg::Event(event)) {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, time::Duration};

    use gacast_core::{AuthState, Core};
    use gacast_matrix::{EventSink, MatrixService};
    use gacast_platform::MemorySecretStore;
    use schnellui::RedrawSignal;

    use super::*;
    use crate::bridge::{Sink, Wake};

    struct NoPrompt;

    impl PassphrasePrompt for NoPrompt {
        fn passphrase(&self, _: PromptReason) -> PromptReply {
            PromptReply::Cancel
        }
    }

    struct Rig {
        browser: Arc<gacast_platform::RecordingBrowser>,
        store: Arc<MemorySecretStore>,
        engine: Arc<Engine>,
        queue: UnboundedSender<Item>,
        ui: mpsc::Receiver<UiMsg>,
        _dir: tempfile::TempDir,
    }

    struct BrokenBrowser;

    impl gacast_platform::Browser for BrokenBrowser {
        fn open(&self, _: &url::Url) -> Result<(), gacast_platform::BrowserError> {
            Err(gacast_platform::BrowserError::new("no browser"))
        }
    }

    impl Rig {
        fn start() -> Self {
            let rec = Arc::new(gacast_platform::RecordingBrowser::new());
            Self::build(rec.clone(), rec, Arc::new(NoPrompt), |store| {
                SecretStoreChoice::Fixed(store)
            })
        }

        fn build(
            browser: Arc<dyn gacast_platform::Browser>,
            rec: Arc<gacast_platform::RecordingBrowser>,
            prompt: Arc<dyn PassphrasePrompt>,
            choice: impl FnOnce(Arc<MemorySecretStore>) -> SecretStoreChoice,
        ) -> Self {
            let dir = tempfile::tempdir().expect("temp dir");
            let (queue, rx) = tokio::sync::mpsc::unbounded_channel();
            let matrix = MatrixService::spawn(
                tokio::runtime::Handle::current(),
                dir.path(),
                Arc::new(Sink(queue.clone(), Default::default())),
            );
            let store = Arc::new(MemorySecretStore::default());
            let engine = Engine::new(
                Dirs {
                    data: dir.path().to_owned(),
                    export: dir.path().join("exports"),
                },
                matrix,
                queue.clone(),
                choice(store.clone()),
                prompt,
                browser,
                Media {
                    logbook: None,
                    audio: Arc::new(crate::calls::SystemAudio),
                    video: Arc::new(crate::video::PlatformVideo::system()),
                    verifier: Arc::new(gacast_platform::NoVerifier),
                    file_picker: Arc::new(gacast_platform::NoFilePicker),
                    lock_wait: LOCK_WAIT,
                },
            );
            let (tx, ui) = mpsc::channel();
            tokio::spawn(pump(
                engine.clone(),
                rx,
                Wake::new(tx, RedrawSignal::default()),
            ));
            Self {
                browser: rec,
                store,
                engine,
                queue,
                ui,
                _dir: dir,
            }
        }

        fn next(&self) -> Event {
            match self.ui.recv_timeout(Duration::from_secs(10)) {
                Ok(UiMsg::Event(e)) => e,
                Ok(
                    UiMsg::Prompt { .. }
                    | UiMsg::Scanned(_)
                    | UiMsg::Command(_)
                    | UiMsg::ShowFailed(_),
                ) => {
                    panic!("unexpected message")
                }
                Err(e) => panic!("no event for the UI: {e}"),
            }
        }

        fn set_pending(&self, protection: Protection) {
            *lock(&self.engine.pending) = Some(PendingSignIn {
                key: SealedBox::new([7; 32]),
                protection,
            });
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn restore_failure_leaves_the_pending_sign_in_alone() {
        let rig = Rig::start();
        rig.set_pending(Protection::Passphrase);

        // The adapter reports a failed restore through its own sink call.
        Sink(rig.queue.clone(), Default::default()).restore_failed(Message::new("restore broke"));
        assert_eq!(rig.next(), Event::AuthFailed(Message::new("restore broke")));
        assert!(lock(&rig.engine.pending).is_some(), "sign-in key kept");

        // A sign-in's own failure ends it.
        rig.queue
            .send(Item::Event(Event::AuthFailed(Message::new("bad password"))))
            .unwrap();
        assert_eq!(rig.next(), Event::AuthFailed(Message::new("bad password")));
        assert!(lock(&rig.engine.pending).is_none(), "sign-in key dropped");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn failed_persist_of_a_re_login_makes_core_drop_the_account() {
        let rig = Rig::start();
        let account = gacast_ui::fixtures::account();
        let id = account.id.clone();
        let mut core = Core::new();
        core.apply(Event::SignedIn(account));
        assert_eq!(core.state.accounts.len(), 1);

        // A passphrase sign-in without its salt cannot be written.
        rig.set_pending(Protection::Passphrase);
        rig.queue
            .send(Item::Session(
                id.clone(),
                SessionBlob::from_string("{}".to_owned()),
            ))
            .unwrap();

        assert_eq!(rig.next(), Event::SignedOut(id.clone()));
        let failed = rig.next();
        assert!(matches!(failed, Event::AuthFailed(_)), "{failed:?}");
        core.apply(Event::SignedOut(id));
        core.apply(failed);
        assert!(core.state.accounts.is_empty(), "core dropped the account");
        assert!(matches!(core.state.auth, AuthState::SignedOut { .. }));
    }

    fn blob(store: &str, token: &str) -> SessionBlob {
        blob_gen(store, token, 0)
    }

    fn blob_gen(store: &str, token: &str, generation: u64) -> SessionBlob {
        SessionBlob::from_string(format!(
            r#"{{"homeserver":"http://h/","store":"{store}","generation":{generation},"session":{{"user_id":"@a:x","device_id":"D","access_token":"{token}"}}}}"#
        ))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn oauth_client_ids_go_through_the_blocking_store_calls() {
        let rig = Rig::start();
        assert_eq!(rig.engine.oauth_client("https://auth.x/").await, None);
        rig.engine
            .set_oauth_client("https://auth.x/", "client-1")
            .await;
        assert_eq!(
            rig.engine.oauth_client("https://auth.x/").await.as_deref(),
            Some("client-1")
        );
        rig.engine.forget_oauth_client("https://auth.x/").await;
        assert_eq!(rig.engine.oauth_client("https://auth.x/").await, None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_older_blob_never_overwrites_a_rotated_one() {
        let rig = Rig::start();
        let id = AccountId::new("@a:x").unwrap();
        rig.set_pending(Protection::SecretStore {
            backend: "memory".to_owned(),
        });
        // The rotated blob (generation 2) wins the race with the sign-in
        // blob (generation 1), which was built before the refresh.
        rig.engine
            .persist_session(&id, blob_gen("sdk-1", "t2", 2))
            .await
            .unwrap();
        let older = blob_gen("sdk-1", "t1", 1);
        assert!(rig.engine.is_rotation(&id, &older));
        rig.engine.update_session(&id, older).await.unwrap();
        let name = session_name("@a:x");
        let stored = String::from_utf8(rig.store.get(&name).unwrap().unwrap().to_vec()).unwrap();
        assert!(stored.contains("t2") && !stored.contains("t1"), "{stored}");

        // A newer one still goes through.
        rig.engine
            .update_session(&id, blob_gen("sdk-1", "t3", 3))
            .await
            .unwrap();
        let stored = String::from_utf8(rig.store.get(&name).unwrap().unwrap().to_vec()).unwrap();
        assert!(stored.contains("t3"), "{stored}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn rotated_tokens_replace_the_stored_session_without_a_sign_in() {
        let rig = Rig::start();
        let id = AccountId::new("@a:x").unwrap();
        rig.set_pending(Protection::SecretStore {
            backend: "memory".to_owned(),
        });
        rig.engine
            .persist_session(&id, blob("sdk-1", "t1"))
            .await
            .unwrap();
        let name = session_name("@a:x");
        let stored = |rig: &Rig| rig.store.get(&name).unwrap().unwrap().to_vec();
        assert!(String::from_utf8(stored(&rig)).unwrap().contains("t1"));

        // Same SDK store: new tokens of the signed-in account.
        let rotated = blob("sdk-1", "t2");
        assert!(rig.engine.is_rotation(&id, &rotated));
        rig.engine.update_session(&id, rotated).await.unwrap();
        let now = String::from_utf8(stored(&rig)).unwrap();
        assert!(now.contains("t2") && !now.contains("t1"));
        // The sign-in slot is untouched by a rotation.
        assert!(lock(&rig.engine.pending).is_none());

        // A new SDK store is another sign-in, not a rotation.
        assert!(!rig.engine.is_rotation(&id, &blob("sdk-2", "t3")));
        assert!(
            !rig.engine
                .is_rotation(&AccountId::new("@b:x").unwrap(), &blob("sdk-1", "t3"))
        );

        // After sign-out nothing is written back.
        rig.engine.forget(&id).await;
        rig.engine
            .update_session(&id, blob("sdk-1", "t4"))
            .await
            .unwrap();
        assert!(rig.store.get(&name).unwrap().is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn browser_url_is_opened_through_the_browser_trait() {
        let rig = Rig::start();
        rig.engine
            .open_browser("https://auth.example/authorize?x=1");
        tokio::time::sleep(Duration::from_millis(200)).await;
        // The rig's browser records instead of starting a real one.
        let rec = rig.browser.opened();
        assert_eq!(rec.len(), 1);
        assert_eq!(rec[0].as_str(), "https://auth.example/authorize?x=1");
    }

    fn url_event() -> Item {
        Item::Event(Event::LoginBrowserUrl {
            flow: 1,
            server: "h.test".to_owned(),
            url: "https://auth.example/authorize".to_owned(),
        })
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cancelled_flow_opens_no_browser() {
        let rig = Rig::start();
        rig.set_pending(Protection::Passphrase);
        rig.engine.cancel_sign_in();
        // The adapter's URL for the cancelled flow arrives late.
        rig.queue.send(url_event()).unwrap();
        let _ = rig.next();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(rig.browser.opened().is_empty());
        assert!(rig.ui.try_recv().is_err(), "nothing else reaches core");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn account_page_url_opens_the_browser() {
        let rig = Rig::start();
        let url = "https://auth.example/account?action=org.matrix.account_deactivate";
        rig.queue
            .send(Item::Event(Event::AccountPageUrl {
                op: gacast_core::PendingOp::DeactivateAccount,
                url: url.to_owned(),
            }))
            .unwrap();
        assert!(matches!(rig.next(), Event::AccountPageUrl { .. }));
        tokio::time::sleep(Duration::from_millis(200)).await;
        let rec = rig.browser.opened();
        assert_eq!(rec.len(), 1);
        assert_eq!(rec[0].as_str(), url);
    }

    /// A server's page is a web page: a mail link from it opens nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_account_page_that_is_a_mail_link_opens_nothing() {
        let rig = Rig::start();
        rig.queue
            .send(Item::Event(Event::AccountPageUrl {
                op: gacast_core::PendingOp::DeactivateAccount,
                url: "mailto:admin@auth.example".to_owned(),
            }))
            .unwrap();
        assert!(matches!(rig.next(), Event::AccountPageUrl { .. }));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(rig.browser.opened().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_older_flows_url_opens_no_browser() {
        let rig = Rig::start();
        rig.set_pending(Protection::Passphrase);
        rig.engine
            .flow
            .store(2, std::sync::atomic::Ordering::SeqCst);
        rig.queue.send(url_event()).unwrap();
        let _ = rig.next();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(rig.browser.opened().is_empty());
    }

    /// Cancels the sign-in while the user is answering the passphrase prompt.
    struct CancelWhileAsking(Mutex<Option<std::sync::Weak<Engine>>>);

    impl PassphrasePrompt for CancelWhileAsking {
        fn passphrase(&self, _: PromptReason) -> PromptReply {
            if let Some(engine) = lock(&self.0).as_ref().and_then(std::sync::Weak::upgrade) {
                engine.cancel_sign_in();
            }
            PromptReply::Passphrase(gacast_platform::SealedString::from("pass"))
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cancel_during_prepare_keeps_the_sign_in_from_the_adapter() {
        let prompt = Arc::new(CancelWhileAsking(Mutex::new(None)));
        let rec = Arc::new(gacast_platform::RecordingBrowser::new());
        let rig = Rig::build(rec.clone(), rec, prompt.clone(), |_| {
            SecretStoreChoice::None
        });
        *lock(&prompt.0) = Some(Arc::downgrade(&rig.engine));
        rig.engine
            .sign_in(Command::LoginSso {
                flow: 1,
                server: "h.test".to_owned(),
                provider: None,
            })
            .await;
        // Nothing was handed over: no key waits and no failure came back.
        assert!(lock(&rig.engine.pending).is_none());
        tokio::time::sleep(Duration::from_millis(200)).await;
        // The storage passphrase was made, and core hears that. Nothing else comes.
        while let Ok(msg) = rig.ui.try_recv() {
            assert!(
                matches!(msg, UiMsg::Event(Event::StorageSettings(_))),
                "the adapter never started a flow"
            );
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn failed_browser_open_keeps_core_waiting() {
        let rec = Arc::new(gacast_platform::RecordingBrowser::new());
        let rig = Rig::build(Arc::new(BrokenBrowser), rec, Arc::new(NoPrompt), |s| {
            SecretStoreChoice::Fixed(s)
        });
        rig.set_pending(Protection::Passphrase);
        rig.engine
            .flow
            .store(1, std::sync::atomic::Ordering::SeqCst);
        rig.queue.send(url_event()).unwrap();
        let e = rig.next();
        assert!(matches!(e, Event::LoginBrowserUrl { .. }), "{e:?}");
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(rig.ui.try_recv().is_err(), "no AuthFailed follows");
        assert!(lock(&rig.engine.pending).is_some(), "flow still live");
    }
}
