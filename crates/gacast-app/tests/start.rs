//! The start with a stored account: the window waits for the account and never shows the
//! sign-in first. No server: the account's key is missing, so the restore fails after the
//! wait, and the sign-in shows with the reason.

mod common;

use std::sync::{Arc, Condvar, Mutex};

use common::*;
use gacast_app::SecretStoreChoice;
use gacast_core::AuthState;
use gacast_platform::{MemorySecretStore, SealedBytes, SecretStore};
use gacast_store::{AccountRecord, Bootstrap, Protection};

/// A memory store whose reads wait until the test lets them through, so the test sees the
/// window while the restore is under way.
#[derive(Default)]
struct HeldStore {
    inner: MemorySecretStore,
    open: Mutex<bool>,
    opened: Condvar,
}

impl HeldStore {
    fn release(&self) {
        *self.open.lock().unwrap() = true;
        self.opened.notify_all();
    }
}

impl SecretStore for HeldStore {
    fn get(&self, name: &str) -> gacast_platform::Result<Option<SealedBytes>> {
        let open = self.open.lock().unwrap();
        drop(self.opened.wait_while(open, |open| !*open).unwrap());
        self.inner.get(name)
    }

    fn put(&self, name: &str, secret: &[u8]) -> gacast_platform::Result<()> {
        self.inner.put(name, secret)
    }

    fn delete(&self, name: &str) -> gacast_platform::Result<()> {
        self.inner.delete(name)
    }

    fn backend(&self) -> &str {
        self.inner.backend()
    }
}

#[test]
fn a_stored_account_is_waited_for_instead_of_the_sign_in() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    Bootstrap::open(dir.path())
        .unwrap()
        .insert(&AccountRecord {
            user_id: "@ada:h.test".into(),
            homeserver: "https://h.test".into(),
            db_dir: "accounts/ada".into(),
            protection: Protection::SecretStore,
            backend: Some("memory".into()),
            argon2_salt: None,
            argon2_params: None,
            wrapped_key: None,
            created_at: 1,
        })
        .unwrap();
    let store = Arc::new(HeldStore::default());
    let mut app = open(
        dir.path(),
        SecretStoreChoice::Fixed(store.clone()),
        Some(FixedPrompt::new(None)),
    );
    app.settle();
    assert_eq!(
        app.handle.ui().with_state(|s| s.auth.clone()),
        AuthState::Restoring
    );
    assert!(!app.has_button("Continue"), "{:?}", app.texts());

    store.release();
    app.wait_for("the sign-in after the failed restore", |s| {
        s.has_button("Continue")
    });
    assert_eq!(
        app.auth_error().map(|m| m.id().to_owned()).as_deref(),
        Some("app.key_missing")
    );
}
