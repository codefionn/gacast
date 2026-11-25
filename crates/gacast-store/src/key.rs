//! Master key and HKDF subkeys.

use {
    chacha20poly1305::aead::{OsRng, rand_core::RngCore},
    hkdf::Hkdf,
    sha2::Sha256,
    std::fmt::{self, Write},
    zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing},
};

/// HKDF label of the key handed to the matrix-sdk store.
pub const LABEL_SDK_STORE: &str = "gacast/v1/sdk-store";
/// HKDF label of the key that seals schemas and rows.
pub const LABEL_SEAL: &str = "gacast/v1/seal";
/// HKDF label of the key that hashes table names and row keys.
pub const LABEL_LOOKUP: &str = "gacast/v1/lookup";
/// HKDF label of the key that seals an account's log database.
pub const LABEL_LOG: &str = "gacast/v1/log";

/// A 32 byte secret. Zeroed on drop. `Debug` never prints the bytes.
pub struct Key([u8; 32]);

impl Key {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// A fresh key from the operating system's CSPRNG.
    pub fn random() -> Self {
        let mut bytes = [0u8; 32];
        OsRng.fill_bytes(&mut bytes);
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// HKDF-SHA256 subkey under `label`.
    pub fn derive(&self, label: &str) -> Key {
        let hk = Hkdf::<Sha256>::new(None, &self.0);
        let mut out = [0u8; 32];
        // 32 bytes is far below the HKDF-SHA256 limit, so this cannot fail.
        hk.expand(label.as_bytes(), &mut out)
            .expect("32 byte HKDF output is valid");
        Key(out)
    }

    pub fn sdk_store(&self) -> Key {
        self.derive(LABEL_SDK_STORE)
    }

    pub fn seal(&self) -> Key {
        self.derive(LABEL_SEAL)
    }

    pub fn lookup(&self) -> Key {
        self.derive(LABEL_LOOKUP)
    }

    /// Domain-separated key for an account's sealed log database.
    pub fn log(&self) -> Key {
        self.derive(LABEL_LOG)
    }

    /// Domain-separated key for one extension's sealed database. Swapping two extension
    /// database files on disk will fail decryption.
    pub fn extension(&self, id: &str) -> Key {
        self.derive(&format!("gacast/v1/ext/{id}"))
    }
}

impl Zeroize for Key {
    fn zeroize(&mut self) {
        self.0.zeroize();
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for Key {}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(<redacted>)")
    }
}

/// The passphrase for the matrix-sdk SQLite store: hex of the sdk-store subkey.
pub fn sdk_store_passphrase(key: &Key) -> Zeroizing<String> {
    let sub = key.sdk_store();
    let mut out = Zeroizing::new(String::with_capacity(64));
    for b in sub.as_bytes() {
        // Writing to a String cannot fail, and capacity is preset so no realloc copies it.
        let _ = write!(out, "{b:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subkeys_differ_and_are_deterministic() {
        let k = Key::from_bytes([7; 32]);
        let (a, b, c) = (k.sdk_store(), k.seal(), k.lookup());
        assert_ne!(a.as_bytes(), b.as_bytes());
        assert_ne!(a.as_bytes(), c.as_bytes());
        assert_ne!(b.as_bytes(), c.as_bytes());
        assert_ne!(a.as_bytes(), k.as_bytes());
        assert_eq!(
            a.as_bytes(),
            Key::from_bytes([7; 32]).sdk_store().as_bytes()
        );
        assert_eq!(b.as_bytes(), Key::from_bytes([7; 32]).seal().as_bytes());
        assert_eq!(c.as_bytes(), Key::from_bytes([7; 32]).lookup().as_bytes());
        assert_ne!(Key::from_bytes([8; 32]).seal().as_bytes(), b.as_bytes());
    }

    #[test]
    fn debug_hides_bytes() {
        let k = Key::from_bytes([0xab; 32]);
        let s = format!("{k:?}");
        assert!(!s.contains("ab") && !s.contains("171"));
        assert_eq!(s, "Key(<redacted>)");
    }

    #[test]
    fn zeroizes() {
        fn assert_zod<T: ZeroizeOnDrop>() {}
        assert_zod::<Key>();
        let mut k = Key::from_bytes([9; 32]);
        k.zeroize();
        assert_eq!(k.as_bytes(), &[0u8; 32]);
    }

    #[test]
    fn passphrase_is_hex_of_sdk_subkey() {
        let k = Key::from_bytes([1; 32]);
        let p = sdk_store_passphrase(&k);
        assert_eq!(p.len(), 64);
        assert!(p.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(&*p, &*sdk_store_passphrase(&Key::from_bytes([1; 32])));
        assert!(p.starts_with(&format!("{:02x}", k.sdk_store().as_bytes()[0])));
    }
}
