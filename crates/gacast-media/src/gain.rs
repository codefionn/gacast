//! Automatic gain control: brings speech to a fixed level without pumping on silence.
//!
//! Frames whose RMS is below [`GATE_DBFS`] do not count as speech. They neither raise the
//! gain nor feed the level estimate, so a quiet room is not turned up. The gain is held
//! through short pauses and drifts back towards 1.0 (0 dB) after half a second of quiet.
//! A peak limiter at [`LIMIT`] follows the gain, so loud speech does not clip.
//!
//! While the speakers play the far end, the chain calls [`GainControl::process_echo`]: the
//! gain stops adapting and stays at [`ECHO_MAX_GAIN_DB`] at most, so what echo cancellation
//! leaves of the echo is not boosted into a loop between the two ends.

use crate::FRAME_SAMPLES;

/// Level the speech is brought to, RMS in dBFS.
pub const TARGET_DBFS: f32 = -18.0;
/// Frames quieter than this (RMS, dBFS) are treated as silence.
pub const GATE_DBFS: f32 = -55.0;
/// How far above the noise floor a frame must be to count as speech, in dB.
pub const ONSET_DB: f32 = 6.0;
/// A noise suppressor that took out more than this many dB found noise, not speech.
pub const NOISE_REMOVED_DB: f32 = 8.0;
/// Rise of the noise floor per 10 ms frame, in dB (3 dB per second).
const FLOOR_RISE_DB: f32 = 0.03;
/// Largest boost, in dB.
pub const MAX_GAIN_DB: f32 = 30.0;
/// Largest boost while the speakers play the far end, in dB. What echo cancellation leaves
/// of the echo is boosted too, and back at the far end it is picked up again: a large boost
/// on both ends closes the loop and rings.
pub const ECHO_MAX_GAIN_DB: f32 = 10.0;
/// Largest cut, in dB.
pub const MIN_GAIN_DB: f32 = -20.0;
/// Peak the output never exceeds, as a fraction of full scale.
pub const LIMIT: f32 = 0.9;

/// Gain rise per 10 ms frame of speech, in dB (30 dB per second).
const UP_DB: f32 = 0.3;
/// Gain fall per 10 ms frame, in dB (150 dB per second).
const DOWN_DB: f32 = 1.5;
/// Quiet frames before the gain starts to relax.
const HOLD_FRAMES: u32 = 50;
/// Relaxation towards 0 dB per quiet frame after the hold, in dB (3 dB per second).
const RELAX_DB: f32 = 0.03;
/// Weight of a speech frame in the level estimate.
const LEVEL_WEIGHT: f32 = 0.05;
/// Release of the limiter per sample.
const LIMITER_RELEASE: f32 = 0.0005;

/// Speech level control for one 48 kHz mono stream.
#[derive(Debug, Clone)]
pub struct GainControl {
    /// Running mean of the power (full scale 1.0) of speech frames.
    power: f32,
    seeded: bool,
    gain_db: f32,
    quiet: u32,
    limiter: f32,
    /// Noise floor estimate in dBFS, `None` until the first frame.
    floor_db: Option<f32>,
}

impl Default for GainControl {
    fn default() -> Self {
        Self::new()
    }
}

impl GainControl {
    pub fn new() -> Self {
        Self {
            power: 0.0,
            seeded: false,
            gain_db: 0.0,
            quiet: 0,
            limiter: 1.0,
            floor_db: None,
        }
    }

    /// The gain applied to the latest frame, in dB.
    pub fn gain_db(&self) -> f32 {
        self.gain_db
    }

    /// Forgets the level and goes back to 0 dB.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Adjusts one frame in place.
    pub fn process(&mut self, frame: &mut [i16]) {
        self.process_with(frame, None);
    }

    /// Adjusts one frame in place. `removed_db` is how much a noise suppressor in front took
    /// out of the recent audio, in dB (smoothed over about 100 ms), when there is one. A
    /// suppressor that removes more than [`NOISE_REMOVED_DB`] has found noise, not speech, so
    /// the frame does not raise the gain, however loud the rest is.
    pub fn process_with(&mut self, frame: &mut [i16], removed_db: Option<f32>) {
        self.run(frame, removed_db, false);
    }

    /// Adjusts one frame that a voice gate in front shut out. It counts as a pause whatever
    /// its level, so a voice the gate keeps out (someone else in the room) never moves the
    /// gain.
    pub fn process_held(&mut self, frame: &mut [i16]) {
        self.run(frame, None, true);
    }

    /// Adjusts one frame while the speakers play the far end. What is left of the echo
    /// must not count as speech, so the frame moves neither the level, the noise floor nor
    /// the pause count, and a gain above [`ECHO_MAX_GAIN_DB`] comes down to it.
    pub fn process_echo(&mut self, frame: &mut [i16]) {
        if self.gain_db > ECHO_MAX_GAIN_DB {
            self.gain_db = (self.gain_db - DOWN_DB).max(ECHO_MAX_GAIN_DB);
        }
        self.apply(frame);
    }

    fn run(&mut self, frame: &mut [i16], removed_db: Option<f32>, held: bool) {
        debug_assert!(frame.len() <= FRAME_SAMPLES * 4);
        let frame_rms = crate::rms(frame);
        let frame_db = 20.0 * frame_rms.max(1e-9).log10();
        let floor = match self.floor_db {
            Some(f) if frame_db >= f => (f + FLOOR_RISE_DB).min(frame_db),
            _ => frame_db,
        };
        self.floor_db = Some(floor);
        let noise = removed_db.is_some_and(|r| r > NOISE_REMOVED_DB);
        if !held && frame_db >= GATE_DBFS && frame_db >= floor + ONSET_DB && !noise {
            self.quiet = 0;
            let p = frame_rms * frame_rms;
            if self.seeded {
                self.power += (p - self.power) * LEVEL_WEIGHT;
            } else {
                self.power = p;
                self.seeded = true;
            }
            let level_db = 10.0 * self.power.max(1e-12).log10();
            let want = (TARGET_DBFS - level_db).clamp(MIN_GAIN_DB, MAX_GAIN_DB);
            if want > self.gain_db {
                self.gain_db = (self.gain_db + UP_DB).min(want);
            } else {
                self.gain_db = (self.gain_db - DOWN_DB).max(want);
            }
        } else {
            self.quiet = self.quiet.saturating_add(1);
            if self.quiet > HOLD_FRAMES {
                self.seeded = false;
                self.gain_db = if self.gain_db > 0.0 {
                    (self.gain_db - RELAX_DB).max(0.0)
                } else {
                    (self.gain_db + RELAX_DB).min(0.0)
                };
            }
        }
        self.apply(frame);
    }

    /// The gain and the limiter.
    fn apply(&mut self, frame: &mut [i16]) {
        let gain = 10f32.powf(self.gain_db / 20.0);
        let ceiling = LIMIT * 32768.0;
        for s in frame.iter_mut() {
            let y = f32::from(*s) * gain;
            let need = (ceiling / y.abs().max(1.0)).min(1.0);
            if need < self.limiter {
                self.limiter = need;
            } else {
                self.limiter += (1.0 - self.limiter) * LIMITER_RELEASE;
            }
            *s = (y * self.limiter).round().clamp(-32768.0, 32767.0) as i16;
        }
    }
}
