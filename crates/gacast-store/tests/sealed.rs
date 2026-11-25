use {
    gacast_store::{Key, Migration, Payload, SealedDb, StoreError, Value},
    redb::{Database, ReadableTable, TableDefinition, TableHandle},
    std::path::Path,
};

fn key(n: u8) -> Key {
    Key::from_bytes([n; 32])
}

fn rows(p: Vec<Payload>) -> Vec<Vec<Value>> {
    match p.into_iter().next() {
        Some(Payload::Select { rows, .. }) => rows,
        other => panic!("expected select, got {other:?}"),
    }
}

fn open(path: &Path) -> SealedDb {
    SealedDb::open(path, &key(1), &[]).unwrap()
}

#[test]
fn sql_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(&dir.path().join("t.redb"));
    db.execute("CREATE TABLE notes (id TEXT PRIMARY KEY, body TEXT, n INTEGER)")
        .unwrap();
    for (id, body, n) in [("a", "one", 3_i64), ("b", "two", 1), ("c", "three", 2)] {
        db.execute_with_params(
            "INSERT INTO notes (id, body, n) VALUES ($1, $2, $3)",
            vec![
                gacast_store::IntoParamLiteral::into_param_literal(id),
                gacast_store::IntoParamLiteral::into_param_literal(body),
                gacast_store::IntoParamLiteral::into_param_literal(n),
            ],
        )
        .unwrap();
    }
    let r = rows(
        db.execute("SELECT id FROM notes WHERE n > 1 ORDER BY n DESC")
            .unwrap(),
    );
    assert_eq!(r.len(), 2);
    assert!(matches!(&r[0][0], Value::Str(x) if x == "a"));
    assert!(matches!(&r[1][0], Value::Str(x) if x == "c"));

    db.execute_with_params("UPDATE notes SET body = $1 WHERE id = $2", ["changed", "b"])
        .unwrap();
    let r = rows(
        db.execute_with_params("SELECT body FROM notes WHERE id = $1", ["b"])
            .unwrap(),
    );
    assert!(matches!(&r[0][0], Value::Str(x) if x == "changed"));

    db.execute_with_params("DELETE FROM notes WHERE id = $1", ["a"])
        .unwrap();
    assert_eq!(rows(db.execute("SELECT id FROM notes").unwrap()).len(), 2);

    // Survives a reopen.
    drop(db);
    let mut db = open(&dir.path().join("t.redb"));
    assert_eq!(rows(db.execute("SELECT id FROM notes").unwrap()).len(), 2);
}

#[test]
fn wrong_key_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.redb");
    drop(open(&path));
    let err = SealedDb::open(&path, &key(2), &[]).unwrap_err();
    assert!(matches!(err, StoreError::WrongKey), "{err:?}");
}

#[test]
fn raw_file_has_no_plaintext() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.redb");
    let mut db = open(&path);
    db.execute("CREATE TABLE very_secret_table (pk TEXT PRIMARY KEY, val TEXT)")
        .unwrap();
    db.execute_with_params(
        "INSERT INTO very_secret_table (pk, val) VALUES ($1, $2)",
        ["primary-key-needle-777", "marker-value-needle-999"],
    )
    .unwrap();
    drop(db);
    let bytes = std::fs::read(&path).unwrap();
    for needle in [
        "very_secret_table",
        "primary-key-needle-777",
        "marker-value-needle-999",
    ] {
        assert!(
            !bytes.windows(needle.len()).any(|w| w == needle.as_bytes()),
            "{needle} found in file"
        );
    }
}

#[test]
fn sealed_value_moved_to_another_key_fails() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.redb");
    let mut db = open(&path);
    db.execute("CREATE TABLE t (pk TEXT PRIMARY KEY, v TEXT)")
        .unwrap();
    db.execute("INSERT INTO t VALUES ('a', 'x')").unwrap();
    db.execute("INSERT INTO t VALUES ('b', 'y')").unwrap();
    drop(db);

    {
        let raw = Database::open(&path).unwrap();
        let txn = raw.begin_write().unwrap();
        let names: Vec<String> = txn
            .list_tables()
            .unwrap()
            .map(|h| h.name().to_owned())
            .filter(|n| n.len() == 64)
            .collect();
        // meta table (sql) and t: find the one with exactly two rows.
        let mut done = false;
        for name in names {
            let def: TableDefinition<&[u8], Vec<u8>> = TableDefinition::new(&name);
            let mut t = txn.open_table(def).unwrap();
            let entries: Vec<(Vec<u8>, Vec<u8>)> = t
                .iter()
                .unwrap()
                .map(|e| {
                    let (k, v) = e.unwrap();
                    (k.value().to_vec(), v.value())
                })
                .collect();
            if entries.len() == 2 {
                t.insert(entries[1].0.as_slice(), entries[0].1.clone())
                    .unwrap();
                done = true;
            }
        }
        assert!(done);
        txn.commit().unwrap();
    }

    let mut db = open(&path);
    assert!(db.execute("SELECT * FROM t").is_err());
}

#[test]
fn rollback_discards_writes() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(&dir.path().join("t.redb"));
    db.execute("CREATE TABLE t (pk TEXT PRIMARY KEY)").unwrap();
    db.execute("INSERT INTO t VALUES ('keep')").unwrap();
    db.execute("BEGIN").unwrap();
    db.execute("INSERT INTO t VALUES ('gone')").unwrap();
    db.execute("CREATE TABLE u (pk TEXT PRIMARY KEY)").unwrap();
    assert_eq!(rows(db.execute("SELECT * FROM t").unwrap()).len(), 2);
    db.execute("ROLLBACK").unwrap();
    assert_eq!(rows(db.execute("SELECT * FROM t").unwrap()).len(), 1);
    assert!(db.execute("SELECT * FROM u").is_err());

    db.execute("BEGIN").unwrap();
    db.execute("INSERT INTO t VALUES ('kept2')").unwrap();
    db.execute("COMMIT").unwrap();
    assert_eq!(rows(db.execute("SELECT * FROM t").unwrap()).len(), 2);
}

const M1: Migration =
    Migration("CREATE TABLE a (pk TEXT PRIMARY KEY); INSERT INTO a VALUES ('m1');");
const M2: Migration =
    Migration("CREATE TABLE b (pk TEXT PRIMARY KEY); INSERT INTO b VALUES ('m2');");

#[test]
fn migrations_apply_once_and_track_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.redb");
    let mut db = SealedDb::open(&path, &key(1), &[M1]).unwrap();
    assert_eq!(db.schema_version().unwrap(), 1);
    drop(db);

    let mut db = SealedDb::open(&path, &key(1), &[M1]).unwrap();
    assert_eq!(rows(db.execute("SELECT * FROM a").unwrap()).len(), 1);
    drop(db);

    let mut db = SealedDb::open(&path, &key(1), &[M1, M2]).unwrap();
    assert_eq!(db.schema_version().unwrap(), 2);
    assert_eq!(rows(db.execute("SELECT * FROM a").unwrap()).len(), 1);
    assert_eq!(rows(db.execute("SELECT * FROM b").unwrap()).len(), 1);
}

#[test]
fn failed_migration_rolls_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.redb");
    let bad = Migration("CREATE TABLE z (pk TEXT PRIMARY KEY); INSERT INTO nope VALUES (1);");
    assert!(SealedDb::open(&path, &key(1), &[M1, bad]).is_err());
    let mut db = SealedDb::open(&path, &key(1), &[M1]).unwrap();
    assert_eq!(db.schema_version().unwrap(), 1);
    assert!(db.execute("SELECT * FROM z").is_err());
}

#[test]
fn newer_stored_version_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.redb");
    drop(SealedDb::open(&path, &key(1), &[M1, M2]).unwrap());
    let err = SealedDb::open(&path, &key(1), &[M1]).unwrap_err();
    assert!(
        matches!(
            err,
            StoreError::NewerVersion {
                stored: 2,
                known: 1
            }
        ),
        "{err:?}"
    );
}

#[test]
fn plain_select_returns_primary_key_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(&dir.path().join("t.redb"));
    db.execute("CREATE TABLE t (id INTEGER PRIMARY KEY)")
        .unwrap();
    for id in [5_i64, 4, 1, 9, 0, 6, 3, 2, 7, 8] {
        db.execute_with_params(
            "INSERT INTO t (id) VALUES ($1)",
            vec![gacast_store::IntoParamLiteral::into_param_literal(id)],
        )
        .unwrap();
    }
    let ids: Vec<Value> = rows(db.execute("SELECT id FROM t").unwrap())
        .into_iter()
        .map(|r| r[0].clone())
        .collect();
    assert_eq!(ids, (0..10).map(Value::I64).collect::<Vec<_>>());
}

#[test]
fn existing_db_missing_check_token_is_rejected_as_corrupt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tampered.redb");
    // Create an existing redb file with no META check token.
    drop(redb::Database::create(&path).unwrap());
    let err = SealedDb::open(&path, &key(1), &[]).unwrap_err();
    assert!(matches!(err, StoreError::Corrupt(_)), "{err:?}");
}
