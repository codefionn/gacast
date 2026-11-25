//! The `storage` capability: a small string store with hard limits.
//!
//! The backend is the extension's own sealed database (one file per extension and account), so
//! the limits protect disk use, not isolation. Reads and writes are blocking and happen on the
//! extension's own thread, never on the UI thread.

use std::collections::BTreeMap;

pub const MAX_KEY_BYTES: usize = 256;
pub const MAX_VALUE_BYTES: usize = 64 * 1024;
pub const MAX_TOTAL_BYTES: usize = 1024 * 1024;
/// Maximum number of distinct keys per extension database (bounds per-row AEAD/B-tree overhead).
pub const MAX_KEYS: usize = 2048;

/// Where one extension keeps its values. [`gacast_store::ExtensionDb`] is the real one.
pub trait ExtensionStorage {
    /// Every stored pair, read once when the extension starts.
    fn entries(&mut self) -> Result<Vec<(String, String)>, String>;
    fn get(&mut self, key: &str) -> Result<Option<String>, String>;
    fn set(&mut self, key: &str, value: &str) -> Result<(), String>;
    fn remove(&mut self, key: &str) -> Result<(), String>;
}

impl ExtensionStorage for gacast_store::ExtensionDb {
    fn entries(&mut self) -> Result<Vec<(String, String)>, String> {
        Self::entries(self).map_err(|e| e.to_string())
    }
    fn get(&mut self, key: &str) -> Result<Option<String>, String> {
        Self::get(self, key).map_err(|e| e.to_string())
    }
    fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        Self::set(self, key, value).map_err(|e| e.to_string())
    }
    fn remove(&mut self, key: &str) -> Result<(), String> {
        Self::remove(self, key).map_err(|e| e.to_string())
    }
}

/// A backend plus the size bookkeeping that enforces the limits.
pub(crate) struct Limited {
    backend: Box<dyn ExtensionStorage>,
    /// Bytes per key (key plus value), so a total never needs a scan.
    sizes: BTreeMap<String, usize>,
    total: usize,
}

impl Limited {
    pub(crate) fn open(mut backend: Box<dyn ExtensionStorage>) -> Result<Self, String> {
        let mut sizes = BTreeMap::new();
        let mut total = 0;
        for (k, v) in backend.entries()? {
            total += k.len() + v.len();
            sizes.insert(k.clone(), k.len() + v.len());
        }
        Ok(Self {
            backend,
            sizes,
            total,
        })
    }

    pub(crate) fn get(&mut self, key: &str) -> Result<Option<String>, String> {
        check_key(key)?;
        if !self.sizes.contains_key(key) {
            return Ok(None);
        }
        self.backend.get(key)
    }

    pub(crate) fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        check_key(key)?;
        if value.len() > MAX_VALUE_BYTES {
            return Err(format!(
                "value is larger than {} KiB",
                MAX_VALUE_BYTES / 1024
            ));
        }
        let new = key.len() + value.len();
        let old = self.sizes.get(key).copied().unwrap_or(0);
        if !self.sizes.contains_key(key) && self.sizes.len() >= MAX_KEYS {
            return Err(format!("storage is full: at most {MAX_KEYS} keys"));
        }
        if self.total - old + new > MAX_TOTAL_BYTES {
            return Err(format!(
                "storage is full: the limit is {} MiB in total",
                MAX_TOTAL_BYTES / (1024 * 1024)
            ));
        }
        self.backend.set(key, value)?;
        self.sizes.insert(key.to_owned(), new);
        self.total = self.total - old + new;
        Ok(())
    }

    pub(crate) fn remove(&mut self, key: &str) -> Result<(), String> {
        check_key(key)?;
        if let Some(old) = self.sizes.get(key).copied() {
            self.backend.remove(key)?;
            self.sizes.remove(key);
            self.total -= old;
        }
        Ok(())
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = &str> {
        self.sizes.keys().map(String::as_str)
    }
}

fn check_key(key: &str) -> Result<(), String> {
    if key.is_empty() {
        Err("key is empty".to_owned())
    } else if key.len() > MAX_KEY_BYTES {
        Err(format!("key is longer than {MAX_KEY_BYTES} bytes"))
    } else {
        Ok(())
    }
}
