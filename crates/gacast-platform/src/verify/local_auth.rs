//! Touch ID, or the Mac login password, through `LAContext`.
//!
//! The policy is `DeviceOwnerAuthentication`: Touch ID when it is set up, else the password.

use std::sync::mpsc;

use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_foundation::{NSError, NSString};
use objc2_local_authentication::{LAContext, LAError, LAPolicy};

use super::{UserVerifier, VerifyError, VerifyMethod};

/// Local authentication through the macOS LocalAuthentication framework.
#[derive(Debug, Default)]
pub struct LocalAuthVerifier {
    _private: (),
}

impl LocalAuthVerifier {
    pub fn new() -> Self {
        Self::default()
    }
}

fn map_error(error: &NSError) -> VerifyError {
    let code = error.code();
    if code == LAError::UserCancel.0
        || code == LAError::SystemCancel.0
        || code == LAError::AppCancel.0
    {
        VerifyError::Cancelled
    } else if code == LAError::AuthenticationFailed.0 {
        VerifyError::NoMatch
    } else if code == LAError::PasscodeNotSet.0 || code == LAError::BiometryNotAvailable.0 {
        VerifyError::Unavailable(gacast_core::Message::with_error(
            "verify.os",
            error.localizedDescription(),
        ))
    } else {
        VerifyError::Failed(gacast_core::Message::with_error(
            "verify.os",
            error.localizedDescription(),
        ))
    }
}

impl UserVerifier for LocalAuthVerifier {
    fn method(&self) -> Option<VerifyMethod> {
        // SAFETY: a fresh context and a plain policy value.
        #[allow(unsafe_code)]
        let ok = unsafe {
            LAContext::new()
                .canEvaluatePolicy_error(LAPolicy::DeviceOwnerAuthentication)
                .is_ok()
        };
        ok.then(|| VerifyMethod::new("lock.method.touch_id"))
    }

    fn verify(&self, reason: &str) -> Result<(), VerifyError> {
        let (tx, rx) = mpsc::channel();
        let reply = RcBlock::new(move |ok: Bool, error: *mut NSError| {
            let result = if ok.as_bool() {
                Ok(())
            } else {
                // SAFETY: LocalAuthentication passes a valid NSError or null when it says no.
                #[allow(unsafe_code)]
                match unsafe { error.as_ref() } {
                    Some(e) => Err(map_error(e)),
                    None => Err(VerifyError::Failed("verify.check_not_passed".into())),
                }
            };
            let _ = tx.send(result);
        });
        let reason = NSString::from_str(reason);
        // The context must outlive the check: releasing an LAContext invalidates it, and that
        // cancels an evaluation still in progress.
        // SAFETY: creating a fresh LAContext has no preconditions; it is a plain alloc+init.
        #[allow(unsafe_code)]
        let context = unsafe { LAContext::new() };
        // SAFETY: the reply block only sends on a channel, which is Send, and it lives until the
        // reply arrives because this thread waits for it.
        #[allow(unsafe_code)]
        unsafe {
            context.evaluatePolicy_localizedReason_reply(
                LAPolicy::DeviceOwnerAuthentication,
                &reason,
                &reply,
            );
        }
        let result = rx
            .recv()
            .unwrap_or_else(|_| Err(VerifyError::Failed("verify.never_answered".into())));
        drop(context);
        result
    }
}
