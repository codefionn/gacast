use gacast_store::{
    AccountDb, AccountRecord, Bootstrap, ExtensionDb, ExtensionGrant, Key, LockSettings,
    Protection, StorageMode, StorageSettings, StoreError, StoredEchoProfile, StoredVolume,
    delete_account_data, extension_db_path, remove_extension_db, sdk_store_passphrase, seal_check,
    unwrap_key, wrap_key,
};

fn rec(id: &str, dir: &str) -> AccountRecord {
    AccountRecord {
        user_id: id.to_owned(),
        homeserver: "https://hs.example".to_owned(),
        db_dir: dir.to_owned(),
        protection: Protection::Passphrase,
        backend: None,
        argon2_salt: Some(vec![1, 2, 3]),
        argon2_params: Some("m=19456,t=2,p=1".to_owned()),
        wrapped_key: None,
        created_at: 42,
    }
}

#[test]
fn bootstrap_crud() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Bootstrap::open(dir.path()).unwrap();
    assert!(b.list().unwrap().is_empty());
    let mut r = rec("@a:x", "acc-a");
    b.insert(&r).unwrap();
    // Quote-heavy input must stay data.
    let nasty = rec("@b'; DROP TABLE accounts; --:x", "acc-b");
    r.backend = None;
    b.insert(&nasty).unwrap();
    assert_eq!(b.get("@a:x").unwrap(), Some(r));
    assert_eq!(b.get(&nasty.user_id).unwrap(), Some(nasty.clone()));
    assert_eq!(b.list().unwrap().len(), 2);
    assert!(b.remove("@a:x").unwrap());
    assert!(!b.remove("@a:x").unwrap());
    assert_eq!(b.list().unwrap().len(), 1);
    drop(b);
    let mut b = Bootstrap::open(dir.path()).unwrap();
    assert_eq!(b.list().unwrap(), vec![nasty]);
}

#[test]
fn account_db_settings_and_session() {
    let dir = tempfile::tempdir().unwrap();
    let key = Key::from_bytes([5; 32]);
    let mut a = AccountDb::open(dir.path(), &key).unwrap();
    assert_eq!(a.get_setting("theme").unwrap(), None);
    a.set_setting("theme", "dark").unwrap();
    a.set_setting("theme", "light").unwrap();
    assert_eq!(a.get_setting("theme").unwrap().as_deref(), Some("light"));
    assert_eq!(a.session_blob().unwrap(), None);
    a.set_session_blob(&[9, 8, 7]).unwrap();
    a.set_session_blob(&[1, 2]).unwrap();
    assert_eq!(a.session_blob().unwrap(), Some(vec![1, 2]));
    drop(a);
    let mut a = AccountDb::open(dir.path(), &key).unwrap();
    assert_eq!(a.get_setting("theme").unwrap().as_deref(), Some("light"));
    a.clear_session().unwrap();
    assert_eq!(a.session_blob().unwrap(), None);
    a.remove_setting("theme").unwrap();
    assert_eq!(a.get_setting("theme").unwrap(), None);
    drop(a);
    let err = AccountDb::open(dir.path(), &Key::from_bytes([6; 32])).unwrap_err();
    assert!(matches!(err, StoreError::WrongKey));
}

#[test]
fn delete_account_data_removes_dir_and_row() {
    let dir = tempfile::tempdir().unwrap();
    let key = Key::from_bytes([5; 32]);
    let mut b = Bootstrap::open(dir.path()).unwrap();
    b.insert(&rec("@a:x", "acc-a")).unwrap();
    b.insert(&rec("@b:x", "acc-b")).unwrap();
    drop(b);
    drop(AccountDb::open(&dir.path().join("acc-a"), &key).unwrap());
    drop(AccountDb::open(&dir.path().join("acc-b"), &key).unwrap());

    delete_account_data(dir.path(), "@a:x").unwrap();
    assert!(!dir.path().join("acc-a").exists());
    assert!(dir.path().join("acc-b").exists());
    let mut b = Bootstrap::open(dir.path()).unwrap();
    assert!(b.get("@a:x").unwrap().is_none());
    assert!(b.get("@b:x").unwrap().is_some());
}

#[test]
fn delete_account_data_rejects_escaping_dir() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Bootstrap::open(dir.path()).unwrap();
    b.insert(&rec("@a:x", "../outside")).unwrap();
    drop(b);
    let err = delete_account_data(dir.path(), "@a:x").unwrap_err();
    assert!(matches!(err, StoreError::InvalidPath(_)));
}

#[test]
fn passphrase_matches_subkey() {
    let k = Key::from_bytes([3; 32]);
    let p = sdk_store_passphrase(&k);
    let expect: String = k
        .sdk_store()
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(&*p, &expect);
}

#[test]
fn delete_through_open_bootstrap() {
    let dir = tempfile::tempdir().unwrap();
    let key = Key::from_bytes([5; 32]);
    let mut b = Bootstrap::open(dir.path()).unwrap();
    b.insert(&rec("@a:x", "acc-a")).unwrap();
    drop(AccountDb::open(&dir.path().join("acc-a"), &key).unwrap());

    b.delete_account_data(dir.path(), "@a:x").unwrap();
    assert!(!dir.path().join("acc-a").exists());
    assert!(b.get("@a:x").unwrap().is_none());
}

#[test]
fn oauth_client_ids_are_cached_per_issuer() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut b = Bootstrap::open(dir.path()).unwrap();
        assert_eq!(b.oauth_client("https://auth.x/").unwrap(), None);
        b.set_oauth_client("https://auth.x/", "client-1").unwrap();
        b.set_oauth_client("https://other.x/", "client-2").unwrap();
        // A second registration replaces the first.
        b.set_oauth_client("https://auth.x/", "client-3").unwrap();
    }
    let mut b = Bootstrap::open(dir.path()).unwrap();
    assert_eq!(
        b.oauth_client("https://auth.x/").unwrap().as_deref(),
        Some("client-3")
    );
    b.remove_oauth_client("https://auth.x/").unwrap();
    assert_eq!(b.oauth_client("https://auth.x/").unwrap(), None);
    assert_eq!(
        b.oauth_client("https://other.x/").unwrap().as_deref(),
        Some("client-2")
    );
}

fn grant(ext: &str, cap: &str, room: Option<&str>) -> ExtensionGrant {
    ExtensionGrant {
        extension: ext.to_owned(),
        capability: cap.to_owned(),
        room: room.map(str::to_owned),
    }
}

#[test]
fn grant_migration_adds_tables_to_an_old_account_db() {
    use gacast_store::{Migration, SealedDb};
    let dir = tempfile::tempdir().unwrap();
    let key = Key::from_bytes([5; 32]);
    // An account.redb as the first release wrote it: only migration 1 applied.
    let mut old = SealedDb::open(
        &dir.path().join(gacast_store::ACCOUNT_FILE),
        &key,
        &[Migration(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT); \
             CREATE TABLE session (id INTEGER PRIMARY KEY, blob BYTEA);",
        )],
    )
    .unwrap();
    old.execute("INSERT INTO settings (key, value) VALUES ('theme', 'dark')")
        .unwrap();
    assert_eq!(old.schema_version().unwrap(), 1);
    drop(old);

    let mut a = AccountDb::open(dir.path(), &key).unwrap();
    assert_eq!(a.db().schema_version().unwrap(), 5);
    assert_eq!(a.get_setting("theme").unwrap().as_deref(), Some("dark"));
    assert!(!a.extension_enabled("org.x.ping").unwrap());
    assert!(a.extension_grants().unwrap().is_empty());
    assert!(a.call_volumes().unwrap().is_empty());
    assert!(a.echo_profiles().unwrap().is_empty());
}

#[test]
fn grants_and_enabled_flag_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let key = Key::from_bytes([5; 32]);
    let mut a = AccountDb::open(dir.path(), &key).unwrap();
    a.set_extension_enabled("org.x.ping", true).unwrap();
    a.set_extension_enabled("org.x.ping", true).unwrap();
    a.add_extension_grant(&grant("org.x.ping", "messages.read", Some("!a:x")))
        .unwrap();
    a.add_extension_grant(&grant("org.x.ping", "messages.read", Some("!b:x")))
        .unwrap();
    a.add_extension_grant(&grant("org.x.ping", "messages.read", Some("!b:x")))
        .unwrap();
    a.add_extension_grant(&grant("org.x.ping", "panel", None))
        .unwrap();
    a.add_extension_grant(&grant("org.y.other", "storage", None))
        .unwrap();
    drop(a);

    let mut a = AccountDb::open(dir.path(), &key).unwrap();
    assert!(a.extension_enabled("org.x.ping").unwrap());
    assert!(!a.extension_enabled("org.y.other").unwrap());
    assert_eq!(a.extension_grants().unwrap().len(), 4);

    // One room, then the rest of a capability.
    a.remove_extension_grant("org.x.ping", "messages.read", Some("!a:x"))
        .unwrap();
    assert_eq!(
        a.extension_grants()
            .unwrap()
            .iter()
            .filter(|g| g.capability == "messages.read")
            .count(),
        1
    );
    a.remove_extension_grant("org.x.ping", "messages.read", None)
        .unwrap();
    a.remove_extension_grant("org.x.ping", "panel", None)
        .unwrap();
    assert_eq!(
        a.extension_grants().unwrap(),
        vec![grant("org.y.other", "storage", None)]
    );

    a.set_extension_enabled("org.x.ping", false).unwrap();
    assert!(!a.extension_enabled("org.x.ping").unwrap());
    a.forget_extension("org.y.other").unwrap();
    assert!(a.extension_grants().unwrap().is_empty());
}

#[test]
fn extension_db_is_one_file_per_extension_and_account() {
    let root = tempfile::tempdir().unwrap();
    let key = Key::from_bytes([5; 32]);
    let acc1 = root.path().join("acc1");
    let acc2 = root.path().join("acc2");

    let mut a = ExtensionDb::open(&acc1, "org.x.ping", &key).unwrap();
    let mut b = ExtensionDb::open(&acc1, "org.x.other", &key).unwrap();
    let mut c = ExtensionDb::open(&acc2, "org.x.ping", &key).unwrap();
    a.set("k", "one").unwrap();
    a.set("k", "uno").unwrap();
    assert_eq!(a.get("k").unwrap().as_deref(), Some("uno"));
    assert_eq!(b.get("k").unwrap(), None);
    assert_eq!(c.get("k").unwrap(), None);
    b.set("only-b", "x'; DROP TABLE kv; --").unwrap();
    assert_eq!(
        b.entries().unwrap(),
        vec![("only-b".to_owned(), "x'; DROP TABLE kv; --".to_owned())]
    );
    a.remove("k").unwrap();
    assert!(a.entries().unwrap().is_empty());

    assert!(extension_db_path(&acc1, "org.x.ping").unwrap().is_file());
    assert!(extension_db_path(&acc1, "org.x.other").unwrap().is_file());
    assert!(extension_db_path(&acc2, "org.x.ping").unwrap().is_file());
    // The file is sealed with the account key.
    drop(a);
    assert!(matches!(
        ExtensionDb::open(&acc1, "org.x.ping", &Key::from_bytes([6; 32])),
        Err(StoreError::WrongKey)
    ));
}

#[test]
fn removing_an_extension_deletes_only_its_database() {
    let root = tempfile::tempdir().unwrap();
    let key = Key::from_bytes([5; 32]);
    let acc = root.path().join("acc");
    drop(ExtensionDb::open(&acc, "org.x.ping", &key).unwrap());
    drop(ExtensionDb::open(&acc, "org.x.other", &key).unwrap());
    remove_extension_db(&acc, "org.x.ping").unwrap();
    assert!(!extension_db_path(&acc, "org.x.ping").unwrap().exists());
    assert!(extension_db_path(&acc, "org.x.other").unwrap().exists());
    // Removing again is fine.
    remove_extension_db(&acc, "org.x.ping").unwrap();
}

#[test]
fn extension_ids_cannot_leave_the_ext_directory() {
    let root = tempfile::tempdir().unwrap();
    for bad in ["", "..", ".hidden", "a/b", "a\\b", "../x", "UPPER", "a b"] {
        assert!(
            matches!(
                extension_db_path(root.path(), bad),
                Err(StoreError::InvalidPath(_))
            ),
            "{bad:?}"
        );
        assert!(remove_extension_db(root.path(), bad).is_err());
    }
}

#[test]
fn deleting_the_account_deletes_every_extension_database() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Bootstrap::open(dir.path()).unwrap();
    b.insert(&rec("@a:x", "acc-a")).unwrap();
    let acc = dir.path().join("acc-a");
    let key = Key::from_bytes([5; 32]);
    drop(ExtensionDb::open(&acc, "org.x.ping", &key).unwrap());
    b.delete_account_data(dir.path(), "@a:x").unwrap();
    assert!(!acc.exists());
}

#[test]
fn state_of_another_install_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = AccountDb::open(dir.path(), &Key::from_bytes([5; 32])).unwrap();
    assert!(a.sync_extension_install("org.x.ping", "t1").unwrap());
    a.set_extension_enabled("org.x.ping", true).unwrap();
    assert!(!a.sync_extension_install("org.x.ping", "t1").unwrap());
    assert!(a.extension_enabled("org.x.ping").unwrap());
    assert!(a.sync_extension_install("org.x.ping", "t2").unwrap());
    assert!(!a.extension_enabled("org.x.ping").unwrap());
}

#[test]
fn app_settings_table_is_added_to_an_old_bootstrap_file() {
    let dir = tempfile::tempdir().unwrap();
    // A bootstrap.redb as stage 11 wrote it: accounts and oauth_clients only.
    {
        let storage =
            gluesql_redb_storage::RedbStorage::new(dir.path().join(gacast_store::BOOTSTRAP_FILE))
                .unwrap();
        let mut glue = gluesql_core::prelude::Glue::new(storage);
        glue.execute(
            "CREATE TABLE accounts (user_id TEXT PRIMARY KEY, homeserver TEXT, db_dir TEXT, \
             protection TEXT, backend TEXT NULL, argon2_salt BYTEA NULL, \
             argon2_params TEXT NULL, created_at INTEGER)",
        )
        .unwrap();
        glue.execute("CREATE TABLE oauth_clients (issuer TEXT PRIMARY KEY, client_id TEXT)")
            .unwrap();
        glue.execute("INSERT INTO oauth_clients (issuer, client_id) VALUES ('https://i', 'c1')")
            .unwrap();
    }
    let mut b = Bootstrap::open(dir.path()).unwrap();
    assert_eq!(b.oauth_client("https://i").unwrap().as_deref(), Some("c1"));
    assert_eq!(b.lock_settings().unwrap(), LockSettings::default());
    b.set_app_setting("k", "v").unwrap();
    drop(b);
    let mut b = Bootstrap::open(dir.path()).unwrap();
    assert_eq!(b.app_setting("k").unwrap().as_deref(), Some("v"));
}

#[test]
fn lock_settings_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Bootstrap::open(dir.path()).unwrap();
    let defaults = b.lock_settings().unwrap();
    assert!(!defaults.enabled);
    assert_eq!(defaults.idle_minutes, 15);
    assert_eq!(defaults.passphrase_hash, None);

    let lock = LockSettings {
        enabled: true,
        idle_minutes: 5,
        passphrase_hash: Some("$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_owned()),
    };
    b.set_lock_settings(&lock).unwrap();
    drop(b);
    let mut b = Bootstrap::open(dir.path()).unwrap();
    assert_eq!(b.lock_settings().unwrap(), lock);
    assert_eq!(
        b.app_setting("lock.enabled").unwrap().as_deref(),
        Some("true")
    );
    assert_eq!(
        b.app_setting("lock.idle_minutes").unwrap().as_deref(),
        Some("5")
    );

    let without = LockSettings {
        passphrase_hash: None,
        idle_minutes: 0,
        ..lock
    };
    b.set_lock_settings(&without).unwrap();
    assert_eq!(b.lock_settings().unwrap(), without);
    assert_eq!(b.app_setting("lock.passphrase_hash").unwrap(), None);
    // Account rows are untouched by settings.
    assert!(b.list().unwrap().is_empty());
}

#[test]
fn a_bad_lock_value_is_corrupt() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Bootstrap::open(dir.path()).unwrap();
    b.set_app_setting("lock.idle_minutes", "soon").unwrap();
    assert!(matches!(b.lock_settings(), Err(StoreError::Corrupt(_))));
    b.set_app_setting("lock.idle_minutes", "5").unwrap();
    b.set_app_setting("lock.enabled", "maybe").unwrap();
    assert!(matches!(b.lock_settings(), Err(StoreError::Corrupt(_))));
}

fn settings(mode: StorageMode, key: &Key, salt: u8) -> StorageSettings {
    StorageSettings {
        mode,
        salt: vec![salt; 16],
        params: "m=8,t=1,p=1".to_owned(),
        check: seal_check(key).unwrap(),
    }
}

#[test]
fn wrapped_key_round_trips_with_the_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Bootstrap::open(dir.path()).unwrap();
    let mut r = rec("@a:x", "acc-a");
    r.argon2_salt = None;
    r.argon2_params = None;
    r.wrapped_key = Some(vec![9; 72]);
    b.insert(&r).unwrap();
    drop(b);
    let mut b = Bootstrap::open(dir.path()).unwrap();
    assert_eq!(b.get("@a:x").unwrap(), Some(r));
}

#[test]
fn wrapped_key_column_is_added_to_an_old_bootstrap_file() {
    let dir = tempfile::tempdir().unwrap();
    // A bootstrap.redb as stage 13 wrote it: no wrapped_key, one legacy passphrase row.
    {
        let storage =
            gluesql_redb_storage::RedbStorage::new(dir.path().join(gacast_store::BOOTSTRAP_FILE))
                .unwrap();
        let mut glue = gluesql_core::prelude::Glue::new(storage);
        glue.execute(
            "CREATE TABLE accounts (user_id TEXT PRIMARY KEY, homeserver TEXT, db_dir TEXT, \
             protection TEXT, backend TEXT NULL, argon2_salt BYTEA NULL, \
             argon2_params TEXT NULL, created_at INTEGER)",
        )
        .unwrap();
        glue.execute("CREATE TABLE oauth_clients (issuer TEXT PRIMARY KEY, client_id TEXT)")
            .unwrap();
        glue.execute(
            "INSERT INTO accounts (user_id, homeserver, db_dir, protection, created_at) \
             VALUES ('@old:x', 'https://hs', 'acc-old', 'passphrase', 7)",
        )
        .unwrap();
    }
    let mut b = Bootstrap::open(dir.path()).unwrap();
    let old = b.get("@old:x").unwrap().unwrap();
    assert_eq!(old.wrapped_key, None);
    assert_eq!(old.created_at, 7);
    // New rows write the column, and a second open leaves it alone.
    let mut new = rec("@new:x", "acc-new");
    new.wrapped_key = Some(vec![1, 2, 3]);
    b.insert(&new).unwrap();
    drop(b);
    let mut b = Bootstrap::open(dir.path()).unwrap();
    assert_eq!(b.list().unwrap().len(), 2);
    assert_eq!(b.get("@new:x").unwrap(), Some(new));
}

#[test]
fn wrapped_key_column_is_added_when_the_old_accounts_table_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    {
        let storage =
            gluesql_redb_storage::RedbStorage::new(dir.path().join(gacast_store::BOOTSTRAP_FILE))
                .unwrap();
        let mut glue = gluesql_core::prelude::Glue::new(storage);
        glue.execute(
            "CREATE TABLE accounts (user_id TEXT PRIMARY KEY, homeserver TEXT, db_dir TEXT, \
             protection TEXT, backend TEXT NULL, argon2_salt BYTEA NULL, \
             argon2_params TEXT NULL, created_at INTEGER)",
        )
        .unwrap();
    }
    let mut b = Bootstrap::open(dir.path()).unwrap();
    let mut new = rec("@new:x", "acc-new");
    new.wrapped_key = Some(vec![4, 5, 6]);
    b.insert(&new).unwrap();
    drop(b);
    let mut b = Bootstrap::open(dir.path()).unwrap();
    assert_eq!(b.get("@new:x").unwrap(), Some(new));
}

#[test]
fn storage_settings_round_trip_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Bootstrap::open(dir.path()).unwrap();
    assert_eq!(b.storage_settings().unwrap(), None);
    let key = Key::random();
    let s = settings(StorageMode::Passphrase, &key, 3);
    b.store_wraps(Some(&s), &[]).unwrap();
    drop(b);
    let mut b = Bootstrap::open(dir.path()).unwrap();
    assert_eq!(b.storage_settings().unwrap(), Some(s));
    assert_eq!(
        b.app_setting("storage.mode").unwrap().as_deref(),
        Some("passphrase")
    );
}

#[test]
fn rewrap_changes_settings_and_every_wrap_together_and_drops_legacy_columns() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Bootstrap::open(dir.path()).unwrap();
    let (old_key, new_key) = (Key::random(), Key::random());
    let (ka, kb) = (Key::random(), Key::random());
    for (id, k) in [("@a:x", &ka), ("@b:x", &kb)] {
        let mut r = rec(id, id);
        r.wrapped_key = Some(wrap_key(&old_key, id, k).unwrap());
        b.insert(&r).unwrap();
    }
    b.store_wraps(Some(&settings(StorageMode::Passphrase, &old_key, 1)), &[])
        .unwrap();
    let new_settings = settings(StorageMode::None, &new_key, 2);
    let wraps = vec![
        ("@a:x".to_owned(), wrap_key(&new_key, "@a:x", &ka).unwrap()),
        ("@b:x".to_owned(), wrap_key(&new_key, "@b:x", &kb).unwrap()),
    ];
    b.store_wraps(Some(&new_settings), &wraps).unwrap();
    assert_eq!(b.storage_settings().unwrap(), Some(new_settings));
    for (id, k) in [("@a:x", &ka), ("@b:x", &kb)] {
        let r = b.get(id).unwrap().unwrap();
        assert_eq!((r.argon2_salt, r.argon2_params), (None, None));
        let back = unwrap_key(&new_key, id, &r.wrapped_key.unwrap()).unwrap();
        assert_eq!(back.as_bytes(), k.as_bytes());
    }
}

#[test]
fn a_failing_rewrap_leaves_settings_and_wraps_as_they_were() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Bootstrap::open(dir.path()).unwrap();
    let (old_key, new_key) = (Key::random(), Key::random());
    let mut r = rec("@a:x", "acc-a");
    let old_wrap = wrap_key(&old_key, "@a:x", &Key::random()).unwrap();
    r.wrapped_key = Some(old_wrap.clone());
    b.insert(&r).unwrap();
    let old_settings = settings(StorageMode::Passphrase, &old_key, 1);
    b.store_wraps(Some(&old_settings), &[]).unwrap();
    // The second wrap names an account that is not there, after the first one was written.
    let wraps = vec![
        ("@a:x".to_owned(), vec![0; 5]),
        ("@ghost:x".to_owned(), vec![0; 5]),
    ];
    let res = b.store_wraps(Some(&settings(StorageMode::None, &new_key, 2)), &wraps);
    assert!(res.is_err());
    assert_eq!(b.storage_settings().unwrap(), Some(old_settings));
    assert_eq!(b.get("@a:x").unwrap().unwrap().wrapped_key, Some(old_wrap));
}

#[test]
fn a_legacy_row_migrates_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Bootstrap::open(dir.path()).unwrap();
    b.insert(&rec("@a:x", "acc-a")).unwrap();
    let key = Key::random();
    let wrapped = wrap_key(&key, "@a:x", &Key::from_bytes([5; 32])).unwrap();
    b.store_wraps(
        Some(&settings(StorageMode::Passphrase, &key, 1)),
        &[("@a:x".to_owned(), wrapped.clone())],
    )
    .unwrap();
    let r = b.get("@a:x").unwrap().unwrap();
    assert_eq!(r.wrapped_key, Some(wrapped));
    assert_eq!(r.argon2_salt, None);
    assert_eq!(r.protection, Protection::Passphrase);
}

#[test]
fn call_volumes_round_trip_one_row_per_user_and_sound() {
    let dir = tempfile::tempdir().unwrap();
    let key = Key::from_bytes([6; 32]);
    let vol = |user: &str, audio: &str, percent, muted| StoredVolume {
        user: user.to_owned(),
        audio: audio.to_owned(),
        percent,
        muted,
    };
    let mut a = AccountDb::open(dir.path(), &key).unwrap();
    a.set_call_volume(&vol("@b:x", "person", 60, false))
        .unwrap();
    a.set_call_volume(&vol("@b:x", "person", 150, true))
        .unwrap();
    a.set_call_volume(&vol("@b:x", "screen", 30, false))
        .unwrap();
    a.set_call_volume(&vol("@c:x", "person", 10, false))
        .unwrap();
    a.remove_call_volume("@c:x", "person").unwrap();
    // Removing what is not there is fine.
    a.remove_call_volume("@d:x", "screen").unwrap();
    drop(a);
    let mut a = AccountDb::open(dir.path(), &key).unwrap();
    assert_eq!(
        a.call_volumes().unwrap(),
        vec![
            vol("@b:x", "person", 150, true),
            vol("@b:x", "screen", 30, false)
        ]
    );
}

#[test]
fn echo_profiles_round_trip_one_row_per_pair_of_devices() {
    let dir = tempfile::tempdir().unwrap();
    let key = Key::from_bytes([7; 32]);
    let profile = |input: &str, output: &str, data: &str| StoredEchoProfile {
        input: input.to_owned(),
        output: output.to_owned(),
        data: data.to_owned(),
    };
    let mut a = AccountDb::open(dir.path(), &key).unwrap();
    a.set_echo_profile(&profile("Mic", "Speakers", "v1;old"))
        .unwrap();
    a.set_echo_profile(&profile("Mic", "Speakers", "v1;new"))
        .unwrap();
    a.set_echo_profile(&profile("Mic", "Headset", "v1;h"))
        .unwrap();
    a.set_echo_profile(&profile("Webcam", "Speakers", "v1;w"))
        .unwrap();
    a.remove_echo_profile("Webcam", "Speakers").unwrap();
    // Removing what is not there is fine.
    a.remove_echo_profile("Nothing", "Speakers").unwrap();
    drop(a);
    let mut a = AccountDb::open(dir.path(), &key).unwrap();
    assert_eq!(
        a.echo_profiles().unwrap(),
        vec![
            profile("Mic", "Headset", "v1;h"),
            profile("Mic", "Speakers", "v1;new"),
        ]
    );
}

#[test]
fn composite_keys_do_not_collide_across_pipe_delimiters() {
    let dir = tempfile::tempdir().unwrap();
    let key = Key::from_bytes([8; 32]);
    let mut a = AccountDb::open(dir.path(), &key).unwrap();
    a.set_echo_profile(&StoredEchoProfile {
        input: "a|b".into(),
        output: "c".into(),
        data: "first".into(),
    })
    .unwrap();
    a.set_echo_profile(&StoredEchoProfile {
        input: "a".into(),
        output: "b|c".into(),
        data: "second".into(),
    })
    .unwrap();
    assert_eq!(a.echo_profiles().unwrap().len(), 2);
}

#[test]
fn extension_dbs_are_cryptographically_isolated_per_id_and_reject_reserved_names() {
    let dir = tempfile::tempdir().unwrap();
    let master = Key::from_bytes([9; 32]);
    let mut ext_a = ExtensionDb::open(dir.path(), "org.example.alpha", &master).unwrap();
    ext_a.set("secret", "alpha-only").unwrap();
    drop(ext_a);

    // Copying alpha's database over beta's must fail authentication because each extension
    // derives a distinct domain-separated subkey.
    let src = dir.path().join("ext").join("org.example.alpha.db");
    let dst = dir.path().join("ext").join("org.example.beta.db");
    std::fs::copy(&src, &dst).unwrap();
    let err = ExtensionDb::open(dir.path(), "org.example.beta", &master).unwrap_err();
    assert!(matches!(err, StoreError::WrongKey), "{err:?}");

    // Windows reserved DOS device names must be rejected.
    assert!(matches!(
        ExtensionDb::open(dir.path(), "con", &master),
        Err(StoreError::InvalidPath(_))
    ));
    assert!(matches!(
        ExtensionDb::open(dir.path(), "aux.ext", &master),
        Err(StoreError::InvalidPath(_))
    ));
}
