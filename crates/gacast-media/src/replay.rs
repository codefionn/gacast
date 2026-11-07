//! The microphone test's replay: records what the microphone chain sends while the user
//! speaks, and plays it back once they stop.
//!
//! [`Replay`] takes one 10 ms frame of the chain's output at a time and hands back the frame
//! to play. It listens with its own automatic [`VoiceGate`], apart from the user's gate, so
//! it hears speech whether the user's gate is on or not. A frame the user's gate shut is
//! silence here too, so a gate that never opens records nothing, which is what a call
//! would send.
//!
//! 1. Listening: the last [`PRE_ROLL_FRAMES`] stay in a ring, so the take starts before the
//!    first loud frame and keeps the start of the first word.
//! 2. Recording: starts when the detector opens. It ends when the detector has heard
//!    [`END_SILENCE_MS`] of quiet, or after [`MAX_TAKE_FRAMES`]. A take with fewer than
//!    [`MIN_VOICED_FRAMES`] open frames was a click or a cough, and the replay goes back to
//!    listening without playing it. The quiet at the end is trimmed to [`TAIL_FRAMES`].
//! 3. Playing: the take goes out a frame at a time, then [`COOLDOWN_FRAMES`] of silence, so
//!    the speakers' buffer and the room's echo die down before it listens again. The
//!    microphone is not recorded while it plays, so the replay never records itself.

use std::collections::VecDeque;

use crate::FRAME_SAMPLES;
use crate::gate::{GateMode, GateSettings, VoiceGate};

/// Frames kept from before the detector opens (200 ms).
pub const PRE_ROLL_FRAMES: usize = 20;
/// Quiet after speech that ends a take.
pub const END_SILENCE_MS: u32 = 800;
/// Open frames a take needs to be played back (250 ms).
pub const MIN_VOICED_FRAMES: usize = 25;
/// Quiet kept at the end of a take (300 ms).
pub const TAIL_FRAMES: usize = 30;
/// Longest take (15 s). A take that reaches it plays at once.
pub const MAX_TAKE_FRAMES: usize = 1500;
/// Silence after playing before listening again (500 ms).
pub const COOLDOWN_FRAMES: usize = 50;

/// What the replay does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayPhase {
    /// Waits for the user to speak.
    Listening,
    /// Records while the user speaks.
    Recording,
    /// Plays the take back, then waits for the room to go quiet.
    Playing,
}

/// The record and replay loop of the microphone test.
pub struct Replay {
    phase: ReplayPhase,
    detector: VoiceGate,
    pre_roll: VecDeque<i16>,
    take: Vec<i16>,
    /// Frames the detector was open for since the take started.
    voiced: usize,
    /// Where playback is in `take`, in samples.
    played: usize,
    /// Silent frames left after the take played.
    cooldown: usize,
}

impl Default for Replay {
    fn default() -> Self {
        Self::new()
    }
}

impl Replay {
    pub fn new() -> Self {
        Self {
            phase: ReplayPhase::Listening,
            detector: VoiceGate::new(),
            pre_roll: VecDeque::with_capacity(PRE_ROLL_FRAMES * FRAME_SAMPLES),
            take: Vec::new(),
            voiced: 0,
            played: 0,
            cooldown: 0,
        }
    }

    pub fn phase(&self) -> ReplayPhase {
        self.phase
    }

    /// Takes the next frame of the chain's output and fills `out` with the next frame to
    /// play: silence unless a take plays. Both are [`FRAME_SAMPLES`] long.
    pub fn step(&mut self, mic: &[i16], out: &mut [i16]) {
        out.fill(0);
        match self.phase {
            ReplayPhase::Listening => self.listen(mic),
            ReplayPhase::Recording => self.record(mic),
            ReplayPhase::Playing => self.play(out),
        }
    }

    fn settings() -> GateSettings {
        GateSettings {
            mode: GateMode::Automatic,
            release_ms: END_SILENCE_MS,
            ..GateSettings::default()
        }
    }

    fn listen(&mut self, mic: &[i16]) {
        if self.detector.listen(mic, Self::settings()) {
            self.take.clear();
            self.take.extend(self.pre_roll.drain(..));
            self.take.extend_from_slice(mic);
            self.voiced = 1;
            self.phase = ReplayPhase::Recording;
            return;
        }
        if self.pre_roll.len() >= PRE_ROLL_FRAMES * FRAME_SAMPLES {
            self.pre_roll.drain(..mic.len());
        }
        self.pre_roll.extend(mic.iter().copied());
    }

    fn record(&mut self, mic: &[i16]) {
        let open = self.detector.listen(mic, Self::settings());
        self.take.extend_from_slice(mic);
        if open {
            self.voiced += 1;
        }
        let frames = self.take.len() / FRAME_SAMPLES;
        if open && frames < MAX_TAKE_FRAMES {
            return;
        }
        if self.voiced < MIN_VOICED_FRAMES {
            // A click or a cough: the detector closed after a few frames.
            self.restart();
            return;
        }
        if !open {
            // The detector held open over END_SILENCE_MS of quiet before it closed.
            let quiet = (END_SILENCE_MS as usize).div_ceil(10);
            let trim = quiet.saturating_sub(TAIL_FRAMES) * FRAME_SAMPLES;
            self.take.truncate(self.take.len().saturating_sub(trim));
        }
        self.played = 0;
        self.cooldown = COOLDOWN_FRAMES;
        self.phase = ReplayPhase::Playing;
    }

    fn play(&mut self, out: &mut [i16]) {
        if self.played < self.take.len() {
            let n = out.len().min(self.take.len() - self.played);
            out[..n].copy_from_slice(&self.take[self.played..self.played + n]);
            self.played += n;
            return;
        }
        self.cooldown = self.cooldown.saturating_sub(1);
        if self.cooldown == 0 {
            self.restart();
        }
    }

    /// Back to listening, with a fresh detector: what it learned of the floor before the
    /// take is stale after a replay.
    fn restart(&mut self) {
        self.take.clear();
        self.pre_roll.clear();
        self.voiced = 0;
        self.played = 0;
        self.detector = VoiceGate::new();
        self.phase = ReplayPhase::Listening;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUIET: i16 = 30;
    const LOUD: i16 = 8000;

    /// A frame of a 200 Hz tone at `amp`, so the RMS is not that of a flat line.
    fn frame(amp: i16) -> Vec<i16> {
        (0..FRAME_SAMPLES)
            .map(|i| {
                let t = i as f32 / crate::SAMPLE_RATE as f32;
                (f32::from(amp) * (2.0 * std::f32::consts::PI * 200.0 * t).sin()) as i16
            })
            .collect()
    }

    /// Runs `frames` of `amp` through `r`, and returns the frames it played.
    fn feed(r: &mut Replay, amp: i16, frames: usize) -> Vec<Vec<i16>> {
        let mic = frame(amp);
        let mut out = vec![0; FRAME_SAMPLES];
        (0..frames)
            .map(|_| {
                r.step(&mic, &mut out);
                out.clone()
            })
            .collect()
    }

    fn loud_frames(played: &[Vec<i16>]) -> usize {
        played
            .iter()
            .filter(|f| crate::rms(f) > f32::from(LOUD) / 32768.0 / 4.0)
            .count()
    }

    #[test]
    fn plays_a_spoken_take_back_after_the_quiet() {
        let mut r = Replay::new();
        feed(&mut r, QUIET, 50);
        assert_eq!(r.phase(), ReplayPhase::Listening);
        feed(&mut r, LOUD, 100);
        assert_eq!(r.phase(), ReplayPhase::Recording);
        let quiet = (END_SILENCE_MS as usize).div_ceil(10);
        let silent = feed(&mut r, QUIET, quiet - 1);
        assert_eq!(r.phase(), ReplayPhase::Recording);
        assert_eq!(loud_frames(&silent), 0, "nothing plays while it records");
        feed(&mut r, QUIET, 1);
        assert_eq!(r.phase(), ReplayPhase::Playing);
        let played = feed(&mut r, QUIET, 100 + PRE_ROLL_FRAMES + TAIL_FRAMES);
        assert_eq!(loud_frames(&played), 100, "every loud frame plays once");
        assert_eq!(r.phase(), ReplayPhase::Playing, "the cooldown follows");
        feed(&mut r, QUIET, COOLDOWN_FRAMES);
        assert_eq!(r.phase(), ReplayPhase::Listening);
    }

    #[test]
    fn the_take_starts_with_the_pre_roll() {
        let mut r = Replay::new();
        feed(&mut r, QUIET, 50);
        feed(&mut r, LOUD, 30);
        feed(&mut r, QUIET, (END_SILENCE_MS as usize).div_ceil(10));
        assert_eq!(r.phase(), ReplayPhase::Playing);
        let played = feed(&mut r, QUIET, PRE_ROLL_FRAMES + 1);
        assert_eq!(loud_frames(&played[..PRE_ROLL_FRAMES]), 0);
        assert_eq!(loud_frames(&played[PRE_ROLL_FRAMES..]), 1);
    }

    #[test]
    fn a_click_is_not_played() {
        let mut r = Replay::new();
        feed(&mut r, QUIET, 50);
        feed(&mut r, LOUD, 1);
        assert_eq!(r.phase(), ReplayPhase::Recording);
        let after = feed(&mut r, QUIET, 200);
        assert_eq!(r.phase(), ReplayPhase::Listening);
        assert_eq!(loud_frames(&after), 0);
    }

    #[test]
    fn a_long_take_plays_at_its_limit() {
        let mut r = Replay::new();
        feed(&mut r, QUIET, 50);
        feed(&mut r, LOUD, MAX_TAKE_FRAMES);
        assert_eq!(r.phase(), ReplayPhase::Playing);
    }

    #[test]
    fn it_does_not_record_while_it_plays() {
        let mut r = Replay::new();
        feed(&mut r, QUIET, 50);
        feed(&mut r, LOUD, 50);
        feed(&mut r, QUIET, (END_SILENCE_MS as usize).div_ceil(10));
        // The speakers' sound comes back into the microphone while the take plays.
        let played = feed(
            &mut r,
            LOUD,
            50 + PRE_ROLL_FRAMES + TAIL_FRAMES + COOLDOWN_FRAMES,
        );
        assert_eq!(loud_frames(&played), 50);
        assert_eq!(r.phase(), ReplayPhase::Listening);
    }

    #[test]
    fn silence_from_a_shut_gate_records_nothing() {
        let mut r = Replay::new();
        let played = feed(&mut r, 0, 500);
        assert_eq!(r.phase(), ReplayPhase::Listening);
        assert_eq!(loud_frames(&played), 0);
    }
}
