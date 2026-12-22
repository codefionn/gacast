//! `DbusNotifier` against a fake portal and a fake notification daemon on a private
//! dbus-daemon bus. Nothing here touches the real session bus.
#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gacast_core::RoomId;
use gacast_platform::{DbusNotifier, DesktopNotification, Notifier};
use zbus::OwnedVariant;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, block_on, connection};

struct Bus {
    child: Child,
    address: String,
    /// Holds the bus config; the daemon reads it at start.
    _config: tempfile::TempDir,
}

/// A session bus with no service directories: `--session` would load the standard ones, and
/// a name nobody owns would then start the real portal or notification daemon.
const CONFIG: &str = r#"<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

impl Bus {
    fn start() -> Self {
        let config = tempfile::tempdir().unwrap();
        let path = config.path().join("bus.conf");
        std::fs::write(&path, CONFIG).unwrap();
        let mut child = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", path.display()))
            .args(["--nofork", "--print-address"])
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("dbus-daemon must be installed to run this test");
        let mut line = String::new();
        let _ = BufReader::new(child.stdout.take().unwrap()).read_line(&mut line);
        let address = line.trim().to_owned();
        assert!(!address.is_empty(), "dbus-daemon printed no address");
        Self {
            child,
            address,
            _config: config,
        }
    }

    fn connect(&self) -> Connection {
        block_on(connection::Builder::address(self.address.as_str()).build()).unwrap()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

type Calls = Arc<Mutex<Vec<String>>>;

struct Daemon {
    calls: Calls,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Daemon {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        _app: String,
        _replaces: u32,
        _icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        _hints: HashMap<String, OwnedVariant>,
        _timeout: i32,
    ) -> u32 {
        let mut calls = self.calls.lock().unwrap();
        calls.push(format!("Notify {summary}|{body}|{}", actions.join(",")));
        calls.len() as u32 + 40
    }

    fn close_notification(&self, id: u32) {
        self.calls.lock().unwrap().push(format!("Close {id}"));
    }

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, key: &str) -> zbus::Result<()>;
}

struct Portal {
    calls: Calls,
}

#[zbus::interface(name = "org.freedesktop.portal.Notification")]
impl Portal {
    fn add_notification(&self, id: String, n: HashMap<String, OwnedVariant>) {
        let text = |k: &str| {
            n.get(k)
                .and_then(|v| String::try_from(v.try_clone().unwrap()).ok())
                .unwrap_or_default()
        };
        self.calls.lock().unwrap().push(format!(
            "Add {id} {}|{}|{}",
            text("title"),
            text("body"),
            text("default-action")
        ));
    }

    fn remove_notification(&self, id: String) {
        self.calls.lock().unwrap().push(format!("Remove {id}"));
    }

    #[zbus(signal)]
    async fn action_invoked(
        emitter: &SignalEmitter<'_>,
        id: &str,
        action: &str,
        parameter: Vec<zbus::Variant<'_>>,
    ) -> zbus::Result<()>;
}

fn note(room: &str, body: Option<&str>) -> DesktopNotification {
    DesktopNotification {
        room: RoomId::new(room).unwrap(),
        title: "Bob".into(),
        body: body.map(str::to_owned),
    }
}

fn wait_until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn clicks(n: &DbusNotifier) -> Arc<Mutex<Vec<RoomId>>> {
    let clicked = Arc::new(Mutex::new(Vec::new()));
    n.on_click({
        let clicked = clicked.clone();
        Arc::new(move |room| clicked.lock().unwrap().push(room))
    });
    clicked
}

#[test]
fn without_a_portal_the_daemon_shows_closes_and_reports_clicks() {
    let bus = Bus::start();
    let calls: Calls = Arc::default();
    let server = block_on(
        connection::Builder::address(bus.address.as_str())
            .name("org.freedesktop.Notifications")
            .serve_at(
                "/org/freedesktop/Notifications",
                Daemon {
                    calls: calls.clone(),
                },
            )
            .build(),
    )
    .unwrap();
    let notifier = DbusNotifier::on_connection(bus.connect());
    let clicked = clicks(&notifier);
    let a = notifier.show(&note("!a:x", Some("hi"))).unwrap();
    let _b = notifier.show(&note("!b:x", None)).unwrap();
    assert_eq!(
        calls.lock().unwrap()[..2],
        [
            "Notify Bob|hi|default,".to_owned(),
            "Notify Bob||default,".to_owned()
        ]
    );
    // The listener subscribes on its own thread: give it a moment, then click the second.
    std::thread::sleep(Duration::from_millis(300));
    let emitter = block_on(
        server
            .object_server()
            .interface::<_, Daemon>("/org/freedesktop/Notifications"),
    )
    .unwrap();
    zbus::block_on(Daemon::action_invoked(
        emitter.signal_emitter(),
        42,
        "default",
    ))
    .unwrap();
    wait_until("the click", || !clicked.lock().unwrap().is_empty());
    assert_eq!(*clicked.lock().unwrap(), vec![RoomId::new("!b:x").unwrap()]);
    notifier.close(a);
    wait_until("the close", || {
        calls.lock().unwrap().iter().any(|c| c == "Close 41")
    });
}

#[test]
fn the_portal_comes_first_and_reports_clicks() {
    let bus = Bus::start();
    let calls: Calls = Arc::default();
    let server = block_on(
        connection::Builder::address(bus.address.as_str())
            .name("org.freedesktop.portal.Desktop")
            .serve_at(
                "/org/freedesktop/portal/desktop",
                Portal {
                    calls: calls.clone(),
                },
            )
            .build(),
    )
    .unwrap();
    let notifier = DbusNotifier::on_connection(bus.connect());
    let clicked = clicks(&notifier);
    let a = notifier.show(&note("!a:x", Some("hi"))).unwrap();
    assert_eq!(
        calls.lock().unwrap()[..],
        [format!("Add gacast-{} Bob|hi|default", a.0)]
    );
    std::thread::sleep(Duration::from_millis(300));
    let emitter = block_on(
        server
            .object_server()
            .interface::<_, Portal>("/org/freedesktop/portal/desktop"),
    )
    .unwrap();
    let id = format!("gacast-{}", a.0);
    zbus::block_on(Portal::action_invoked(
        emitter.signal_emitter(),
        &id,
        "default",
        vec![],
    ))
    .unwrap();
    wait_until("the click", || !clicked.lock().unwrap().is_empty());
    assert_eq!(*clicked.lock().unwrap(), vec![RoomId::new("!a:x").unwrap()]);
    notifier.close(a);
    wait_until("the remove", || {
        calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| *c == format!("Remove {id}"))
    });
}

#[test]
fn with_no_service_show_fails() {
    let bus = Bus::start();
    let notifier = DbusNotifier::on_connection(bus.connect());
    assert!(notifier.show(&note("!a:x", None)).is_err());
}
