//! One sealed database file per extension and account: `<account dir>/ext/<id>.db`.
//!
//! The file holds only that extension's key-value pairs, so no bug in the host can show one
//! extension another's data. It is sealed with the account key like `account.redb`.

use {
    crate::{
        db::{Migration, SealedDb},
        error::{Result, StoreError},
        key::Key,
    },
    gluesql_core::{data::Value, executor::Payload},
    std::path::{Path, PathBuf},
};

/// The directory of extension databases inside an account directory.
pub const EXTENSION_DIR: &str = "ext";

const MIGRATIONS: &[Migration] = &[Migration(
    "CREATE TABLE kv (key TEXT PRIMARY KEY, value TEXT);",
)];

/// Windows reserved DOS device names that must not appear as the leading stem of a filename.
fn is_windows_reserved(id: &str) -> bool {
    let stem = id.split('.').next().unwrap_or("");
    matches!(
        stem,
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

/// `<account_dir>/ext/<id>.db`. The id must be lowercase ASCII letters, digits, `.` or `-`, and
/// must not start with `.` or name a Windows reserved device, so it cannot leave the directory.
pub fn extension_db_path(account_dir: &Path, id: &str) -> Result<PathBuf> {
    let ok = !id.is_empty()
        && !id.starts_with('.')
        && !id.ends_with('.')
        && !id.contains("..")
        && !is_windows_reserved(id)
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-');
    if !ok {
        return Err(StoreError::InvalidPath(id.to_owned()));
    }
    Ok(account_dir.join(EXTENSION_DIR).join(format!("{id}.db")))
}

/// Deletes the extension's database file. A missing file is fine.
pub fn remove_extension_db(account_dir: &Path, id: &str) -> Result<()> {
    match std::fs::remove_file(extension_db_path(account_dir, id)?) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Key-value storage of one extension. Blocking: run it off the UI thread.
#[derive(Debug)]
pub struct ExtensionDb {
    db: SealedDb,
}

impl ExtensionDb {
    /// Opens or creates the database of extension `id` under `account_dir`, deriving a
    /// domain-separated subkey from the account master `key`.
    pub fn open(account_dir: &Path, id: &str, key: &Key) -> Result<Self> {
        let ext_key = key.extension(id);
        Self::open_with_derived_key(account_dir, id, &ext_key)
    }

    /// Opens or creates the database of extension `id` under `account_dir` using an already
    /// derived extension key ([`Key::extension`]), so an extension VM thread never receives the
    /// account master key.
    pub fn open_with_derived_key(account_dir: &Path, id: &str, ext_key: &Key) -> Result<Self> {
        let path = extension_db_path(account_dir, id)?;
        if let Some(dir) = path.parent() {
            crate::sealed::create_private_dir(dir)?;
        }
        Ok(Self {
            db: SealedDb::open(&path, ext_key, MIGRATIONS)?,
        })
    }

    pub fn get(&mut self, key: &str) -> Result<Option<String>> {
        let p = self
            .db
            .execute_with_params("SELECT value FROM kv WHERE key = $1", [key])?;
        match select_rows(p)?.into_iter().next() {
            None => Ok(None),
            Some(row) => Ok(Some(text(row.into_iter().next())?)),
        }
    }

    pub fn set(&mut self, key: &str, value: &str) -> Result<()> {
        self.db.execute("BEGIN")?;
        let res = self
            .db
            .execute_with_params("DELETE FROM kv WHERE key = $1", [key])
            .and_then(|_| {
                self.db.execute_with_params(
                    "INSERT INTO kv (key, value) VALUES ($1, $2)",
                    [key, value],
                )
            });
        match res {
            Ok(_) => self.db.execute("COMMIT").map(|_| ()),
            Err(e) => {
                let _ = self.db.execute("ROLLBACK");
                Err(e)
            }
        }
    }

    pub fn remove(&mut self, key: &str) -> Result<()> {
        self.db
            .execute_with_params("DELETE FROM kv WHERE key = $1", [key])?;
        Ok(())
    }

    /// Every pair, ordered by key.
    pub fn entries(&mut self) -> Result<Vec<(String, String)>> {
        let p = self.db.execute("SELECT key, value FROM kv ORDER BY key")?;
        select_rows(p)?
            .into_iter()
            .map(|row| {
                let mut cells = row.into_iter();
                Ok((text(cells.next())?, text(cells.next())?))
            })
            .collect()
    }
}

fn select_rows(payloads: Vec<Payload>) -> Result<Vec<Vec<Value>>> {
    match payloads.into_iter().next() {
        Some(Payload::Select { rows, .. }) => Ok(rows),
        _ => Err(StoreError::Corrupt("expected a select result".to_owned())),
    }
}

fn text(v: Option<Value>) -> Result<String> {
    match v {
        Some(Value::Str(s)) => Ok(s),
        other => Err(StoreError::Corrupt(format!("expected text, got {other:?}"))),
    }
}
