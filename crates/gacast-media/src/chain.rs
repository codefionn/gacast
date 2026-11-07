//! The microphone chain: echo cancellation, noise suppression, gain control, in that order,
//! with an optional voice gate around gain control.
//!
//! [`MicChain`] wraps any [`AudioSource`]. Each `read` pulls a frame from the inner source
//! and runs it through the stages that are switched on. The voice gate ([`crate::gate`])
//! decides on the frame as noise suppression left it and fades the frame after gain
//! control. While the gate is closed, gain control treats the frame as a pause.
//!
//! The stages work in place on the frame the caller passed, so a frame costs no
//! allocation: the buffers are made when the chain is built.
//!
//! The stages run on a capture thread of their own. The AEC3 port is not `Send`, so it has
//! to be built and used on one thread. gacast-rtc calls `read` every 10 ms on a blocking
//! thread through `spawn_blocking`, because it waits and must not hold an async worker.
//!
//! Echo cancellation needs every sample the microphone recorded, in order: a gap or a
//! dropped stretch moves the echo against the far end, and AEC3 takes about a second to find
//! it again. So `read` takes everything the inner source has ready ([`AudioSource::drain`]),
//! queues it for the capture thread, and waits until the thread has cleaned every whole frame
//! in the queue. Then it hands out the oldest cleaned frame. Latency is trimmed only after
//! cleaning: cleaned frames that were never needed over a second of reads are dropped, and
//! no more than [`OUT_FRAMES`] wait at any time. A source that cannot drain is read one
//! frame per call. The queues are made up front, so nothing is allocated per frame.
//!
//! If the thread has not caught up within 100 ms, `read` sends the newest raw frame instead,
//! and keeps doing that without waiting until the thread is through its queue. The samples
//! stay queued, so echo cancellation still sees them. The chain only gives up when the
//! capture thread is gone.
//!
//! Noise suppression is a trait ([`Denoise`]) because the model lives in gacast-denoise,
//! which depends on this crate. gacast-app adapts the model and installs it with
//! [`MicControls::install_denoiser`]. Until one is installed the stage passes audio through.
//! Installing another one later (the user picked another device, or a GPU stopped) swaps it
//! between two frames: the chain takes it with `try_lock`, so a swap never blocks the audio.
//! The stage it replaces is not dropped on the capture thread, because a GPU stage tears down
//! a device when it drops. The capture thread sends it to a retire thread that only drops
//! what it receives. The stage that is still installed when the chain ends goes the same way.
//!
//! Each processed frame also leaves a [`MicReading`] on the controls: how loud the
//! microphone is as it arrives, after noise suppression, and as it goes out, and what the
//! voice gate decided. Settings shows it so the user can see the microphone work and what
//! the processing does to it.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::analysis::{LevelGauge, db_percent};
use crate::echo::{EchoCanceller, EchoTuning, FarEnd};
use crate::gain::GainControl;
use crate::gate::{GateMode, GateSettings, VoiceGate};
use crate::{AudioSource, FRAME_SAMPLES, SAMPLE_RATE};

/// What the chain heard on its latest frames, for a level meter. The levels are in percent
/// of the gauge ([`crate::level_percent`]): they rise at once and fall back over a third of
/// a second, as the call bar's microphone does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MicReading {
    /// The microphone as it arrives, before any stage.
    pub input: u8,
    /// After echo cancellation and noise suppression: what the voice gate judges.
    pub voice: u8,
    /// What goes out, after the voice gate and gain control.
    pub output: u8,
    /// Whether the voice gate let the latest frame through. Always true while it is off.
    pub open: bool,
    /// Where the voice gate opens on the same scale: the manual threshold, or the automatic
    /// gate's noise floor plus its margin. `None` while the gate is off.
    pub opens_at: Option<u8>,
}

impl Default for MicReading {
    /// Silence through a gate that is off.
    fn default() -> Self {
        Self {
            input: 0,
            voice: 0,
            output: 0,
            open: true,
            opens_at: None,
        }
    }
}

/// `opens_at` of a gate that is off.
const NO_THRESHOLD: u8 = u8::MAX;

/// A noise suppression stage working on 10 ms frames of 48 kHz audio, in place.
pub trait Denoise: Send {
    fn process(&mut self, frame: &mut [i16]);
    /// Clears the model state. Called when the stage is switched back on.
    fn reset(&mut self) {}
    /// Called once when the chain takes the stage. A stage that replaces a part of itself
    /// while it runs hands the old part to `retire`, so it does not drop on the capture
    /// thread.
    fn attach(&mut self, _retire: Retire) {}
}

/// Drops what it is given on the chain's retire thread, off the capture thread. If that
/// thread is gone the value drops where `give` was called.
#[derive(Clone)]
pub struct Retire {
    tx: std::sync::mpsc::Sender<Box<dyn Send>>,
}

impl Retire {
    /// Hands `value` over to be dropped.
    pub fn give(&self, value: impl Send + 'static) {
        let _ = self.tx.send(Box::new(value));
    }
}

struct Shared {
    noise_suppression: AtomicBool,
    echo_cancellation: AtomicBool,
    gain_control: AtomicBool,
    /// The voice gate: its mode as a number, the threshold as `f32` bits, the release in ms.
    /// Three stores, so a frame may see a half-made change. That frame is still a valid gate.
    gate_mode: AtomicU8,
    gate_threshold: AtomicU32,
    gate_release: AtomicU32,
    /// The user's level in percent, applied last, so the output meter shows it.
    level: AtomicU16,
    /// The latest [`MicReading`], written by the capture thread every frame.
    meter_input: LevelGauge,
    meter_voice: LevelGauge,
    meter_output: LevelGauge,
    meter_open: AtomicBool,
    /// Gauge percent, or [`NO_THRESHOLD`].
    meter_opens_at: AtomicU8,
    /// Set when `pending` holds a new denoiser.
    fresh: AtomicBool,
    pending: Mutex<Option<Box<dyn Denoise>>>,
    /// Set when `tuning` changed since the capture thread built its canceller.
    tuning_fresh: AtomicBool,
    tuning: Mutex<EchoTuning>,
}

/// Live switches of a [`MicChain`]. Cloning gives another handle to the same chain.
#[derive(Clone)]
pub struct MicControls {
    shared: Arc<Shared>,
}

impl MicControls {
    pub fn new(noise_suppression: bool, echo_cancellation: bool, gain_control: bool) -> Self {
        Self {
            shared: Arc::new(Shared {
                noise_suppression: AtomicBool::new(noise_suppression),
                echo_cancellation: AtomicBool::new(echo_cancellation),
                gain_control: AtomicBool::new(gain_control),
                gate_mode: AtomicU8::new(mode_code(GateMode::Off)),
                gate_threshold: AtomicU32::new(GateSettings::default().threshold_db.to_bits()),
                gate_release: AtomicU32::new(GateSettings::default().release_ms),
                level: AtomicU16::new(100),
                meter_input: LevelGauge::new(),
                meter_voice: LevelGauge::new(),
                meter_output: LevelGauge::new(),
                meter_open: AtomicBool::new(true),
                meter_opens_at: AtomicU8::new(NO_THRESHOLD),
                fresh: AtomicBool::new(false),
                pending: Mutex::new(None),
                tuning_fresh: AtomicBool::new(false),
                tuning: Mutex::new(EchoTuning::default()),
            }),
        }
    }

    pub fn set_noise_suppression(&self, on: bool) {
        self.shared.noise_suppression.store(on, Ordering::Relaxed);
    }

    pub fn set_echo_cancellation(&self, on: bool) {
        self.shared.echo_cancellation.store(on, Ordering::Relaxed);
    }

    pub fn set_gain_control(&self, on: bool) {
        self.shared.gain_control.store(on, Ordering::Relaxed);
    }

    /// The voice gate. Off until set.
    pub fn set_voice_gate(&self, gate: GateSettings) {
        let sh = &self.shared;
        sh.gate_threshold
            .store(gate.threshold_db.to_bits(), Ordering::Relaxed);
        sh.gate_release.store(gate.release_ms, Ordering::Relaxed);
        sh.gate_mode.store(mode_code(gate.mode), Ordering::Relaxed);
    }

    pub fn voice_gate(&self) -> GateSettings {
        let sh = &self.shared;
        GateSettings {
            mode: match sh.gate_mode.load(Ordering::Relaxed) {
                1 => GateMode::Automatic,
                2 => GateMode::Manual,
                _ => GateMode::Off,
            },
            threshold_db: f32::from_bits(sh.gate_threshold.load(Ordering::Relaxed)),
            release_ms: sh.gate_release.load(Ordering::Relaxed),
        }
    }

    /// The level of what the chain sends, in percent of what the stages make. 100 until set.
    pub fn set_level(&self, percent: u16) {
        self.shared.level.store(percent, Ordering::Relaxed);
    }

    pub fn level(&self) -> u16 {
        self.shared.level.load(Ordering::Relaxed)
    }

    pub fn noise_suppression(&self) -> bool {
        self.shared.noise_suppression.load(Ordering::Relaxed)
    }

    pub fn echo_cancellation(&self) -> bool {
        self.shared.echo_cancellation.load(Ordering::Relaxed)
    }

    pub fn gain_control(&self) -> bool {
        self.shared.gain_control.load(Ordering::Relaxed)
    }

    /// What the chain heard on its latest frames. Silent until it has processed one.
    pub fn reading(&self) -> MicReading {
        let sh = &self.shared;
        let opens_at = sh.meter_opens_at.load(Ordering::Relaxed);
        MicReading {
            input: sh.meter_input.get().0,
            voice: sh.meter_voice.get().0,
            output: sh.meter_output.get().0,
            open: sh.meter_open.load(Ordering::Relaxed),
            opens_at: (opens_at != NO_THRESHOLD).then_some(opens_at),
        }
    }

    /// Writes the reading of one frame. The capture thread calls it.
    fn record(&self, input: f32, voice: f32, output: f32, open: bool, opens_at: Option<f32>) {
        let sh = &self.shared;
        sh.meter_input.push(input, false);
        sh.meter_voice.push(voice, false);
        sh.meter_output.push(output, false);
        sh.meter_open.store(open, Ordering::Relaxed);
        let opens_at = opens_at.map_or(NO_THRESHOLD, |db| db_percent(db).round() as u8);
        sh.meter_opens_at.store(opens_at, Ordering::Relaxed);
    }

    /// How echo cancellation is set up, from an echo setup of the devices in use. The
    /// chain builds a new canceller with it before its next frame, which then learns the
    /// echo again from the start. [`EchoTuning::default`] is AEC3's own setup.
    pub fn set_echo_tuning(&self, tuning: EchoTuning) {
        let sh = &self.shared;
        let mut t = sh.tuning.lock().unwrap_or_else(|e| e.into_inner());
        if *t != tuning {
            *t = tuning;
            sh.tuning_fresh.store(true, Ordering::Release);
        }
    }

    /// The echo tuning set last.
    pub fn echo_tuning(&self) -> EchoTuning {
        *self
            .shared
            .tuning
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// Hands a denoiser to the chain. The chain takes it before its next frame.
    pub fn install_denoiser(&self, denoiser: Box<dyn Denoise>) {
        if let Ok(mut p) = self.shared.pending.lock() {
            *p = Some(denoiser);
            self.shared.fresh.store(true, Ordering::Release);
        }
    }
}

fn mode_code(mode: GateMode) -> u8 {
    match mode {
        GateMode::Off => 0,
        GateMode::Automatic => 1,
        GateMode::Manual => 2,
    }
}

impl Default for MicControls {
    fn default() -> Self {
        Self::new(true, true, true)
    }
}

struct Core {
    controls: MicControls,
    far: FarEnd,
    echo: EchoCanceller,
    denoiser: Option<Box<dyn Denoise>>,
    /// Where a replaced stage goes to be dropped, off the capture thread.
    retire: Retire,
    gain: GainControl,
    gate: VoiceGate,
    // What the stages did on the previous frame, to reset one when it comes back on.
    was_ns: bool,
    was_agc: bool,
    /// Smoothed power before and after the noise stage, to tell what it removed.
    ns_in: f32,
    ns_out: f32,
    /// Microphone frames left until the far end counts as quiet again.
    far_hang: u32,
    /// Microphone frames until the next echo report in the log.
    report_in: u32,
}

/// A far end frame at least this loud (RMS, full scale 1.0) counts as playing: -50 dBFS.
const FAR_ACTIVE_RMS: f32 = 0.003_16;
/// Microphone frames the far end still counts as playing after its last loud frame: 300 ms,
/// which covers the speakers, the room and the microphone.
const FAR_HANG_FRAMES: u32 = 30;
/// Microphone frames between two echo reports in the log: 5 s.
const REPORT_FRAMES: u32 = 500;

impl Drop for Core {
    fn drop(&mut self) {
        if let Some(d) = self.denoiser.take() {
            self.retire.give(d);
        }
        // A stage installed but never taken is dropped off this thread too.
        let pending = match self.controls.shared.pending.lock() {
            Ok(mut p) => p.take(),
            Err(e) => e.into_inner().take(),
        };
        if let Some(d) = pending {
            self.retire.give(d);
        }
    }
}

impl Core {
    fn take_new_denoiser(&mut self) {
        let sh = &self.controls.shared;
        if !sh.fresh.load(Ordering::Acquire) {
            return;
        }
        // A held lock means the installer is mid-write: try again next frame.
        if let Ok(mut p) = sh.pending.try_lock() {
            if let Some(mut d) = p.take() {
                d.attach(self.retire.clone());
                if let Some(old) = self.denoiser.replace(d) {
                    // A closed channel means the retire thread is gone: drop here then.
                    self.retire.give(old);
                }
                self.was_ns = false;
            }
            sh.fresh.store(false, Ordering::Release);
        }
    }

    /// Builds the canceller again when the tuning changed. Never waits on the lock.
    fn take_new_tuning(&mut self) {
        let sh = &self.controls.shared;
        if !sh.tuning_fresh.load(Ordering::Acquire) {
            return;
        }
        if let Ok(t) = sh.tuning.try_lock() {
            self.echo = EchoCanceller::with_tuning(&t);
            sh.tuning_fresh.store(false, Ordering::Release);
        }
    }

    fn process(&mut self, frame: &mut [i16]) {
        self.take_new_denoiser();
        self.take_new_tuning();
        let input = crate::rms(frame);

        let aec = self.controls.echo_cancellation();
        let echo = &mut self.echo;
        let mut far_loud = false;
        // Always drain, so the far end never lags behind when the stage is off.
        while self.far.pop_with(|f| {
            if aec {
                echo.push_far(f);
            }
            far_loud |= crate::rms(f) >= FAR_ACTIVE_RMS;
        }) {}
        self.far_hang = if far_loud {
            FAR_HANG_FRAMES
        } else {
            self.far_hang.saturating_sub(1)
        };
        if aec {
            self.echo.process(frame);
            self.report_in = self.report_in.saturating_sub(1);
            if self.report_in == 0 {
                self.report_in = REPORT_FRAMES;
                let r = self.echo.report();
                tracing::debug!(
                    delay_ms = r.delay_ms,
                    erl_db = r.erl_db,
                    erle_db = r.erle_db,
                    render_jitter = ?r.render_jitter,
                    capture_jitter = ?r.capture_jitter,
                    far_playing = self.far_hang > 0,
                    "echo cancellation"
                );
            }
        }

        let ns = self.controls.noise_suppression();
        let mut removed = None;
        if ns && let Some(d) = self.denoiser.as_mut() {
            if !self.was_ns {
                d.reset();
                self.ns_in = 0.0;
                self.ns_out = 0.0;
            }
            let before = crate::rms(frame);
            d.process(frame);
            let after = crate::rms(frame);
            // About 100 ms, longer than the model's delay.
            self.ns_in += (before * before - self.ns_in) * 0.1;
            self.ns_out += (after * after - self.ns_out) * 0.1;
            if self.ns_in > 1e-10 {
                removed = Some(10.0 * (self.ns_in / self.ns_out.max(1e-12)).log10());
            }
        }
        self.was_ns = ns;

        let gate = self.controls.voice_gate();
        let voice = crate::rms(frame);
        let open = self.gate.listen(frame, gate);
        let opens_at = self.gate.opens_at_db(gate);

        let agc = self.controls.gain_control();
        if agc {
            if !self.was_agc {
                self.gain.reset();
            }
            if !open {
                self.gain.process_held(frame);
            } else if aec && self.far_hang > 0 {
                // What echo cancellation left of the echo must not raise the gain.
                self.gain.process_echo(frame);
            } else {
                self.gain.process_with(frame, removed);
            }
        }
        self.was_agc = agc;

        self.gate.apply(frame);
        crate::level::scale(frame, self.controls.level());
        self.controls
            .record(input, voice, crate::rms(frame), open, opens_at);
    }
}

/// Raw samples queued for the capture thread at most: 200 ms. A longer backlog loses its
/// oldest samples.
const IN_CAP: usize = FRAME_SAMPLES * 20;
/// Cleaned frames that may wait to go out: 60 ms. Older ones are dropped.
pub const OUT_FRAMES: usize = 6;
/// Reads over which the chain looks for cleaned frames it never needed: one second.
const TRIM_READS: u32 = 100;

struct Slot {
    /// Raw samples not taken by the capture thread yet, oldest first. Never above
    /// [`IN_CAP`], so it does not grow past what it was made with.
    input: VecDeque<i16>,
    /// Cleaned frames not handed out yet, oldest first.
    output: VecDeque<i16>,
    /// The capture thread is cleaning a frame it took from `input`.
    busy: bool,
    quit: bool,
    /// Set by the capture thread when it leaves, whatever the reason.
    dead: bool,
}

impl Slot {
    /// Whether the capture thread still has work queued.
    fn pending(&self) -> bool {
        self.busy || self.input.len() >= FRAME_SAMPLES
    }
}

struct Hand {
    slot: Mutex<Slot>,
    cv: Condvar,
}

/// Marks the capture thread as gone when it returns or panics.
struct Exit(Arc<Hand>);

impl Drop for Exit {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.0.slot.lock() {
            slot.dead = true;
        }
        self.0.cv.notify_all();
    }
}

/// How long `read` waits for the capture thread before it passes the frame through raw.
const WAIT: Duration = Duration::from_millis(100);

/// An [`AudioSource`] that cleans what the inner source produces.
///
/// See the module documentation for how it queues samples and what it does when the
/// capture thread falls behind.
pub struct MicChain {
    inner: Box<dyn AudioSource>,
    hand: Arc<Hand>,
    thread: Option<JoinHandle<()>>,
    broken: bool,
    /// The latest read gave up waiting, and the capture thread had work left.
    stalled: bool,
    warned_stall: bool,
    warned_overflow: bool,
    /// What the latest read took from `inner`. Made for a second of audio up front.
    fresh: Vec<i16>,
    /// Fewest cleaned frames left waiting after a read, over the current window.
    low: usize,
    reads: u32,
}

impl MicChain {
    /// Builds the chain and starts its capture thread. `far` is what the speakers play.
    pub fn new(inner: Box<dyn AudioSource>, far: FarEnd, controls: MicControls) -> Self {
        let hand = Arc::new(Hand {
            slot: Mutex::new(Slot {
                input: VecDeque::with_capacity(IN_CAP),
                output: VecDeque::with_capacity((OUT_FRAMES + 1) * FRAME_SAMPLES),
                busy: false,
                quit: false,
                dead: false,
            }),
            cv: Condvar::new(),
        });
        let h = hand.clone();
        let (retire, retired) = std::sync::mpsc::channel::<Box<dyn Send>>();
        // Ends when the capture thread drops its sender; drops whatever is still queued.
        if let Err(e) = std::thread::Builder::new()
            .name("gacast-mic-retire".into())
            .spawn(move || while retired.recv().is_ok() {})
        {
            tracing::warn!("mic chain: no retire thread: {e}");
        }
        let thread = std::thread::Builder::new()
            .name("gacast-mic-chain".into())
            .spawn(move || {
                let _exit = Exit(h.clone());
                controls
                    .shared
                    .tuning_fresh
                    .store(false, Ordering::Release);
                let echo = EchoCanceller::with_tuning(&controls.echo_tuning());
                let mut core = Core {
                    controls,
                    far,
                    echo,
                    denoiser: None,
                    retire: Retire { tx: retire },
                    gain: GainControl::new(),
                    gate: VoiceGate::new(),
                    was_ns: false,
                    was_agc: false,
                    ns_in: 0.0,
                    ns_out: 0.0,
                    far_hang: 0,
                    report_in: REPORT_FRAMES,
                };
                let mut buf = [0i16; FRAME_SAMPLES];
                loop {
                    {
                        let Ok(mut slot) = h.slot.lock() else { return };
                        while slot.input.len() < FRAME_SAMPLES && !slot.quit {
                            slot = match h.cv.wait(slot) {
                                Ok(s) => s,
                                Err(_) => return,
                            };
                        }
                        if slot.quit {
                            return;
                        }
                        for (d, s) in buf.iter_mut().zip(slot.input.drain(..FRAME_SAMPLES)) {
                            *d = s;
                        }
                        slot.busy = true;
                    }
                    // Not under the lock, so a slow frame never blocks `read`.
                    core.process(&mut buf);
                    let Ok(mut slot) = h.slot.lock() else { return };
                    if slot.quit {
                        return;
                    }
                    if slot.output.len() >= OUT_FRAMES * FRAME_SAMPLES {
                        slot.output.drain(..FRAME_SAMPLES);
                    }
                    slot.output.extend(buf);
                    slot.busy = false;
                    h.cv.notify_all();
                }
            })
            .ok();
        let broken = thread.is_none();
        if broken {
            tracing::warn!("mic chain: capture thread did not start, audio goes out unprocessed");
        }
        Self {
            inner,
            hand,
            thread,
            broken,
            stalled: false,
            warned_stall: false,
            warned_overflow: false,
            fresh: Vec::with_capacity(SAMPLE_RATE as usize),
            low: usize::MAX,
            reads: 0,
        }
    }

    fn give_up(&mut self) {
        if !self.broken {
            tracing::warn!("mic chain: capture thread is gone, audio goes out unprocessed");
        }
        self.broken = true;
    }

    /// Hands out the oldest cleaned frame, or silence when there is none, and drops cleaned
    /// frames that stayed unneeded for a whole window of reads.
    fn take(&mut self, output: &mut VecDeque<i16>, frame: &mut [i16]) {
        let queued = output.len() / FRAME_SAMPLES;
        let left = if queued == 0 {
            frame.fill(0);
            0
        } else {
            for (d, s) in frame.iter_mut().zip(output.drain(..FRAME_SAMPLES)) {
                *d = s;
            }
            queued - 1
        };
        self.low = self.low.min(left);
        self.reads += 1;
        if self.reads >= TRIM_READS {
            if self.low > 0 && self.low != usize::MAX {
                output.drain(..self.low * FRAME_SAMPLES);
            }
            self.low = usize::MAX;
            self.reads = 0;
        }
    }
}

/// The newest whole frame of `fresh`, raw, or silence if it holds less than a frame.
fn raw(frame: &mut [i16], fresh: &[i16]) {
    match fresh.len().checked_sub(FRAME_SAMPLES) {
        Some(at) => frame.copy_from_slice(&fresh[at..]),
        None => frame.fill(0),
    }
}

impl AudioSource for MicChain {
    fn read(&mut self, frame: &mut [i16]) {
        if self.broken || frame.len() != FRAME_SAMPLES {
            self.inner.read(frame);
            return;
        }
        self.fresh.clear();
        if !self.inner.drain(&mut self.fresh) {
            self.inner.read(frame);
            self.fresh.extend_from_slice(frame);
        }
        let hand = self.hand.clone();
        let Ok(mut slot) = hand.slot.lock() else {
            self.give_up();
            return raw(frame, &self.fresh);
        };
        if slot.dead {
            drop(slot);
            self.give_up();
            return raw(frame, &self.fresh);
        }
        // Whether the thread is still on what earlier reads queued.
        let behind = slot.pending();
        let new = &self.fresh[self.fresh.len().saturating_sub(IN_CAP)..];
        let over = (slot.input.len() + new.len()).saturating_sub(IN_CAP);
        if over > 0 {
            slot.input.drain(..over);
            if !self.warned_overflow {
                self.warned_overflow = true;
                tracing::warn!("mic chain: fell over 200 ms behind, dropping the oldest audio");
            }
        }
        slot.input.extend(new.iter().copied());
        hand.cv.notify_all();
        if self.stalled && behind {
            // Still catching up: do not wait again.
            drop(slot);
            return raw(frame, &self.fresh);
        }
        let mut slot = match hand
            .cv
            .wait_timeout_while(slot, WAIT, |s| s.pending() && !s.dead)
        {
            Ok((slot, _)) => slot,
            Err(_) => {
                self.give_up();
                return raw(frame, &self.fresh);
            }
        };
        if slot.dead {
            drop(slot);
            self.give_up();
            return raw(frame, &self.fresh);
        }
        if slot.pending() {
            drop(slot);
            self.stalled = true;
            if !self.warned_stall {
                self.warned_stall = true;
                tracing::warn!(
                    "mic chain: cleaning took over 100 ms, passing audio through until it caught up"
                );
            }
            return raw(frame, &self.fresh);
        }
        self.stalled = false;
        self.take(&mut slot.output, frame);
    }
}

impl Drop for MicChain {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.hand.slot.lock() {
            slot.quit = true;
        }
        self.hand.cv.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
