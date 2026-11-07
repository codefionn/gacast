//! Fingerprint check through fprintd, over D-Bus.
//!
//! The flow is the fprintd one: `GetDefaultDevice` on the manager, `ListEnrolledFingers`,
//! `Claim`, `VerifyStart("any")`, then `VerifyStatus` signals until a result, then `VerifyStop`
//! and `Release`. fprintd says match or no match and releases no key.

use std::time::Duration;

use futures_lite::{StreamExt, future};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedObjectPath;

use super::{UserVerifier, VerifyError, VerifyMethod};

const DEST: &str = "net.reactivated.Fprint";
const MANAGER_PATH: &str = "/net/reactivated/Fprint/Manager";
const MANAGER_IFACE: &str = "net.reactivated.Fprint.Manager";
const DEVICE_IFACE: &str = "net.reactivated.Fprint.Device";

/// Attempts the reader may end with a retry status before the check gives up.
const MAX_RETRIES: u32 = 10;

/// Fingerprint check on a D-Bus connection to fprintd.
///
/// Built on a [`Connection`] it is handed, so tests point it at a private bus.
pub struct FprintVerifier {
    conn: Connection,
    user: String,
    timeout: Duration,
    method_timeout: Duration,
}

/// How long a check waits for a finger before it gives up. fprintd has no limit of its own.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// How long one fprintd method call may take. Every call answers at once when fprintd is
/// healthy, so a call that takes longer means fprintd hung.
const DEFAULT_METHOD_TIMEOUT: Duration = Duration::from_secs(5);

impl FprintVerifier {
    /// Uses the connection for the current user. An empty user name means the caller.
    pub fn new(conn: Connection) -> Self {
        Self::for_user(conn, "")
    }

    pub fn for_user(conn: Connection, user: impl Into<String>) -> Self {
        Self {
            conn,
            user: user.into(),
            timeout: DEFAULT_TIMEOUT,
            method_timeout: DEFAULT_METHOD_TIMEOUT,
        }
    }

    /// Sets how long one check waits for the reader to report. Tests use a short one.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Sets how long one fprintd method call may take (`GetDefaultDevice`, `ListEnrolledFingers`,
    /// `Claim`, `VerifyStart`, `VerifyStop` and `Release`). A hung fprintd then ends the check with
    /// an error instead of blocking it forever.
    #[must_use]
    pub fn with_method_timeout(mut self, timeout: Duration) -> Self {
        self.method_timeout = timeout;
        self
    }

    /// Connects to the system bus, where fprintd lives.
    pub fn on_system_bus() -> Result<Self, VerifyError> {
        let conn = Connection::system().map_err(|e| {
            VerifyError::Unavailable(gacast_core::Message::with_error("verify.no_system_bus", e))
        })?;
        Ok(Self::new(conn))
    }

    fn device(&self) -> Result<Proxy<'static>, VerifyError> {
        let manager = Proxy::new(&self.conn, DEST, MANAGER_PATH, MANAGER_IFACE).map_err(failed)?;
        let path: OwnedObjectPath = call(&manager, "GetDefaultDevice", &(), self.method_timeout)?;
        Proxy::new(&self.conn, DEST, path, DEVICE_IFACE).map_err(failed)
    }

    fn run(&self, dev: &Proxy<'static>) -> Result<(), VerifyError> {
        let mut signals =
            zbus::block_on(dev.inner().receive_signal("VerifyStatus")).map_err(failed)?;
        start(dev, self.method_timeout)?;
        let mut retries = 0;
        loop {
            let timeout = self.timeout;
            let next = zbus::block_on(future::or(async { Some(signals.next().await) }, async {
                async_io::Timer::after(timeout).await;
                None
            }));
            let msg = match next {
                None => return Err(VerifyError::Failed("verify.no_finger".into())),
                Some(None) => {
                    return Err(VerifyError::Unavailable("verify.fprintd_closed".into()));
                }
                Some(Some(msg)) => msg,
            };
            let (status, done): (String, bool) = msg.body().deserialize().map_err(failed)?;
            match status.as_str() {
                "verify-match" => return Ok(()),
                "verify-no-match" => return Err(VerifyError::NoMatch),
                "verify-disconnected" => {
                    return Err(VerifyError::Unavailable(
                        "verify.reader_disconnected".into(),
                    ));
                }
                s if s.starts_with("verify-retry-") => {
                    retries += 1;
                    if retries > MAX_RETRIES {
                        return Err(VerifyError::Failed("verify.reader_cannot_read".into()));
                    }
                    if done {
                        // The reader ended this attempt. Ask for a new one.
                        let _: Result<(), _> = call(dev, "VerifyStop", &(), self.method_timeout);
                        start(dev, self.method_timeout)?;
                    }
                }
                other => {
                    return Err(VerifyError::Failed(
                        gacast_core::Message::new("verify.reader_reported").with("status", other),
                    ));
                }
            }
        }
    }
}

fn start(dev: &Proxy<'static>, timeout: Duration) -> Result<(), VerifyError> {
    call(dev, "VerifyStart", &("any",), timeout)
}

/// One method call that gives up after `timeout`, so a hung fprintd cannot block the check.
fn call<B, R>(
    proxy: &Proxy<'_>,
    method: &'static str,
    body: &B,
    timeout: Duration,
) -> Result<R, VerifyError>
where
    B: zbus::export::serde::ser::Serialize + zbus::zvariant::DynamicType,
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    zbus::block_on(future::or(
        async { proxy.inner().call(method, body).await.map_err(failed) },
        async {
            async_io::Timer::after(timeout).await;
            Err(VerifyError::Failed(
                gacast_core::Message::new("verify.fprintd_timeout")
                    .with("method", method)
                    .with("seconds", timeout.as_secs_f32().to_string()),
            ))
        },
    ))
}

fn failed(e: zbus::Error) -> VerifyError {
    VerifyError::Failed(gacast_core::Message::with_error("verify.os", e))
}

impl UserVerifier for FprintVerifier {
    fn method(&self) -> Option<VerifyMethod> {
        let dev = self.device().ok()?;
        let fingers: Vec<String> = call(
            &dev,
            "ListEnrolledFingers",
            &(self.user.as_str(),),
            self.method_timeout,
        )
        .ok()?;
        (!fingers.is_empty()).then(|| VerifyMethod::new("lock.method.fingerprint"))
    }

    fn verify(&self, _reason: &str) -> Result<(), VerifyError> {
        let dev = self.device().map_err(|e| {
            VerifyError::Unavailable(
                gacast_core::Message::new("verify.no_reader").with("reason", e.message()),
            )
        })?;
        if let Err(e) = call::<_, ()>(&dev, "Claim", &(self.user.as_str(),), self.method_timeout) {
            // A Claim that timed out may still finish later and keep the reader claimed by
            // this connection, which lives as long as the app. Give it back to be sure.
            if let Err(e) = call::<_, ()>(&dev, "Release", &(), self.method_timeout) {
                log::debug!("fprintd Release after a failed Claim: {e}");
            }
            return Err(VerifyError::Unavailable(
                gacast_core::Message::new("verify.reader_busy").with("reason", e.message()),
            ));
        }
        let result = self.run(&dev);
        // Always give the reader back, whatever happened.
        if let Err(e) = call::<_, ()>(&dev, "VerifyStop", &(), self.method_timeout) {
            log::debug!("fprintd VerifyStop: {e}");
        }
        if let Err(e) = call::<_, ()>(&dev, "Release", &(), self.method_timeout) {
            log::warn!("fprintd Release: {e}");
        }
        result
    }
}
