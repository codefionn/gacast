//! Synthetic backends for tests: a tone, silence, and a sink that records what it hears.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::analysis::{goertzel_ratio, rms};
use crate::{AudioSink, AudioSource, SAMPLE_RATE};

/// A sine wave at a fixed frequency, at a quarter of full scale unless told otherwise.
#[derive(Debug, Clone)]
pub struct ToneSource {
    hz: f32,
    phase: f64,
    amplitude: f64,
}

impl ToneSource {
    const AMPLITUDE: f64 = 8192.0;

    pub fn new(hz: f32) -> Self {
        Self {
            hz,
            phase: 0.0,
            amplitude: Self::AMPLITUDE,
        }
    }

    /// A tone whose peak is `fraction` of full scale (0.0 to 1.0).
    pub fn with_amplitude(hz: f32, fraction: f32) -> Self {
        Self {
            amplitude: f64::from(fraction.clamp(0.0, 1.0)) * 32767.0,
            ..Self::new(hz)
        }
    }

    pub fn hz(&self) -> f32 {
        self.hz
    }
}

impl AudioSource for ToneSource {
    fn read(&mut self, frame: &mut [i16]) {
        let step = 2.0 * std::f64::consts::PI * f64::from(self.hz) / f64::from(SAMPLE_RATE);
        for s in frame {
            *s = (self.phase.sin() * self.amplitude) as i16;
            self.phase += step;
            if self.phase > 2.0 * std::f64::consts::PI {
                self.phase -= 2.0 * std::f64::consts::PI;
            }
        }
    }
}

/// Zeros, forever.
#[derive(Debug, Default, Clone, Copy)]
pub struct SilenceSource;

impl AudioSource for SilenceSource {
    fn read(&mut self, frame: &mut [i16]) {
        frame.fill(0);
    }
}

/// Keeps the last [`RecordingSink::KEEP_SECONDS`] seconds it was given. Clones share one
/// recording, so a test keeps a handle while the call owns the other.
#[derive(Debug, Clone, Default)]
pub struct RecordingSink {
    inner: Arc<Mutex<Recording>>,
}

#[derive(Debug, Default)]
struct Recording {
    samples: VecDeque<i16>,
    total: u64,
}

impl RecordingSink {
    pub const KEEP_SECONDS: usize = 10;
    /// Share of the energy that must sit at the tone's frequency for [`Self::hears`].
    pub const TONE_RATIO: f32 = 0.6;
    /// RMS below which a recording counts as silent (about -60 dBFS).
    pub const SILENCE_RMS: f32 = 0.001;

    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Recording> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn last(&self, millis: u64) -> Vec<i16> {
        let rec = self.lock();
        let want = (u64::from(SAMPLE_RATE) * millis / 1000) as usize;
        let skip = rec.samples.len().saturating_sub(want);
        rec.samples.iter().skip(skip).copied().collect()
    }

    /// Samples received since creation or the last [`Self::clear`].
    pub fn total_samples(&self) -> u64 {
        self.lock().total
    }

    /// Forgets everything recorded so far.
    pub fn clear(&self) {
        let mut rec = self.lock();
        rec.samples.clear();
        rec.total = 0;
    }

    /// RMS (0.0 to 1.0) over the last `millis` milliseconds.
    pub fn rms_last(&self, millis: u64) -> f32 {
        rms(&self.last(millis))
    }

    /// Whether the last `millis` milliseconds are a tone at `hz`. A window with less than
    /// the full `millis` recorded so far is judged on what exists, but never on nothing.
    pub fn hears_in_last(&self, hz: f32, millis: u64) -> bool {
        let window = self.last(millis);
        !window.is_empty()
            && rms(&window) >= Self::SILENCE_RMS
            && goertzel_ratio(&window, hz, SAMPLE_RATE) >= Self::TONE_RATIO
    }

    /// Whether the last half second is a tone at `hz`.
    pub fn hears(&self, hz: f32) -> bool {
        self.hears_in_last(hz, 500)
    }

    /// Whether the last `millis` milliseconds are silent, with at least that much recorded.
    pub fn silent_for(&self, millis: u64) -> bool {
        let window = self.last(millis);
        let want = (u64::from(SAMPLE_RATE) * millis / 1000) as usize;
        window.len() >= want && rms(&window) < Self::SILENCE_RMS
    }
}

impl AudioSink for RecordingSink {
    fn write(&mut self, frame: &[i16]) {
        let mut rec = self.lock();
        rec.total += frame.len() as u64;
        rec.samples.extend(frame.iter().copied());
        let cap = SAMPLE_RATE as usize * Self::KEEP_SECONDS;
        while rec.samples.len() > cap {
            rec.samples.pop_front();
        }
    }
}

/// One speaker's way into the microphone in an [`EchoRoom`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoomPath {
    /// From the speaker to the microphone, in ms.
    pub delay_ms: f32,
    /// The amplitude of the echo against what the speaker plays.
    pub gain: f32,
    /// A second, weaker reflection this much later, in ms, at a third of `gain`.
    pub reflection_ms: f32,
}

impl RoomPath {
    /// A speaker the microphone does not hear.
    pub const NONE: Self = Self {
        delay_ms: 0.0,
        gain: 0.0,
        reflection_ms: 0.0,
    };
}

/// A room for tests: what its speakers play comes back into its microphone. Each speaker has
/// its own path. Time moves with what the speakers are given: every frame written makes one
/// frame of microphone audio, so it runs as fast as the test drives it.
///
/// `distortion` is the share of a cubic term the speakers add at the peak of the echo setup's
/// sweeps, and `noise` the room noise as a peak in samples.
#[derive(Clone)]
pub struct EchoRoom {
    inner: Arc<Mutex<Room>>,
}

struct Room {
    left: RoomPath,
    right: RoomPath,
    stereo: bool,
    distortion: f32,
    noise: f32,
    seed: u32,
    side: crate::Side,
    played_left: Vec<f32>,
    played_right: Vec<f32>,
    heard: VecDeque<i16>,
}

impl EchoRoom {
    pub fn new(left: RoomPath, right: RoomPath, stereo: bool) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Room {
                left,
                right,
                stereo,
                distortion: 0.0,
                noise: 0.0,
                seed: 1,
                side: crate::Side::Both,
                played_left: Vec::new(),
                played_right: Vec::new(),
                heard: VecDeque::new(),
            })),
        }
    }

    #[must_use]
    pub fn with_distortion(self, distortion: f32) -> Self {
        self.lock().distortion = distortion;
        self
    }

    #[must_use]
    pub fn with_noise(self, peak: f32) -> Self {
        self.lock().noise = peak;
        self
    }

    fn lock(&self) -> MutexGuard<'_, Room> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The room's speakers.
    pub fn speakers(&self) -> Box<dyn AudioSink> {
        Box::new(RoomSpeakers(self.clone()))
    }

    /// The room's microphone.
    pub fn microphone(&self) -> Box<dyn AudioSource> {
        Box::new(RoomMicrophone(self.clone()))
    }
}

impl Room {
    fn echo(&self, played: &[f32], path: RoomPath, at: usize) -> f32 {
        if path.gain == 0.0 {
            return 0.0;
        }
        let rate = SAMPLE_RATE as f32 / 1000.0;
        let d1 = (path.delay_ms * rate).round() as usize;
        let d2 = ((path.delay_ms + path.reflection_ms) * rate).round() as usize;
        let take = |d: usize| at.checked_sub(d).map_or(0.0, |i| played[i]);
        path.gain * (take(d1) + take(d2) / 3.0)
    }
}

struct RoomSpeakers(EchoRoom);

impl AudioSink for RoomSpeakers {
    fn write(&mut self, frame: &[i16]) {
        let mut room = self.0.lock();
        let peak = crate::calibrate::SWEEP_PEAK;
        let d = room.distortion;
        let (to_left, to_right) = match room.side {
            crate::Side::Both => (true, true),
            crate::Side::Left => (true, false),
            crate::Side::Right => (false, true),
        };
        for &s in frame {
            let x = f32::from(s) / 32768.0;
            let x = x + d * x * x * x / (peak * peak);
            room.played_left.push(if to_left { x } else { 0.0 });
            room.played_right.push(if to_right { x } else { 0.0 });
            let at = room.played_left.len() - 1;
            let y = room.echo(&room.played_left, room.left, at)
                + room.echo(&room.played_right, room.right, at);
            room.seed = room
                .seed
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223);
            let n = ((room.seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0) * room.noise;
            let v = (y * 32768.0 + n).round().clamp(-32768.0, 32767.0) as i16;
            room.heard.push_back(v);
        }
    }

    fn route(&mut self, side: crate::Side) -> bool {
        let mut room = self.0.lock();
        if side != crate::Side::Both && !room.stereo {
            room.side = crate::Side::Both;
            return false;
        }
        room.side = side;
        true
    }
}

struct RoomMicrophone(EchoRoom);

impl AudioSource for RoomMicrophone {
    fn read(&mut self, frame: &mut [i16]) {
        let mut room = self.0.lock();
        for s in frame {
            *s = room.heard.pop_front().unwrap_or(0);
        }
    }

    fn drain(&mut self, out: &mut Vec<i16>) -> bool {
        out.extend(self.0.lock().heard.drain(..));
        true
    }
}
