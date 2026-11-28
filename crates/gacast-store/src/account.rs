//! Bootstrap database, per-account database and account deletion.

use {
    crate::{
        db::{Migration, SealedDb},
        error::{Result, StoreError},
        key::Key,
        storage::{StorageMode, StorageSettings, from_hex, to_hex},
    },
    gluesql_core::{data::Value, executor::Payload, prelude::Glue, translate::IntoParamLiteral},
    gluesql_redb_storage::RedbStorage,
    std::path::{Component, Path, PathBuf},
};

pub const BOOTSTRAP_FILE: &str = "bootstrap.redb";
pub const ACCOUNT_FILE: &str = "account.redb";

/// How an account's key is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protection {
    SecretStore,
    Passphrase,
}

impl Protection {
    fn as_str(self) -> &'static str {
        match self {
            Protection::SecretStore => "secret_store",
            Protection::Passphrase => "passphrase",
        }
    }

    fn parse(s: &str) -> Result<Self> {
        match s {
            "secret_store" => Ok(Protection::SecretStore),
            "passphrase" => Ok(Protection::Passphrase),
            other => Err(StoreError::Corrupt(format!("unknown protection {other:?}"))),
        }
    }
}

/// A row of the bootstrap `accounts` table. It holds no secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRecord {
    pub user_id: String,
    pub homeserver: String,
    /// Account directory, relative to the data dir.
    pub db_dir: String,
    pub protection: Protection,
    pub backend: Option<String>,
    pub argon2_salt: Option<Vec<u8>>,
    pub argon2_params: Option<String>,
    /// The account key sealed under the app-wide storage key (see [`StorageSettings`]). Set for
    /// passphrase accounts. A passphrase row without it is a legacy row with its own salt.
    pub wrapped_key: Option<Vec<u8>>,
    pub created_at: i64,
}

/// `bootstrap.redb` in the data dir: plain GlueSQL on redb, no account keys.
///
/// It does hold the app lock settings, among them the Argon2id hash of the lock passphrase. That
/// hash is a guessable verifier, not a key: it hides the app, and everything else stays sealed.
///
/// GlueSQL calls are blocking. Run them on a background task, never the UI thread.
pub struct Bootstrap {
    glue: Glue<RedbStorage>,
}

const LOCK_ENABLED: &str = "lock.enabled";
const LOCK_IDLE_MINUTES: &str = "lock.idle_minutes";
const LOCK_PASSPHRASE_HASH: &str = "lock.passphrase_hash";

/// App lock settings, kept in the bootstrap database because they are needed before any account
/// key is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockSettings {
    pub enabled: bool,
    /// Minutes without input before the app locks. 0 means never.
    pub idle_minutes: u32,
    /// Argon2id PHC string of the lock passphrase, if one is set.
    pub passphrase_hash: Option<String>,
}

impl LockSettings {
    pub const DEFAULT_IDLE_MINUTES: u32 = 15;
}

impl Default for LockSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            idle_minutes: Self::DEFAULT_IDLE_MINUTES,
            passphrase_hash: None,
        }
    }
}

const SELECT_COLS: &str = "user_id, homeserver, db_dir, protection, backend, argon2_salt, \
     argon2_params, wrapped_key, created_at";

const STORAGE_MODE: &str = "storage.mode";
const STORAGE_SALT: &str = "storage.kdf_salt";
const STORAGE_PARAMS: &str = "storage.kdf_params";
const STORAGE_CHECK: &str = "storage.check";

impl Bootstrap {
    /// Opens `<data_dir>/bootstrap.redb`, creating the directory and file if needed.
    pub fn open(data_dir: &Path) -> Result<Self> {
        crate::sealed::create_private_dir(data_dir)?;
        let path = data_dir.join(BOOTSTRAP_FILE);
        let storage = RedbStorage::new(&path)?;
        crate::sealed::restrict_file(&path)?;
        let mut glue = Glue::new(storage);
        glue.execute(
            "CREATE TABLE IF NOT EXISTS accounts (user_id TEXT PRIMARY KEY, homeserver TEXT, \
             db_dir TEXT, protection TEXT, backend TEXT NULL, argon2_salt BYTEA NULL, \
             argon2_params TEXT NULL, wrapped_key BYTEA NULL, created_at INTEGER)",
        )?;
        // Files from before the app-wide storage passphrase have no `wrapped_key` column.
        // Row evaluation cannot tell: on an empty table a probe SELECT succeeds anyway.
        let has_column = glue
            .execute("SHOW COLUMNS FROM accounts")?
            .into_iter()
            .any(|p| match p {
                Payload::ShowColumns(cols) => cols.iter().any(|(n, _)| n == "wrapped_key"),
                _ => false,
            });
        if !has_column {
            glue.execute("ALTER TABLE accounts ADD COLUMN wrapped_key BYTEA NULL")?;
        }
        // Registered OAuth clients per issuer. A client id is public, and no
        // account exists yet when it is needed, so it lives here.
        glue.execute(
            "CREATE TABLE IF NOT EXISTS oauth_clients (issuer TEXT PRIMARY KEY, client_id TEXT)",
        )?;
        // App-wide settings needed before any account key is read. Older files get this
        // table the first time they are opened.
        glue.execute("CREATE TABLE IF NOT EXISTS app_settings (key TEXT PRIMARY KEY, value TEXT)")?;
        Ok(Self { glue })
    }

    /// The raw value of an app-wide setting.
    pub fn app_setting(&mut self, key: &str) -> Result<Option<String>> {
        let payloads = self
            .glue
            .execute_with_params("SELECT value FROM app_settings WHERE key = $1", [key])?;
        let Some(Payload::Select { rows, .. }) = payloads.into_iter().next() else {
            return Err(StoreError::Corrupt("expected a select result".to_owned()));
        };
        match rows.first().and_then(|r| r.first()) {
            Some(v) => text(v).map(Some),
            None => Ok(None),
        }
    }

    /// Sets (or replaces) an app-wide setting. The delete and insert commit together.
    pub fn set_app_setting(&mut self, key: &str, value: &str) -> Result<()> {
        self.transaction(|b| b.put_app_setting(key, value))
    }

    fn put_app_setting(&mut self, key: &str, value: &str) -> Result<()> {
        self.remove_app_setting(key)?;
        self.glue.execute_with_params(
            "INSERT INTO app_settings (key, value) VALUES ($1, $2)",
            [key, value],
        )?;
        Ok(())
    }

    /// Runs `f` between BEGIN and COMMIT, and rolls back if it fails.
    fn transaction<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.glue.execute("BEGIN")?;
        match f(self) {
            Ok(v) => {
                self.glue.execute("COMMIT")?;
                Ok(v)
            }
            Err(e) => {
                let _ = self.glue.execute("ROLLBACK");
                Err(e)
            }
        }
    }

    /// Removes an app-wide setting. Returns true if a row was removed.
    pub fn remove_app_setting(&mut self, key: &str) -> Result<bool> {
        let payloads = self
            .glue
            .execute_with_params("DELETE FROM app_settings WHERE key = $1", [key])?;
        Ok(matches!(payloads.first(), Some(Payload::Delete(n)) if *n > 0))
    }

    /// The app lock settings. Missing keys give the defaults (off, 15 minutes, no passphrase).
    pub fn lock_settings(&mut self) -> Result<LockSettings> {
        let enabled = match self.app_setting(LOCK_ENABLED)?.as_deref() {
            None | Some("false") => false,
            Some("true") => true,
            Some(other) => {
                return Err(StoreError::Corrupt(format!("{LOCK_ENABLED} is {other:?}")));
            }
        };
        let idle_minutes = match self.app_setting(LOCK_IDLE_MINUTES)? {
            None => LockSettings::DEFAULT_IDLE_MINUTES,
            Some(v) => v
                .parse()
                .map_err(|_| StoreError::Corrupt(format!("{LOCK_IDLE_MINUTES} is {v:?}")))?,
        };
        let passphrase_hash = self.app_setting(LOCK_PASSPHRASE_HASH)?;
        Ok(LockSettings {
            enabled,
            idle_minutes,
            passphrase_hash,
        })
    }

    /// Stores the app lock settings in one transaction, so a failure leaves the old ones. A
    /// `None` passphrase hash removes the stored one.
    pub fn set_lock_settings(&mut self, lock: &LockSettings) -> Result<()> {
        self.transaction(|b| b.write_lock_settings(lock))
    }

    fn write_lock_settings(&mut self, lock: &LockSettings) -> Result<()> {
        self.put_app_setting(LOCK_ENABLED, if lock.enabled { "true" } else { "false" })?;
        self.put_app_setting(LOCK_IDLE_MINUTES, &lock.idle_minutes.to_string())?;
        match &lock.passphrase_hash {
            Some(hash) => self.put_app_setting(LOCK_PASSPHRASE_HASH, hash)?,
            None => {
                self.remove_app_setting(LOCK_PASSPHRASE_HASH)?;
            }
        }
        Ok(())
    }

    /// The storage key's settings, or `None` if none were ever set up (no passphrase account was
    /// created, or only legacy rows exist).
    pub fn storage_settings(&mut self) -> Result<Option<StorageSettings>> {
        let Some(mode) = self.app_setting(STORAGE_MODE)? else {
            return Ok(None);
        };
        let mut need = |key: &str| {
            self.app_setting(key)?
                .ok_or_else(|| StoreError::Corrupt(format!("{key} is missing")))
        };
        let salt = from_hex(&need(STORAGE_SALT)?)?;
        let params = need(STORAGE_PARAMS)?;
        let check = from_hex(&need(STORAGE_CHECK)?)?;
        Ok(Some(StorageSettings {
            mode: StorageMode::parse(&mode)?,
            salt,
            params,
            check,
        }))
    }

    /// Stores the storage key's settings and, with them, the account keys wrapped under the new
    /// key, in one transaction: a failure leaves the old settings and the old wraps. `wraps` are
    /// `(user id, wrapped key)`. A row that gets a wrapped key loses its legacy salt and
    /// parameters, so this also migrates a legacy row. Pass `None` settings to keep the stored
    /// ones (a legacy row migrating under an existing storage key).
    pub fn store_wraps(
        &mut self,
        settings: Option<&StorageSettings>,
        wraps: &[(String, Vec<u8>)],
    ) -> Result<()> {
        self.transaction(|b| {
            if let Some(s) = settings {
                b.put_app_setting(STORAGE_MODE, s.mode.as_str())?;
                b.put_app_setting(STORAGE_SALT, &to_hex(&s.salt))?;
                b.put_app_setting(STORAGE_PARAMS, &s.params)?;
                b.put_app_setting(STORAGE_CHECK, &to_hex(&s.check))?;
            }
            for (user, wrapped) in wraps {
                let payloads = b.glue.execute_with_params(
                    "UPDATE accounts SET wrapped_key = $1, argon2_salt = NULL, \
                     argon2_params = NULL WHERE user_id = $2",
                    vec![
                        Some(wrapped.clone()).into_param_literal(),
                        user.clone().into_param_literal(),
                    ],
                )?;
                if !matches!(payloads.first(), Some(Payload::Update(1))) {
                    return Err(StoreError::Corrupt(format!("no account row for {user}")));
                }
            }
            Ok(())
        })
    }

    pub fn list(&mut self) -> Result<Vec<AccountRecord>> {
        let sql = format!("SELECT {SELECT_COLS} FROM accounts ORDER BY created_at");
        let payloads = self.glue.execute(&sql)?;
        rows_to_records(payloads)
    }

    pub fn get(&mut self, user_id: &str) -> Result<Option<AccountRecord>> {
        let sql = format!("SELECT {SELECT_COLS} FROM accounts WHERE user_id = $1");
        let payloads = self.glue.execute_with_params(&sql, [user_id])?;
        Ok(rows_to_records(payloads)?.into_iter().next())
    }

    pub fn insert(&mut self, rec: &AccountRecord) -> Result<()> {
        self.glue.execute_with_params(
            "INSERT INTO accounts (user_id, homeserver, db_dir, protection, backend, \
             argon2_salt, argon2_params, wrapped_key, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            vec![
                rec.user_id.clone().into_param_literal(),
                rec.homeserver.clone().into_param_literal(),
                rec.db_dir.clone().into_param_literal(),
                rec.protection.as_str().into_param_literal(),
                rec.backend.clone().into_param_literal(),
                rec.argon2_salt.clone().into_param_literal(),
                rec.argon2_params.clone().into_param_literal(),
                rec.wrapped_key.clone().into_param_literal(),
                rec.created_at.into_param_literal(),
            ],
        )?;
        Ok(())
    }

    /// The client id gacast registered with the authorization server `issuer`.
    pub fn oauth_client(&mut self, issuer: &str) -> Result<Option<String>> {
        let payloads = self.glue.execute_with_params(
            "SELECT client_id FROM oauth_clients WHERE issuer = $1",
            [issuer],
        )?;
        let Some(Payload::Select { rows, .. }) = payloads.into_iter().next() else {
            return Err(StoreError::Corrupt("expected a select result".to_owned()));
        };
        match rows.first().and_then(|r| r.first()) {
            Some(v) => text(v).map(Some),
            None => Ok(None),
        }
    }

    /// Remembers (or replaces) the client id for `issuer`.
    pub fn set_oauth_client(&mut self, issuer: &str, client_id: &str) -> Result<()> {
        self.remove_oauth_client(issuer)?;
        self.glue.execute_with_params(
            "INSERT INTO oauth_clients (issuer, client_id) VALUES ($1, $2)",
            [issuer, client_id],
        )?;
        Ok(())
    }

    /// Forgets the client id for `issuer`, for example after the server
    /// stopped knowing it.
    pub fn remove_oauth_client(&mut self, issuer: &str) -> Result<()> {
        self.glue
            .execute_with_params("DELETE FROM oauth_clients WHERE issuer = $1", [issuer])?;
        Ok(())
    }

    /// Returns true if a row was removed.
    pub fn remove(&mut self, user_id: &str) -> Result<bool> {
        let payloads = self
            .glue
            .execute_with_params("DELETE FROM accounts WHERE user_id = $1", [user_id])?;
        Ok(matches!(payloads.first(), Some(Payload::Delete(n)) if *n > 0))
    }
}

fn text(v: &Value) -> Result<String> {
    match v {
        Value::Str(s) => Ok(s.clone()),
        other => Err(StoreError::Corrupt(format!("expected text, got {other:?}"))),
    }
}

fn opt_text(v: &Value) -> Result<Option<String>> {
    match v {
        Value::Null => Ok(None),
        other => text(other).map(Some),
    }
}

fn rows_to_records(payloads: Vec<Payload>) -> Result<Vec<AccountRecord>> {
    let Some(Payload::Select { rows, .. }) = payloads.into_iter().next() else {
        return Err(StoreError::Corrupt("expected a select result".to_owned()));
    };
    rows.iter()
        .map(|r| {
            let [
                user_id,
                homeserver,
                db_dir,
                protection,
                backend,
                salt,
                params,
                wrapped,
                created,
            ] = r.as_slice()
            else {
                return Err(StoreError::Corrupt("unexpected column count".to_owned()));
            };
            Ok(AccountRecord {
                user_id: text(user_id)?,
                homeserver: text(homeserver)?,
                db_dir: text(db_dir)?,
                protection: Protection::parse(&text(protection)?)?,
                backend: opt_text(backend)?,
                argon2_salt: match salt {
                    Value::Null => None,
                    Value::Bytea(b) => Some(b.clone()),
                    other => {
                        return Err(StoreError::Corrupt(format!(
                            "expected bytes, got {other:?}"
                        )));
                    }
                },
                argon2_params: opt_text(params)?,
                wrapped_key: match wrapped {
                    Value::Null => None,
                    Value::Bytea(b) => Some(b.clone()),
                    other => {
                        return Err(StoreError::Corrupt(format!(
                            "expected bytes, got {other:?}"
                        )));
                    }
                },
                created_at: match created {
                    Value::I64(n) => *n,
                    other => {
                        return Err(StoreError::Corrupt(format!(
                            "expected integer, got {other:?}"
                        )));
                    }
                },
            })
        })
        .collect()
}

const ACCOUNT_MIGRATIONS: &[Migration] = &[
    Migration(
        "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT); \
         CREATE TABLE session (id INTEGER PRIMARY KEY, blob BYTEA);",
    ),
    // Extensions: the enabled flag and one row per grant. `key` joins the three columns, so a
    // grant is unique. `room` is empty for a capability that has no room scope.
    Migration(
        "CREATE TABLE ext_state (id TEXT PRIMARY KEY, enabled INTEGER); \
         CREATE TABLE ext_grants (\
             key TEXT PRIMARY KEY, ext TEXT, capability TEXT, room TEXT);",
    ),
    // The install an account's extension state belongs to, so state left behind by a removed
    // extension never applies to a later install of the same id.
    Migration("CREATE TABLE ext_install (id TEXT PRIMARY KEY, token TEXT);"),
    // How loud the user hears someone in calls, one row per Matrix user and sound, only
    // where it is not the default. `key` joins `mxid` and `audio`, so a row is unique. The
    // column is not called `user`: GlueSQL reads that as a function.
    Migration(
        "CREATE TABLE call_volumes (\
             key TEXT PRIMARY KEY, mxid TEXT, audio TEXT, percent INTEGER, muted INTEGER);",
    ),
    // The echo profiles the echo setup made, one row per microphone and speakers. `key`
    // joins the two names, so a row is unique. `data` is the profile as the app encodes it.
    Migration(
        "CREATE TABLE echo_profiles (\
             key TEXT PRIMARY KEY, input TEXT, output TEXT, data TEXT);",
    ),
];

/// An echo profile as stored: the microphone and the speakers by name, and the profile as
/// the app encodes it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct StoredEchoProfile {
    pub input: String,
    pub output: String,
    pub data: String,
}

/// Length-prefixed composite primary key encoding so delimiter characters inside fields
/// cannot cause two distinct tuples to collide.
fn composite_key(parts: &[&str]) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            out.push('|');
        }
        let _ = write!(out, "{}:{part}", part.len());
    }
    out
}

fn echo_key(input: &str, output: &str) -> String {
    composite_key(&[input, output])
}

/// How loud the user hears one sound of one Matrix user in calls. `audio` names the sound
/// ("person", "microphone" or "screen"); the store keeps it as it gets it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct StoredVolume {
    pub user: String,
    pub audio: String,
    pub percent: u16,
    pub muted: bool,
}

fn volume_key(user: &str, audio: &str) -> String {
    composite_key(&[user, audio])
}

/// One capability the user granted to an extension on this account. `room` is `None` for a
/// capability that has no room scope.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ExtensionGrant {
    pub extension: String,
    pub capability: String,
    pub room: Option<String>,
}

impl ExtensionGrant {
    fn key(&self) -> String {
        composite_key(&[
            &self.extension,
            &self.capability,
            self.room.as_deref().unwrap_or(""),
        ])
    }
}

const SESSION_ID: i64 = 1;

/// `account.redb` in an account's dir, sealed with the account key.
#[derive(Debug)]
pub struct AccountDb {
    db: SealedDb,
}

impl AccountDb {
    /// Opens `<account_dir>/account.redb`, creating the directory and file if needed.
    pub fn open(account_dir: &Path, key: &Key) -> Result<Self> {
        crate::sealed::create_private_dir(account_dir)?;
        let db = SealedDb::open(&account_dir.join(ACCOUNT_FILE), key, ACCOUNT_MIGRATIONS)?;
        Ok(Self { db })
    }

    pub fn db(&mut self) -> &mut SealedDb {
        &mut self.db
    }

    pub fn get_setting(&mut self, key: &str) -> Result<Option<String>> {
        let p = self
            .db
            .execute_with_params("SELECT value FROM settings WHERE key = $1", [key])?;
        match first_cell(p) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => text(&v).map(Some),
        }
    }

    pub fn set_setting(&mut self, key: &str, value: &str) -> Result<()> {
        self.db.execute("BEGIN")?;
        let res = (|| {
            self.db
                .execute_with_params("DELETE FROM settings WHERE key = $1", [key])?;
            self.db.execute_with_params(
                "INSERT INTO settings (key, value) VALUES ($1, $2)",
                [key, value],
            )
        })();
        self.finish(res.map(|_| ()))
    }

    pub fn remove_setting(&mut self, key: &str) -> Result<()> {
        self.db
            .execute_with_params("DELETE FROM settings WHERE key = $1", [key])?;
        Ok(())
    }

    pub fn session_blob(&mut self) -> Result<Option<Vec<u8>>> {
        let p = self
            .db
            .execute_with_params("SELECT blob FROM session WHERE id = $1", [SESSION_ID])?;
        match first_cell(p) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bytea(b)) => Ok(Some(b)),
            Some(other) => Err(StoreError::Corrupt(format!(
                "expected bytes, got {other:?}"
            ))),
        }
    }

    pub fn set_session_blob(&mut self, blob: &[u8]) -> Result<()> {
        self.db.execute("BEGIN")?;
        let res = (|| {
            self.db
                .execute_with_params("DELETE FROM session WHERE id = $1", [SESSION_ID])?;
            self.db.execute_with_params(
                "INSERT INTO session (id, blob) VALUES ($1, $2)",
                vec![SESSION_ID.into_param_literal(), blob.into_param_literal()],
            )
        })();
        self.finish(res.map(|_| ()))
    }

    /// Whether the user enabled the extension. An extension never seen is disabled.
    pub fn extension_enabled(&mut self, id: &str) -> Result<bool> {
        let p = self
            .db
            .execute_with_params("SELECT enabled FROM ext_state WHERE id = $1", [id])?;
        Ok(matches!(first_cell(p), Some(Value::I64(n)) if n != 0))
    }

    pub fn set_extension_enabled(&mut self, id: &str, enabled: bool) -> Result<()> {
        self.db.execute("BEGIN")?;
        let res = (|| {
            self.db
                .execute_with_params("DELETE FROM ext_state WHERE id = $1", [id])?;
            self.db.execute_with_params(
                "INSERT INTO ext_state (id, enabled) VALUES ($1, $2)",
                vec![
                    id.into_param_literal(),
                    i64::from(enabled).into_param_literal(),
                ],
            )
        })();
        self.finish(res.map(|_| ()))
    }

    /// Every grant of every extension, in a stable order.
    pub fn extension_grants(&mut self) -> Result<Vec<ExtensionGrant>> {
        let p = self
            .db
            .execute("SELECT ext, capability, room FROM ext_grants")?;
        let Some(Payload::Select { rows, .. }) = p.into_iter().next() else {
            return Err(StoreError::Corrupt("expected a select result".to_owned()));
        };
        let mut out = rows
            .iter()
            .map(|r| {
                let [ext, capability, room] = r.as_slice() else {
                    return Err(StoreError::Corrupt("bad grant row".to_owned()));
                };
                let room = opt_text(room)?.filter(|r| !r.is_empty());
                Ok(ExtensionGrant {
                    extension: text(ext)?,
                    capability: text(capability)?,
                    room,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        out.sort();
        Ok(out)
    }

    /// Every stored call volume, in a stable order.
    pub fn call_volumes(&mut self) -> Result<Vec<StoredVolume>> {
        let p = self
            .db
            .execute("SELECT mxid, audio, percent, muted FROM call_volumes")?;
        let Some(Payload::Select { rows, .. }) = p.into_iter().next() else {
            return Err(StoreError::Corrupt("expected a select result".to_owned()));
        };
        let int = |v: &Value| match v {
            Value::I64(n) => Ok(*n),
            other => Err(StoreError::Corrupt(format!(
                "expected integer, got {other:?}"
            ))),
        };
        let mut out = rows
            .iter()
            .map(|r| {
                let [user, audio, percent, muted] = r.as_slice() else {
                    return Err(StoreError::Corrupt("bad call volume row".to_owned()));
                };
                Ok(StoredVolume {
                    user: text(user)?,
                    audio: text(audio)?,
                    percent: u16::try_from(int(percent)?.clamp(0, i64::from(u16::MAX)))
                        .unwrap_or(u16::MAX),
                    muted: int(muted)? != 0,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        out.sort();
        Ok(out)
    }

    /// Keeps `volume`, in place of the one stored for its user and sound.
    pub fn set_call_volume(&mut self, volume: &StoredVolume) -> Result<()> {
        let key = volume_key(&volume.user, &volume.audio);
        self.db.execute("BEGIN")?;
        let res = (|| {
            self.db
                .execute_with_params("DELETE FROM call_volumes WHERE key = $1", [key.as_str()])?;
            self.db.execute_with_params(
                "INSERT INTO call_volumes (key, mxid, audio, percent, muted) \
                 VALUES ($1, $2, $3, $4, $5)",
                vec![
                    key.as_str().into_param_literal(),
                    volume.user.as_str().into_param_literal(),
                    volume.audio.as_str().into_param_literal(),
                    i64::from(volume.percent).into_param_literal(),
                    i64::from(volume.muted).into_param_literal(),
                ],
            )
        })();
        self.finish(res.map(|_| ()))
    }

    /// Forgets the volume of `audio` of `user`: it is the default again.
    pub fn remove_call_volume(&mut self, user: &str, audio: &str) -> Result<()> {
        let key = volume_key(user, audio);
        self.db
            .execute_with_params("DELETE FROM call_volumes WHERE key = $1", [key.as_str()])?;
        Ok(())
    }

    /// Every stored echo profile, in a stable order.
    pub fn echo_profiles(&mut self) -> Result<Vec<StoredEchoProfile>> {
        let p = self
            .db
            .execute("SELECT input, output, data FROM echo_profiles")?;
        let Some(Payload::Select { rows, .. }) = p.into_iter().next() else {
            return Err(StoreError::Corrupt("expected a select result".to_owned()));
        };
        let mut out = rows
            .iter()
            .map(|r| {
                let [input, output, data] = r.as_slice() else {
                    return Err(StoreError::Corrupt("bad echo profile row".to_owned()));
                };
                Ok(StoredEchoProfile {
                    input: text(input)?,
                    output: text(output)?,
                    data: text(data)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        out.sort();
        Ok(out)
    }

    /// Keeps `profile`, in place of the one stored for its devices.
    pub fn set_echo_profile(&mut self, profile: &StoredEchoProfile) -> Result<()> {
        let key = echo_key(&profile.input, &profile.output);
        self.db.execute("BEGIN")?;
        let res = (|| {
            self.db
                .execute_with_params("DELETE FROM echo_profiles WHERE key = $1", [key.as_str()])?;
            self.db.execute_with_params(
                "INSERT INTO echo_profiles (key, input, output, data) VALUES ($1, $2, $3, $4)",
                [
                    key.as_str(),
                    profile.input.as_str(),
                    profile.output.as_str(),
                    profile.data.as_str(),
                ],
            )
        })();
        self.finish(res.map(|_| ()))
    }

    /// Forgets the echo profile of `input` and `output`.
    pub fn remove_echo_profile(&mut self, input: &str, output: &str) -> Result<()> {
        let key = echo_key(input, output);
        self.db
            .execute_with_params("DELETE FROM echo_profiles WHERE key = $1", [key.as_str()])?;
        Ok(())
    }

    /// Adds a grant. Granting twice is fine.
    pub fn add_extension_grant(&mut self, grant: &ExtensionGrant) -> Result<()> {
        let key = grant.key();
        self.db.execute("BEGIN")?;
        let res = (|| {
            self.db
                .execute_with_params("DELETE FROM ext_grants WHERE key = $1", [key.as_str()])?;
            self.db.execute_with_params(
                "INSERT INTO ext_grants (key, ext, capability, room) VALUES ($1, $2, $3, $4)",
                vec![
                    key.as_str().into_param_literal(),
                    grant.extension.as_str().into_param_literal(),
                    grant.capability.as_str().into_param_literal(),
                    grant.room.as_deref().unwrap_or("").into_param_literal(),
                ],
            )
        })();
        self.finish(res.map(|_| ()))
    }

    /// Removes one grant, or with `room` `None` every grant of the capability.
    pub fn remove_extension_grant(
        &mut self,
        extension: &str,
        capability: &str,
        room: Option<&str>,
    ) -> Result<()> {
        match room {
            Some(room) => {
                let key = ExtensionGrant {
                    extension: extension.to_owned(),
                    capability: capability.to_owned(),
                    room: Some(room.to_owned()),
                }
                .key();
                self.db
                    .execute_with_params("DELETE FROM ext_grants WHERE key = $1", [key])?;
            }
            None => {
                self.db.execute_with_params(
                    "DELETE FROM ext_grants WHERE ext = $1 AND capability = $2",
                    [extension, capability],
                )?;
            }
        }
        Ok(())
    }

    /// Drops the enabled flag and every grant of the extension.
    pub fn forget_extension(&mut self, id: &str) -> Result<()> {
        self.db.execute("BEGIN")?;
        let res = (|| {
            self.db
                .execute_with_params("DELETE FROM ext_state WHERE id = $1", [id])?;
            self.db
                .execute_with_params("DELETE FROM ext_install WHERE id = $1", [id])?;
            self.db
                .execute_with_params("DELETE FROM ext_grants WHERE ext = $1", [id])
        })();
        self.finish(res.map(|_| ()))
    }

    /// Ties the extension's state to the install `token`. State recorded for another install
    /// (or for none) is dropped. Returns whether it was.
    pub fn sync_extension_install(&mut self, id: &str, token: &str) -> Result<bool> {
        let p = self
            .db
            .execute_with_params("SELECT token FROM ext_install WHERE id = $1", [id])?;
        let stored = match first_cell(p) {
            None | Some(Value::Null) => None,
            Some(v) => Some(text(&v)?),
        };
        if stored.as_deref() == Some(token) {
            return Ok(false);
        }
        self.forget_extension(id)?;
        self.db.execute_with_params(
            "INSERT INTO ext_install (id, token) VALUES ($1, $2)",
            [id, token],
        )?;
        Ok(true)
    }

    pub fn clear_session(&mut self) -> Result<()> {
        self.db
            .execute_with_params("DELETE FROM session WHERE id = $1", [SESSION_ID])?;
        Ok(())
    }

    fn finish(&mut self, res: Result<()>) -> Result<()> {
        match res {
            Ok(()) => {
                self.db.execute("COMMIT")?;
                Ok(())
            }
            Err(e) => {
                let _ = self.db.execute("ROLLBACK");
                Err(e)
            }
        }
    }
}

fn first_cell(payloads: Vec<Payload>) -> Option<Value> {
    match payloads.into_iter().next() {
        Some(Payload::Select { rows, .. }) => rows.into_iter().next()?.into_iter().next(),
        _ => None,
    }
}

/// Removes the account's directory and its bootstrap row.
///
/// Opens the bootstrap database itself. redb locks a file per open, so a caller that already
/// holds a [`Bootstrap`] for `data_dir` must call [`Bootstrap::delete_account_data`] instead.
pub fn delete_account_data(data_dir: &Path, user_id: &str) -> Result<()> {
    Bootstrap::open(data_dir)?.delete_account_data(data_dir, user_id)
}

impl Bootstrap {
    /// Removes the account's directory and its bootstrap row, using this open bootstrap.
    ///
    /// The directory comes from the row's `db_dir`, which must be a relative path with no `..`.
    /// Files in it are removed first, so a failure leaves the row for a retry.
    pub fn delete_account_data(&mut self, data_dir: &Path, user_id: &str) -> Result<()> {
        delete_with(self, data_dir, user_id)
    }
}

fn delete_with(boot: &mut Bootstrap, data_dir: &Path, user_id: &str) -> Result<()> {
    if let Some(rec) = boot.get(user_id)? {
        let rel = Path::new(&rec.db_dir);
        let safe = rel.components().count() > 0
            && rel.components().all(|c| matches!(c, Component::Normal(_)));
        if !safe {
            return Err(StoreError::InvalidPath(rec.db_dir));
        }
        let dir: PathBuf = data_dir.join(rel);
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    boot.remove(user_id)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn the_bootstrap_dir_and_file_are_private_from_the_start() {
        use std::os::unix::fs::PermissionsExt;
        let parent = tempfile::tempdir().unwrap();
        // A data dir that already exists with loose permissions, as an older version left it.
        let dir = parent.path().join("gacast");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = Bootstrap::open(&dir).unwrap();
        let dir_mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(
            dir_mode & 0o777,
            0o700,
            "data dir must be 0700 before files appear"
        );
        let file_mode = std::fs::metadata(dir.join(BOOTSTRAP_FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(file_mode & 0o777, 0o600, "bootstrap.redb must be 0600");
    }

    #[test]
    fn failed_lock_write_keeps_the_old_settings() {
        let dir = tempfile::tempdir().unwrap();
        let mut b = Bootstrap::open(dir.path()).unwrap();
        let old = LockSettings {
            enabled: true,
            idle_minutes: 5,
            passphrase_hash: Some("old-hash".to_owned()),
        };
        b.set_lock_settings(&old).unwrap();
        let new = LockSettings {
            enabled: false,
            idle_minutes: 30,
            passphrase_hash: Some("new-hash".to_owned()),
        };
        let res: Result<()> = b.transaction(|b| {
            b.write_lock_settings(&new)?;
            Err(StoreError::Corrupt("injected".to_owned()))
        });
        assert!(res.is_err());
        assert_eq!(b.lock_settings().unwrap(), old);
    }
}
