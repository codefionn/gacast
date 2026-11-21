//! Local storage for gacast: GlueSQL on redb, with every account schema and row sealed.
//! The plain bootstrap file also holds app settings such as the app lock.
//!
//! GlueSQL calls here are blocking. Callers (gacast-app) run them on background tasks, never on
//! the UI thread. The matrix-sdk stores are not part of this crate.

#![deny(clippy::str_to_string)]

mod account;
mod db;
mod error;
mod extension;
mod key;
mod log;
mod sealed;
mod storage;

pub use {
    account::{
        ACCOUNT_FILE, AccountDb, AccountRecord, BOOTSTRAP_FILE, Bootstrap, ExtensionGrant,
        LockSettings, Protection, StoredEchoProfile, StoredVolume, delete_account_data,
    },
    db::{Migration, SealedDb},
    error::{Result, StoreError},
    extension::{EXTENSION_DIR, ExtensionDb, extension_db_path, remove_extension_db},
    gluesql_core::{data::Value, executor::Payload, translate::IntoParamLiteral},
    key::{Key, LABEL_LOOKUP, LABEL_SDK_STORE, LABEL_SEAL, sdk_store_passphrase},
    log::{LOG_FILE, LogDb, LogLine},
    sealed::SealedStorage,
    storage::{StorageMode, StorageSettings, check_matches, seal_check, unwrap_key, wrap_key},
};
