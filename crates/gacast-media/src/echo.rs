//! Echo cancellation for the microphone, around the pure Rust WebRTC AEC3 port in `aec3`.
//!
//! The far end is what gacast plays on the speakers. The output path hands every frame it
//! plays to a [`FarEnd`], and the microphone chain drains that into [`EchoCanceller::push_far`]
//! before it cleans each captured frame with [`EchoCanceller::process`].
//!
//! The far end has to be what the speakers play, sample for sample. AEC3 finds the delay
//! from the far end to its echo, but every jump in that delay costs it about a second to find
//! again, and the echo leaks while it looks. So a device sink records the far end in its
//! stream callback, as the device takes each sample, with [`PlayedTap`]. Samples the sink
//! drops because it fell behind never reach the far end, and the silence it plays when it
//! runs dry does. [`FarEndTee`] asks the sink to do that ([`AudioSink::tap`]) and only
//! records the frames itself for a sink that cannot.
//!
//! `FarEnd` is a small ring of whole frames behind a mutex. It is allocated once. When the
//! microphone side falls behind, the oldest frames are dropped, so the far end never grows.
//!
//! A far end can also be everything the system plays, recorded where the system mixes it
//! for the speakers. Then echo cancellation removes the sound of other apps too, and of
//! another gacast on the same computer, whose playback gacast's own tap never sees. Two
//! writers then share one far end through [`FarEnd::gated`] handles, and one switch picks
//! which one is heard, so the far end never holds both at once.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use aec3::api::config::{EchoCanceller3Config, MaskingThresholds};
use aec3::api::control::EchoControl;
use aec3::audio_processing::aec3::echo_canceller3::EchoCanceller3;
use aec3::audio_processing::audio_buffer::AudioBuffer;

use crate::{AudioSink, FRAME_SAMPLES, SAMPLE_RATE, Side};

/// Frames the far end keeps for the microphone side: 200 ms.
const FAR_FRAMES: usize = 20;

struct Ring {
    frames: Box<[[i16; FRAME_SAMPLES]]>,
    /// Index of the oldest frame and the number of frames held.
    head: usize,
    len: usize,
}

/// What the speakers play, shared between the output path and the microphone chain.
///
/// Cloning gives another handle to the same ring.
#[derive(Clone)]
pub struct FarEnd {
    ring: Arc<Mutex<Ring>>,
    /// A handle that only stores while the switch is set as it says.
    gate: Option<(Arc<AtomicBool>, bool)>,
}

impl Default for FarEnd {
    fn default() -> Self {
        Self::new()
    }
}

impl FarEnd {
    pub fn new() -> Self {
        Self {
            ring: Arc::new(Mutex::new(Ring {
                frames: vec![[0; FRAME_SAMPLES]; FAR_FRAMES].into_boxed_slice(),
                head: 0,
                len: 0,
            })),
            gate: None,
        }
    }

    /// Another handle to the same far end whose [`push`](Self::push) only stores while
    /// `switch` is `stores_when`. Two writers with opposite gates take turns on one far end.
    #[must_use]
    pub fn gated(&self, switch: Arc<AtomicBool>, stores_when: bool) -> Self {
        Self {
            ring: self.ring.clone(),
            gate: Some((switch, stores_when)),
        }
    }

    /// Stores one played frame. The oldest frame goes when the ring is full. A gated handle
    /// whose gate is shut drops it.
    pub fn push(&self, frame: &[i16]) {
        debug_assert_eq!(frame.len(), FRAME_SAMPLES);
        if let Some((switch, stores_when)) = &self.gate
            && switch.load(Ordering::Relaxed) != *stores_when
        {
            return;
        }
        let Ok(mut r) = self.ring.lock() else { return };
        if r.len == FAR_FRAMES {
            r.head = (r.head + 1) % FAR_FRAMES;
            r.len -= 1;
        }
        let at = (r.head + r.len) % FAR_FRAMES;
        let n = frame.len().min(FRAME_SAMPLES);
        r.frames[at][..n].copy_from_slice(&frame[..n]);
        r.len += 1;
    }

    /// Hands the oldest stored frame to `f`, if there is one. `f` runs after the lock is
    /// released, so a slow `f` never holds up the speakers' stream callback.
    pub fn pop_with(&self, f: impl FnOnce(&[i16])) -> bool {
        let mut frame = [0i16; FRAME_SAMPLES];
        {
            let Ok(mut r) = self.ring.lock() else {
                return false;
            };
            if r.len == 0 {
                return false;
            }
            let at = r.head;
            r.head = (r.head + 1) % FAR_FRAMES;
            r.len -= 1;
            frame.copy_from_slice(&r.frames[at]);
        }
        f(&frame);
        true
    }

    /// Drops everything stored.
    pub fn clear(&self) {
        if let Ok(mut r) = self.ring.lock() {
            r.len = 0;
        }
    }
}

/// Collects samples as a device plays them and hands them to a [`FarEnd`] in whole frames.
///
/// A device sink keeps one in its stream callback and records every sample it takes,
/// silence included. It allocates nothing.
pub struct PlayedTap {
    far: FarEnd,
    frame: [i16; FRAME_SAMPLES],
    len: usize,
}

impl PlayedTap {
    pub fn new(far: FarEnd) -> Self {
        Self {
            far,
            frame: [0; FRAME_SAMPLES],
            len: 0,
        }
    }

    /// Records one sample the device took.
    pub fn record(&mut self, sample: i16) {
        self.frame[self.len] = sample;
        self.len += 1;
        if self.len == FRAME_SAMPLES {
            self.far.push(&self.frame);
            self.len = 0;
        }
    }
}

/// A sink that plays into `inner` and gives what plays to a [`FarEnd`].
///
/// It asks `inner` to record the far end where the device plays it ([`AudioSink::tap`]).
/// Only when `inner` cannot does the tee record each frame as it is written.
pub struct FarEndTee {
    inner: Box<dyn AudioSink>,
    far: FarEnd,
    /// Whether `inner` records the far end itself.
    tapped: bool,
}

impl FarEndTee {
    pub fn new(mut inner: Box<dyn AudioSink>, far: FarEnd) -> Self {
        let tapped = inner.tap(&far);
        Self { inner, far, tapped }
    }
}

impl AudioSink for FarEndTee {
    fn write(&mut self, frame: &[i16]) {
        if !self.tapped {
            self.far.push(frame);
        }
        self.inner.write(frame);
    }

    fn tap(&mut self, far: &FarEnd) -> bool {
        self.inner.tap(far)
    }

    fn route(&mut self, side: Side) -> bool {
        self.inner.route(side)
    }
}

/// How AEC3 is set up for one microphone and one pair of speakers, from an echo setup
/// ([`crate::calibrate`]). The default is AEC3's own setup.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EchoTuning {
    /// Where the echo starts, in ms after the far end plays. AEC3 starts out aligned there
    /// instead of at its own guess, so it removes echo from the first second of a call.
    /// `None` keeps AEC3's guess.
    pub delay_ms: Option<u16>,
    /// How long the echo lasts from where it starts, in ms: the length of the filter that
    /// models it. AEC3's own is [`EchoTuning::DEFAULT_LENGTH_MS`].
    pub length_ms: u16,
    /// The echo path's power gain AEC3 assumes until its filter has learned the real one.
    pub echo_gain: f32,
    /// How hard the suppressor works on what the filter leaves: -1 light, 0 AEC3's own,
    /// 1 strong, 2 strongest. Stronger cuts more echo, and more of the near end while both
    /// talk. Light is for an echo close to the room's noise, where the suppressor would
    /// mostly cut the voice.
    pub suppression: i8,
}

impl Default for EchoTuning {
    fn default() -> Self {
        Self {
            delay_ms: None,
            length_ms: Self::DEFAULT_LENGTH_MS,
            echo_gain: 1.0,
            suppression: 0,
        }
    }
}

impl EchoTuning {
    /// AEC3's own filter: 13 blocks of 4 ms.
    pub const DEFAULT_LENGTH_MS: u16 = 52;
    /// The longest filter a tuning asks for: 32 blocks. Longer costs more CPU than the echo
    /// it would still catch is worth.
    pub const MAX_LENGTH_MS: u16 = 128;
    /// The lightest suppression.
    pub const LIGHT_SUPPRESSION: i8 = -1;
    /// The strongest suppression.
    pub const MAX_SUPPRESSION: i8 = 2;
    const BLOCK_MS: u16 = 4;

    /// `self` with every number in its range.
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            delay_ms: self.delay_ms.map(|d| d.min(500)),
            length_ms: self
                .length_ms
                .clamp(Self::DEFAULT_LENGTH_MS, Self::MAX_LENGTH_MS),
            echo_gain: if self.echo_gain.is_finite() {
                self.echo_gain.clamp(0.01, 8.0)
            } else {
                1.0
            },
            suppression: self
                .suppression
                .clamp(Self::LIGHT_SUPPRESSION, Self::MAX_SUPPRESSION),
        }
    }

    /// The AEC3 configuration of this tuning.
    pub fn config(&self) -> EchoCanceller3Config {
        let t = self.clamped();
        let mut c = EchoCanceller3Config::default();
        let blocks = usize::from(t.length_ms.div_ceil(Self::BLOCK_MS));
        // The initial filters too: AEC3 uses them for its first seconds, and a tuned
        // canceller should catch the whole echo from the start.
        for len in [
            &mut c.filter.main.length_blocks,
            &mut c.filter.shadow.length_blocks,
            &mut c.filter.main_initial.length_blocks,
            &mut c.filter.shadow_initial.length_blocks,
        ] {
            *len = (*len).max(blocks);
        }
        if let Some(delay) = t.delay_ms {
            // One block early: AEC3 keeps headroom in front of the echo itself.
            c.delay.default_delay = usize::from(delay / Self::BLOCK_MS).saturating_sub(1);
        }
        c.ep_strength.default_gain = t.echo_gain;
        if t.suppression < 0 {
            // Light: the suppressor lets through echo up to about twice the near end in
            // the low bands and as loud as it in the high ones, in both of its states. On
            // a recorded double talk with the echo 30 dB down, this cut a third fewer of
            // the voice's loud frames, and an echo 8 dB over the room's noise still ended
            // at the noise.
            for s in [
                &mut c.suppressor.normal_tuning,
                &mut c.suppressor.nearend_tuning,
            ] {
                s.mask_lf = MaskingThresholds::new(2.0, 2.4, s.mask_lf.emr_transparent);
                s.mask_hf = MaskingThresholds::new(1.0, 1.2, s.mask_hf.emr_transparent);
            }
            return c;
        }
        let (lf, hf, len) = match t.suppression {
            0 => return c,
            1 => ((0.2, 0.3), (0.05, 0.07), 0.88),
            _ => ((0.12, 0.2), (0.03, 0.05), 0.92),
        };
        let n = &mut c.suppressor.normal_tuning;
        n.mask_lf = MaskingThresholds::new(lf.0, lf.1, n.mask_lf.emr_transparent);
        n.mask_hf = MaskingThresholds::new(hf.0, hf.1, n.mask_hf.emr_transparent);
        c.ep_strength.default_len = len;
        c
    }
}

/// Removes what the speakers played from what the microphone heard.
///
/// 48 kHz mono, 10 ms frames. AEC3 finds the echo delay on its own, so the caller does not
/// have to know how far the speakers are from the microphone. Before the filter has
/// converged (the first second or so of far-end audio) the echo is only partly removed.
pub struct EchoCanceller {
    aec: EchoCanceller3,
    far: AudioBuffer,
    near: AudioBuffer,
}

impl Default for EchoCanceller {
    fn default() -> Self {
        Self::new()
    }
}

impl EchoCanceller {
    pub fn new() -> Self {
        Self::with_tuning(&EchoTuning::default())
    }

    /// A canceller set up by an echo setup.
    pub fn with_tuning(tuning: &EchoTuning) -> Self {
        let rate = SAMPLE_RATE as usize;
        let buffer = || AudioBuffer::from_sample_rates(rate, 1, rate, 1, rate);
        Self {
            aec: EchoCanceller3::new(tuning.config(), rate as i32, 1, 1),
            far: buffer(),
            near: buffer(),
        }
    }

    /// Feeds one frame the speakers play. Call it for every frame, also for silence.
    pub fn push_far(&mut self, frame: &[i16]) {
        let dst = self.far.channel_mut(0);
        for (d, &s) in dst.iter_mut().zip(frame) {
            *d = f32::from(s);
        }
        self.far.split_into_frequency_bands();
        self.aec.analyze_render(&mut self.far);
    }

    /// Cleans one microphone frame in place.
    pub fn process(&mut self, frame: &mut [i16]) {
        let dst = self.near.channel_mut(0);
        for (d, &s) in dst.iter_mut().zip(frame.iter()) {
            *d = f32::from(s);
        }
        self.aec.analyze_capture(&mut self.near);
        self.near.split_into_frequency_bands();
        self.aec.process_capture(&mut self.near, false);
        self.near.merge_frequency_bands();
        for (o, &s) in frame.iter_mut().zip(self.near.channel(0)) {
            *o = s.round().clamp(-32768.0, 32767.0) as i16;
        }
    }

    /// The echo return loss enhancement AEC3 reports, in dB.
    pub fn reported_erle_db(&self) -> f64 {
        self.aec.metrics().echo_return_loss_enhancement
    }

    /// What AEC3 reports about itself: the echo delay it found, how much echo it removes,
    /// and how unevenly the far end and the microphone arrive.
    pub fn report(&self) -> EchoReport {
        let m = self.aec.metrics();
        EchoReport {
            delay_ms: m.delay_ms,
            erl_db: m.echo_return_loss,
            erle_db: m.echo_return_loss_enhancement,
            render_jitter: (m.render_jitter_min, m.render_jitter_max),
            capture_jitter: (m.capture_jitter_min, m.capture_jitter_max),
        }
    }
}

/// A snapshot of [`EchoCanceller::report`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EchoReport {
    /// The delay from the far end to its echo in the microphone that AEC3 aligns to, in ms.
    pub delay_ms: i32,
    /// How much quieter the echo is than the far end, in dB.
    pub erl_db: f64,
    /// How much of the echo AEC3 removes, in dB.
    pub erle_db: f64,
    /// Fewest and most far end frames between two microphone frames.
    pub render_jitter: (i32, i32),
    /// Fewest and most microphone frames between two far end frames.
    pub capture_jitter: (i32, i32),
}
