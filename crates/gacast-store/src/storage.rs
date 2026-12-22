//! The app-wide storage key: its settings, the sealed check value and the wrapping of account
//! keys.
//!
//! With no secret store, one storage key protects every account on the machine. The app derives
//! it with Argon2id (in gacast-platform) from the storage passphrase, or from the empty
//! passphrase when the user skipped it. This module holds what is stored around it:
//!
//! - [`StorageSettings`]: the mode, the salt, the Argon2id parameters and the sealed check value,
//!   kept in the bootstrap `app_settings` table.
//! - The check value, an XChaCha20-Poly1305 seal of a fixed string. It tells a wrong passphrase
//!   from a right one without opening an account.
//! - Wrapping: an account's random key sealed under the storage key, stored in the account's
//!   bootstrap row.

use {
    crate::{
        error::{Result, StoreError},
        key::Key,
    },
    chacha20poly1305::{
        KeyInit, XChaCha20Poly1305, XNonce,
        aead::{Aead, Payload},
    },
    std::fmt::Write,
    zeroize::Zeroizing,
};

/// HKDF label of the key that seals the check value and wraps account keys.
const LABEL_WRAP: &str = "gacast/v1/storage-wrap";
const CHECK_PLAINTEXT: &[u8] = b"gacast storage check v1";
const NONCE_LEN: usize = 24;

/// Whether the storage key comes from a passphrase the user types or from the empty one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageMode {
    /// The user set a storage passphrase. Start asks for it.
    Passphrase,
    /// The user skipped it: the key comes from the empty passphrase and start never asks.
    None,
}

impl StorageMode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            StorageMode::Passphrase => "passphrase",
            StorageMode::None => "none",
        }
    }

    pub(crate) fn parse(s: &str) -> Result<Self> {
        match s {
            "passphrase" => Ok(StorageMode::Passphrase),
            "none" => Ok(StorageMode::None),
            other => Err(StoreError::Corrupt(format!(
                "unknown storage mode {other:?}"
            ))),
        }
    }
}

/// What the bootstrap database keeps of the storage key. No secret: the salt and parameters are
/// public, and the check value is sealed under the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageSettings {
    pub mode: StorageMode,
    /// The 16 byte Argon2id salt.
    pub salt: Vec<u8>,
    /// The Argon2id parameters, as gacast-platform prints them.
    pub params: String,
    /// The sealed check value, see [`seal_check`].
    pub check: Vec<u8>,
}

fn cipher(storage: &Key) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(storage.derive(LABEL_WRAP).as_bytes().into())
}

fn seal(storage: &Key, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).expect("OS random source unavailable");
    let ct = cipher(storage)
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| StoreError::Seal)?;
    let mut out = Vec::with_capacity(NONCE_LEN + ct.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

fn unseal(storage: &Key, aad: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    if sealed.len() < NONCE_LEN {
        return Err(StoreError::Unseal);
    }
    let (nonce, ct) = sealed.split_at(NONCE_LEN);
    let nonce = XNonce::try_from(nonce).map_err(|_| StoreError::Unseal)?;
    cipher(storage)
        .decrypt(&nonce, Payload { msg: ct, aad })
        .map(Zeroizing::new)
        .map_err(|_| StoreError::Unseal)
}

/// Seals the fixed check string under `storage`. Store the result in [`StorageSettings::check`].
pub fn seal_check(storage: &Key) -> Result<Vec<u8>> {
    seal(storage, b"check", CHECK_PLAINTEXT)
}

/// True if `check` opens with `storage`: the key came from the right passphrase.
pub fn check_matches(storage: &Key, check: &[u8]) -> bool {
    unseal(storage, b"check", check).is_ok_and(|pt| pt.as_slice() == CHECK_PLAINTEXT)
}

fn wrap_aad(user: &str) -> Vec<u8> {
    let mut aad = b"wrap:".to_vec();
    aad.extend_from_slice(user.as_bytes());
    aad
}

/// Seals an account's key under `storage`. The user id is bound in, so a wrapped key moved to
/// another account's row does not open.
pub fn wrap_key(storage: &Key, user: &str, account_key: &Key) -> Result<Vec<u8>> {
    seal(storage, &wrap_aad(user), account_key.as_bytes())
}

/// Opens a wrapped account key. A wrong storage key is [`StoreError::WrongKey`].
pub fn unwrap_key(storage: &Key, user: &str, wrapped: &[u8]) -> Result<Key> {
    let bytes = unseal(storage, &wrap_aad(user), wrapped).map_err(|e| match e {
        StoreError::Unseal => StoreError::WrongKey,
        other => other,
    })?;
    if bytes.len() != 32 {
        return Err(StoreError::Corrupt(
            "wrapped key has the wrong length".to_owned(),
        ));
    }
    let mut raw = Zeroizing::new([0u8; 32]);
    raw.copy_from_slice(&bytes);
    Ok(Key::from_bytes(*raw))
}

pub(crate) fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        // Writing to a String cannot fail.
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub(crate) fn from_hex(s: &str) -> Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return Err(StoreError::Corrupt(
            "bad hex in storage settings".to_owned(),
        ));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&s[i..i + 2], 16)
                .map_err(|_| StoreError::Corrupt("bad hex in storage settings".to_owned()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_and_unwrap_round_trip() {
        let storage = Key::random();
        let account = Key::random();
        let wrapped = wrap_key(&storage, "@a:x", &account).unwrap();
        assert_ne!(&wrapped[NONCE_LEN..], account.as_bytes().as_slice());
        let back = unwrap_key(&storage, "@a:x", &wrapped).unwrap();
        assert_eq!(back.as_bytes(), account.as_bytes());
    }

    #[test]
    fn a_wrong_storage_key_or_another_user_does_not_unwrap() {
        let storage = Key::random();
        let wrapped = wrap_key(&storage, "@a:x", &Key::random()).unwrap();
        assert!(matches!(
            unwrap_key(&Key::random(), "@a:x", &wrapped),
            Err(StoreError::WrongKey)
        ));
        assert!(matches!(
            unwrap_key(&storage, "@b:x", &wrapped),
            Err(StoreError::WrongKey)
        ));
        assert!(matches!(
            unwrap_key(&storage, "@a:x", &wrapped[..10]),
            Err(StoreError::WrongKey)
        ));
    }

    #[test]
    fn two_wraps_of_one_key_differ() {
        let storage = Key::random();
        let account = Key::random();
        assert_ne!(
            wrap_key(&storage, "@a:x", &account).unwrap(),
            wrap_key(&storage, "@a:x", &account).unwrap()
        );
    }

    #[test]
    fn the_check_value_tells_keys_apart() {
        let storage = Key::random();
        let check = seal_check(&storage).unwrap();
        assert!(check_matches(&storage, &check));
        assert!(!check_matches(&Key::random(), &check));
        assert!(!check_matches(&storage, &check[..5]));
        // A wrapped key is not a check value.
        let wrapped = wrap_key(&storage, "check", &Key::random()).unwrap();
        assert!(!check_matches(&storage, &wrapped));
    }

    #[test]
    fn hex_round_trips_and_rejects_junk() {
        assert_eq!(
            from_hex(&to_hex(&[0, 1, 254, 255])).unwrap(),
            [0, 1, 254, 255]
        );
        assert!(from_hex("abc").is_err());
        assert!(from_hex("zz").is_err());
    }
}
