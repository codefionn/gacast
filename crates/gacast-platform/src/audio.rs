//! Which microphone and speakers the system uses by default, named as the devices
//! themselves.
//!
//! On Linux cpal lists the sound server as devices of its own ("default", "pipewire",
//! "pulse"), and its default device is called "default" whatever plays behind it. Those
//! names say nothing about the speakers in the room, so on Linux the defaults come from
//! PipeWire: the description of its default sink and source. On Windows and macOS cpal's
//! default device already carries the device's own name.
//!
//! Changes come from PipeWire's metadata on Linux and from the audio endpoint service on
//! Windows (see [`windows`]). Elsewhere a watch looks again every two seconds.
//!
//! PipeWire moves a stream that plays on the default to the new default. A stream on
//! Windows or macOS stays on the device it opened, so there the app opens the new default
//! itself ([`default_streams_follow`]).

#[cfg(target_os = "windows")]
mod windows;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// The devices the system uses by default, by name. `None` when there is none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioDefaults {
    pub input: Option<String>,
    pub output: Option<String>,
}

impl AudioDefaults {
    /// Fills what is missing with cpal's names for the default devices.
    fn or_cpal(self) -> Self {
        Self {
            input: self.input.or_else(gacast_media::default_input_name),
            output: self.output.or_else(gacast_media::default_output_name),
        }
    }
}

/// Names in cpal's device lists that are no device of their own: they play to and record
/// from whatever the system uses by default at the time.
pub fn default_device_aliases() -> &'static [&'static str] {
    if cfg!(target_os = "linux") {
        &["default", "pipewire", "pulse"]
    } else {
        &[]
    }
}

/// Whether a stream opened on the default device moves to the new one when the default
/// changes. When it does not, whoever opened it opens the new default.
pub fn default_streams_follow() -> bool {
    cfg!(target_os = "linux")
}

/// How long [`audio_defaults`] waits for PipeWire.
#[cfg(target_os = "linux")]
const ASK_TIMEOUT: Duration = Duration::from_secs(1);
/// How long a watch waits before it looks again: after PipeWire or the Windows service went
/// away, or between two looks where only polling tells of a change.
const RETRY: Duration = Duration::from_secs(2);

/// The devices the system uses by default now. Blocks for a moment: it asks the system.
pub fn audio_defaults() -> AudioDefaults {
    #[cfg(target_os = "linux")]
    {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let thread_stop = stop.clone();
        let spawned = std::thread::Builder::new()
            .name("gacast-audio-defaults".into())
            .spawn(move || {
                let tx2 = tx.clone();
                if let Err(e) = crate::capture::defaults::watch(thread_stop, true, move |d| {
                    let _ = tx2.send(d);
                }) {
                    log::debug!("no default devices from PipeWire: {e}");
                }
                drop(tx);
            });
        if spawned.is_ok() {
            let got = rx.recv_timeout(ASK_TIMEOUT).ok();
            stop.store(true, Ordering::Release);
            if let Some(d) = got {
                return d.or_cpal();
            }
        }
    }
    AudioDefaults::default().or_cpal()
}

/// Tells of the system's default devices: once at the start, and again whenever they
/// change. Dropping it stops it.
pub struct AudioDefaultsWatch {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl AudioDefaultsWatch {
    /// Calls `changed` from a thread of its own with the defaults now, and with the new
    /// ones on every change.
    pub fn start(changed: impl FnMut(AudioDefaults) + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let join = std::thread::Builder::new()
            .name("gacast-audio-defaults-watch".into())
            .spawn(move || run(&thread_stop, changed))
            .inspect_err(|e| log::warn!("no thread to watch the default audio devices: {e}"))
            .ok();
        Self { stop, join }
    }
}

impl Drop for AudioDefaultsWatch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// Sleeps `RETRY` in short steps. False when `stop` came on meanwhile.
fn wait(stop: &AtomicBool) -> bool {
    let step = Duration::from_millis(100);
    let mut slept = Duration::ZERO;
    while slept < RETRY {
        if stop.load(Ordering::Acquire) {
            return false;
        }
        std::thread::sleep(step);
        slept += step;
    }
    !stop.load(Ordering::Acquire)
}

fn run(stop: &Arc<AtomicBool>, changed: impl FnMut(AudioDefaults) + Send + 'static) {
    let changed = Arc::new(Mutex::new(changed));
    let last: Arc<Mutex<Option<AudioDefaults>>> = Arc::default();
    // Tells `changed` of `now` when it differs from what it heard last.
    let tell = move |now: AudioDefaults| {
        let now = now.or_cpal();
        let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
        if last.as_ref() != Some(&now) {
            *last = Some(now.clone());
            (changed.lock().unwrap_or_else(|e| e.into_inner()))(now);
        }
    };
    loop {
        #[cfg(target_os = "linux")]
        match crate::capture::defaults::watch(stop.clone(), false, tell.clone()) {
            Ok(()) if stop.load(Ordering::Acquire) => return,
            Ok(()) => log::info!("PipeWire went away; watching the default devices again"),
            Err(e) => {
                log::debug!("no default devices from PipeWire: {e}");
                // Without PipeWire cpal's names are all there is.
                tell(AudioDefaults::default());
            }
        }
        #[cfg(target_os = "windows")]
        match windows::watch(stop, &tell) {
            Ok(()) if stop.load(Ordering::Acquire) => return,
            Ok(()) => log::info!("lost the audio device service; watching the defaults again"),
            Err(e) => {
                log::warn!("not told of new default audio devices: {e}");
                tell(AudioDefaults::default());
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        tell(AudioDefaults::default());
        if !wait(stop) {
            return;
        }
    }
}
