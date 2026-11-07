//! Level meter, speaking detector and tone detector. Pure functions over `i16` samples.

use crate::FRAME_SAMPLES;

/// Root mean square of `samples`, from 0.0 (silence) to 1.0 (full scale square wave).
pub fn rms(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples
        .iter()
        .map(|&s| {
            let x = f64::from(s) / 32768.0;
            x * x
        })
        .sum();
    (sum / samples.len() as f64).sqrt() as f32
}

/// How much of the energy in `samples` sits at `hz`, from 0.0 to about 1.0.
///
/// A Goertzel filter gives the power of one frequency bin. Dividing by the total energy
/// makes the result independent of volume: a pure tone at `hz` scores near 1.0, noise or
/// another tone scores near 0.0, and silence scores 0.0.
pub fn goertzel_ratio(samples: &[i16], hz: f32, sample_rate: u32) -> f32 {
    let n = samples.len();
    if n == 0 {
        return 0.0;
    }
    let omega = 2.0 * std::f64::consts::PI * f64::from(hz) / f64::from(sample_rate);
    let coeff = 2.0 * omega.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    let mut energy = 0.0f64;
    for &x in samples {
        let x = f64::from(x) / 32768.0;
        energy += x * x;
        let s0 = x + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    if energy <= f64::EPSILON {
        return 0.0;
    }
    let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    (2.0 * power / (n as f64 * energy)).clamp(0.0, 1.5) as f32
}

/// A running level: the RMS of the latest frame, with a peak that falls back slowly.
#[derive(Debug, Default, Clone)]
pub struct LevelMeter {
    level: f32,
    peak: f32,
}

impl LevelMeter {
    /// Peak fall per frame. At 10 ms frames the peak drops from 1.0 to 0 in about 0.7 s.
    const FALL: f32 = 0.015;

    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds one frame and returns its level.
    pub fn push(&mut self, frame: &[i16]) -> f32 {
        self.level = rms(frame);
        self.peak = self.level.max(self.peak - Self::FALL);
        self.level
    }

    /// RMS of the latest frame.
    pub fn level(&self) -> f32 {
        self.level
    }

    /// Highest recent level.
    pub fn peak(&self) -> f32 {
        self.peak
    }
}

/// The quietest level the gauge shows, in dB below full scale. Room noise sits under it.
const GAUGE_FLOOR_DB: f32 = -60.0;
/// The level that fills the gauge. Speech close to the microphone reaches it.
const GAUGE_FULL_DB: f32 = -12.0;
/// How far the shown level falls per 10 ms frame, in percent: full to empty in a third of a
/// second, so the fill follows syllables without flickering.
const GAUGE_FALL: f32 = 3.0;

/// How loud `rms` is on a scale a person reads: 0 at the floor, 100 at a loud voice. The scale
/// is in decibels, so a voice twice as loud moves the fill by the same step anywhere on it.
pub fn level_percent(rms: f32) -> f32 {
    if rms <= 0.0 {
        return 0.0;
    }
    db_percent(20.0 * rms.log10())
}

/// Where a level of `db` dBFS sits on the same scale as [`level_percent`].
pub fn db_percent(db: f32) -> f32 {
    ((db - GAUGE_FLOOR_DB) / (GAUGE_FULL_DB - GAUGE_FLOOR_DB) * 100.0).clamp(0.0, 100.0)
}

/// The microphone's level for the UI: how loud it is in percent, and whether the user counts
/// as speaking. The audio task writes it every frame and the UI thread reads it when it draws.
/// Clones share the value.
#[derive(Debug, Clone, Default)]
pub struct LevelGauge {
    packed: std::sync::Arc<std::sync::atomic::AtomicU16>,
}

impl LevelGauge {
    const SPEAKING: u16 = 1 << 8;

    pub fn new() -> Self {
        Self::default()
    }

    /// Writes the level of one frame. The shown level rises at once and falls by
    /// [`GAUGE_FALL`] a frame.
    pub fn push(&self, rms: f32, speaking: bool) {
        let (shown, _) = self.get();
        let percent = level_percent(rms).max(f32::from(shown) - GAUGE_FALL);
        self.set(percent.round() as u8, speaking);
    }

    /// Writes the level as it is, with no fall.
    pub fn set(&self, percent: u8, speaking: bool) {
        let flag = if speaking { Self::SPEAKING } else { 0 };
        self.packed.store(
            u16::from(percent.min(100)) | flag,
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    /// The level in percent, and whether the user is speaking.
    pub fn get(&self) -> (u8, bool) {
        let packed = self.packed.load(std::sync::atomic::Ordering::Relaxed);
        ((packed & 0xFF) as u8, packed & Self::SPEAKING != 0)
    }
}

/// Decides when someone is speaking: the RMS is over the threshold, and stays "speaking"
/// for 200 ms after the last loud frame so gaps between words do not flicker.
#[derive(Debug, Clone)]
pub struct SpeakingDetector {
    threshold: f32,
    hold_frames: u32,
    left: u32,
    speaking: bool,
}

impl SpeakingDetector {
    /// RMS that counts as speech. About -34 dBFS: above room noise, below a quiet voice.
    pub const DEFAULT_THRESHOLD: f32 = 0.02;
    /// 200 ms of 10 ms frames.
    pub const HOLD_FRAMES: u32 = 20;

    pub fn new() -> Self {
        Self::with_threshold(Self::DEFAULT_THRESHOLD)
    }

    pub fn with_threshold(threshold: f32) -> Self {
        Self {
            threshold,
            hold_frames: Self::HOLD_FRAMES,
            left: 0,
            speaking: false,
        }
    }

    /// Feeds one 10 ms frame. Returns `Some(now_speaking)` when the state changed.
    pub fn push(&mut self, frame: &[i16]) -> Option<bool> {
        debug_assert!(frame.len() <= FRAME_SAMPLES * 4);
        if rms(frame) >= self.threshold {
            self.left = self.hold_frames;
        } else {
            self.left = self.left.saturating_sub(1);
        }
        let now = self.left > 0;
        if now == self.speaking {
            None
        } else {
            self.speaking = now;
            Some(now)
        }
    }

    pub fn is_speaking(&self) -> bool {
        self.speaking
    }
}

impl Default for SpeakingDetector {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gauge_scale_runs_from_the_floor_to_a_loud_voice() {
        assert_eq!(level_percent(0.0), 0.0);
        // -60 dB and under is empty, -12 dB and over is full.
        assert_eq!(level_percent(0.001), 0.0);
        assert_eq!(level_percent(0.0005), 0.0);
        assert_eq!(level_percent(0.5), 100.0);
        // -36 dB is half way.
        let half = level_percent(10f32.powf(-36.0 / 20.0));
        assert!((half - 50.0).abs() < 0.5, "{half}");
    }

    #[test]
    fn the_gauge_rises_at_once_and_falls_slowly() {
        let gauge = LevelGauge::new();
        let reader = gauge.clone();
        gauge.push(0.5, true);
        assert_eq!(reader.get(), (100, true));
        // Silence: the fill drops a step a frame and the flag goes at once.
        gauge.push(0.0, false);
        assert_eq!(reader.get(), (97, false));
        for _ in 0..40 {
            gauge.push(0.0, false);
        }
        assert_eq!(reader.get(), (0, false));
    }
}
