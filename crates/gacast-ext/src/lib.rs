//! Runs gacast extensions: sandboxed oximond VMs, one thread each, with capability tables.
//!
//! An extension is a directory with `extension.toml` and Lua sources ([`Manifest`]). The user
//! enables it and grants each capability separately (SOUL rule 4). The host builds one VM per
//! extension with `StandardLibrary::Pure`, on that extension's own thread, and installs a
//! capability table only when it is granted. An ungranted API does not exist in the VM. Lua
//! sources load only from the extension directory ([`sandbox::Sources`]).
//!
//! A watchdog gives every load and every event a 100 ms slice and then sets the VM's interrupt
//! flag. The extension stops with "took longer than 100 ms" and the user can restart it. Known
//! gap: oximond has no memory limit hook, so the 64 MiB cap is not enforced yet. A VM that
//! ignores the interrupt is left behind on its thread, since a thread cannot be killed.
//!
//! Storage and install calls are blocking (GlueSQL and the filesystem). Callers run
//! [`ExtensionHost::start`], [`ExtensionHost::stop`] and [`install`] off the UI thread.
//! Delivering events and draining reports never blocks.

mod host;
pub mod install;
mod manifest;
pub mod sandbox;
mod storage;
mod vm;
mod watchdog;

pub use {
    host::{ExtensionHost, HostEvent, Limits, StartSpec, StorageFactory},
    install::{INSTALL_ID, InstallError, Installed, install, remove, scan},
    manifest::{API_VERSION, MANIFEST_FILE, Manifest, check_id},
    storage::{ExtensionStorage, MAX_KEY_BYTES, MAX_TOTAL_BYTES, MAX_VALUE_BYTES},
    vm::{Grants, IncomingCall, IncomingMessage},
};
