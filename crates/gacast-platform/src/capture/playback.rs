//! What the system plays, recorded where PipeWire mixes it for the default speakers.
//!
//! Echo cancellation needs to hear everything that comes out of the speakers. gacast's own
//! playback tap only sees gacast's sound. The sound of other apps, or of a second gacast on
//! the same computer, reaches the microphone with nothing to cancel it against. Two gacast
//! windows in one call on one computer then pass each other's voice around in a loop.
//!
//! A [`PlaybackMonitor`] reads the monitor of the default sink: a capture stream with
//! `stream.capture.sink`, which WirePlumber links to that sink's monitor ports. PipeWire
//! mixes the stream down to mono at 48 kHz. Every sample goes into a [`FarEnd`] through a
//! [`PlayedTap`]. While samples flow it sets a shared switch, and when they stop for
//! 200 ms it clears it, so the call's own playback tap takes over again.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use gacast_media::{FarEnd, PlayedTap, SAMPLE_RATE};
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use spa::param::audio::{AudioFormat, AudioInfoRaw};
use spa::pod::{Object, Pod, Value};

use super::linux::pipewire_init;

/// Timer ticks without a sample before the switch goes off: 200 ms.
const QUIET_TICKS: u32 = 4;
const TICK: Duration = Duration::from_millis(50);

/// Records the system's playback into a far end while it lives. Dropping it stops the
/// recording and clears the switch at once.
pub struct PlaybackMonitor {
    stop: Arc<AtomicBool>,
    live: Arc<AtomicBool>,
}

impl PlaybackMonitor {
    /// Starts reading the default sink's monitor into `far` on a thread of its own.
    ///
    /// `live` is on while samples flow. It stays off when PipeWire is missing, the stream
    /// fails, or the sink plays nothing at all, and the reason goes to the log.
    pub fn start(far: FarEnd, live: Arc<AtomicBool>) -> Self {
        Self::start_for(None, far, live)
    }

    /// Like [`PlaybackMonitor::start`], monitoring `output` (by description, node name, or ALSA
    /// card name) when `Some`, or the default sink when `None` or a default alias.
    pub fn start_for(output: Option<&str>, far: FarEnd, live: Arc<AtomicBool>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (thread_stop, thread_live) = (stop.clone(), live.clone());
        let output = output.map(str::to_owned);
        let spawned = std::thread::Builder::new()
            .name("gacast-playback-monitor".into())
            .spawn(move || {
                if let Err(e) = run(output.as_deref(), far, &thread_live, &thread_stop) {
                    log::warn!("recording the system's playback failed: {e}");
                }
                thread_live.store(false, Ordering::Release);
            });
        if let Err(e) = spawned {
            log::warn!("no thread for the system's playback: {e}");
        }
        Self { stop, live }
    }
}

impl Drop for PlaybackMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.live.store(false, Ordering::Release);
    }
}

/// The format the stream asks for: mono 16 bit at the call's rate.
fn format_pod() -> Vec<u8> {
    let mut info = AudioInfoRaw::new();
    info.set_format(AudioFormat::S16LE);
    info.set_rate(SAMPLE_RATE);
    info.set_channels(1);
    let mut position = [0; spa::sys::SPA_AUDIO_MAX_CHANNELS as usize];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_MONO;
    info.set_position(position);
    let obj = Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    };
    spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &Value::Object(obj),
    )
    .map(|(cursor, _)| cursor.into_inner())
    .unwrap_or_default()
}

fn run(
    output: Option<&str>,
    far: FarEnd,
    live: &Arc<AtomicBool>,
    stop: &Arc<AtomicBool>,
) -> Result<(), String> {
    pipewire_init().map_err(|e| e.to_string())?;
    let target = output
        .filter(|n| !crate::audio::default_device_aliases().contains(n))
        .and_then(|name| super::audio::resolve_node(name, false))
        .transpose()?;
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|e| format!("loop: {e}"))?;
    let context =
        pw::context::ContextRc::new(&mainloop, None).map_err(|e| format!("context: {e}"))?;
    let core = context
        .connect_rc(None)
        .map_err(|e| format!("connect: {e}"))?;

    let mut props = properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Communication",
        *pw::keys::NODE_NAME => "gacast-echo-reference",
        *pw::keys::NODE_DESCRIPTION => "gacast echo cancellation",
        // `PW_KEY_STREAM_CAPTURE_SINK`: read the sink's monitor, not a microphone.
        "stream.capture.sink" => "true",
        // Never fall back to a microphone when the sink goes away.
        "node.dont-reconnect" => "true",
    };
    if let Some(node) = target {
        props.insert("target.object", node);
    }
    let stream = pw::stream::StreamBox::new(&core, "gacast-echo-reference", props)
        .map_err(|e| format!("stream: {e}"))?;

    let samples = Arc::new(AtomicU64::new(0));
    let counted = samples.clone();
    let failed_loop = mainloop.clone();
    let _listener = stream
        .add_local_listener_with_user_data(PlayedTap::new(far))
        .state_changed(move |_, _, old, new| {
            log::debug!("playback monitor {old:?} -> {new:?}");
            match new {
                pw::stream::StreamState::Error(msg) => {
                    log::warn!("the playback monitor failed: {msg}");
                    failed_loop.quit();
                }
                pw::stream::StreamState::Unconnected
                    if old != pw::stream::StreamState::Unconnected =>
                {
                    failed_loop.quit();
                }
                _ => {}
            }
        })
        .process(move |stream, tap| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            for d in buffer.datas_mut() {
                let (size, offset) = {
                    let c = d.chunk();
                    (c.size() as usize, c.offset() as usize)
                };
                let Some(bytes) = d.data() else { continue };
                let end = (offset + size).min(bytes.len());
                let bytes = &bytes[offset.min(end)..end];
                for pair in bytes.chunks_exact(2) {
                    tap.record(i16::from_le_bytes([pair[0], pair[1]]));
                }
                counted.fetch_add((bytes.len() / 2) as u64, Ordering::Relaxed);
            }
        })
        .register()
        .map_err(|e| format!("listener: {e}"))?;

    let pod_bytes = format_pod();
    let pod = Pod::from_bytes(&pod_bytes).ok_or("bad format pod")?;
    stream
        .connect(
            spa::utils::Direction::Input,
            None,
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut [pod],
        )
        .map_err(|e| format!("connect the stream: {e}"))?;

    // Watch the sample count and the stop flag. The switch is written on every tick, so a
    // monitor dropped while this one starts cannot leave it off.
    let quit_loop = mainloop.clone();
    let (stop, live) = (stop.clone(), live.clone());
    let seen = std::cell::Cell::new(0);
    let quiet = std::cell::Cell::new(QUIET_TICKS);
    let timer = mainloop.loop_().add_timer(move |_| {
        if stop.load(Ordering::Acquire) {
            live.store(false, Ordering::Release);
            quit_loop.quit();
            return;
        }
        let now = samples.load(Ordering::Relaxed);
        quiet.set(if now == seen.get() {
            quiet.get() + 1
        } else {
            0
        });
        seen.set(now);
        live.store(quiet.get() < QUIET_TICKS, Ordering::Release);
    });
    let _ = timer.update_timer(Some(TICK), Some(TICK));
    mainloop.run();
    let _ = stream.disconnect();
    Ok(())
}
