//! Reads the real PipeWire daemon's default sink monitor. Ignored by default: it needs a
//! running PipeWire session. Run with `--ignored` on a desktop.
#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gacast_media::FarEnd;
use gacast_platform::PlaybackMonitor;

#[test]
#[ignore = "needs a running PipeWire session"]
fn the_default_sink_monitor_fills_the_far_end() {
    let far = FarEnd::new();
    let live = Arc::new(AtomicBool::new(false));
    let monitor = PlaybackMonitor::start(far.clone(), live.clone());
    let until = Instant::now() + Duration::from_secs(3);
    while !live.load(Ordering::Acquire) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(live.load(Ordering::Acquire), "no samples from the monitor");
    std::thread::sleep(Duration::from_millis(100));
    let mut frames = 0;
    while far.pop_with(|_| {}) {
        frames += 1;
    }
    assert!(frames >= 5, "{frames} frames");
    if let Ok(out) = std::process::Command::new("pw-link").arg("-l").output() {
        let links = String::from_utf8_lossy(&out.stdout);
        let ours: Vec<&str> = links
            .lines()
            .skip_while(|l| !l.contains("gacast-echo-reference"))
            .take(3)
            .collect();
        eprintln!("{}", ours.join("\n"));
    }
    drop(monitor);
    assert!(!live.load(Ordering::Acquire));
}
