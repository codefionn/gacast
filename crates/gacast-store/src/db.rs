//! `SealedDb`: SQL on a sealed redb file, with versioned migrations.

use {
    crate::{
        error::{Result, StoreError},
        key::Key,
        sealed::SealedStorage,
    },
    gluesql_core::{data::Value, executor::Payload, prelude::Glue, translate::IntoParamLiteral},
    std::path::Path,
};

const VERSION_KEY: &str = "schema_version";

/// One migration: an SQL script. Its version is its position in the list, starting at 1.
#[derive(Debug, Clone, Copy)]
pub struct Migration(pub &'static str);

#[derive(Debug)]
pub struct SealedDb {
    glue: Glue<SealedStorage>,
}

impl SealedDb {
    /// Opens (or creates) the file, checks the key, then applies pending migrations.
    pub fn open(path: &Path, key: &Key, migrations: &[Migration]) -> Result<Self> {
        let storage = SealedStorage::open(path, key)?;
        let mut db = Self {
            glue: Glue::new(storage),
        };
        db.migrate(migrations)?;
        Ok(db)
    }

    pub fn execute(&mut self, sql: &str) -> Result<Vec<Payload>> {
        Ok(self.glue.execute(sql)?)
    }

    /// Runs `sql` with `$1`, `$2`, ... bound to `params`. Use this for all user data.
    pub fn execute_with_params<I, P>(&mut self, sql: &str, params: I) -> Result<Vec<Payload>>
    where
        I: IntoIterator<Item = P>,
        P: IntoParamLiteral,
    {
        Ok(self.glue.execute_with_params(sql, params)?)
    }

    /// The stored schema version (0 for a fresh database).
    pub fn schema_version(&mut self) -> Result<i64> {
        let payloads =
            self.execute_with_params("SELECT value FROM meta WHERE key = $1", [VERSION_KEY])?;
        match payloads.into_iter().next() {
            Some(Payload::Select { rows, .. }) => match rows.first().and_then(|r| r.first()) {
                Some(Value::I64(v)) => Ok(*v),
                None => Ok(0),
                Some(other) => Err(StoreError::Corrupt(format!(
                    "unexpected schema version value {other:?}"
                ))),
            },
            _ => Err(StoreError::Corrupt(
                "version query returned no rows".to_owned(),
            )),
        }
    }

    fn migrate(&mut self, migrations: &[Migration]) -> Result<()> {
        self.execute("CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value INTEGER)")?;
        let known = migrations.len() as i64;
        let stored = self.schema_version()?;
        if stored > known {
            return Err(StoreError::NewerVersion { stored, known });
        }
        for (i, m) in migrations.iter().enumerate().skip(stored.max(0) as usize) {
            let version = i as i64 + 1;
            self.execute("BEGIN")?;
            let res = self.apply(m, version);
            match res {
                Ok(()) => {
                    self.execute("COMMIT")?;
                }
                Err(e) => {
                    let _ = self.execute("ROLLBACK");
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    fn apply(&mut self, m: &Migration, version: i64) -> Result<()> {
        self.execute(m.0)?;
        // Upsert the version in the same transaction as the script.
        self.execute_with_params("DELETE FROM meta WHERE key = $1", [VERSION_KEY])?;
        self.execute_with_params(
            "INSERT INTO meta (key, value) VALUES ($1, $2)",
            vec![
                VERSION_KEY.into_param_literal(),
                version.into_param_literal(),
            ],
        )?;
        Ok(())
    }
}
