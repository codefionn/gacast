//! Automatic gain control: brings speech to a fixed level without pumping on silence.
//!
//! Frames whose RMS is below [`GATE_DBFS`] do not count as speech. They neither raise the
//! gain nor feed the level estimate, so a quiet room is not turned up.
//!
//! The first [`LEARN_FRAMES`] frames of speech learn the level: the estimate is their mean in
//! dB, so one click or plosive does not pass for a loud voice, the gain rises fast, and it
//! does not cut. A quiet microphone reaches the target within the first words instead of
//! after seconds of talking. Pauses keep the gain and the level; only after
//! [`RELAX_AFTER_FRAMES`] of quiet does the gain drift back towards 1.0 (0 dB).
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
/// Gain rise per 10 ms frame of speech while the level is learnt, in dB (150 dB per second).
const FAST_UP_DB: f32 = 1.5;
/// Frames of speech the level is learnt from, 300 ms of talking.
pub const LEARN_FRAMES: u32 = 30;
/// Rise of the applied gain per frame back to the gain after the far end stopped, in dB.
const ECHO_RECOVER_DB: f32 = 3.0;
/// Gain fall per 10 ms frame, in dB (150 dB per second).
const DOWN_DB: f32 = 1.5;
/// Quiet frames before the gain starts to relax, 10 seconds: a pause between two turns of
/// a conversation keeps the gain.
pub const RELAX_AFTER_FRAMES: u32 = 1_000;
/// Relaxation towards 0 dB per quiet frame after the hold, in dB (3 dB per second).
const RELAX_DB: f32 = 0.03;
/// Weight of a speech frame in the level estimate.
const LEVEL_WEIGHT: f32 = 0.05;
/// Release of the limiter per sample.
const LIMITER_RELEASE: f32 = 0.0005;

/// The mean of `powers` without the loudest tenth of them (at least one from three on), so a
/// click or a plosive among the first words does not pass for the level of the voice.
/// Sorts `powers` in place.
fn trimmed_mean(powers: &mut [f32]) -> f32 {
    powers.sort_unstable_by(f32::total_cmp);
    let drop = if powers.len() >= 3 {
        powers.len().div_ceil(10)
    } else {
        0
    };
    let kept = &powers[..powers.len() - drop];
    kept.iter().sum::<f32>() / kept.len() as f32
}

/// Speech level control for one 48 kHz mono stream.
#[derive(Debug, Clone)]
pub struct GainControl {
    /// Running mean of the power (full scale 1.0) of speech frames.
    power: f32,
    /// Frames of speech heard, up to [`LEARN_FRAMES`] and a little past.
    learned: u32,
    /// The powers of the speech frames the level is learnt from.
    learn: [f32; LEARN_FRAMES as usize],
    /// The gain the level asks for, in dB.
    target_db: f32,
    /// The gain applied to the latest frame, in dB: `target_db`, held down while the far end
    /// plays.
    applied_db: f32,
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
            learned: 0,
            learn: [0.0; LEARN_FRAMES as usize],
            target_db: 0.0,
            applied_db: 0.0,
            quiet: 0,
            limiter: 1.0,
            floor_db: None,
        }
    }

    /// The gain applied to the latest frame, in dB.
    pub fn gain_db(&self) -> f32 {
        self.applied_db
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
    /// the pause count, and a gain above [`ECHO_MAX_GAIN_DB`] comes down to it. The learnt
    /// gain stays: once the far end stops, the voice is back at its level within a few
    /// frames instead of climbing from the cap.
    pub fn process_echo(&mut self, frame: &mut [i16]) {
        let cap = self.target_db.min(ECHO_MAX_GAIN_DB);
        if self.applied_db > cap {
            self.applied_db = (self.applied_db - DOWN_DB).max(cap);
        } else {
            self.applied_db = cap.min(self.applied_db + ECHO_RECOVER_DB);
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
            self.learned = self.learned.saturating_add(1);
            let learning = self.learned <= LEARN_FRAMES;
            let level_db = if learning {
                let n = self.learned as usize;
                self.learn[n - 1] = p;
                self.power = trimmed_mean(&mut self.learn[..n]);
                10.0 * self.power.max(1e-12).log10()
            } else {
                self.power += (p - self.power) * LEVEL_WEIGHT;
                10.0 * self.power.max(1e-12).log10()
            };
            let mut want = (TARGET_DBFS - level_db).clamp(MIN_GAIN_DB, MAX_GAIN_DB);
            // Before the level is known a cut would only make a quiet voice quieter.
            if learning {
                want = want.max(0.0);
            }
            let up = if learning { FAST_UP_DB } else { UP_DB };
            if want > self.target_db {
                self.target_db = (self.target_db + up).min(want);
            } else {
                self.target_db = (self.target_db - DOWN_DB).max(want);
            }
        } else {
            self.quiet = self.quiet.saturating_add(1);
            if self.quiet > RELAX_AFTER_FRAMES {
                self.target_db = if self.target_db > 0.0 {
                    (self.target_db - RELAX_DB).max(0.0)
                } else {
                    (self.target_db + RELAX_DB).min(0.0)
                };
            }
        }
        // Back from the far end the applied gain catches up in a few frames.
        self.applied_db = if self.applied_db < self.target_db {
            (self.applied_db + ECHO_RECOVER_DB).min(self.target_db)
        } else {
            self.target_db
        };
        self.apply(frame);
    }

    /// The gain and the limiter.
    fn apply(&mut self, frame: &mut [i16]) {
        let gain = 10f32.powf(self.applied_db / 20.0);
        let ceiling = LIMIT * 32768.0;
        for s in frame.iter_mut() {
            let y = f32::from(*s) * gain;
            let need = (ceiling / y.abs().max(1.0)).min(1.0);
            if need < self.limiter {
                self.limiter = need;
            } else {
                // The release never lets a sample past the ceiling.
                self.limiter = (self.limiter + (1.0 - self.limiter) * LIMITER_RELEASE).min(need);
            }
            *s = (y * self.limiter).round().clamp(-32768.0, 32767.0) as i16;
        }
    }
}
