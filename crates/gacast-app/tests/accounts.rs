//! gacast-app against Synapse and Conduit from the testbed: key handling,
//! restore and sign-out.
//!
//! No exclusions: every test runs on both servers.
//! The test thread is the UI thread; the app's runtime does the rest.

mod common;

use std::{path::Path, sync::Arc};

use common::*;
use gacast_app::SecretStoreChoice;
use gacast_core::Command;
use gacast_platform::{KdfParams, PromptReason, SecretStore, derive_key};
use gacast_store::{AccountDb, Bootstrap, Key, Protection, StorageMode, StoreError, unwrap_key};
use gacast_testbed::{ServerKind, Testbed};

fn bootstrap_rows(dir: &Path) -> Vec<gacast_store::AccountRecord> {
    Bootstrap::open(dir).unwrap().list().unwrap()
}

fn left_over(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir.join("accounts")) {
        found.extend(
            entries
                .flatten()
                .map(|e| format!("accounts/{:?}", e.file_name())),
        );
    }
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("sdk-") {
            found.push(name);
        }
    }
    found
}

/// What sign-out leaves in `dir` once the next start has run. Sign-out removes the account's
/// SDK store, but where an open file cannot be removed (Windows) the store of a client the SDK
/// still holds stays: its name goes on the removal list instead, and the next start removes
/// it. So a store still there must be on that list, and `reopen` (the next start) must take
/// it away. Anything else left over is returned.
fn left_over_after_start(dir: &Path, reopen: impl FnOnce() -> Session) -> Vec<String> {
    let listed = std::fs::read_to_string(dir.join("remove-at-start.txt")).unwrap_or_default();
    let unlisted: Vec<String> = left_over(dir)
        .into_iter()
        .filter(|name| !listed.lines().any(|l| l == name))
        .collect();
    if !unlisted.is_empty() || listed.is_empty() {
        return unlisted;
    }
    let mut app = reopen();
    app.wait_for("the next start to remove the listed stores", |_| {
        left_over(dir).is_empty() && !dir.join("remove-at-start.txt").exists()
    });
    drop(app);
    left_over(dir)
}

fn secret_store_path_stores_key_and_session_restores_offline_and_signs_out(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user("ada", "pw-ada-1"),
    )
    .unwrap();
    let user = format!("@ada:{}", tb.server_name());
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(RecordingStore::default());
    let choice = || SecretStoreChoice::Fixed(store.clone());
    let prompt = FixedPrompt::new(Some("never asked"));

    // First sign-in, through the login form.
    {
        let mut app = open(dir.path(), choice(), Some(prompt.clone()));
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("sign-in", |s| s.ready() && s.has_button("Add"));
        app.click("Add");
        app.click("Create space");
        app.type_into("Space name", "Harbor Lights");
        app.click("Create");
        // A new space is listed under the homeserver. Pinned, it has its entry in the sidebar.
        app.wait_for("the pin", |s| s.has_button("Pin to sidebar"));
        app.click("Pin to sidebar");
        app.wait_for("the new space", |s| s.has_button("Harbor Lights"));
        app.click("Profile");
        assert!(app.mentions("Protected by memory"), "{:?}", app.texts());
    }
    assert!(
        prompt.reasons().is_empty(),
        "a secret store needs no passphrase"
    );
    let key = store.inner.get(&format!("account-key/{user}")).unwrap();
    assert_eq!(key.expect("account key stored").len(), 32);
    let session = store.inner.get(&format!("session/{user}")).unwrap();
    assert!(!session.expect("session stored").is_empty());
    let rows = bootstrap_rows(dir.path());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].user_id, user);
    assert_eq!(rows[0].protection, Protection::SecretStore);
    assert_eq!(rows[0].backend.as_deref(), Some("memory"));
    assert!(rows[0].argon2_salt.is_none() && rows[0].argon2_params.is_none());

    // Restart with the server gone: the cache shows the space.
    rt.block_on(tb.shutdown()).unwrap();
    {
        let mut app = open(dir.path(), choice(), Some(prompt.clone()));
        app.wait_for("restored account with cached space", |s| {
            s.ready() && s.has_button("Harbor Lights")
        });
        // Sign out. The dead server only makes the logout call fail.
        app.click("Profile");
        app.click("Sign out");
        app.wait_for("login screen", |s| !s.ready() && s.has_button("Continue"));
    }
    assert!(
        bootstrap_rows(dir.path()).is_empty(),
        "bootstrap row removed"
    );
    assert!(
        store
            .inner
            .get(&format!("account-key/{user}"))
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .inner
            .get(&format!("session/{user}"))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        left_over_after_start(dir.path(), || open(dir.path(), choice(), None)),
        Vec::<String>::new()
    );

    // Every secret-store call ran off the UI thread.
    let threads = store.threads.lock().unwrap();
    assert!(!threads.is_empty());
    assert!(!threads.contains(&std::thread::current().id()));
}
gacast_testbed::server_matrix!(
    secret_store_path_stores_key_and_session_restores_offline_and_signs_out
);

/// The storage key the stored settings describe, from `passphrase`.
fn storage_key(dir: &Path, passphrase: &str) -> Key {
    let mut boot = Bootstrap::open(dir).unwrap();
    let settings = boot.storage_settings().unwrap().expect("storage settings");
    let salt: [u8; 16] = settings.salt.clone().try_into().unwrap();
    let params: KdfParams = settings.params.parse().unwrap();
    let key = derive_key(passphrase, &salt, &params);
    assert!(
        gacast_store::check_matches(&Key::from_bytes(*key), &settings.check),
        "the check value must open with this passphrase"
    );
    Key::from_bytes(*key)
}

fn storage_mode(dir: &Path) -> Option<StorageMode> {
    Bootstrap::open(dir)
        .unwrap()
        .storage_settings()
        .unwrap()
        .map(|s| s.mode)
}

/// The sealed check value of the storage settings, which a new passphrase changes.
fn bootstrap_storage_check(dir: &Path) -> Vec<u8> {
    Bootstrap::open(dir)
        .unwrap()
        .storage_settings()
        .unwrap()
        .expect("storage settings")
        .check
}

fn register(rt: &tokio::runtime::Runtime, tb: &Testbed, server: ServerKind, name: &str) -> String {
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user(name, &format!("pw-{name}-1")),
    )
    .unwrap();
    format!("@{name}:{}", tb.server_name())
}

/// Signs in `name` as another account, through the same command the Add account page sends.
fn add_account(app: &mut Session, tb: &Testbed, name: &str, user: &str) {
    app.handle.ui().dispatch(Command::Login {
        homeserver: tb.homeserver_url().to_string(),
        username: name.to_owned(),
        password: format!("pw-{name}-1"),
    });
    let user = user.to_owned();
    app.wait_for("the added account", move |s| {
        s.ready()
            && s.handle.ui().with_state(|st| {
                st.active_account
                    .as_ref()
                    .is_some_and(|a| a.as_str() == user)
            })
    });
}

fn accounts(s: &Session) -> usize {
    s.handle.ui().with_state(|st| st.accounts.len())
}

/// `(used, has_passphrase)` as the Storage card sees it.
fn storage_state(s: &Session) -> (bool, bool) {
    s.handle
        .ui()
        .with_state(|st| (st.storage.used, st.storage.has_passphrase))
}

fn restored(app: &mut Session, n: usize) {
    app.wait_for("every account restored", move |s| {
        s.ready() && accounts(s) == n
    });
}

fn passphrase_path_asks_dialog_seals_session_refuses_wrong_passphrase_and_signs_out(
    server: ServerKind,
) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    register(&rt, &tb, server, "ada");
    let dir = tempfile::tempdir().unwrap();
    let passphrase = "correct horse battery";

    // First sign-in with no secret store: the UI dialog asks for the storage passphrase.
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, None);
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("the passphrase dialog", |s| s.has_button("Set passphrase"));
        assert!(app.mentions("Storage passphrase"));
        assert!(app.mentions("Protects every account on this computer."));
        assert!(app.has_button("Use no passphrase"));
        assert!(!app.mentions("@ada"), "the dialog names no account");
        app.type_into("Passphrase", passphrase);
        app.type_into("Confirm passphrase", passphrase);
        app.click("Set passphrase");
        app.wait_for("sign-in", |s| s.ready() && s.has_button("Add"));
        app.click("Profile");
        assert!(
            app.mentions("Protected by the storage passphrase"),
            "{:?}",
            app.texts()
        );
    }
    let rows = bootstrap_rows(dir.path());
    assert_eq!(rows.len(), 1);
    let rec = &rows[0];
    assert_eq!(rec.protection, Protection::Passphrase);
    assert!(rec.backend.is_none());
    // The account has its own random key, wrapped with the storage key: no per-account salt.
    assert!(rec.argon2_salt.is_none() && rec.argon2_params.is_none());
    let wrapped = rec.wrapped_key.clone().expect("wrapped key recorded");
    assert_eq!(storage_mode(dir.path()), Some(StorageMode::Passphrase));
    // The session sits in the sealed database, and only the unwrapped key opens it.
    let account_dir = dir.path().join(&rec.db_dir);
    let account_key = unwrap_key(&storage_key(dir.path(), passphrase), &rec.user_id, &wrapped)
        .expect("the storage passphrase unwraps the account key");
    let mut db = AccountDb::open(&account_dir, &account_key).unwrap();
    assert!(db.session_blob().unwrap().is_some_and(|b| !b.is_empty()));
    drop(db);
    assert!(matches!(
        AccountDb::open(&account_dir, &Key::from_bytes([7; 32])),
        Err(StoreError::WrongKey)
    ));
    // Not the passphrase's own key either: the key is random, not derived.
    let storage = storage_key(dir.path(), passphrase);
    assert!(matches!(
        AccountDb::open(&account_dir, &storage),
        Err(StoreError::WrongKey)
    ));

    // A wrong passphrase on restart is refused, and the error shows.
    let bad = FixedPrompt::new(Some("definitely wrong"));
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(bad.clone()));
        app.wait_for("the refusal", |s| s.auth_error().is_some());
        assert!(!app.ready());
        let error = app.auth_error().unwrap();
        assert!(error.is("storage.wrong_passphrase"), "{}", error.describe());
        assert!(
            app.mentions("Wrong storage passphrase"),
            "{:?}",
            app.texts()
        );
    }
    assert_eq!(
        bad.reasons(),
        [
            PromptReason::Unlock,
            PromptReason::Retry,
            PromptReason::Retry
        ]
    );
    assert_eq!(
        bootstrap_rows(dir.path()).len(),
        1,
        "a refusal deletes nothing"
    );

    // The right one restores, then signing out removes everything but the storage settings.
    let good = FixedPrompt::new(Some(passphrase));
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(good.clone()));
        app.wait_for("restore", |s| s.ready() && s.has_button("Add"));
        app.click("Profile");
        app.click("Sign out");
        app.wait_for("login screen", |s| !s.ready() && s.has_button("Continue"));
    }
    assert_eq!(good.reasons(), [PromptReason::Unlock]);
    assert!(bootstrap_rows(dir.path()).is_empty());
    assert_eq!(
        left_over_after_start(dir.path(), || {
            open(dir.path(), SecretStoreChoice::None, None)
        }),
        Vec::<String>::new()
    );
    assert_eq!(
        storage_mode(dir.path()),
        Some(StorageMode::Passphrase),
        "signing out the last account keeps the storage passphrase"
    );
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(
    passphrase_path_asks_dialog_seals_session_refuses_wrong_passphrase_and_signs_out
);

/// With no account left that uses the storage passphrase, forgetting it must not block every
/// later sign-in: the prompt offers Start over, and the old settings go.
fn a_forgotten_storage_passphrase_is_started_over_when_no_account_uses_it(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    register(&rt, &tb, server, "ada");
    let dir = tempfile::tempdir().unwrap();

    // The passphrase is set with the first sign-in, then the only account signs out.
    {
        let first = FixedPrompt::script([Say::Pass("forgotten storage phrase")]);
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(first));
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("ada", |s| s.ready() && s.has_button("Add"));
        app.click("Profile");
        app.click("Sign out");
        app.wait_for("login screen", |s| !s.ready() && s.has_button("Continue"));
    }
    assert!(bootstrap_rows(dir.path()).is_empty());
    assert_eq!(storage_mode(dir.path()), Some(StorageMode::Passphrase));
    let old = bootstrap_storage_check(dir.path());

    // The next sign-in asks with Start over. Choosing it asks for a new passphrase.
    let second = FixedPrompt::script([Say::StartOver, Say::Pass("fresh storage phrase")]);
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(second.clone()));
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("ada again", |s| s.ready() && s.has_button("Add"));
    }
    assert_eq!(
        second.reasons(),
        [PromptReason::UnlockStartOver, PromptReason::Create]
    );
    assert_ne!(bootstrap_storage_check(dir.path()), old, "new settings");

    // Only the new passphrase opens the account now.
    let third = FixedPrompt::new(Some("fresh storage phrase"));
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(third.clone()));
        restored(&mut app, 1);
    }
    assert_eq!(third.reasons(), [PromptReason::Unlock]);
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(
    a_forgotten_storage_passphrase_is_started_over_when_no_account_uses_it
);

fn two_accounts_ask_once_at_sign_in_and_once_at_restart(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    register(&rt, &tb, server, "ada");
    let bob = register(&rt, &tb, server, "bob");
    let dir = tempfile::tempdir().unwrap();
    let phrase = "one phrase for both";

    // Both sign-ins together ask once: the second account reuses the unlocked storage key.
    let first = FixedPrompt::script([Say::Pass(phrase)]);
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(first.clone()));
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("ada", |s| s.ready() && s.has_button("Add"));
        add_account(&mut app, &tb, "bob", &bob);
        app.wait_for("both accounts", |s| accounts(s) == 2);
        assert_eq!(storage_state(&app), (true, true));
    }
    assert_eq!(first.reasons(), [PromptReason::Create]);
    let rows = bootstrap_rows(dir.path());
    assert_eq!(rows.len(), 2);
    for rec in &rows {
        assert!(rec.wrapped_key.is_some(), "{}", rec.user_id);
        assert!(rec.argon2_salt.is_none() && rec.argon2_params.is_none());
    }
    let keys: Vec<_> = rows.iter().map(|r| r.wrapped_key.clone()).collect();
    assert_ne!(keys[0], keys[1], "each account has its own key");

    // A restart asks once for both.
    let second = FixedPrompt::script([Say::Pass(phrase)]);
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(second.clone()));
        restored(&mut app, 2);
        assert_eq!(storage_state(&app), (true, true));
    }
    assert_eq!(second.reasons(), [PromptReason::Unlock]);
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(two_accounts_ask_once_at_sign_in_and_once_at_restart);

fn skip_means_a_restart_opens_both_accounts_with_no_dialog(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    register(&rt, &tb, server, "ada");
    let bob = register(&rt, &tb, server, "bob");
    let dir = tempfile::tempdir().unwrap();

    // The real dialog, and its Skip button.
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, None);
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("the passphrase dialog", |s| {
            s.has_button("Use no passphrase")
        });
        assert!(app.mentions(
            "Without a passphrase, anyone who can read this computer's files can read your messages."
        ));
        // The first click asks to confirm, the second skips.
        app.click("Use no passphrase");
        assert!(app.mentions("Click Use no passphrase again to confirm."));
        app.click("Use no passphrase");
        app.wait_for("ada", |s| s.ready() && s.has_button("Add"));
        // The second account does not ask again.
        add_account(&mut app, &tb, "bob", &bob);
        assert!(!app.has_button("Use no passphrase"));
        app.wait_for("both accounts", |s| accounts(s) == 2);
        assert_eq!(storage_state(&app), (true, false));
        app.click("Profile");
        assert!(app.mentions("No storage passphrase"), "{:?}", app.texts());
    }
    assert_eq!(storage_mode(dir.path()), Some(StorageMode::None));
    assert!(
        bootstrap_rows(dir.path())
            .iter()
            .all(|r| r.wrapped_key.is_some())
    );

    // A restart never asks: a prompt that cancels is never reached.
    let never = FixedPrompt::script([]);
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(never.clone()));
        restored(&mut app, 2);
        assert_eq!(storage_state(&app), (true, false));
    }
    assert_eq!(never.asked(), 0);
    // The real UI shows no dialog either.
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, None);
        restored(&mut app, 2);
        assert!(!app.has_button("Unlock") && !app.has_button("Use no passphrase"));
    }
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(skip_means_a_restart_opens_both_accounts_with_no_dialog);

fn set_change_and_remove_from_settings_survive_a_restart(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    register(&rt, &tb, server, "ada");
    let bob = register(&rt, &tb, server, "bob");
    let dir = tempfile::tempdir().unwrap();
    let (one, two, three) = (
        "first storage phrase",
        "second storage phrase",
        "third phrase",
    );
    let set = |app: &Session, new: &'static str| {
        app.handle
            .ui()
            .dispatch(Command::SetStoragePassphrase(new.to_owned().into()));
    };
    let change = |app: &Session, current: &'static str, new: &'static str| {
        app.handle.ui().dispatch(Command::ChangeStoragePassphrase {
            current: current.to_owned().into(),
            new: new.to_owned().into(),
        });
    };
    let remove = |app: &Session, current: &'static str| {
        app.handle.ui().dispatch(Command::RemoveStoragePassphrase {
            current: current.to_owned().into(),
        });
    };
    let wait_state = |app: &mut Session, want: (bool, bool)| {
        app.wait_for("the storage state", move |s| storage_state(s) == want);
    };

    // Skip at the first sign-in, two accounts, then Set from settings.
    {
        let prompt = FixedPrompt::script([Say::Skip]);
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(prompt));
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("ada", |s| s.ready() && s.has_button("Add"));
        add_account(&mut app, &tb, "bob", &bob);
        wait_state(&mut app, (true, false));
        set(&app, one);
        wait_state(&mut app, (true, true));
        // A second Set is refused by core: there is a passphrase now.
        set(&app, "ignored, already set");
    }
    assert_eq!(storage_mode(dir.path()), Some(StorageMode::Passphrase));

    // The set passphrase opens both accounts after a restart, with one question. Change it.
    let ask_one = FixedPrompt::script([Say::Pass(one)]);
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(ask_one.clone()));
        restored(&mut app, 2);
        // The app reports the storage state once the accounts are back.
        wait_state(&mut app, (true, true));
        // A wrong current passphrase changes nothing and says so.
        change(&app, "not the current one", "never used");
        app.wait_for("the refusal", |s| {
            s.handle.ui().with_state(|st| {
                st.storage
                    .error
                    .as_ref()
                    .is_some_and(|e| e.is("storage.wrong_current"))
            })
        });
        change(&app, one, two);
        // Settings commands run in order: this refusal arrives after the change is stored.
        change(&app, "still not the current one", "never used");
        app.wait_for("the change", |s| {
            s.handle.ui().with_state(|st| {
                st.storage
                    .error
                    .as_ref()
                    .is_some_and(|e| e.is("storage.wrong_current"))
            })
        });
    }
    assert_eq!(ask_one.reasons(), [PromptReason::Unlock]);
    // The old passphrase is gone, the new one opens the same keys.
    let before: Vec<_> = bootstrap_rows(dir.path());
    assert!(before.iter().all(|r| r.wrapped_key.is_some()));

    // The old one is refused now, the new one restores. Remove it.
    let stale = FixedPrompt::new(Some(one));
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(stale.clone()));
        app.wait_for("the refusal", |s| s.auth_error().is_some());
        assert!(!app.ready());
    }
    assert_eq!(stale.asked(), 3);
    let ask_two = FixedPrompt::script([Say::Pass(two)]);
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(ask_two.clone()));
        restored(&mut app, 2);
        wait_state(&mut app, (true, true));
        remove(&app, two);
        wait_state(&mut app, (true, false));
    }
    assert_eq!(ask_two.reasons(), [PromptReason::Unlock]);
    assert_eq!(storage_mode(dir.path()), Some(StorageMode::None));

    // After Remove nothing asks. Set again, and that survives a restart too.
    let none = FixedPrompt::script([]);
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(none.clone()));
        restored(&mut app, 2);
        wait_state(&mut app, (true, false));
        set(&app, three);
        wait_state(&mut app, (true, true));
    }
    assert_eq!(none.asked(), 0);
    let ask_three = FixedPrompt::script([Say::Pass(three)]);
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(ask_three.clone()));
        restored(&mut app, 2);
    }
    assert_eq!(ask_three.reasons(), [PromptReason::Unlock]);
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(set_change_and_remove_from_settings_survive_a_restart);

fn a_wrong_storage_passphrase_keeps_every_account_closed_after_the_try_limit(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    register(&rt, &tb, server, "ada");
    let bob = register(&rt, &tb, server, "bob");
    let dir = tempfile::tempdir().unwrap();
    let phrase = "the right phrase";
    {
        let prompt = FixedPrompt::script([Say::Pass(phrase)]);
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(prompt));
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("ada", |s| s.ready() && s.has_button("Add"));
        add_account(&mut app, &tb, "bob", &bob);
        app.wait_for("both accounts", |s| accounts(s) == 2);
    }

    let bad = FixedPrompt::new(Some("a wrong phrase"));
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(bad.clone()));
        app.wait_for("the refusal", |s| s.auth_error().is_some());
        // Nothing opened: no account, no session.
        assert!(!app.ready());
        assert_eq!(accounts(&app), 0);
    }
    assert_eq!(
        bad.reasons(),
        [
            PromptReason::Unlock,
            PromptReason::Retry,
            PromptReason::Retry
        ],
        "one prompt sequence for both accounts"
    );
    assert_eq!(bootstrap_rows(dir.path()).len(), 2, "nothing was deleted");

    // Cancelling is a refusal too, with one line.
    let cancel = FixedPrompt::new(None);
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(cancel.clone()));
        app.wait_for("the refusal", |s| s.auth_error().is_some());
        assert!(app.auth_error().unwrap().is("storage.unlock_cancelled"));
        assert_eq!(accounts(&app), 0);
    }
    assert_eq!(cancel.reasons(), [PromptReason::Unlock]);

    let good = FixedPrompt::script([Say::Pass(phrase)]);
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(good));
        restored(&mut app, 2);
    }
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(
    a_wrong_storage_passphrase_keeps_every_account_closed_after_the_try_limit
);

/// Makes the row of `user` look as the old code wrote it: the account key derived from
/// `passphrase` under its own salt, no wrapped key. The sealed account database moves to that key.
/// The SDK store was sealed under the old key, so it is dropped and made again at restore.
fn make_legacy(dir: &Path, user: &str, storage_phrase: &str, passphrase: &str) {
    let storage = storage_key(dir, storage_phrase);
    let mut boot = Bootstrap::open(dir).unwrap();
    let mut rec = boot.get(user).unwrap().expect("row");
    let old = unwrap_key(&storage, user, rec.wrapped_key.as_deref().unwrap()).unwrap();
    let account_dir = dir.join(&rec.db_dir);
    let session = AccountDb::open(&account_dir, &old)
        .unwrap()
        .session_blob()
        .unwrap()
        .expect("session");
    std::fs::remove_file(account_dir.join(gacast_store::ACCOUNT_FILE)).unwrap();
    let salt = gacast_platform::new_salt();
    let params = KdfParams::default();
    let key = derive_key(passphrase, &salt, &params);
    AccountDb::open(&account_dir, &Key::from_bytes(*key))
        .unwrap()
        .set_session_blob(&session)
        .unwrap();
    rec.wrapped_key = None;
    rec.argon2_salt = Some(salt.to_vec());
    rec.argon2_params = Some(params.to_string());
    boot.remove(user).unwrap();
    boot.insert(&rec).unwrap();
    drop(boot);
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.file_name().to_string_lossy().starts_with("sdk-") {
            std::fs::remove_dir_all(entry.path()).unwrap();
        }
    }
}

fn a_legacy_row_migrates_on_the_first_start_and_never_asks_per_account_again(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    let ada = register(&rt, &tb, server, "ada");
    let bob = register(&rt, &tb, server, "bob");
    let dir = tempfile::tempdir().unwrap();
    {
        let prompt = FixedPrompt::script([Say::Pass("throwaway storage")]);
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(prompt));
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("ada", |s| s.ready() && s.has_button("Add"));
        add_account(&mut app, &tb, "bob", &bob);
        app.wait_for("both accounts", |s| accounts(s) == 2);
    }
    // Written the old way: each account with its own salt, no storage settings at all.
    // Each account has a passphrase of its own, and Bob's differs from Ada's by one letter.
    make_legacy(dir.path(), &ada, "throwaway storage", "shared old phrase");
    make_legacy(dir.path(), &bob, "throwaway storage", "shared old phrasf");
    {
        let mut boot = Bootstrap::open(dir.path()).unwrap();
        for key in ["mode", "kdf_salt", "kdf_params", "check"] {
            boot.remove_app_setting(&format!("storage.{key}")).unwrap();
        }
    }
    assert!(
        bootstrap_rows(dir.path())
            .iter()
            .all(|r| r.wrapped_key.is_none() && r.argon2_salt.is_some())
    );

    // The first start: one prompt for the shared passphrase, which opens Ada's account. Bob's
    // account asks once for its own, by name.
    let migrate = FixedPrompt::script([
        Say::Pass("shared old phrase"),
        Say::Pass("shared old phrasf"),
    ]);
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(migrate.clone()));
        restored(&mut app, 2);
        assert_eq!(storage_state(&app), (true, true));
    }
    let reasons = migrate.reasons();
    assert_eq!(reasons.len(), 2, "{reasons:?}");
    assert_eq!(reasons[0], PromptReason::Unlock);
    assert!(
        matches!(&reasons[1], PromptReason::LegacyUnlock { account } if account.is("passphrase.legacy")),
        "{reasons:?}"
    );
    let rows = bootstrap_rows(dir.path());
    assert!(
        rows.iter().all(|r| r.wrapped_key.is_some()
            && r.argon2_salt.is_none()
            && r.argon2_params.is_none())
    );
    assert_eq!(storage_mode(dir.path()), Some(StorageMode::Passphrase));

    // The next start asks once, for the storage passphrase (Ada's old one), and no account again.
    let again = FixedPrompt::script([Say::Pass("shared old phrase")]);
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(again.clone()));
        restored(&mut app, 2);
    }
    assert_eq!(again.reasons(), [PromptReason::Unlock]);
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(
    a_legacy_row_migrates_on_the_first_start_and_never_asks_per_account_again
);

/// One damaged legacy account fails by itself. It must not close the account whose passphrase
/// opens, nor the storage key the migration sets up.
fn a_damaged_legacy_account_does_not_close_the_others(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    let ada = register(&rt, &tb, server, "ada");
    let bob = register(&rt, &tb, server, "bob");
    let dir = tempfile::tempdir().unwrap();
    {
        let prompt = FixedPrompt::script([Say::Pass("throwaway storage")]);
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(prompt));
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("ada", |s| s.ready() && s.has_button("Add"));
        add_account(&mut app, &tb, "bob", &bob);
        app.wait_for("both accounts", |s| accounts(s) == 2);
    }
    make_legacy(dir.path(), &ada, "throwaway storage", "shared old phrase");
    make_legacy(dir.path(), &bob, "throwaway storage", "shared old phrase");
    {
        let mut boot = Bootstrap::open(dir.path()).unwrap();
        for key in ["mode", "kdf_salt", "kdf_params", "check"] {
            boot.remove_app_setting(&format!("storage.{key}")).unwrap();
        }
    }
    // Bob's database is damaged, in a way that is not a wrong key.
    let bobs_file = {
        let rows = bootstrap_rows(dir.path());
        let rec = rows.iter().find(|r| r.user_id == bob).expect("bob's row");
        dir.path()
            .join(&rec.db_dir)
            .join(gacast_store::ACCOUNT_FILE)
    };
    std::fs::write(&bobs_file, b"not a database at all").unwrap();

    let prompt = FixedPrompt::new(Some("shared old phrase"));
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(prompt));
        app.wait_for("ada alone", |s| s.ready() && accounts(s) == 1);
        app.wait_for("the storage card", |s| storage_state(s) == (true, true));
    }
    let rows = bootstrap_rows(dir.path());
    let row = |user: &str| rows.iter().find(|r| r.user_id == user).expect("row");
    assert!(row(&ada).wrapped_key.is_some(), "ada migrated");
    assert!(
        row(&bob).wrapped_key.is_none() && row(&bob).argon2_salt.is_some(),
        "bob stays as he was"
    );
    assert_eq!(storage_mode(dir.path()), Some(StorageMode::Passphrase));
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(a_damaged_legacy_account_does_not_close_the_others);

#[test]
fn no_secret_store_and_no_passphrase_refuses_to_sign_in() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let cancel = FixedPrompt::new(None);
    let mut app = open(dir.path(), SecretStoreChoice::None, Some(cancel.clone()));
    // No network is touched: the refusal comes before the sign-in starts.
    app.submit_login_offline("http://127.0.0.1:9", "ada", "pw", "Sign in");
    app.wait_for("the refusal", |s| s.auth_error().is_some());
    assert!(app.mentions("passphrase"), "{:?}", app.texts());
    assert_eq!(cancel.reasons(), [PromptReason::Create]);
    drop(app);
    assert!(bootstrap_rows(dir.path()).is_empty());
    assert_eq!(left_over(dir.path()), Vec::<String>::new());
}

/// A sign-in that has read the storage key when the passphrase changes must not wrap its key
/// under the old one: the change waits for the write, and moves the new account too.
fn a_sign_in_finishing_during_a_passphrase_change_is_wrapped_under_the_new_key(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    register(&rt, &tb, server, "ada");
    register(&rt, &tb, server, "bob");
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = ("the old storage phrase", "the new storage phrase");

    {
        let prompt = FixedPrompt::script([Say::Pass(old)]);
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(prompt));
        app.submit_login(tb.homeserver_url().as_str(), "ada", "pw-ada-1", "Sign in");
        app.wait_for("ada", |s| s.ready() && s.has_button("Add"));

        // Bob's sign-in is held after it read the storage key.
        let held = gacast_app::testing::pause_next_account_write();
        app.handle.ui().dispatch(Command::Login {
            homeserver: tb.homeserver_url().to_string(),
            username: "bob".to_owned(),
            password: "pw-bob-1".to_owned(),
        });
        let mut reached = false;
        for _ in 0..90 {
            app.step();
            if held.wait_reached(std::time::Duration::from_secs(1)) {
                reached = true;
                break;
            }
        }
        assert!(reached, "the sign-in reached the account write");

        app.handle.ui().dispatch(Command::ChangeStoragePassphrase {
            current: old.to_owned().into(),
            new: new.to_owned().into(),
        });
        // The change has had time to run, and waits for the write.
        for _ in 0..10 {
            app.step();
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        held.release();
        app.wait_for("bob", |s| accounts(s) == 2);
        // Settings commands run in order: this refusal arrives after the change is stored.
        app.handle.ui().dispatch(Command::ChangeStoragePassphrase {
            current: "not the current one".to_owned().into(),
            new: "never used".to_owned().into(),
        });
        app.wait_for("the change", |s| {
            s.handle.ui().with_state(|st| {
                st.storage
                    .error
                    .as_ref()
                    .is_some_and(|e| e.is("storage.wrong_current"))
            })
        });
    }
    // Both accounts open with the new passphrase and neither with the old one.
    let stale = FixedPrompt::new(Some(old));
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(stale));
        app.wait_for("the refusal", |s| s.auth_error().is_some());
        assert!(!app.ready());
    }
    let fresh = FixedPrompt::script([Say::Pass(new)]);
    {
        let mut app = open(dir.path(), SecretStoreChoice::None, Some(fresh));
        restored(&mut app, 2);
    }
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(
    a_sign_in_finishing_during_a_passphrase_change_is_wrapped_under_the_new_key
);
