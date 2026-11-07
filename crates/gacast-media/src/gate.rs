//! Voice gate: sends silence while the user is not speaking.
//!
//! The chain asks the gate about each 10 ms frame after noise suppression and before gain
//! control. Gain control raises the floor in pauses, so a fixed threshold after it would
//! drift. In [`GateMode::Manual`] a frame is loud when its RMS reaches the threshold in
//! dBFS. In [`GateMode::Automatic`] the gate tracks the noise floor and a frame is loud when
//! it is [`AUTO_MARGIN_DB`] above it.
//!
//! The gate opens on the first loud frame. There is no lookahead, so the first frame of a
//! word can lose its first 5 ms to the fade-in, and nothing more. It stays open for the
//! release time after the last loud frame, then fades out over 20 ms. A fade, not a cut,
//! because a step to zero clicks.
//!
//! A single loud frame (a key press) does not get the full release. Until the gate has
//! heard [`CONFIRM_FRAMES`] loud frames since it opened, it closes after
//! [`UNCONFIRMED_HOLD_FRAMES`] quiet ones. A syllable is longer than that, so speech keeps
//! the full release, and a keyboard opens the gate for 30 ms instead of 250.

use crate::FRAME_SAMPLES;

/// Lowest manual threshold, RMS in dBFS.
pub const MIN_THRESHOLD_DB: f32 = -60.0;
/// Highest manual threshold, RMS in dBFS.
pub const MAX_THRESHOLD_DB: f32 = -20.0;
/// Threshold of a fresh manual gate. Low enough for a quiet voice on a headset.
pub const DEFAULT_THRESHOLD_DB: f32 = -40.0;
/// Shortest release. Below about 150 ms the ends of words get cut.
pub const MIN_RELEASE_MS: u32 = 100;
/// Longest release.
pub const MAX_RELEASE_MS: u32 = 1000;
/// Release of a fresh gate.
pub const DEFAULT_RELEASE_MS: u32 = 250;
/// How far above the noise floor a frame must be to open the automatic gate, in dB.
pub const AUTO_MARGIN_DB: f32 = 10.0;
/// The automatic gate never opens below this, RMS in dBFS: it is silence whatever the floor.
pub const AUTO_MIN_DB: f32 = -60.0;
/// Rise of the automatic noise floor per frame, in dB (3 dB per second).
const FLOOR_RISE_DB: f32 = 0.03;
/// Loud frames after opening that make the gate trust it heard speech.
pub const CONFIRM_FRAMES: u32 = 3;
/// Quiet frames before a gate that was not confirmed closes.
pub const UNCONFIRMED_HOLD_FRAMES: u32 = 3;
/// Fade-in length in samples (5 ms).
const FADE_IN: f32 = 240.0;
/// Fade-out length in samples (20 ms).
const FADE_OUT: f32 = 960.0;

/// How the gate decides.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GateMode {
    /// Everything goes through.
    #[default]
    Off,
    /// Opens above the tracked noise floor.
    Automatic,
    /// Opens above a fixed threshold.
    Manual,
}

/// What the user set. Out of range values are clamped where they are used.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GateSettings {
    pub mode: GateMode,
    /// The manual threshold, RMS in dBFS.
    pub threshold_db: f32,
    /// How long the gate stays open after the last loud frame.
    pub release_ms: u32,
}

impl Default for GateSettings {
    fn default() -> Self {
        Self {
            mode: GateMode::Off,
            threshold_db: DEFAULT_THRESHOLD_DB,
            release_ms: DEFAULT_RELEASE_MS,
        }
    }
}

impl GateSettings {
    /// Frames the gate stays open after the last loud one.
    fn hold_frames(&self) -> u32 {
        self.release_ms
            .clamp(MIN_RELEASE_MS, MAX_RELEASE_MS)
            .div_ceil(10)
    }
}

/// The gate for one 48 kHz mono stream.
#[derive(Debug, Clone)]
pub struct VoiceGate {
    open: bool,
    /// Quiet frames left before the gate closes.
    left: u32,
    /// Loud frames heard since the gate opened, up to [`CONFIRM_FRAMES`].
    heard: u32,
    /// Noise floor in dBFS for the automatic mode, `None` until the first frame.
    floor_db: Option<f32>,
    /// The fade's current gain, 0.0 (closed) to 1.0 (open).
    level: f32,
    mode: GateMode,
}

impl Default for VoiceGate {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceGate {
    pub fn new() -> Self {
        Self {
            open: true,
            left: 0,
            heard: 0,
            floor_db: None,
            level: 1.0,
            mode: GateMode::Off,
        }
    }

    /// Whether the last frame [`listen`](Self::listen) saw left the gate open. Always true
    /// while the gate is off.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The level a frame must reach to open the gate, RMS in dBFS: the manual threshold, or
    /// the automatic gate's noise floor plus [`AUTO_MARGIN_DB`]. `None` while the gate is off,
    /// and for the automatic gate until it has heard a frame.
    pub fn opens_at_db(&self, settings: GateSettings) -> Option<f32> {
        match settings.mode {
            GateMode::Off => None,
            GateMode::Manual => Some(
                settings
                    .threshold_db
                    .clamp(MIN_THRESHOLD_DB, MAX_THRESHOLD_DB),
            ),
            GateMode::Automatic if self.mode == GateMode::Automatic => self
                .floor_db
                .map(|floor| (floor + AUTO_MARGIN_DB).max(AUTO_MIN_DB)),
            GateMode::Automatic => None,
        }
    }

    /// Decides from `frame` whether the gate is open, and returns that. Call it before any
    /// stage that changes the level, then [`apply`](Self::apply) at the end.
    pub fn listen(&mut self, frame: &[i16], settings: GateSettings) -> bool {
        debug_assert!(frame.len() <= FRAME_SAMPLES * 4);
        if settings.mode != self.mode {
            // A new mode starts from what it hears now, not from the old mode's state.
            self.floor_db = None;
            self.left = 0;
            self.heard = 0;
            self.mode = settings.mode;
        }
        let frame_db = 20.0 * crate::rms(frame).max(1e-9).log10();
        let loud = match settings.mode {
            GateMode::Off => {
                self.open = true;
                return true;
            }
            GateMode::Manual => {
                frame_db
                    >= settings
                        .threshold_db
                        .clamp(MIN_THRESHOLD_DB, MAX_THRESHOLD_DB)
            }
            GateMode::Automatic => {
                let floor = match self.floor_db {
                    Some(f) if frame_db >= f => (f + FLOOR_RISE_DB).min(frame_db),
                    _ => frame_db,
                };
                self.floor_db = Some(floor);
                frame_db >= AUTO_MIN_DB && frame_db >= floor + AUTO_MARGIN_DB
            }
        };
        if loud {
            if !self.open || self.left == 0 {
                self.heard = 0;
            }
            self.heard = (self.heard + 1).min(CONFIRM_FRAMES);
            self.left = if self.heard >= CONFIRM_FRAMES {
                settings.hold_frames()
            } else {
                UNCONFIRMED_HOLD_FRAMES
            };
            self.open = true;
        } else if self.left > 0 {
            self.left -= 1;
            self.open = self.left > 0;
        } else {
            self.open = false;
        }
        self.open
    }

    /// Fades `frame` towards the last decision. Leaves it untouched while fully open.
    pub fn apply(&mut self, frame: &mut [i16]) {
        let (target, step) = if self.open {
            (1.0, 1.0 / FADE_IN)
        } else {
            (0.0, 1.0 / FADE_OUT)
        };
        if self.level == target {
            if target == 0.0 {
                frame.fill(0);
            }
            return;
        }
        for s in frame.iter_mut() {
            self.level = if self.level < target {
                (self.level + step).min(target)
            } else {
                (self.level - step).max(target)
            };
            *s = (f32::from(*s) * self.level).round() as i16;
        }
    }

    /// [`listen`](Self::listen) and [`apply`](Self::apply) in one step.
    pub fn process(&mut self, frame: &mut [i16], settings: GateSettings) -> bool {
        let open = self.listen(frame, settings);
        self.apply(frame);
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(amp: f32) -> [i16; FRAME_SAMPLES] {
        let mut f = [0i16; FRAME_SAMPLES];
        for (i, s) in f.iter_mut().enumerate() {
            let t = i as f32 / 48_000.0;
            *s = (amp * 32768.0 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()) as i16;
        }
        f
    }

    fn manual(threshold_db: f32, release_ms: u32) -> GateSettings {
        GateSettings {
            mode: GateMode::Manual,
            threshold_db,
            release_ms,
        }
    }

    /// RMS of -20 dBFS: a sine with amplitude 0.1414.
    const LOUD: f32 = 0.1414;
    /// RMS of -50 dBFS.
    const QUIET: f32 = 0.00447;

    #[test]
    fn off_passes_everything_through() {
        let mut g = VoiceGate::new();
        let mut f = tone(QUIET);
        let before = f;
        assert!(g.process(&mut f, GateSettings::default()));
        assert_eq!(f, before);
    }

    #[test]
    fn manual_closes_after_the_release_and_reopens_on_speech() {
        let mut g = VoiceGate::new();
        let s = manual(-30.0, 250);
        for _ in 0..10 {
            assert!(g.process(&mut tone(LOUD), s));
        }
        // Open for 250 ms of quiet frames, closed on the 25th.
        for i in 1..=25 {
            let open = g.process(&mut tone(QUIET), s);
            assert_eq!(open, i < 25, "quiet frame {i}");
        }
        // After the 20 ms fade-out, quiet frames come out as zeros.
        for _ in 0..3 {
            g.process(&mut tone(QUIET), s);
        }
        let mut f = tone(QUIET);
        g.process(&mut f, s);
        assert!(f.iter().all(|&x| x == 0));
        // One loud frame opens it again at once.
        let mut f = tone(LOUD);
        assert!(g.process(&mut f, s));
        assert!(crate::rms(&f) > 0.08);
    }

    #[test]
    fn a_single_click_gets_a_short_hold() {
        let mut g = VoiceGate::new();
        let s = manual(-30.0, 1000);
        // Closed to start with.
        g.process(&mut tone(QUIET), s);
        assert!(!g.is_open());
        assert!(g.process(&mut tone(LOUD), s));
        let mut open = 0;
        for _ in 0..20 {
            if g.process(&mut tone(QUIET), s) {
                open += 1;
            }
        }
        assert_eq!(open, UNCONFIRMED_HOLD_FRAMES - 1);
    }

    #[test]
    fn the_fades_have_no_step() {
        let mut g = VoiceGate::new();
        let s = manual(-30.0, 100);
        let mut out = Vec::new();
        // Closed and fully faded out to start with.
        for _ in 0..3 {
            g.process(&mut [0i16; FRAME_SAMPLES], s);
        }
        // A constant (DC) input: any jump in the output is the gate's own.
        let dc = [8000i16; FRAME_SAMPLES];
        let low = [100i16; FRAME_SAMPLES];
        for _ in 0..20 {
            let mut f = dc;
            g.process(&mut f, s);
            out.extend_from_slice(&f);
        }
        for _ in 0..20 {
            let mut f = low;
            g.process(&mut f, s);
            out.extend_from_slice(&f);
        }
        // The largest change between two samples comes from the step 8000 -> 100 at the
        // input, never from the gate: fading in moves at most 8000/240 per sample.
        let steps: Vec<i32> = out
            .windows(2)
            .map(|w| (i32::from(w[1]) - i32::from(w[0])).abs())
            .collect();
        let gate_steps = steps.iter().filter(|&&d| d > 40 && d < 7000).count();
        assert_eq!(gate_steps, 0, "a fade jumped");
        assert_eq!(*out.last().unwrap(), 0);
    }

    #[test]
    fn automatic_ignores_a_steady_floor_that_rises_slowly() {
        let mut g = VoiceGate::new();
        let s = GateSettings {
            mode: GateMode::Automatic,
            ..GateSettings::default()
        };
        // Steady noise at -50 dBFS rising by 1 dB per second for 10 seconds.
        let mut opened = 0;
        for i in 0..1000 {
            let amp = QUIET * 10f32.powf(i as f32 / 100.0 / 20.0);
            if g.process(&mut tone(amp), s) && i > 0 {
                opened += 1;
            }
        }
        assert_eq!(opened, 0);
        // Speech 20 dB over the floor opens it.
        assert!(g.process(&mut tone(QUIET * 10.0 * 10f32.powf(0.5)), s));
    }
}
