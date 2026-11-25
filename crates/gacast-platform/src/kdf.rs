use std::fmt;
use std::str::FromStr;

use argon2::{Algorithm, Argon2, Params, Version};

use crate::harden::SealedBox;

/// Argon2id cost parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfParams {
    /// Memory in KiB.
    pub m_kib: u32,
    /// Passes over memory.
    pub t: u32,
    /// Lanes.
    pub p: u32,
}

impl Default for KdfParams {
    fn default() -> Self {
        Self {
            m_kib: 65536,
            t: 3,
            p: 1,
        }
    }
}

/// Error from parsing a [`KdfParams`] string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KdfParamsParseError(String);

impl fmt::Display for KdfParamsParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid kdf params: {}", self.0)
    }
}

impl std::error::Error for KdfParamsParseError {}

/// Form: `argon2id:m=65536,t=3,p=1`.
impl fmt::Display for KdfParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "argon2id:m={},t={},p={}", self.m_kib, self.t, self.p)
    }
}

/// Upper bounds on parsed Argon2id parameters so a tampered bootstrap database cannot trigger
/// an out-of-memory allocation or multi-minute stall.
const MAX_M_KIB: u32 = 1024 * 1024; // 1 GiB
const MAX_T: u32 = 100;
const MAX_P: u32 = 16;

impl FromStr for KdfParams {
    type Err = KdfParamsParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = |m: &str| KdfParamsParseError(m.to_owned());
        let rest = s
            .strip_prefix("argon2id:")
            .ok_or_else(|| err("missing argon2id: prefix"))?;
        let mut parts = rest.split(',');
        let mut field = |key: &str| -> Result<u32, KdfParamsParseError> {
            parts
                .next()
                .and_then(|p| p.strip_prefix(key))
                .and_then(|p| p.strip_prefix('='))
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| err(&format!("bad or missing {key}")))
        };
        let m_kib = field("m")?;
        let t = field("t")?;
        let p = field("p")?;
        if parts.next().is_some() {
            return Err(err("trailing fields"));
        }
        if m_kib > MAX_M_KIB || t > MAX_T || p > MAX_P {
            return Err(err("kdf parameters exceed safety bounds"));
        }
        Params::new(m_kib, t, p, Some(32)).map_err(|e| KdfParamsParseError(e.to_string()))?;
        Ok(Self { m_kib, t, p })
    }
}

/// Derives a 32 byte key from a passphrase with Argon2id (version 0x13). The key lives in
/// sealed memory: guard pages, locked into RAM, zeroized on drop.
///
/// # Panics
/// If `params` are out of range for Argon2. Params from `FromStr` and
/// `Default` are always valid.
pub fn derive_key(passphrase: &str, salt: &[u8; 16], params: &KdfParams) -> SealedBox<[u8; 32]> {
    let p = Params::new(params.m_kib, params.t, params.p, Some(32))
        .expect("KdfParams out of range for Argon2");
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, p);
    let mut out = SealedBox::new([0u8; 32]);
    argon
        .hash_password_into(passphrase.as_bytes(), salt, &mut *out)
        .expect("Argon2 with a 16 byte salt and 32 byte output cannot fail");
    out
}

/// A fresh random salt from the OS CSPRNG.
pub fn new_salt() -> [u8; 16] {
    let mut s = [0u8; 16];
    getrandom::fill(&mut s).expect("OS random source unavailable");
    s
}

/// A fresh random 32 byte account key from the OS CSPRNG, in sealed memory.
pub fn new_account_key() -> SealedBox<[u8; 32]> {
    let mut k = SealedBox::new([0u8; 32]);
    getrandom::fill(&mut *k).expect("OS random source unavailable");
    k
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_round_trip() {
        let p = KdfParams::default();
        assert_eq!(p.to_string(), "argon2id:m=65536,t=3,p=1");
        assert_eq!(p.to_string().parse::<KdfParams>().unwrap(), p);
        let q = KdfParams {
            m_kib: 8,
            t: 1,
            p: 1,
        };
        assert_eq!(q.to_string().parse::<KdfParams>().unwrap(), q);
    }

    #[test]
    fn params_reject_garbage() {
        for s in [
            "",
            "argon2id:",
            "argon2i:m=8,t=1,p=1",
            "argon2id:m=8,t=1",
            "argon2id:m=8,t=1,p=1,x=2",
            "argon2id:m=0,t=0,p=0",
            "argon2id:m=4000000,t=1,p=1",
            "argon2id:m=8,t=1000,p=1",
            "argon2id:m=8,t=1,p=64",
        ] {
            assert!(s.parse::<KdfParams>().is_err(), "{s}");
        }
    }

    #[test]
    fn the_storage_key_depends_on_passphrase_and_salt_and_allows_the_empty_one() {
        let fast = KdfParams {
            m_kib: 8,
            t: 1,
            p: 1,
        };
        let salt = new_salt();
        let a = derive_key("one", &salt, &fast);
        assert_eq!(*a, *derive_key("one", &salt, &fast));
        assert_ne!(*a, *derive_key("two", &salt, &fast));
        assert_ne!(*a, *derive_key("one", &new_salt(), &fast));
        // Skip derives from the empty passphrase with the stored salt, the same way each start.
        assert_eq!(*derive_key("", &salt, &fast), *derive_key("", &salt, &fast));
        assert_ne!(*derive_key("", &salt, &fast), *a);
    }
}
