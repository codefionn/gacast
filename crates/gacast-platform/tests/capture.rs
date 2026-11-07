//! The PipeWire capture path against a private PipeWire daemon.
//!
//! The test starts its own `pipewire` in a temporary runtime directory and a
//! `gst-launch-1.0 videotestsrc ! pipewiresink` node that paints red. It connects the
//! capture stream to that daemon through its socket, so no portal, no consent dialog, no
//! real camera and no real screen is involved. Both processes are killed and reaped when
//! the test ends, pass or fail.
#![cfg(target_os = "linux")]

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use gacast_media::FrameProbe;
use gacast_platform::{PipeWireTarget, open_pipewire_fd, open_pipewire_socket, pipewire_cameras};

const CONF: &str = r#"
context.properties = {
    core.daemon = true
    core.name   = pipewire-gacast
}
context.spa-libs = {
    support.* = support/libspa-support
}
context.modules = [
    { name = libpipewire-module-protocol-native }
    { name = libpipewire-module-client-node }
    { name = libpipewire-module-access }
    { name = libpipewire-module-metadata }
    { name = libpipewire-module-adapter }
    { name = libpipewire-module-link-factory }
    { name = libpipewire-module-spa-node-factory }
]
# Something has to drive the graph. A real setup gets this from its session manager.
context.objects = [
    { factory = spa-node-factory
        args = {
            factory.name = support.node.driver
            node.name    = Dummy-Driver
            priority.driver = 20000
        }
    }
]
"#;

/// A private PipeWire daemon and the processes that talk to it. Drop stops them all.
struct Daemon {
    dir: PathBuf,
    children: Vec<Child>,
}

impl Daemon {
    fn cmd(&self, program: &str) -> Command {
        let mut c = Command::new(program);
        c.env("XDG_RUNTIME_DIR", &self.dir)
            .env("PIPEWIRE_RUNTIME_DIR", &self.dir)
            .env("PIPEWIRE_REMOTE", "pipewire-gacast")
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .stdin(Stdio::null());
        c
    }

    fn start() -> Self {
        // One directory per daemon, because the tests of this file run in parallel.
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("gacast-pw-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let conf = dir.join("pw.conf");
        std::fs::write(&conf, CONF).unwrap();
        let mut d = Daemon {
            dir,
            children: Vec::new(),
        };
        let pw = d
            .cmd("pipewire")
            .arg("-c")
            .arg(&conf)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("pipewire must be installed to run this test");
        d.children.push(pw);
        wait_for("the private daemon's socket", || d.socket().exists());
        d
    }

    fn socket(&self) -> PathBuf {
        self.dir.join("pipewire-gacast")
    }

    fn spawn_red_camera(&mut self) {
        self.spawn_red_source("media.class=Video/Source,node.name=gacast-test");
    }

    /// A red test source with these stream properties.
    fn spawn_red_source(&mut self, props: &str) {
        let child = self
            .cmd("gst-launch-1.0")
            .args([
                "-q",
                "videotestsrc",
                "is-live=true",
                "pattern=solid-color",
                "foreground-color=0xffff0000",
                "!",
                "video/x-raw,format=BGRx,width=160,height=120,framerate=15/1",
                "!",
                "pipewiresink",
                &format!("stream-properties=props,{props}"),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("gst-launch-1.0 with the pipewire plugin must be installed");
        self.children.push(child);
    }

    /// The port names `pw-link` lists, for `-o` (outputs) or `-i` (inputs).
    fn ports(&self, flag: &str) -> Vec<String> {
        let out = self
            .cmd("pw-link")
            .arg(flag)
            .stderr(Stdio::null())
            .output()
            .expect("pw-link must be installed to run this test");
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .collect()
    }

    fn port(&self, flag: &str, node: &str) -> Option<String> {
        self.ports(flag)
            .into_iter()
            .find(|p| p.starts_with(&format!("{node}:")))
    }

    /// Kills every child and returns their pids.
    fn stop(&mut self) -> Vec<u32> {
        let mut pids = Vec::new();
        // Newest first: the camera before the daemon it talks to.
        while let Some(mut c) = self.children.pop() {
            pids.push(c.id());
            let _ = c.kill();
            let _ = c.wait();
        }
        pids
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.stop();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(15);
    while Instant::now() < until {
        if ready() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

#[test]
fn frames_arrive_from_a_private_pipewire_daemon() {
    let mut daemon = Daemon::start();
    daemon.spawn_red_camera();
    wait_for("the test camera's output port", || {
        daemon.port("-o", "gacast-test").is_some()
    });

    let fd = UnixStream::connect(daemon.socket()).unwrap().into();
    let mut source = open_pipewire_fd(fd, None, PipeWireTarget::Camera).expect("connects");

    // There is no session manager in this private daemon, so link the two nodes by hand.
    wait_for("the capture stream's input port", || {
        daemon.port("-i", "gacast-capture").is_some()
    });
    let out = daemon.port("-o", "gacast-test").unwrap();
    let inp = daemon.port("-i", "gacast-capture").unwrap();
    let status = daemon.cmd("pw-link").arg(&out).arg(&inp).status().unwrap();
    assert!(status.success(), "pw-link {out} {inp}");

    let probe = FrameProbe::new();
    wait_for("three frames", || {
        probe.pump(source.as_mut());
        probe.count() >= 3
    });
    let frame = probe.last().unwrap();
    assert_eq!((frame.width, frame.height), (160, 120));
    // The camera sends BGRx. Red has to come out as red, so the channel order is right.
    assert_eq!(probe.dominant_colour(), Some([255, 0, 0, 255]));

    // Dropping the source stops the capture thread, and no process outlives the test.
    drop(source);
    let pids = daemon.stop();
    assert_eq!(pids.len(), 2);
    assert!(pids.iter().all(|p| !alive(*p)), "a child is still running");
}

#[test]
fn a_dead_socket_is_an_error_not_a_hang() {
    // A socket pair whose far end closes at once: no PipeWire daemon talks on it.
    let (a, b) = UnixStream::pair().unwrap();
    drop(b);
    let start = Instant::now();
    let result = open_pipewire_fd(a.into(), None, PipeWireTarget::Screen);
    // Either the connect fails, or the stream starts and the loop ends by itself. Neither
    // may block the caller for long.
    assert!(start.elapsed() < Duration::from_secs(10));
    // A connect that fails is the error. A stream that did start must end by itself and say
    // so, instead of staying "live" with no frames for ever.
    if let Ok(source) = result {
        wait_for("the source on a dead socket to end", || {
            source.ended().is_some()
        });
    }
}

#[test]
fn killing_the_daemon_ends_the_source() {
    let mut daemon = Daemon::start();
    daemon.spawn_red_camera();
    wait_for("the test camera's output port", || {
        daemon.port("-o", "gacast-test").is_some()
    });
    let fd = UnixStream::connect(daemon.socket()).unwrap().into();
    let mut source = open_pipewire_fd(fd, None, PipeWireTarget::Camera).expect("connects");
    wait_for("the capture stream's input port", || {
        daemon.port("-i", "gacast-capture").is_some()
    });
    let out = daemon.port("-o", "gacast-test").unwrap();
    let inp = daemon.port("-i", "gacast-capture").unwrap();
    assert!(
        daemon
            .cmd("pw-link")
            .arg(&out)
            .arg(&inp)
            .status()
            .unwrap()
            .success()
    );
    let probe = FrameProbe::new();
    wait_for("a frame", || {
        probe.pump(source.as_mut());
        probe.count() >= 1
    });
    assert_eq!(source.ended(), None, "a running capture has not ended");

    daemon.stop();
    wait_for("the source to report the end", || source.ended().is_some());
    assert!(source.poll().is_none() || source.ended().is_some());
}

// Without a portal the camera comes from the daemon itself: listed by its node, opened by
// name through the daemon's socket.
#[test]
fn without_a_portal_cameras_are_listed_and_opened_on_the_daemon() {
    let mut daemon = Daemon::start();
    daemon.spawn_red_source(
        "media.class=Video/Source,media.role=Camera,node.name=gacast-test,\
         node.description=Red-Cam",
    );
    // Another app's video output: a video source, but no camera.
    daemon.spawn_red_source("media.class=Video/Source,node.name=gacast-other");
    wait_for("both test sources", || {
        daemon.port("-o", "gacast-test").is_some() && daemon.port("-o", "gacast-other").is_some()
    });

    let socket = daemon.socket();
    let cameras = pipewire_cameras(Some(&socket)).expect("lists");
    let listed: Vec<_> = cameras
        .iter()
        .map(|c| (c.id.as_str(), c.name.as_str()))
        .collect();
    assert_eq!(listed, [("pipewire:gacast-test", "Red-Cam")]);

    let mut source =
        open_pipewire_socket(Some(&socket), Some("gacast-test"), PipeWireTarget::Camera)
            .expect("connects");
    // No session manager here either: link by hand, as `target.object` would.
    wait_for("the capture stream's input port", || {
        daemon.port("-i", "gacast-capture").is_some()
    });
    let out = daemon.port("-o", "gacast-test").unwrap();
    let inp = daemon.port("-i", "gacast-capture").unwrap();
    assert!(
        daemon
            .cmd("pw-link")
            .arg(&out)
            .arg(&inp)
            .status()
            .unwrap()
            .success()
    );
    let probe = FrameProbe::new();
    wait_for("three frames", || {
        probe.pump(source.as_mut());
        probe.count() >= 3
    });
    assert_eq!(probe.dominant_colour(), Some([255, 0, 0, 255]));
    drop(source);
    let pids = daemon.stop();
    assert!(pids.iter().all(|p| !alive(*p)), "a child is still running");
}

#[test]
fn listing_cameras_on_a_missing_socket_is_an_error_not_a_hang() {
    let dir = std::env::temp_dir().join(format!("gacast-pw-none-{}", std::process::id()));
    let start = Instant::now();
    assert!(pipewire_cameras(Some(&dir.join("no-such-socket"))).is_err());
    assert!(start.elapsed() < Duration::from_secs(10));
}
