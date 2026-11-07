//! Windows Hello through `IUserConsentVerifierInterop`.
//!
//! Desktop apps must use the interop call with the HWND of their window. The window handle comes
//! from the UI after the window opens: call [`set_verify_window`] with it.

use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Security::Credentials::UI::{
    UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
use windows::core::{HSTRING, factory};

use super::{UserVerifier, VerifyError, VerifyMethod};

static WINDOW: AtomicIsize = AtomicIsize::new(0);

/// Tells the Hello check which window owns its dialog. Pass the HWND as an integer.
pub fn set_verify_window(hwnd: isize) {
    WINDOW.store(hwnd, Ordering::Release);
}

/// Windows Hello (face, fingerprint or PIN).
#[derive(Debug, Default)]
pub struct HelloVerifier {
    _private: (),
}

impl HelloVerifier {
    pub fn new() -> Self {
        Self::default()
    }
}

fn failed(e: windows::core::Error) -> VerifyError {
    VerifyError::Failed(gacast_core::Message::with_error("verify.os", e))
}

impl UserVerifier for HelloVerifier {
    fn method(&self) -> Option<VerifyMethod> {
        let availability = UserConsentVerifier::CheckAvailabilityAsync()
            .ok()?
            .join()
            .ok()?;
        (availability == UserConsentVerifierAvailability::Available)
            .then(|| VerifyMethod::new("lock.method.hello"))
    }

    fn verify(&self, reason: &str) -> Result<(), VerifyError> {
        let hwnd = WINDOW.load(Ordering::Acquire);
        if hwnd == 0 {
            return Err(VerifyError::Unavailable("verify.window_not_open".into()));
        }
        let interop =
            factory::<UserConsentVerifier, IUserConsentVerifierInterop>().map_err(failed)?;
        let message = HSTRING::from(reason);
        // SAFETY: `hwnd` came from the UI's own window through `set_verify_window`, and the
        // message outlives the call.
        #[allow(unsafe_code)]
        let op: windows_future::IAsyncOperation<UserConsentVerificationResult> = unsafe {
            interop
                .RequestVerificationForWindowAsync(HWND(hwnd as *mut _), &message)
                .map_err(failed)?
        };
        let result = op.join().map_err(failed)?;
        match result {
            UserConsentVerificationResult::Verified => Ok(()),
            UserConsentVerificationResult::Canceled => Err(VerifyError::Cancelled),
            UserConsentVerificationResult::RetriesExhausted => Err(VerifyError::NoMatch),
            UserConsentVerificationResult::DeviceNotPresent => {
                Err(VerifyError::Unavailable("verify.hello.no_device".into()))
            }
            UserConsentVerificationResult::NotConfiguredForUser => {
                Err(VerifyError::Unavailable("verify.hello.not_set_up".into()))
            }
            UserConsentVerificationResult::DisabledByPolicy => {
                Err(VerifyError::Unavailable("verify.hello.policy".into()))
            }
            UserConsentVerificationResult::DeviceBusy => {
                Err(VerifyError::Failed("verify.hello.busy".into()))
            }
            other => Err(VerifyError::Failed(
                gacast_core::Message::new("verify.hello.returned")
                    .with("code", other.0.to_string()),
            )),
        }
    }
}
