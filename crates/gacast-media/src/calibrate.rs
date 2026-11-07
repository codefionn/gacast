//! The echo setup: it plays quiet sine sweeps on each speaker, finds the echo path each one
//! shows in the microphone, sets up echo cancellation for that path, and checks the result.
//!
//! A sweep glides from [`SWEEP_LOW_HZ`] to [`SWEEP_HIGH_HZ`] with its frequency rising
//! exponentially, at [`SWEEP_PEAK`] of full scale, so it sounds like a soft chirp. The setup
//! records what the speakers played (through a [`FarEndTee`], so a device sink records it
//! where it plays) and what the microphone heard, in step, 10 ms at a time. Dividing the
//! microphone's spectrum by the far end's gives the impulse response of the echo path
//! ([`measure`]). From it come the delay of the first echo, its level, how long it rings on,
//! and the harmonics the speaker adds, which an exponential sweep puts before the echo in
//! time, where they are easy to tell apart.
//!
//! Both speakers are measured in one recording, so their delays compare: how long the
//! devices buffer differs from one stream to the next, but stays put within one.
//!
//! [`plan`] turns the paths into an [`EchoTuning`]: the filter covers the earliest echo to
//! the latest one's ringing, AEC3 assumes an echo as loud as the measured one until it has
//! learned the real one, and a speaker that distorts gets stronger suppression, because a
//! linear filter cannot model distortion. An echo that stays close to the room's noise in a
//! call gets light suppression: there the suppressor mostly cuts the voice while both talk. Where the echo starts is left to AEC3: the
//! devices' buffering moves it between streams.
//!
//! Then up to [`MAX_ROUNDS`] check rounds play a few seconds of quiet chords of sines on both
//! speakers and run AEC3 with the tuning over the recording ([`evaluate`]). A round that removes enough
//! echo ends the setup. One that does not tries a few changes to the tuning on the same
//! recording ([`improve`]), keeps the mildest one that is good enough or else the best, and
//! the next round checks it on a new recording.
//!
//! [`run`] drives the whole setup on a source and a sink, in real time or as fast as a
//! synthetic room answers.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;

use crate::echo::{EchoCanceller, EchoTuning, FarEnd, FarEndTee};
use crate::{AudioSink, AudioSource, FRAME_SAMPLES, SAMPLE_RATE, Side};

/// Peak of the sweeps, as a fraction of full scale: -26 dBFS, a soft chirp.
pub const SWEEP_PEAK: f32 = 0.05;
/// Where the sweeps start and end, in Hz: the band where speech and its echo live.
pub const SWEEP_LOW_HZ: f32 = 150.0;
pub const SWEEP_HIGH_HZ: f32 = 10_000.0;
/// Echo cancellation that removes this much is good enough, in dB.
pub const TARGET_DB: f32 = 25.0;
/// Check rounds at most.
pub const MAX_ROUNDS: u8 = 3;

const RATE: f32 = SAMPLE_RATE as f32;
/// The room alone, to know how loud it is.
const QUIET_MS: usize = 500;
/// One measuring sweep, and the silence before and after it. The silence after leaves room
/// for the longest delay and ringing looked for, and for the noise estimate behind them.
const SWEEP_MS: usize = 1200;
const LEAD_MS: usize = 200;
const AFTER_MS: usize = 1500;
/// The longest delay and ringing [`measure`] looks for.
const MAX_DELAY_MS: usize = 500;
const MAX_TAIL_MS: usize = 400;
/// The stretch of the impulse response that holds only noise: after any echo.
const NOISE_FROM_MS: usize = 1000;
const NOISE_TO_MS: usize = 1400;
/// An echo this far over the noise counts as heard, in dB.
const HEARD_DB: f32 = 20.0;
/// The RMS a far end has in a call, in samples: -20 dBFS.
const CALL_LEVEL: f64 = 3277.0;
/// A check result this close to what the room's noise allows counts as good, in dB.
const NOISE_MARGIN_DB: f32 = 3.0;
/// A change that does not reach the target is only kept when it gains this much, in dB.
const MIN_GAIN_DB: f32 = 1.0;
/// A check whose echo stands out from the room's noise by less than this cannot tell how
/// much echo was removed, in dB.
const MEASURABLE_DB: f32 = 10.0;
/// The margin over the measured echo that AEC3 assumes before it has learned the real
/// echo, in dB: room for speakers turned up after the setup.
const ECHO_GAIN_MARGIN_DB: f32 = 10.0;
/// An echo of a far end at [`CALL_LEVEL`] that stays this close over the room's noise gets
/// light suppression, in dB. The margin leaves room for louder speakers and a louder far
/// end, and the light suppressor still took an echo 8 dB over the noise down to it.
const LIGHT_MARGIN_DB: f32 = 10.0;

fn ms(ms: usize) -> usize {
    ms * SAMPLE_RATE as usize / 1000
}

/// An exponential sine sweep from `from_hz` to `to_hz` over `len_ms`, with 15 ms fades at
/// both ends, peaking at [`SWEEP_PEAK`].
pub fn sweep(len_ms: usize, from_hz: f32, to_hz: f32) -> Vec<i16> {
    let n = ms(len_ms);
    let t_len = n as f32 / RATE;
    let k = (to_hz / from_hz).ln();
    let fade = ms(15) as f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / RATE;
            let phase =
                2.0 * std::f32::consts::PI * from_hz * t_len / k * ((t * k / t_len).exp() - 1.0);
            let edge = (i as f32).min((n - 1 - i) as f32);
            let env = if edge < fade {
                0.5 - 0.5 * (std::f32::consts::PI * edge / fade).cos()
            } else {
                1.0
            };
            (phase.sin() * env * SWEEP_PEAK * 32767.0).round() as i16
        })
        .collect()
}

fn silence(len_ms: usize) -> Vec<i16> {
    vec![0; ms(len_ms)]
}

/// What a measuring step plays: silence, one rising sweep, and silence for the echo.
pub fn measuring_signal() -> Vec<i16> {
    let mut s = silence(LEAD_MS);
    s.extend(sweep(SWEEP_MS, SWEEP_LOW_HZ, SWEEP_HIGH_HZ));
    s.extend(silence(AFTER_MS));
    s
}

/// Chords in a check round, and how long each sounds and pauses, in ms.
const CHORDS: usize = 12;
const CHORD_MS: usize = 260;
const CHORD_GAP_MS: usize = 40;
/// The FFT a chord is made with: 341 ms, so a chord of 260 ms never repeats itself.
const CHORD_FFT: usize = 16_384;
/// Sines in a chord sit this far apart on average, in Hz.
const CHORD_SPACING_HZ: f32 = 40.0;
/// Times [`evaluate`] runs a check recording through AEC3 in a row. Only the last run
/// counts: a call runs AEC3 for minutes, so what matters is how it does once it has learned,
/// and the setup should not have to play for longer to find out.
const PASSES: usize = 2;

/// What a check round plays: chords of quiet sines, then silence for the echo to end. Each
/// chord holds a sine about every [`CHORD_SPACING_HZ`] across the band of the sweeps, at
/// random frequencies and phases, and the next chord picks new ones. A canceller learns
/// every band at once and treats a lone tone as too poor a signal to learn from, so the
/// check needs sines that cover the band densely; to the ear it is a soft rushing. The
/// peak stays at [`SWEEP_PEAK`].
pub fn check_signal() -> Vec<i16> {
    let mut seed = 0x9e37_79b9u32;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };
    let ifft = FftPlanner::<f32>::new().plan_fft_inverse(CHORD_FFT);
    let bin_hz = RATE / CHORD_FFT as f32;
    let step = (CHORD_SPACING_HZ / bin_hz).round() as usize;
    let (low, high) = (
        (SWEEP_LOW_HZ / bin_hz).ceil() as usize,
        (SWEEP_HIGH_HZ / bin_hz).floor() as usize,
    );
    let len = ms(CHORD_MS);
    let fade = ms(15) as f32;
    let mut s = Vec::new();
    let mut spectrum = vec![Complex32::new(0.0, 0.0); CHORD_FFT];
    for _ in 0..CHORDS {
        spectrum.fill(Complex32::new(0.0, 0.0));
        let mut k = low;
        while k < high {
            let at = (k + (random() * step as f32) as usize).min(high);
            let phase = random() * std::f32::consts::TAU;
            let c = Complex32::from_polar(1.0, phase);
            spectrum[at] = c;
            spectrum[CHORD_FFT - at] = c.conj();
            k += step;
        }
        ifft.process(&mut spectrum);
        let chord: Vec<f32> = spectrum[..len].iter().map(|c| c.re).collect();
        let peak = chord.iter().fold(1e-9f32, |m, x| m.max(x.abs()));
        for (i, x) in chord.iter().enumerate() {
            let edge = (i as f32).min((len - 1 - i) as f32);
            let env = if edge < fade {
                0.5 - 0.5 * (std::f32::consts::PI * edge / fade).cos()
            } else {
                1.0
            };
            s.push((x / peak * env * SWEEP_PEAK * 32767.0).round() as i16);
        }
        s.extend(silence(CHORD_GAP_MS));
    }
    s.extend(silence(400));
    s
}

/// The echo path of one speaker as one measuring sweep showed it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EchoPath {
    /// The echo stands out from the room's noise by [`HEARD_DB`] or more. Everything else
    /// is only meaningful when it does.
    pub heard: bool,
    /// From the far end to the first echo, in ms.
    pub delay_ms: f32,
    /// How loud the echo is against what was played, in dB. 0 dB is as loud.
    pub level_db: f32,
    /// How long the echo rings on until it is 30 dB down, or until it sinks into the noise
    /// when the noise is closer than that, in ms.
    pub tail_ms: f32,
    /// How loud the harmonics the speaker added are against the echo, in dB.
    pub distortion_db: f32,
    /// How far the strongest echo stands out from the noise, in dB.
    pub snr_db: f32,
}

impl EchoPath {
    /// A path in which nothing was heard.
    pub const SILENT: Self = Self {
        heard: false,
        delay_ms: 0.0,
        level_db: -100.0,
        tail_ms: 0.0,
        distortion_db: -100.0,
        snr_db: 0.0,
    };
}

fn db(power_ratio: f32) -> f32 {
    10.0 * power_ratio.max(1e-12).log10()
}

/// The impulse response from `far` to `mic`, recorded in step: lag 0 at index 0, negative
/// lags from the end backwards. Only the band of the sweeps is kept. Also returns the share
/// of the spectrum that band covers.
fn impulse_response(far: &[i16], mic: &[i16]) -> (Vec<f32>, f32) {
    let n = far.len().min(mic.len());
    let size = (2 * n).next_power_of_two().max(2);
    let mut planner = FftPlanner::<f32>::new();
    let forward = planner.plan_fft_forward(size);
    let inverse = planner.plan_fft_inverse(size);
    let load = |x: &[i16]| {
        let mut v = vec![Complex32::new(0.0, 0.0); size];
        for (d, &s) in v.iter_mut().zip(&x[..n]) {
            d.re = f32::from(s) / 32768.0;
        }
        v
    };
    let mut f = load(far);
    let mut m = load(mic);
    forward.process(&mut f);
    forward.process(&mut m);
    let bin_hz = RATE / size as f32;
    let in_band = |k: usize| {
        let hz = k.min(size - k) as f32 * bin_hz;
        (SWEEP_LOW_HZ * 1.1..=SWEEP_HIGH_HZ * 0.9).contains(&hz)
    };
    let peak = (0..size)
        .filter(|&k| in_band(k))
        .map(|k| f[k].norm_sqr())
        .fold(0.0f32, f32::max);
    let floor = peak * 1e-3 + 1e-20;
    let mut kept = 0usize;
    let mut h = vec![Complex32::new(0.0, 0.0); size];
    for k in 0..size {
        if in_band(k) {
            kept += 1;
            h[k] = m[k] * f[k].conj() / (f[k].norm_sqr() + floor);
        }
    }
    inverse.process(&mut h);
    let scale = 1.0 / size as f32;
    (
        h.iter().map(|c| c.re * scale).collect(),
        kept as f32 / size as f32,
    )
}

/// The echo path from what was played (`far`) to what the microphone heard (`mic`), both
/// recorded in step while one measuring sweep ([`measuring_signal`]) played.
pub fn measure(far: &[i16], mic: &[i16]) -> EchoPath {
    let n = far.len().min(mic.len());
    if n < ms(NOISE_TO_MS) {
        return EchoPath::SILENT;
    }
    let (h, band) = impulse_response(far, mic);
    let size = h.len();
    let e = |i: usize| h[i] * h[i];
    let noise = (ms(NOISE_FROM_MS)..ms(NOISE_TO_MS)).map(e).sum::<f32>()
        / (ms(NOISE_TO_MS) - ms(NOISE_FROM_MS)) as f32
        + 1e-20;
    let Some(peak) = (0..ms(MAX_DELAY_MS)).max_by(|&a, &b| e(a).total_cmp(&e(b))) else {
        return EchoPath::SILENT;
    };
    let snr_db = db(e(peak) / noise);
    if snr_db < HEARD_DB {
        return EchoPath {
            snr_db,
            ..EchoPath::SILENT
        };
    }
    // The first echo: an earlier reflection up to 5 ms before the strongest one counts when
    // it is at least a quarter as tall.
    let tall = 0.25 * h[peak].abs();
    let onset = (peak.saturating_sub(ms(5))..=peak)
        .find(|&i| h[i].abs() >= tall)
        .unwrap_or(peak);
    // Ringing, on an envelope of 2 ms windows: the energy still to come from each window
    // on, without the noise, up to where the envelope sinks into the noise. The noise taken
    // off sample by sample would leave each upward wiggle of it in, and every echo would
    // seem to ring on to the end of the reach.
    let win = ms(2);
    let windows = ms(MAX_TAIL_MS) / win;
    let env: Vec<f32> = (0..windows)
        .map(|w| {
            let at = onset + w * win;
            (at..at + win).map(e).sum::<f32>() / win as f32
        })
        .collect();
    // The last stretch of 10 ms that stands 6 dB over the noise: past it there is nothing
    // to tell from noise. 2 ms is too short for this: a room's hum is low, and a window
    // shorter than its wave swings with it.
    let per = ms(10) / win;
    let end = (0..windows / per)
        .rev()
        .find(|&w| env[w * per..(w + 1) * per].iter().sum::<f32>() / per as f32 > 4.0 * noise)
        .map_or(1, |w| (w + 1) * per);
    let mut rest = vec![0.0f32; end + 1];
    for w in (0..end).rev() {
        rest[w] = rest[w + 1] + (env[w] - noise).max(0.0);
    }
    let total = rest[0].max(1e-20);
    let tail = (0..end).find(|&w| rest[w] <= total * 1e-3).unwrap_or(end) * win;
    let start = onset.saturating_sub(ms(1));
    let span = onset + tail - start;
    let energy = (start..onset + tail).map(e).sum::<f32>() - noise * span as f32;
    // A peak over the noise with no more energy around it than the noise has is a wiggle
    // of the noise.
    if energy <= 5.0 * noise * (2.0 * span as f32).sqrt() {
        return EchoPath {
            snr_db,
            ..EchoPath::SILENT
        };
    }
    // The harmonics land 20 to 300 ms before the echo. They count only when they stand out
    // from what that much noise sums to by chance.
    let reach = ms(300) - ms(20);
    let summed = (ms(20)..ms(300)).map(|lag| e(size - lag)).sum::<f32>() - noise * reach as f32;
    let chance = 5.0 * noise * (2.0 * reach as f32).sqrt();
    let harmonics = if summed > chance { summed } else { 0.0 };
    EchoPath {
        heard: true,
        delay_ms: onset as f32 * 1000.0 / RATE,
        level_db: db(energy / band),
        tail_ms: tail as f32 * 1000.0 / RATE,
        distortion_db: db(harmonics / energy),
        snr_db,
    }
}

/// The tuning for speakers whose echo paths are `paths`, in a room whose noise is
/// `noise_dbfs`: they play the same signal, so the filter has to reach from the earliest
/// echo to the end of the latest one's ringing.
pub fn plan(paths: &[EchoPath], noise_dbfs: f32) -> EchoTuning {
    let heard: Vec<&EchoPath> = paths.iter().filter(|p| p.heard).collect();
    if heard.is_empty() {
        return EchoTuning::default();
    }
    let start = heard.iter().map(|p| p.delay_ms).fold(f32::MAX, f32::min);
    let end = heard
        .iter()
        .map(|p| p.delay_ms + p.tail_ms)
        .fold(0.0f32, f32::max);
    let power: f32 = heard.iter().map(|p| 10f32.powf(p.level_db / 10.0)).sum();
    let distortion = heard
        .iter()
        .map(|p| p.distortion_db)
        .fold(f32::MIN, f32::max);
    // Where a call's echo stays close to the room's noise, the suppressor finds little to
    // remove and mostly cuts the voice while both talk.
    let call_echo_dbfs = 20.0 * (CALL_LEVEL as f32 / 32768.0).log10() + db(power);
    let suppression = if distortion > -15.0 {
        2
    } else if distortion > -25.0 || db(power) > 0.0 {
        1
    } else if call_echo_dbfs <= noise_dbfs + LIGHT_MARGIN_DB {
        EchoTuning::LIGHT_SUPPRESSION
    } else {
        0
    };
    EchoTuning {
        // How long the devices buffer moves the echo from one stream to the next: AEC3
        // finds it in each call.
        delay_ms: None,
        // A margin of 12 ms: the filter starts a block early and the ringing fades slowly.
        length_ms: (end - start + 12.0).ceil() as u16,
        // AEC3 assumes this echo path gain, an amplitude, until its filter has learned the
        // real one. Out of the box it assumes an echo as loud as what plays, and a
        // suppressor that expects that much echo cuts into the voice while the far end
        // talks.
        echo_gain: 10f32.powf((db(power) + ECHO_GAIN_MARGIN_DB) / 20.0),
        suppression,
    }
    .clamped()
}

/// What AEC3 with a tuning did to one check recording.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Check {
    /// How much echo it removed, in dB.
    pub removed_db: f32,
    /// The most it could have removed, with the room's noise left in, in dB.
    pub ceiling_db: f32,
    /// The delay AEC3 found, in ms. 0 when it found none.
    pub found_delay_ms: i32,
}

impl Check {
    /// Whether the result is good enough to stop: the target, or close to what the room's
    /// noise allows.
    pub fn good(&self) -> bool {
        self.removed_db >= TARGET_DB.min(self.ceiling_db - NOISE_MARGIN_DB)
    }

    /// Whether the echo stood out from the room's noise enough to tell how much of it was
    /// removed. When it did not, the echo is quieter than the room, and there is nothing a
    /// change could do better.
    pub fn measurable(&self) -> bool {
        self.ceiling_db >= MEASURABLE_DB
    }
}

fn energy(x: &[i16]) -> f64 {
    x.iter().map(|&s| f64::from(s) * f64::from(s)).sum()
}

/// Runs AEC3 with `tuning` over a recording, `far` and `mic` in step, and says how much
/// echo it removed while the far end played. `noise` is the room's power per sample (full
/// scale 32768). `None` when the far end never played.
pub fn evaluate(tuning: &EchoTuning, far: &[i16], mic: &[i16], noise: f64) -> Option<Check> {
    let frames = far.len().min(mic.len()) / FRAME_SAMPLES;
    let span = |f: usize| f * FRAME_SAMPLES..(f + 1) * FRAME_SAMPLES;
    // -60 dBFS: the far end is playing.
    let playing = |f: usize| crate::rms(&far[span(f)]) > 1e-3;
    // The setup plays quietly, but AEC3 adapts its filter only to a far end at the level of
    // speech in a call. The echo path is linear, so the recording is brought up to that level,
    // both sides alike, noise too, and AEC3 sees what it would in a call.
    let (sum, count) = (0..frames)
        .filter(|&f| playing(f))
        .fold((0.0f64, 0usize), |(e, n), f| {
            (e + energy(&far[span(f)]), n + FRAME_SAMPLES)
        });
    if count == 0 {
        return None;
    }
    let rms = (sum / count as f64).sqrt();
    let gain = (CALL_LEVEL / rms.max(1.0)).max(1.0);
    let lift = |x: &[i16], out: &mut [i16]| {
        for (o, &s) in out.iter_mut().zip(x) {
            *o = (f64::from(s) * gain).round().clamp(-32768.0, 32767.0) as i16;
        }
    };
    let mut aec = EchoCanceller::with_tuning(tuning);
    let mut far_frame = [0i16; FRAME_SAMPLES];
    let mut out = [0i16; FRAME_SAMPLES];
    let (mut heard, mut left, mut counted) = (0.0f64, 0.0f64, 0usize);
    // The recording ends in silence, so its runs join without a seam.
    for (pass, f) in (0..PASSES).flat_map(|p| (0..frames).map(move |f| (p, f))) {
        lift(&far[span(f)], &mut far_frame);
        aec.push_far(&far_frame);
        lift(&mic[span(f)], &mut out);
        let before = energy(&out);
        aec.process(&mut out);
        if pass + 1 == PASSES && playing(f) {
            heard += before;
            left += energy(&out);
            counted += FRAME_SAMPLES;
        }
    }
    if counted == 0 {
        return None;
    }
    let floor = noise * gain * gain * counted as f64;
    Some(Check {
        removed_db: (10.0 * (heard / left.max(1.0)).log10()) as f32,
        ceiling_db: (10.0 * (heard / floor.max(1.0)).log10()) as f32,
        found_delay_ms: aec.report().delay_ms,
    })
}

/// A change a check round made to the tuning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// A longer filter, for an echo that rings on longer than measured.
    Longer,
    /// Stronger suppression, for echo the filter cannot model.
    Stronger,
}

impl Change {
    /// The changes from the mildest on: stronger suppression cuts into the near end while
    /// both talk. There is no change of where AEC3 starts: the delay a check finds holds for
    /// that stream only.
    pub const ALL: [Change; 2] = [Change::Longer, Change::Stronger];

    /// The tuning `t` with this change, or `None` when `t` is already at its end.
    pub fn apply(self, t: EchoTuning) -> Option<EchoTuning> {
        let next = match self {
            Change::Longer => EchoTuning {
                length_ms: t.length_ms + 32,
                ..t
            },
            Change::Stronger => EchoTuning {
                suppression: t.suppression + 1,
                ..t
            },
        }
        .clamped();
        (next != t).then_some(next)
    }
}

/// One check round: how the tuning in use did, and what changed after it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Round {
    pub check: Check,
    /// The change made after the check, if any.
    pub change: Option<Change>,
    /// How much the changed tuning removed from the same recording, in dB.
    pub expected_db: Option<f32>,
}

/// Tries every change on the recording of a check that was not good enough. Keeps the
/// mildest change that is good, else the one that removes most if it gains at least
/// [`MIN_GAIN_DB`]. Returns the tuning to use next and the round.
pub fn improve(
    tuning: EchoTuning,
    check: Check,
    far: &[i16],
    mic: &[i16],
    noise: f64,
) -> (EchoTuning, Round) {
    let tried: Vec<(Change, EchoTuning, Check)> = Change::ALL
        .iter()
        .filter_map(|&c| {
            let t = c.apply(tuning)?;
            Some((c, t, evaluate(&t, far, mic, noise)?))
        })
        .collect();
    let good = tried.iter().find(|(_, _, c)| c.good());
    let best = tried
        .iter()
        .max_by(|a, b| a.2.removed_db.total_cmp(&b.2.removed_db))
        .filter(|(_, _, c)| c.removed_db >= check.removed_db + MIN_GAIN_DB);
    match good.or(best) {
        Some(&(change, next, result)) => (
            next,
            Round {
                check,
                change: Some(change),
                expected_db: Some(result.removed_db),
            },
        ),
        None => (
            tuning,
            Round {
                check,
                change: None,
                expected_db: None,
            },
        ),
    }
}

/// What the setup is doing, for its progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Listening to the room.
    Quiet,
    /// A sweep on one speaker, or on both for a sink with one channel.
    Speaker(Side),
    /// Check round 1 to [`MAX_ROUNDS`].
    Check(u8),
}

/// What the setup found and made.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    /// How loud the room was, in dBFS.
    pub noise_dbfs: f32,
    /// The echo path of each speaker: left and right, or both for a sink with one channel.
    pub paths: Vec<(Side, EchoPath)>,
    /// The tuning to use with these devices.
    pub tuning: EchoTuning,
    /// The check rounds. Empty when no echo was heard: then there is nothing to check.
    pub rounds: Vec<Round>,
}

/// Why the setup stopped without a result.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SetupError {
    #[error("the microphone gave no audio")]
    NoMicrophone,
    #[error("the setup was cancelled")]
    Cancelled,
}

struct Recorder<'a> {
    source: Box<dyn AudioSource>,
    sink: FarEndTee,
    far: FarEnd,
    paced: bool,
    cancel: &'a AtomicBool,
    next: Instant,
    fresh: Vec<i16>,
}

impl Recorder<'_> {
    /// Moves what the microphone has ready into `out`. Reads one frame from a source that
    /// cannot drain.
    fn listen(&mut self, out: &mut Vec<i16>) {
        self.fresh.clear();
        if !self.source.drain(&mut self.fresh) {
            let mut frame = [0i16; FRAME_SAMPLES];
            self.source.read(&mut frame);
            self.fresh.extend_from_slice(&frame);
        }
        out.extend_from_slice(&self.fresh);
    }

    fn pace(&mut self) {
        if !self.paced {
            return;
        }
        self.next += Duration::from_millis(10);
        let now = Instant::now();
        match self.next.checked_duration_since(now) {
            Some(wait) => std::thread::sleep(wait),
            None if now - self.next > Duration::from_millis(100) => self.next = now,
            None => {}
        }
    }

    /// Plays `signal` on `side` and returns what played and what the microphone heard,
    /// in step and of one length.
    fn record(&mut self, signal: &[i16], side: Side) -> Result<(Vec<i16>, Vec<i16>), SetupError> {
        let mut all = self.record_all(&[(signal, side)], |_| {})?;
        Ok(all.remove(0))
    }

    /// Plays the `segments` one after the other, each on its side, as one recording, and
    /// returns the recording cut at the segments' starts: they keep one alignment of what
    /// played to what was heard, so delays compare between them. `at` hears of each
    /// segment as it starts. A segment should end in enough silence for the echo of what
    /// it played to fade before the next one starts.
    fn record_all(
        &mut self,
        segments: &[(&[i16], Side)],
        mut at: impl FnMut(usize),
    ) -> Result<Vec<Recording>, SetupError> {
        let Some(&(_, first)) = segments.first() else {
            return Ok(Vec::new());
        };
        self.sink.route(first);
        // What came before belongs to no step.
        let mut drop = Vec::new();
        self.listen(&mut drop);
        while self.far.pop_with(|_| {}) {}
        self.next = Instant::now();
        let total: usize = segments.iter().map(|(s, _)| s.len()).sum();
        let mut far = Vec::with_capacity(total + ms(200));
        let mut mic = Vec::with_capacity(total + ms(200));
        let mut frame = [0i16; FRAME_SAMPLES];
        // Where each segment starts in what was written, in whole frames.
        let mut starts = Vec::with_capacity(segments.len());
        let mut written = 0;
        for (i, &(signal, side)) in segments.iter().enumerate() {
            at(i);
            // The frames of the segment before that are still queued play on this side too:
            // they are its silence at the end.
            self.sink.route(side);
            starts.push(written);
            for chunk in signal.chunks(FRAME_SAMPLES) {
                if self.cancel.load(Ordering::Relaxed) {
                    self.sink.route(Side::Both);
                    return Err(SetupError::Cancelled);
                }
                frame.fill(0);
                frame[..chunk.len()].copy_from_slice(chunk);
                self.sink.write(&frame);
                written += FRAME_SAMPLES;
                self.pace();
                self.listen(&mut mic);
                while self.far.pop_with(|f| far.extend_from_slice(f)) {}
            }
        }
        self.sink.route(Side::Both);
        let n = far.len().min(mic.len());
        let cut = |i: usize| {
            let from = starts[i].min(n);
            let to = starts.get(i + 1).map_or(n, |&s| s.min(n));
            (far[from..to].to_vec(), mic[from..to].to_vec())
        };
        Ok((0..segments.len()).map(cut).collect())
    }
}

/// One recording the setup made: what it played and what the microphone heard, in step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Take {
    pub step: Step,
    pub far: Vec<i16>,
    pub mic: Vec<i16>,
}

/// Runs the echo setup: the room, each speaker, and up to [`MAX_ROUNDS`] checks. `paced`
/// plays in real time, as devices need; a synthetic room runs as fast as it answers.
/// `progress` hears of each step as it starts. `cancel` stops the setup within 10 ms.
///
/// # Errors
///
/// When the microphone gives nothing, or `cancel` is set.
pub fn run(
    source: Box<dyn AudioSource>,
    sink: Box<dyn AudioSink>,
    paced: bool,
    cancel: &AtomicBool,
    progress: impl FnMut(Step),
) -> Result<Outcome, SetupError> {
    run_recorded(source, sink, paced, cancel, progress).map(|(outcome, _)| outcome)
}

/// [`run`], and the recordings it made, in order, for [`replay`] and for listening.
///
/// # Errors
///
/// As [`run`].
pub fn run_recorded(
    source: Box<dyn AudioSource>,
    sink: Box<dyn AudioSink>,
    paced: bool,
    cancel: &AtomicBool,
    mut progress: impl FnMut(Step),
) -> Result<(Outcome, Vec<Take>), SetupError> {
    let far = FarEnd::new();
    let mut rec = Recorder {
        source,
        sink: FarEndTee::new(sink, far.clone()),
        far,
        paced,
        cancel,
        next: Instant::now(),
        fresh: Vec::with_capacity(SAMPLE_RATE as usize),
    };
    let stereo = rec.sink.route(Side::Left);
    rec.sink.route(Side::Both);
    let mut takes = Vec::new();
    let outcome = drive(stereo, |parts| {
        let segments: Vec<(&[i16], Side)> = parts.iter().map(|&(_, s, side)| (s, side)).collect();
        let recorded = rec.record_all(&segments, |i| progress(parts[i].0))?;
        for (&(step, _, _), (far, mic)) in parts.iter().zip(&recorded) {
            takes.push(Take {
                step,
                far: far.clone(),
                mic: mic.clone(),
            });
        }
        Ok(Some(recorded))
    })?;
    Ok((outcome, takes))
}

/// The setup over recordings it made before, without devices: the same steps, measures and
/// rounds, so a change to them can be tried on real rooms. A round past the recordings ends
/// the checks.
///
/// # Errors
///
/// When the recordings hold no room recording.
pub fn replay(takes: &[Take]) -> Result<Outcome, SetupError> {
    let stereo = takes.iter().any(|t| t.step == Step::Speaker(Side::Left));
    drive(stereo, |parts| {
        Ok(parts
            .iter()
            .map(|&(step, _, _)| {
                takes
                    .iter()
                    .find(|t| t.step == step)
                    .map(|t| (t.far.clone(), t.mic.clone()))
            })
            .collect())
    })
}

/// Plays `signal` on both speakers and records the microphone in real time (or as fast as
/// a synthetic room answers when not `paced`): what played and what was heard, in step.
///
/// # Errors
///
/// When `cancel` is set.
pub fn play_and_record(
    source: Box<dyn AudioSource>,
    sink: Box<dyn AudioSink>,
    signal: &[i16],
    paced: bool,
    cancel: &AtomicBool,
) -> Result<(Vec<i16>, Vec<i16>), SetupError> {
    let far = FarEnd::new();
    let mut rec = Recorder {
        source,
        sink: FarEndTee::new(sink, far.clone()),
        far,
        paced,
        cancel,
        next: Instant::now(),
        fresh: Vec::with_capacity(SAMPLE_RATE as usize),
    };
    rec.record(signal, Side::Both)
}

/// What a recording gives the setup: what played and what was heard for each part, `None`
/// when there is no such recording (a replay that ends early).
type Recorded = Result<Option<Vec<Recording>>, SetupError>;

/// What played and what the microphone heard, in step and of one length.
type Recording = (Vec<i16>, Vec<i16>);

/// A part of a recording: the step it is, the signal and the side it plays on.
type Part<'a> = (Step, &'a [i16], Side);

/// One part on its own through `record`.
fn once(
    record: &mut impl FnMut(&[Part<'_>]) -> Recorded,
    step: Step,
    signal: &[i16],
    side: Side,
) -> Result<Option<Recording>, SetupError> {
    Ok(record(&[(step, signal, side)])?.and_then(|mut r| r.pop()))
}

/// The setup's steps over `record`, which plays the parts of one recording one after the
/// other and returns what each recorded.
fn drive(
    stereo: bool,
    mut record: impl FnMut(&[Part<'_>]) -> Recorded,
) -> Result<Outcome, SetupError> {
    let (_, quiet) = once(&mut record, Step::Quiet, &silence(QUIET_MS), Side::Both)?
        .ok_or(SetupError::NoMicrophone)?;
    let settled = &quiet[ms(100).min(quiet.len())..];
    if settled.is_empty() {
        return Err(SetupError::NoMicrophone);
    }
    // At least one step of 16 bits, so a digital silence still has a floor.
    let noise = (energy(settled) / settled.len() as f64).max(1.0);
    let noise_dbfs = (10.0 * (noise / (32768.0 * 32768.0)).log10()) as f32;

    let sides: &[Side] = if stereo {
        &[Side::Left, Side::Right]
    } else {
        &[Side::Both]
    };
    let signal = measuring_signal();
    // All speakers in one recording, so their delays compare.
    let parts: Vec<Part<'_>> = sides
        .iter()
        .map(|&side| (Step::Speaker(side), signal.as_slice(), side))
        .collect();
    let recorded = record(&parts)?.unwrap_or_default();
    let mut paths = Vec::new();
    for (&side, (far, mic)) in sides.iter().zip(recorded) {
        paths.push((side, measure(&far, &mic)));
    }
    let mut tuning = plan(
        &paths.iter().map(|(_, p)| *p).collect::<Vec<_>>(),
        noise_dbfs,
    );

    let mut rounds = Vec::new();
    if paths.iter().any(|(_, p)| p.heard) {
        let check = check_signal();
        for round in 1..=MAX_ROUNDS {
            let Some((far, mic)) = once(&mut record, Step::Check(round), &check, Side::Both)?
            else {
                break;
            };
            let Some(result) = evaluate(&tuning, &far, &mic, noise) else {
                break;
            };
            // An echo under the room's noise leaves nothing to improve.
            if result.good() || !result.measurable() {
                rounds.push(Round {
                    check: result,
                    change: None,
                    expected_db: None,
                });
                break;
            }
            let (next, r) = improve(tuning, result, &far, &mic, noise);
            rounds.push(r);
            if r.change.is_none() {
                break;
            }
            tuning = next;
        }
    }
    Ok(Outcome {
        noise_dbfs,
        paths,
        tuning,
        rounds,
    })
}
