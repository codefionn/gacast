//! `FprintVerifier` against a fake fprintd on a private dbus-daemon bus.
//!
//! Each test starts its own bus and kills it at the end. Nothing here touches the real session
//! or system bus, a real reader or polkit.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use gacast_platform::{FprintVerifier, UserVerifier, VerifyError, VerifyMethod};
use zbus::blocking::{Connection, connection};
use zbus::object_server::SignalEmitter;

/// A private session bus. Drop kills the daemon and reaps it.
struct Bus {
    child: Child,
    address: String,
}

impl Bus {
    fn start() -> Self {
        let mut child = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address"])
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("dbus-daemon must be installed to run this test");
        let mut line = String::new();
        let read = BufReader::new(child.stdout.take().unwrap()).read_line(&mut line);
        let address = line.trim().to_owned();
        if read.is_err() || address.is_empty() {
            let _ = child.kill();
            let _ = child.wait();
            panic!("dbus-daemon printed no address");
        }
        Self { child, address }
    }

    fn connect(&self) -> Connection {
        connection::Builder::address(self.address.as_str())
            .unwrap()
            .build()
            .unwrap()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// What the fake reader does.
struct Script {
    /// `ListEnrolledFingers` result. Empty answers like fprintd does with nothing enrolled.
    fingers: Vec<String>,
    /// One list of `(result, done)` signals per `VerifyStart` call.
    attempts: Vec<Vec<(&'static str, bool)>>,
}

type Calls = Arc<Mutex<Vec<String>>>;

/// The one method call the fake never answers, if any.
type Hang = Option<&'static str>;

/// Never returns when `hang` names `method`: a fprintd that hung.
async fn stall(hang: Hang, method: &str) {
    if hang == Some(method) {
        async_io::Timer::after(std::time::Duration::from_secs(120)).await;
    }
}

struct Manager {
    hang: Hang,
}

#[zbus::interface(name = "net.reactivated.Fprint.Manager")]
impl Manager {
    async fn get_default_device(&self) -> zbus::zvariant::OwnedObjectPath {
        stall(self.hang, "GetDefaultDevice").await;
        zbus::zvariant::OwnedObjectPath::try_from("/net/reactivated/Fprint/Device/0").unwrap()
    }
}

struct Device {
    script: Mutex<Script>,
    calls: Calls,
    hang: Hang,
}

impl Device {
    fn note(&self, call: &str) {
        self.calls.lock().unwrap().push(call.to_owned());
    }
}

#[zbus::interface(name = "net.reactivated.Fprint.Device")]
impl Device {
    async fn list_enrolled_fingers(&self, _user: String) -> zbus::fdo::Result<Vec<String>> {
        self.note("ListEnrolledFingers");
        stall(self.hang, "ListEnrolledFingers").await;
        let fingers = self.script.lock().unwrap().fingers.clone();
        if fingers.is_empty() {
            return Err(zbus::fdo::Error::Failed(
                "net.reactivated.Fprint.Error.NoEnrolledPrints".to_owned(),
            ));
        }
        Ok(fingers)
    }

    async fn claim(&self, _user: String) {
        self.note("Claim");
        stall(self.hang, "Claim").await;
    }

    async fn release(&self) {
        self.note("Release");
        stall(self.hang, "Release").await;
    }

    async fn verify_stop(&self) {
        self.note("VerifyStop");
        stall(self.hang, "VerifyStop").await;
    }

    async fn verify_start(
        &self,
        finger: String,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        self.note(&format!("VerifyStart {finger}"));
        stall(self.hang, "VerifyStart").await;
        let attempt = {
            let mut script = self.script.lock().unwrap();
            if script.attempts.is_empty() {
                Vec::new()
            } else {
                script.attempts.remove(0)
            }
        };
        for (result, done) in attempt {
            Self::verify_status(&emitter, result.to_owned(), done)
                .await
                .unwrap();
        }
    }

    #[zbus(signal)]
    async fn verify_status(
        emitter: &SignalEmitter<'_>,
        result: String,
        done: bool,
    ) -> zbus::Result<()>;
}

/// A bus with the fake fprintd on it, and a verifier connected to it.
struct Rig {
    _bus: Bus,
    _server: Connection,
    calls: Calls,
    verifier: FprintVerifier,
}

fn rig(fingers: &[&str], attempts: Vec<Vec<(&'static str, bool)>>) -> Rig {
    rig_hanging(fingers, attempts, None)
}

/// A rig whose fprintd never answers the method call named `hang`.
fn rig_hanging(fingers: &[&str], attempts: Vec<Vec<(&'static str, bool)>>, hang: Hang) -> Rig {
    let bus = Bus::start();
    let calls: Calls = Arc::default();
    let device = Device {
        script: Mutex::new(Script {
            fingers: fingers.iter().map(|f| (*f).to_owned()).collect(),
            attempts,
        }),
        calls: calls.clone(),
        hang,
    };
    let server = connection::Builder::address(bus.address.as_str())
        .unwrap()
        .name("net.reactivated.Fprint")
        .unwrap()
        .serve_at("/net/reactivated/Fprint/Manager", Manager { hang })
        .unwrap()
        .serve_at("/net/reactivated/Fprint/Device/0", device)
        .unwrap()
        .build()
        .unwrap();
    let verifier = FprintVerifier::new(bus.connect());
    Rig {
        _bus: bus,
        _server: server,
        calls,
        verifier,
    }
}

impl Rig {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    /// The reader was claimed, then stopped and released, in that order, exactly once.
    fn assert_released(&self) {
        let calls = self.calls();
        let claim = calls.iter().position(|c| c == "Claim").expect("Claim ran");
        assert_eq!(
            calls.iter().filter(|c| *c == "Claim").count(),
            1,
            "{calls:?}"
        );
        assert_eq!(
            calls.last().map(String::as_str),
            Some("Release"),
            "{calls:?}"
        );
        assert_eq!(
            calls.iter().filter(|c| *c == "Release").count(),
            1,
            "{calls:?}"
        );
        assert!(
            calls[claim..].iter().any(|c| c == "VerifyStop"),
            "{calls:?}"
        );
    }
}

#[test]
fn silent_reader_times_out_and_releases() {
    let mut rig = rig(&["x"], vec![vec![]]);
    rig.verifier = rig
        .verifier
        .with_timeout(std::time::Duration::from_millis(300));
    let started = std::time::Instant::now();
    assert!(matches!(
        rig.verifier.verify("unlock"),
        Err(VerifyError::Failed(_))
    ));
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    rig.assert_released();
}

const METHOD_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(300);

fn bounded(rig: Rig) -> Rig {
    Rig {
        verifier: rig.verifier.with_method_timeout(METHOD_TIMEOUT),
        ..rig
    }
}

#[test]
fn a_method_call_fprintd_never_answers_ends_verify_with_an_error() {
    for hang in ["GetDefaultDevice", "Claim", "VerifyStart"] {
        let rig = bounded(rig_hanging(
            &["x"],
            vec![vec![("verify-match", true)]],
            Some(hang),
        ));
        let started = std::time::Instant::now();
        let result = rig.verifier.verify("unlock");
        assert!(
            matches!(
                result,
                Err(VerifyError::Failed(_) | VerifyError::Unavailable(_))
            ),
            "{hang}: {result:?}"
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "{hang} took {:?}",
            started.elapsed()
        );
    }
}

// A Claim that timed out may still go through later; the reader must not stay claimed.
#[test]
fn a_hung_claim_is_still_released() {
    let rig = bounded(rig_hanging(
        &["x"],
        vec![vec![("verify-match", true)]],
        Some("Claim"),
    ));
    assert!(rig.verifier.verify("unlock").is_err());
    let calls = rig.calls();
    let claim = calls.iter().position(|c| c == "Claim").expect("Claim ran");
    assert!(
        calls[claim..].iter().any(|c| c == "Release"),
        "no Release after the hung Claim: {calls:?}"
    );
}

#[test]
fn a_hung_list_of_fingers_means_no_method_within_the_timeout() {
    let rig = bounded(rig_hanging(&["x"], vec![], Some("ListEnrolledFingers")));
    let started = std::time::Instant::now();
    assert_eq!(rig.verifier.method(), None);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    let rig = bounded(rig_hanging(&["x"], vec![], Some("GetDefaultDevice")));
    assert_eq!(rig.verifier.method(), None);
}

#[test]
fn a_hung_stop_or_release_does_not_hold_back_the_result() {
    for hang in ["VerifyStop", "Release"] {
        let rig = bounded(rig_hanging(
            &["x"],
            vec![vec![("verify-match", true)]],
            Some(hang),
        ));
        let started = std::time::Instant::now();
        assert_eq!(rig.verifier.verify("unlock"), Ok(()), "{hang}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "{hang} took {:?}",
            started.elapsed()
        );
        // Both are still tried, once each.
        let calls = rig.calls();
        assert!(calls.contains(&"VerifyStop".to_owned()), "{calls:?}");
        assert!(calls.contains(&"Release".to_owned()), "{calls:?}");
    }
}

#[test]
fn match_unlocks_and_releases() {
    let rig = rig(&["right-index-finger"], vec![vec![("verify-match", true)]]);
    assert_eq!(
        rig.verifier.method(),
        Some(VerifyMethod::new("lock.method.fingerprint"))
    );
    assert_eq!(rig.verifier.verify("Unlock gacast"), Ok(()));
    assert!(rig.calls().contains(&"VerifyStart any".to_owned()));
    rig.assert_released();
}

#[test]
fn no_match_is_reported_and_releases() {
    let rig = rig(&["left-thumb"], vec![vec![("verify-no-match", true)]]);
    assert_eq!(
        rig.verifier.verify("Unlock gacast"),
        Err(VerifyError::NoMatch)
    );
    rig.assert_released();
}

#[test]
fn retry_then_match_succeeds() {
    // A retry that does not end the attempt, then a match.
    let rig = rig(
        &["left-thumb"],
        vec![vec![("verify-retry-scan", false), ("verify-match", true)]],
    );
    assert_eq!(rig.verifier.verify("Unlock gacast"), Ok(()));
    rig.assert_released();
}

#[test]
fn retry_that_ends_the_attempt_starts_a_new_one() {
    let rig = rig(
        &["left-thumb"],
        vec![
            vec![("verify-retry-too-short", true)],
            vec![("verify-match", true)],
        ],
    );
    assert_eq!(rig.verifier.verify("Unlock gacast"), Ok(()));
    let starts = rig
        .calls()
        .iter()
        .filter(|c| c.starts_with("VerifyStart"))
        .count();
    assert_eq!(starts, 2);
    rig.assert_released();
}

#[test]
fn disconnected_reader_is_unavailable_and_releases() {
    let rig = rig(&["left-thumb"], vec![vec![("verify-disconnected", true)]]);
    assert!(matches!(
        rig.verifier.verify("Unlock gacast"),
        Err(VerifyError::Unavailable(_))
    ));
    rig.assert_released();
}

#[test]
fn unknown_error_fails_and_releases() {
    let rig = rig(&["left-thumb"], vec![vec![("verify-unknown-error", true)]]);
    assert!(matches!(
        rig.verifier.verify("Unlock gacast"),
        Err(VerifyError::Failed(_))
    ));
    rig.assert_released();
}

#[test]
fn no_enrolled_fingers_means_no_method() {
    let rig = rig(&[], vec![]);
    assert_eq!(rig.verifier.method(), None);
}

#[test]
fn no_fprintd_on_the_bus_means_no_method_and_unavailable() {
    let bus = Bus::start();
    let verifier = FprintVerifier::new(bus.connect());
    assert_eq!(verifier.method(), None);
    assert!(matches!(
        verifier.verify("Unlock gacast"),
        Err(VerifyError::Unavailable(_))
    ));
}
