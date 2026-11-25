//! Proving who is at the keyboard, for the app lock.
//!
//! [`UserVerifier`] is the strongest local check the platform offers: Windows Hello, Touch ID or
//! the Mac login password, or a fingerprint through fprintd on Linux. The check only answers yes
//! or no. It releases no key, so it hides the app and nothing more. [`system_verifier`] picks the
//! one for this OS, and [`NoVerifier`] stands in when there is none.
//!
//! When no platform check exists, the app falls back to a lock passphrase. This module hashes it
//! with Argon2id into a PHC string ([`hash_lock_passphrase`]) and checks a try against that
//! string ([`verify_lock_passphrase`]). The hash is a separate thing from the key path in
//! `kdf.rs`.

use std::fmt;
use std::sync::Arc;

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use zeroize::Zeroizing;

#[cfg(target_os = "linux")]
mod fprint;
#[cfg(target_os = "windows")]
mod hello;
#[cfg(target_os = "macos")]
mod local_auth;

#[cfg(target_os = "linux")]
pub use fprint::FprintVerifier;
#[cfg(target_os = "windows")]
pub use hello::HelloVerifier;
#[cfg(target_os = "macos")]
pub use local_auth::LocalAuthVerifier;

/// What the user does to unlock, as one short name for the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyMethod {
    /// The message of the method: `lock.method.hello`, `lock.method.touch_id` or
    /// `lock.method.fingerprint`.
    pub name: gacast_core::Message,
}

impl VerifyMethod {
    pub fn new(name: impl Into<gacast_core::Message>) -> Self {
        Self { name: name.into() }
    }
}

/// Why a check did not pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    /// The user dismissed the check.
    Cancelled,
    /// The check ran and the user did not match.
    NoMatch,
    /// The check cannot run here, for example no reader or nothing enrolled.
    Unavailable(gacast_core::Message),
    /// The check broke for another reason.
    Failed(gacast_core::Message),
}

impl VerifyError {
    /// The error as a message for the user. A check that did not match or was cancelled names
    /// no method here: the app words those with the method's name.
    #[must_use]
    pub fn message(&self) -> gacast_core::Message {
        match self {
            Self::Cancelled => gacast_core::Message::new("verify.cancelled"),
            Self::NoMatch => gacast_core::Message::new("verify.no_match"),
            Self::Unavailable(m) | Self::Failed(m) => m.clone(),
        }
    }
}

impl fmt::Display for VerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("the check was cancelled"),
            Self::NoMatch => f.write_str("it did not match"),
            Self::Unavailable(why) | Self::Failed(why) => f.write_str(&why.describe()),
        }
    }
}

impl std::error::Error for VerifyError {}

/// A local check that the person at the keyboard is the device owner.
pub trait UserVerifier: Send + Sync {
    /// The check this platform offers right now, or `None` when there is none.
    fn method(&self) -> Option<VerifyMethod>;
    /// Runs the check and blocks until it ends. `reason` is shown by the OS where it has a place
    /// for it. Call this off the UI thread.
    fn verify(&self, reason: &str) -> Result<(), VerifyError>;
}

/// Tells the Windows Hello check which window owns its dialog (an HWND as an integer). It does
/// nothing on other systems, so the app can call it without a `cfg` of its own.
pub fn set_verify_window(hwnd: isize) {
    #[cfg(target_os = "windows")]
    hello::set_verify_window(hwnd);
    #[cfg(not(target_os = "windows"))]
    let _ = hwnd;
}

/// The verifier for this OS.
pub fn system_verifier() -> Arc<dyn UserVerifier> {
    #[cfg(target_os = "windows")]
    return Arc::new(HelloVerifier::new());
    #[cfg(target_os = "macos")]
    return Arc::new(LocalAuthVerifier::new());
    #[cfg(target_os = "linux")]
    return match FprintVerifier::on_system_bus() {
        Ok(v) => Arc::new(v),
        Err(e) => {
            log::info!("no fingerprint check: {e}");
            Arc::new(NoVerifier)
        }
    };
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    return Arc::new(NoVerifier);
}

/// A platform with no check. `method()` is `None` and `verify` always says so.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoVerifier;

impl UserVerifier for NoVerifier {
    fn method(&self) -> Option<VerifyMethod> {
        None
    }

    fn verify(&self, _reason: &str) -> Result<(), VerifyError> {
        Err(VerifyError::Unavailable("verify.none".into()))
    }
}

/// Hashes the lock passphrase into an Argon2id PHC string with a random salt.
pub fn hash_lock_passphrase(passphrase: Zeroizing<String>) -> Result<String, VerifyError> {
    Argon2::default()
        .hash_password(passphrase.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| VerifyError::Failed(gacast_core::Message::with_error("verify.hash_failed", e)))
}

/// Checks `passphrase` against a PHC string made by [`hash_lock_passphrase`]. A wrong passphrase
/// is [`VerifyError::NoMatch`]. A hash that does not parse or exceeds Argon2 safety bounds is
/// [`VerifyError::Failed`].
pub fn verify_lock_passphrase(
    passphrase: &Zeroizing<String>,
    phc: &str,
) -> Result<(), VerifyError> {
    const MAX_M_KIB: u32 = 1024 * 1024;
    const MAX_T: u32 = 100;
    const MAX_P: u32 = 16;

    let hash = PasswordHash::new(phc).map_err(|e| {
        VerifyError::Failed(gacast_core::Message::with_error(
            "verify.hash_unreadable",
            e,
        ))
    })?;
    if hash.algorithm.as_str() != "argon2id" {
        return Err(VerifyError::Failed(gacast_core::Message::with_error(
            "verify.hash_unreadable",
            "unsupported hash algorithm",
        )));
    }
    let params = argon2::Params::try_from(&hash).map_err(|e| {
        VerifyError::Failed(gacast_core::Message::with_error(
            "verify.hash_unreadable",
            e,
        ))
    })?;
    if params.m_cost() > MAX_M_KIB || params.t_cost() > MAX_T || params.p_cost() > MAX_P {
        return Err(VerifyError::Failed(gacast_core::Message::with_error(
            "verify.hash_unreadable",
            "hash parameters exceed safety bounds",
        )));
    }
    match Argon2::default().verify_password(passphrase.as_bytes(), &hash) {
        Ok(()) => Ok(()),
        Err(argon2::password_hash::Error::PasswordInvalid) => Err(VerifyError::NoMatch),
        Err(e) => Err(VerifyError::Failed(gacast_core::Message::with_error(
            "verify.check_failed",
            e,
        ))),
    }
}

/// A verifier that plays back scripted results and counts calls, for tests.
#[cfg(any(test, feature = "testing"))]
#[derive(Debug)]
pub struct ScriptedVerifier {
    method: Option<VerifyMethod>,
    state: std::sync::Mutex<ScriptState>,
}

#[cfg(any(test, feature = "testing"))]
#[derive(Debug, Default)]
struct ScriptState {
    results: std::collections::VecDeque<Result<(), VerifyError>>,
    reasons: Vec<String>,
}

#[cfg(any(test, feature = "testing"))]
impl ScriptedVerifier {
    /// `results` are returned by successive `verify` calls. When they run out, `verify` fails
    /// with [`VerifyError::Failed`].
    pub fn new(
        method: Option<&'static str>,
        results: impl IntoIterator<Item = Result<(), VerifyError>>,
    ) -> Self {
        Self {
            method: method.map(VerifyMethod::new),
            state: std::sync::Mutex::new(ScriptState {
                results: results.into_iter().collect(),
                reasons: Vec::new(),
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, ScriptState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// How many times `verify` ran.
    pub fn calls(&self) -> usize {
        self.state().reasons.len()
    }

    /// The reason text of every `verify` call.
    pub fn reasons(&self) -> Vec<String> {
        self.state().reasons.clone()
    }
}

#[cfg(any(test, feature = "testing"))]
impl UserVerifier for ScriptedVerifier {
    fn method(&self) -> Option<VerifyMethod> {
        self.method.clone()
    }

    fn verify(&self, reason: &str) -> Result<(), VerifyError> {
        let mut state = self.state();
        state.reasons.push(reason.to_owned());
        state
            .results
            .pop_front()
            .unwrap_or_else(|| Err(VerifyError::Failed("verify.no_result_left".into())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pass(s: &str) -> Zeroizing<String> {
        Zeroizing::new(s.to_owned())
    }

    #[test]
    fn lock_hash_is_argon2id_phc_and_verifies() {
        let hash = hash_lock_passphrase(pass("correct horse")).unwrap();
        assert!(hash.starts_with("$argon2id$v=19$"), "{hash}");
        assert!(!hash.contains("correct horse"));
        assert_eq!(
            verify_lock_passphrase(&pass("correct horse"), &hash),
            Ok(())
        );
        assert_eq!(
            verify_lock_passphrase(&pass("wrong horse"), &hash),
            Err(VerifyError::NoMatch)
        );
        assert_eq!(
            verify_lock_passphrase(&pass(""), &hash),
            Err(VerifyError::NoMatch)
        );
    }

    #[test]
    fn lock_hash_salts_every_hash() {
        let a = hash_lock_passphrase(pass("same")).unwrap();
        let b = hash_lock_passphrase(pass("same")).unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn unreadable_hash_is_a_failure_not_a_mismatch() {
        assert!(matches!(
            verify_lock_passphrase(&pass("x"), "not a phc string"),
            Err(VerifyError::Failed(_))
        ));
        // Huge Argon2 memory cost and non-argon2id algorithms are rejected before running KDF.
        assert!(matches!(
            verify_lock_passphrase(
                &pass("x"),
                "$argon2id$v=19$m=4000000,t=1,p=1$c2FsdHNhbHRzYWx0$aGFzaGhhc2hoYXNoaGFzaA"
            ),
            Err(VerifyError::Failed(_))
        ));
        assert!(matches!(
            verify_lock_passphrase(
                &pass("x"),
                "$argon2d$v=19$m=8,t=1,p=1$c2FsdHNhbHRzYWx0$aGFzaGhhc2hoYXNoaGFzaA"
            ),
            Err(VerifyError::Failed(_))
        ));
    }

    #[test]
    fn set_verify_window_is_callable_everywhere() {
        set_verify_window(0);
    }

    #[test]
    fn no_verifier_has_no_method() {
        assert_eq!(NoVerifier.method(), None);
        assert!(matches!(
            NoVerifier.verify("unlock"),
            Err(VerifyError::Unavailable(_))
        ));
    }

    #[test]
    fn scripted_verifier_plays_results_and_counts() {
        let v = ScriptedVerifier::new(
            Some("lock.method.fingerprint"),
            [Err(VerifyError::NoMatch), Ok(())],
        );
        assert_eq!(
            v.method(),
            Some(VerifyMethod::new("lock.method.fingerprint"))
        );
        assert_eq!(v.verify("a"), Err(VerifyError::NoMatch));
        assert_eq!(v.verify("b"), Ok(()));
        assert!(matches!(v.verify("c"), Err(VerifyError::Failed(_))));
        assert_eq!(v.calls(), 3);
        assert_eq!(v.reasons(), ["a", "b", "c"]);
    }
}
