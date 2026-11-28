//! Linux audio capture and playback through PipeWire.
//!
//! Opening a named hardware device through ALSA (`cpal`'s `plughw:<card>`) bypasses PipeWire and
//! takes an exclusive lock on the sound card: if PipeWire or a second gacast session is already
//! using that device, opening fails with `EBUSY` / "no audio device named ...". Going through
//! PipeWire lets multiple sessions share the same microphone and speakers, matches the device
//! names reported by [`crate::audio_defaults`], and lets [`super::PlaybackMonitor`] monitor any
//! chosen output sink.
//!
//! Every entry point returns `None` when PipeWire is unavailable so callers can fall back to cpal.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use gacast_media::{AudioSink, AudioSource, FRAME_SAMPLES, FarEnd, PlayedTap, SAMPLE_RATE, Side};
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use spa::param::audio::{AudioFormat, AudioInfoRaw};
use spa::pod::{Object, Pod, Value};

use super::linux::pipewire_init;

/// One second at 48 kHz, matching `CpalSource` / `CpalSink`.
const RING_CAP: usize = SAMPLE_RATE as usize;
/// How long registry queries wait for PipeWire to answer.
const QUERY_TIMEOUT: Duration = Duration::from_secs(1);
/// How often stream loops poll their stop flag.
const STOP_TICK: Duration = Duration::from_millis(50);

/// Metadata collected for one PipeWire audio node.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AudioNode {
    /// PipeWire `node.name`, passed as `target.object`.
    name: String,
    /// Human-readable label shown in Settings (`node.description`, else `node.nick`, else `name`).
    description: String,
    nick: Option<String>,
    card_name: Option<String>,
    is_input: bool,
    is_output: bool,
}

fn node_from_props<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Option<AudioNode> {
    let class = get("media.class")?;
    let is_input =
        class == "Audio/Source" || class.starts_with("Audio/Source/") || class == "Audio/Duplex";
    let is_output =
        class == "Audio/Sink" || class.starts_with("Audio/Sink/") || class == "Audio/Duplex";
    if !is_input && !is_output {
        return None;
    }
    let name = get("node.name")?.to_owned();
    let nick = get("node.nick").map(str::to_owned);
    let description = get("node.description")
        .or(nick.as_deref())
        .unwrap_or(&name)
        .to_owned();
    let card_name = get("alsa.card_name").map(str::to_owned);
    Some(AudioNode {
        name,
        description,
        nick,
        card_name,
        is_input,
        is_output,
    })
}

/// Resolves a user-chosen device name to a PipeWire `node.name`.
///
/// Matches exact `node.description`, `node.name`, `node.nick`, or `alsa.card_name` first, then
/// falls back to a case-insensitive prefix match (so a saved ALSA card name like
/// `"Scarlett Solo USB"` still matches `"Scarlett Solo USB Analog Stereo"`).
fn match_node<'a>(nodes: &'a [AudioNode], wanted: &str, input: bool) -> Option<&'a str> {
    let candidates = || {
        nodes
            .iter()
            .filter(|n| if input { n.is_input } else { n.is_output })
    };
    if let Some(n) = candidates().find(|n| n.description == wanted) {
        return Some(&n.name);
    }
    if let Some(n) = candidates().find(|n| n.name == wanted) {
        return Some(&n.name);
    }
    if let Some(n) = candidates().find(|n| n.nick.as_deref() == Some(wanted)) {
        return Some(&n.name);
    }
    if let Some(n) = candidates().find(|n| n.card_name.as_deref() == Some(wanted)) {
        return Some(&n.name);
    }
    let lower = wanted.to_ascii_lowercase();
    candidates()
        .find(|n| {
            let desc = n.description.to_ascii_lowercase();
            desc == lower
                || desc.starts_with(&lower)
                || n.card_name
                    .as_deref()
                    .is_some_and(|c| c.to_ascii_lowercase() == lower)
        })
        .map(|n| n.name.as_str())
}

fn is_default_alias(name: &str) -> bool {
    crate::audio::default_device_aliases().contains(&name)
}

/// Queries the PipeWire daemon for all audio nodes. `None` when PipeWire is unavailable.
fn query_nodes() -> Option<Vec<AudioNode>> {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("gacast-pw-audio-list".into())
        .spawn(move || {
            let _ = tx.send(query_nodes_sync());
        });
    if spawned.is_err() {
        return None;
    }
    rx.recv_timeout(QUERY_TIMEOUT).ok().flatten()
}

fn query_nodes_sync() -> Option<Vec<AudioNode>> {
    pipewire_init().ok()?;
    let mainloop = pw::main_loop::MainLoopRc::new(None).ok()?;
    let context = pw::context::ContextRc::new(&mainloop, None).ok()?;
    let core = context.connect_rc(None).ok()?;
    let registry = core.get_registry_rc().ok()?;

    let found = Rc::new(RefCell::new(Vec::new()));
    let _registry_listener = {
        let found = found.clone();
        registry
            .add_listener_local()
            .global(move |global| {
                if global.type_ != pw::types::ObjectType::Node {
                    return;
                }
                let Some(props) = global.props else { return };
                if let Some(node) = node_from_props(|k| props.get(k)) {
                    found.borrow_mut().push(node);
                }
            })
            .register()
    };
    let pending = core.sync(0).ok()?;
    let done = Rc::new(Cell::new(false));
    let _core_listener = {
        let (mainloop, done) = (mainloop.clone(), done.clone());
        let failed = mainloop.clone();
        core.add_listener_local()
            .done(move |id, seq| {
                if id == pw::core::PW_ID_CORE && seq == pending {
                    done.set(true);
                    mainloop.quit();
                }
            })
            .error(move |id, _seq, _res, _msg| {
                if id == pw::core::PW_ID_CORE {
                    failed.quit();
                }
            })
            .register()
    };
    let quit = mainloop.clone();
    let timer = mainloop.loop_().add_timer(move |_| quit.quit());
    let _ = timer.update_timer(Some(QUERY_TIMEOUT), None);
    mainloop.run();
    if !done.get() {
        return None;
    }
    Some(found.take())
}

/// Resolves `name` to a PipeWire `node.name` for capture (`input = true`) or playback (`false`).
/// Returns `None` if PipeWire is unavailable, `Some(Ok(node))` on match, `Some(Err(msg))` when
/// PipeWire is up but has no matching node.
pub(crate) fn resolve_node(name: &str, input: bool) -> Option<Result<String, String>> {
    let nodes = query_nodes()?;
    match match_node(&nodes, name, input) {
        Some(node) => Some(Ok(node.to_owned())),
        None => Some(Err(format!("no audio device named {name:?}"))),
    }
}

/// Lists PipeWire input device descriptions, or `None` when PipeWire is unavailable.
pub fn pipewire_audio_inputs() -> Option<Vec<String>> {
    let nodes = query_nodes()?;
    let mut names = Vec::new();
    for node in nodes.into_iter().filter(|n| n.is_input) {
        if !names.contains(&node.description) {
            names.push(node.description);
        }
    }
    Some(names)
}

/// Lists PipeWire output device descriptions, or `None` when PipeWire is unavailable.
pub fn pipewire_audio_outputs() -> Option<Vec<String>> {
    let nodes = query_nodes()?;
    let mut names = Vec::new();
    for node in nodes.into_iter().filter(|n| n.is_output) {
        if !names.contains(&node.description) {
            names.push(node.description);
        }
    }
    Some(names)
}

fn format_pod(channels: u32) -> Vec<u8> {
    let mut info = AudioInfoRaw::new();
    info.set_format(AudioFormat::S16LE);
    info.set_rate(SAMPLE_RATE);
    info.set_channels(channels);
    let mut position = [0; spa::sys::SPA_AUDIO_MAX_CHANNELS as usize];
    if channels == 1 {
        position[0] = spa::sys::SPA_AUDIO_CHANNEL_MONO;
    } else {
        position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
        position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
    }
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

/// Result of trying to connect a PipeWire stream: `Unavailable` means PipeWire itself could not
/// be reached so callers may fall back to ALSA/cpal.
enum StartOutcome {
    Ready,
    Unavailable,
    Failed(String),
}

struct StreamGuard {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Drop for StreamGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

type Ring = Arc<Mutex<VecDeque<i16>>>;

fn lock_ring(ring: &Ring) -> std::sync::MutexGuard<'_, VecDeque<i16>> {
    ring.lock().unwrap_or_else(|e| e.into_inner())
}

struct PipeWireSource {
    ring: Ring,
    _guard: StreamGuard,
}

impl AudioSource for PipeWireSource {
    fn read(&mut self, frame: &mut [i16]) {
        let mut ring = lock_ring(&self.ring);
        let excess = ring.len().saturating_sub(FRAME_SAMPLES * 6);
        ring.drain(..excess);
        for s in frame.iter_mut() {
            *s = ring.pop_front().unwrap_or(0);
        }
    }

    fn drain(&mut self, out: &mut Vec<i16>) -> bool {
        out.extend(lock_ring(&self.ring).drain(..));
        true
    }
}

/// Opens a PipeWire microphone stream for `device` (`None` or a default alias uses the system
/// default). Returns `None` when PipeWire is unavailable so the caller can fall back to cpal.
pub fn open_pipewire_audio_input(
    device: Option<&str>,
) -> Option<Result<Box<dyn AudioSource>, String>> {
    let target = match device.filter(|n| !is_default_alias(n)) {
        None => None,
        Some(name) => match resolve_node(name, true)? {
            Ok(node) => Some(node),
            Err(e) => return Some(Err(e)),
        },
    };
    let ring: Ring = Ring::default();
    let cb_ring = ring.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let (ready_tx, ready_rx) = mpsc::channel();
    let join = std::thread::Builder::new()
        .name("gacast-pw-audio-in".into())
        .spawn(move || {
            run_input(target, cb_ring, &thread_stop, &ready_tx);
        })
        .ok()?;
    match ready_rx.recv() {
        Ok(StartOutcome::Ready) => Some(Ok(Box::new(PipeWireSource {
            ring,
            _guard: StreamGuard {
                stop,
                join: Some(join),
            },
        }))),
        Ok(StartOutcome::Unavailable) => {
            let _ = join.join();
            None
        }
        Ok(StartOutcome::Failed(e)) => {
            let _ = join.join();
            Some(Err(e))
        }
        Err(_) => {
            let _ = join.join();
            None
        }
    }
}

fn run_input(
    target: Option<String>,
    ring: Ring,
    stop: &Arc<AtomicBool>,
    ready: &mpsc::Sender<StartOutcome>,
) {
    if pipewire_init().is_err() {
        let _ = ready.send(StartOutcome::Unavailable);
        return;
    }
    let Ok(mainloop) = pw::main_loop::MainLoopRc::new(None) else {
        let _ = ready.send(StartOutcome::Unavailable);
        return;
    };
    let Ok(context) = pw::context::ContextRc::new(&mainloop, None) else {
        let _ = ready.send(StartOutcome::Unavailable);
        return;
    };
    let Ok(core) = context.connect_rc(None) else {
        let _ = ready.send(StartOutcome::Unavailable);
        return;
    };

    let mut props = properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Communication",
        *pw::keys::NODE_NAME => "gacast-microphone",
        *pw::keys::NODE_DESCRIPTION => "gacast microphone",
        *pw::keys::NODE_LATENCY => "480/48000",
    };
    if let Some(node) = target {
        props.insert("target.object", node);
    }
    let stream = match pw::stream::StreamBox::new(&core, "gacast-microphone", props) {
        Ok(s) => s,
        Err(e) => {
            let _ = ready.send(StartOutcome::Failed(format!("PipeWire stream: {e}")));
            return;
        }
    };

    let failed_loop = mainloop.clone();
    let _listener = match stream
        .add_local_listener_with_user_data(ring)
        .state_changed(move |_, _, old, new| {
            log::debug!("PipeWire audio input {old:?} -> {new:?}");
            match new {
                pw::stream::StreamState::Error(msg) => {
                    log::warn!("PipeWire audio input failed: {msg}");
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
        .process(|stream, ring| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let mut guard = lock_ring(ring);
            for d in buffer.datas_mut() {
                let (size, offset) = {
                    let c = d.chunk();
                    (c.size() as usize, c.offset() as usize)
                };
                let Some(bytes) = d.data() else { continue };
                let end = (offset + size).min(bytes.len());
                let bytes = &bytes[offset.min(end)..end];
                for pair in bytes.chunks_exact(2) {
                    guard.push_back(i16::from_le_bytes([pair[0], pair[1]]));
                }
            }
            let over = guard.len().saturating_sub(RING_CAP);
            guard.drain(..over);
        })
        .register()
    {
        Ok(l) => l,
        Err(e) => {
            let _ = ready.send(StartOutcome::Failed(format!("PipeWire listener: {e}")));
            return;
        }
    };

    let pod_bytes = format_pod(1);
    let Some(pod) = Pod::from_bytes(&pod_bytes) else {
        let _ = ready.send(StartOutcome::Failed("bad PipeWire audio format pod".into()));
        return;
    };
    if let Err(e) = stream.connect(
        spa::utils::Direction::Input,
        None,
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
        &mut [pod],
    ) {
        let _ = ready.send(StartOutcome::Failed(format!("PipeWire connect: {e}")));
        return;
    }

    let quit_loop = mainloop.clone();
    let stop = stop.clone();
    let timer = mainloop.loop_().add_timer(move |_| {
        if stop.load(Ordering::Acquire) {
            quit_loop.quit();
        }
    });
    let _ = timer.update_timer(Some(STOP_TICK), Some(STOP_TICK));

    let _ = ready.send(StartOutcome::Ready);
    mainloop.run();
    let _ = stream.disconnect();
}

#[derive(Default)]
struct Playing {
    queue: VecDeque<i16>,
    tap: Option<PlayedTap>,
    side: Side,
}

type PlayingRef = Arc<Mutex<Playing>>;

fn lock_playing(p: &PlayingRef) -> std::sync::MutexGuard<'_, Playing> {
    p.lock().unwrap_or_else(|e| e.into_inner())
}

struct PipeWireSink {
    playing: PlayingRef,
    _guard: StreamGuard,
}

impl AudioSink for PipeWireSink {
    fn write(&mut self, frame: &[i16]) {
        let mut p = lock_playing(&self.playing);
        p.queue.extend(frame.iter().copied());
        let over = p.queue.len().saturating_sub(RING_CAP / 4);
        p.queue.drain(..over);
    }

    fn tap(&mut self, far: &FarEnd) -> bool {
        lock_playing(&self.playing).tap = Some(PlayedTap::new(far.clone()));
        true
    }

    fn route(&mut self, side: Side) -> bool {
        lock_playing(&self.playing).side = side;
        true
    }
}

/// Opens a PipeWire playback stream for `device` (`None` or a default alias uses the system
/// default). Returns `None` when PipeWire is unavailable so the caller can fall back to cpal.
pub fn open_pipewire_audio_output(
    device: Option<&str>,
) -> Option<Result<Box<dyn AudioSink>, String>> {
    let target = match device.filter(|n| !is_default_alias(n)) {
        None => None,
        Some(name) => match resolve_node(name, false)? {
            Ok(node) => Some(node),
            Err(e) => return Some(Err(e)),
        },
    };
    let playing = PlayingRef::default();
    let cb_playing = playing.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let (ready_tx, ready_rx) = mpsc::channel();
    let join = std::thread::Builder::new()
        .name("gacast-pw-audio-out".into())
        .spawn(move || {
            run_output(target, cb_playing, &thread_stop, &ready_tx);
        })
        .ok()?;
    match ready_rx.recv() {
        Ok(StartOutcome::Ready) => Some(Ok(Box::new(PipeWireSink {
            playing,
            _guard: StreamGuard {
                stop,
                join: Some(join),
            },
        }))),
        Ok(StartOutcome::Unavailable) => {
            let _ = join.join();
            None
        }
        Ok(StartOutcome::Failed(e)) => {
            let _ = join.join();
            Some(Err(e))
        }
        Err(_) => {
            let _ = join.join();
            None
        }
    }
}

fn run_output(
    target: Option<String>,
    playing: PlayingRef,
    stop: &Arc<AtomicBool>,
    ready: &mpsc::Sender<StartOutcome>,
) {
    if pipewire_init().is_err() {
        let _ = ready.send(StartOutcome::Unavailable);
        return;
    }
    let Ok(mainloop) = pw::main_loop::MainLoopRc::new(None) else {
        let _ = ready.send(StartOutcome::Unavailable);
        return;
    };
    let Ok(context) = pw::context::ContextRc::new(&mainloop, None) else {
        let _ = ready.send(StartOutcome::Unavailable);
        return;
    };
    let Ok(core) = context.connect_rc(None) else {
        let _ = ready.send(StartOutcome::Unavailable);
        return;
    };

    let mut props = properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Playback",
        *pw::keys::MEDIA_ROLE => "Communication",
        *pw::keys::NODE_NAME => "gacast-speakers",
        *pw::keys::NODE_DESCRIPTION => "gacast speakers",
        *pw::keys::NODE_LATENCY => "480/48000",
    };
    if let Some(node) = target {
        props.insert("target.object", node);
    }
    let stream = match pw::stream::StreamBox::new(&core, "gacast-speakers", props) {
        Ok(s) => s,
        Err(e) => {
            let _ = ready.send(StartOutcome::Failed(format!("PipeWire stream: {e}")));
            return;
        }
    };

    let failed_loop = mainloop.clone();
    let _listener = match stream
        .add_local_listener_with_user_data(playing)
        .state_changed(move |_, _, old, new| {
            log::debug!("PipeWire audio output {old:?} -> {new:?}");
            match new {
                pw::stream::StreamState::Error(msg) => {
                    log::warn!("PipeWire audio output failed: {msg}");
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
        .process(|stream, playing| {
            const FRAME_BYTES: usize = 4; // stereo S16LE
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let requested = buffer.requested() as usize;
            let Some(d) = buffer.datas_mut().first_mut() else {
                return;
            };
            let written_bytes = if let Some(bytes) = d.data() {
                let max_frames = bytes.len() / FRAME_BYTES;
                let frames = if requested > 0 {
                    requested.min(max_frames)
                } else {
                    FRAME_SAMPLES.min(max_frames)
                };
                let mut p = lock_playing(playing);
                let Playing { queue, tap, side } = &mut *p;
                for frame_idx in 0..frames {
                    let s = queue.pop_front().unwrap_or(0);
                    if let Some(tap) = tap.as_mut() {
                        tap.record(s);
                    }
                    let (left, right) = match side {
                        Side::Both => (s, s),
                        Side::Left => (s, 0),
                        Side::Right => (0, s),
                    };
                    let at = frame_idx * FRAME_BYTES;
                    bytes[at..at + 2].copy_from_slice(&left.to_le_bytes());
                    bytes[at + 2..at + 4].copy_from_slice(&right.to_le_bytes());
                }
                frames * FRAME_BYTES
            } else {
                0
            };
            let chunk = d.chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = FRAME_BYTES as i32;
            *chunk.size_mut() = written_bytes as u32;
        })
        .register()
    {
        Ok(l) => l,
        Err(e) => {
            let _ = ready.send(StartOutcome::Failed(format!("PipeWire listener: {e}")));
            return;
        }
    };

    let pod_bytes = format_pod(2);
    let Some(pod) = Pod::from_bytes(&pod_bytes) else {
        let _ = ready.send(StartOutcome::Failed("bad PipeWire audio format pod".into()));
        return;
    };
    if let Err(e) = stream.connect(
        spa::utils::Direction::Output,
        None,
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
        &mut [pod],
    ) {
        let _ = ready.send(StartOutcome::Failed(format!("PipeWire connect: {e}")));
        return;
    }

    let quit_loop = mainloop.clone();
    let stop = stop.clone();
    let timer = mainloop.loop_().add_timer(move |_| {
        if stop.load(Ordering::Acquire) {
            quit_loop.quit();
        }
    });
    let _ = timer.update_timer(Some(STOP_TICK), Some(STOP_TICK));

    let _ = ready.send(StartOutcome::Ready);
    mainloop.run();
    let _ = stream.disconnect();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<&'a str> {
        |k| pairs.iter().find(|(key, _)| *key == k).map(|(_, v)| *v)
    }

    #[test]
    fn audio_nodes_classify_sources_sinks_and_duplex() {
        let mic = node_from_props(props(&[
            ("media.class", "Audio/Source"),
            ("node.name", "alsa_input.usb-Scarlett_Solo-00.mono-fallback"),
            ("node.description", "Scarlett Solo USB Analog Mono"),
            ("alsa.card_name", "Scarlett Solo USB"),
        ]))
        .expect("source");
        assert!(mic.is_input && !mic.is_output);
        assert_eq!(mic.description, "Scarlett Solo USB Analog Mono");
        assert_eq!(mic.card_name.as_deref(), Some("Scarlett Solo USB"));

        let speakers = node_from_props(props(&[
            ("media.class", "Audio/Sink"),
            ("node.name", "alsa_output.usb-OWC-00.analog-stereo"),
            (
                "node.description",
                "OWC Thunderbolt 3 Audio Device Analog Stereo",
            ),
            ("alsa.card_name", "OWC Thunderbolt 3 Audio Device"),
        ]))
        .expect("sink");
        assert!(!speakers.is_input && speakers.is_output);

        let duplex = node_from_props(props(&[
            ("media.class", "Audio/Duplex"),
            ("node.name", "alsa_card.pro"),
            ("node.description", "Pro Audio"),
        ]))
        .expect("duplex");
        assert!(duplex.is_input && duplex.is_output);

        assert!(
            node_from_props(props(&[
                ("media.class", "Stream/Output/Audio"),
                ("node.name", "gacast-speakers"),
            ]))
            .is_none()
        );
    }

    #[test]
    fn match_node_resolves_pipewire_descriptions_and_saved_alsa_card_names() {
        let nodes = vec![
            AudioNode {
                name: "alsa_input.usb-Scarlett_Solo-00.mono-fallback".into(),
                description: "Scarlett Solo USB Analog Mono".into(),
                nick: Some("Scarlett Solo".into()),
                card_name: Some("Scarlett Solo USB".into()),
                is_input: true,
                is_output: false,
            },
            AudioNode {
                name: "alsa_output.usb-OWC-00.analog-stereo".into(),
                description: "OWC Thunderbolt 3 Audio Device Analog Stereo".into(),
                nick: Some("OWC Audio".into()),
                card_name: Some("OWC Thunderbolt 3 Audio Device".into()),
                is_input: false,
                is_output: true,
            },
        ];
        // Exact PipeWire description
        assert_eq!(
            match_node(&nodes, "Scarlett Solo USB Analog Mono", true),
            Some("alsa_input.usb-Scarlett_Solo-00.mono-fallback")
        );
        // Saved ALSA card name still resolves to the right PipeWire node
        assert_eq!(
            match_node(&nodes, "Scarlett Solo USB", true),
            Some("alsa_input.usb-Scarlett_Solo-00.mono-fallback")
        );
        assert_eq!(
            match_node(&nodes, "OWC Thunderbolt 3 Audio Device", false),
            Some("alsa_output.usb-OWC-00.analog-stereo")
        );
        // Direction is respected
        assert_eq!(match_node(&nodes, "Scarlett Solo USB", false), None);
        assert_eq!(match_node(&nodes, "No such device", true), None);
    }
}
