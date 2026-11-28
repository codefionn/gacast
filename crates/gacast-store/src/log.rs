//! The log of the app: what it wrote with `tracing`, kept for a few days so that a user can
//! hand the lines around a problem to whoever fixes it.
//!
//! There are two of them. `log.redb` in the data dir is plain GlueSQL on redb, like the
//! bootstrap file: it is written before any account key is read, since a failed sign-in is
//! one of the things it has to show. So it holds no messages, keys or tokens. `log.redb` in
//! an account's dir is sealed with the account key, like everything else there, and takes the
//! lines that say more. The app decides what goes where.
//!
//! GlueSQL calls are blocking. The app writes from its own thread.

use {
    crate::{
        db::{Migration, SealedDb},
        error::{Result, StoreError},
        key::Key,
    },
    gluesql_core::{
        data::Value,
        executor::Payload,
        prelude::Glue,
        translate::{IntoParamLiteral, ParamLiteral},
    },
    gluesql_redb_storage::RedbStorage,
    std::path::Path,
};

const CREATE: &str = "CREATE TABLE IF NOT EXISTS lines (id INTEGER PRIMARY KEY, at_ms INTEGER, \
                      level TEXT, target TEXT, line TEXT)";

/// Where the lines are: the plain file, or a sealed one.
enum Store {
    Plain(Box<Glue<RedbStorage>>),
    Sealed(Box<SealedDb>),
}

impl Store {
    fn run(&mut self, sql: &str, params: Vec<ParamLiteral>) -> Result<Vec<Payload>> {
        match self {
            Store::Plain(glue) => Ok(glue.execute_with_params(sql, params)?),
            Store::Sealed(db) => db.execute_with_params(sql, params),
        }
    }
}

pub const LOG_FILE: &str = "log.redb";

/// One line of the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    /// When it was written, in milliseconds since the epoch.
    pub at_ms: i64,
    /// `ERROR`, `WARN`, `INFO`, `DEBUG` or `TRACE`.
    pub level: String,
    /// The module that wrote it.
    pub target: String,
    pub text: String,
}

pub struct LogDb {
    store: Store,
    /// The id of the next line. Ids grow with the order of writing.
    next: i64,
}

fn int(v: &Value) -> Result<i64> {
    match v {
        Value::I64(n) => Ok(*n),
        other => Err(StoreError::Corrupt(format!(
            "expected an integer, got {other:?}"
        ))),
    }
}

fn text(v: &Value) -> Result<String> {
    match v {
        Value::Str(s) => Ok(s.clone()),
        other => Err(StoreError::Corrupt(format!("expected text, got {other:?}"))),
    }
}

fn rows(payloads: Vec<Payload>) -> Result<Vec<Vec<Value>>> {
    match payloads.into_iter().next() {
        Some(Payload::Select { rows, .. }) => Ok(rows),
        _ => Err(StoreError::Corrupt("expected a select result".to_owned())),
    }
}

impl LogDb {
    /// Opens `<data_dir>/log.redb`, creating the directory and file if needed.
    pub fn open(data_dir: &Path) -> Result<Self> {
        crate::sealed::create_private_dir(data_dir)?;
        let path = data_dir.join(LOG_FILE);
        let storage = RedbStorage::new(&path)?;
        crate::sealed::restrict_file(&path)?;
        let mut glue = Glue::new(storage);
        glue.execute(CREATE)?;
        Self::over(Store::Plain(Box::new(glue)))
    }

    /// Opens `<account_dir>/log.redb`, sealed with a domain-separated subkey of the account key.
    pub fn open_sealed(account_dir: &Path, key: &Key) -> Result<Self> {
        crate::sealed::create_private_dir(account_dir)?;
        let log_key = key.log();
        let db = SealedDb::open(&account_dir.join(LOG_FILE), &log_key, &[Migration(CREATE)])?;
        Self::over(Store::Sealed(Box::new(db)))
    }

    fn over(mut store: Store) -> Result<Self> {
        let last = rows(store.run("SELECT id FROM lines ORDER BY id DESC LIMIT 1", Vec::new())?)?;
        let next = match last.first().and_then(|r| r.first()) {
            Some(v) => int(v)?.saturating_add(1),
            None => 1,
        };
        Ok(Self { store, next })
    }

    /// Adds `lines` in their order. They commit together.
    pub fn append(&mut self, lines: &[LogLine]) -> Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        let mut sql = String::from("INSERT INTO lines (id, at_ms, level, target, line) VALUES ");
        let mut params = Vec::with_capacity(lines.len() * 5);
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                sql.push_str(", ");
            }
            let p = i * 5;
            sql.push_str(&format!(
                "(${}, ${}, ${}, ${}, ${})",
                p + 1,
                p + 2,
                p + 3,
                p + 4,
                p + 5
            ));
            params.push((self.next + i as i64).into_param_literal());
            params.push(line.at_ms.into_param_literal());
            params.push(line.level.clone().into_param_literal());
            params.push(line.target.clone().into_param_literal());
            params.push(line.text.clone().into_param_literal());
        }
        self.store.run(&sql, params)?;
        self.next += lines.len() as i64;
        Ok(())
    }

    /// The lines written at `since_ms` or later, oldest first.
    pub fn since(&mut self, since_ms: i64) -> Result<Vec<LogLine>> {
        let found = rows(self.store.run(
            "SELECT at_ms, level, target, line FROM lines WHERE at_ms >= $1 ORDER BY id",
            vec![since_ms.into_param_literal()],
        )?)?;
        found
            .iter()
            .map(|r| match r.as_slice() {
                [at, level, target, line] => Ok(LogLine {
                    at_ms: int(at)?,
                    level: text(level)?,
                    target: text(target)?,
                    text: text(line)?,
                }),
                _ => Err(StoreError::Corrupt("expected four columns".to_owned())),
            })
            .collect()
    }

    /// Drops the lines written before `before_ms`, and the oldest beyond the newest `keep`.
    pub fn prune(&mut self, before_ms: i64, keep: i64) -> Result<()> {
        self.store.run(
            "DELETE FROM lines WHERE at_ms < $1 OR id < $2",
            vec![
                before_ms.into_param_literal(),
                self.next.saturating_sub(keep).into_param_literal(),
            ],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(at_ms: i64, text: &str) -> LogLine {
        LogLine {
            at_ms,
            level: "INFO".to_owned(),
            target: "gacast_app::calls".to_owned(),
            text: text.to_owned(),
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_log_dir_and_file_are_private_from_the_start() {
        use std::os::unix::fs::PermissionsExt;
        let parent = tempfile::tempdir().unwrap();
        // A data dir that already exists with loose permissions, as an older version left it.
        let dir = parent.path().join("gacast");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = LogDb::open(&dir).unwrap();
        let dir_mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(
            dir_mode & 0o777,
            0o700,
            "data dir must be 0700 before files appear"
        );
        let file_mode = std::fs::metadata(dir.join(LOG_FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(file_mode & 0o777, 0o600, "log.redb must be 0600");
    }

    #[test]
    fn lines_come_back_in_order_from_a_point_in_time_and_outlive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        {
            let mut db = LogDb::open(dir.path()).unwrap();
            db.append(&[line(10, "one"), line(20, "it's \"two\"\n$1")])
                .unwrap();
            db.append(&[]).unwrap();
        }
        let mut db = LogDb::open(dir.path()).unwrap();
        db.append(&[line(30, "three")]).unwrap();
        let all = db.since(0).unwrap();
        assert_eq!(
            all.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["one", "it's \"two\"\n$1", "three"]
        );
        assert_eq!(all[0], line(10, "one"));
        assert_eq!(db.since(20).unwrap().len(), 2);
        assert!(db.since(31).unwrap().is_empty());
    }

    #[test]
    fn a_sealed_log_keeps_lines_under_its_key_and_shows_none_of_them_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let key = Key::from_bytes([7; 32]);
        {
            let mut db = LogDb::open_sealed(dir.path(), &key).unwrap();
            db.append(&[line(10, "sync said hello-needle")]).unwrap();
        }
        let mut db = LogDb::open_sealed(dir.path(), &key).unwrap();
        db.append(&[line(20, "two")]).unwrap();
        let all = db.since(0).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].text, "sync said hello-needle");
        db.prune(15, 100).unwrap();
        assert_eq!(db.since(0).unwrap().len(), 1);
        drop(db);
        let raw = std::fs::read(dir.path().join(LOG_FILE)).unwrap();
        assert!(!raw.windows(12).any(|w| w == b"hello-needle"));
        assert!(LogDb::open_sealed(dir.path(), &Key::from_bytes([8; 32])).is_err());
    }

    #[test]
    fn pruning_drops_old_lines_and_keeps_no_more_than_asked() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = LogDb::open(dir.path()).unwrap();
        let lines: Vec<LogLine> = (1..=10).map(|n| line(n * 10, &n.to_string())).collect();
        db.append(&lines).unwrap();
        // By age: the lines before 35 go.
        db.prune(35, 100).unwrap();
        assert_eq!(db.since(0).unwrap().len(), 7);
        // By count: the newest three stay.
        db.prune(0, 3).unwrap();
        let left = db.since(0).unwrap();
        assert_eq!(
            left.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["8", "9", "10"]
        );
        // New lines still come after the old ones.
        db.append(&[line(5, "late")]).unwrap();
        assert_eq!(db.since(0).unwrap().last().unwrap().text, "late");
    }
}
