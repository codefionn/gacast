//! The 48 kHz wrapper, checked with a model that only delays its input.

use std::collections::VecDeque;
use std::time::Duration;

use gacast_denoise::{Denoiser, Suppressor};
use gacast_media::FRAME_SAMPLES;

/// A model that returns its input `delay` samples late, at 16 kHz with a 256 sample hop.
struct Delay {
    line: VecDeque<f32>,
    delay: usize,
}

impl Delay {
    fn new(delay: usize) -> Self {
        Self {
            line: std::iter::repeat_n(0.0, delay).collect(),
            delay,
        }
    }
}

impl Denoiser for Delay {
    fn sample_rate(&self) -> u32 {
        16_000
    }
    fn frame_len(&self) -> usize {
        256
    }
    fn latency(&self) -> Duration {
        Duration::from_nanos(self.delay as u64 * 1_000_000_000 / 16_000)
    }
    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        for (i, o) in input.iter().zip(output.iter_mut()) {
            self.line.push_back(*i);
            *o = self.line.pop_front().unwrap();
        }
    }
    fn reset(&mut self) {
        self.line = std::iter::repeat_n(0.0, self.delay).collect();
    }
}

fn suppressor() -> Suppressor {
    Suppressor::new(Box::new(Delay::new(256)))
}

fn run(s: &mut Suppressor, x: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0; x.len()];
    s.process(x, &mut out);
    out
}

#[test]
fn an_impulse_comes_out_after_exactly_the_reported_latency() {
    let mut s = suppressor();
    let at = 10 * FRAME_SAMPLES;
    let mut x = vec![0.0; 40 * FRAME_SAMPLES];
    x[at] = 1.0;
    let y = run(&mut s, &x);
    let peak = y
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .unwrap()
        .0;
    assert_eq!(peak - at, s.latency_samples());
    assert!(
        s.latency() <= Duration::from_millis(40),
        "{:?}",
        s.latency()
    );
}

#[test]
fn frame_by_frame_equals_one_call() {
    let x: Vec<f32> = (0..100 * FRAME_SAMPLES)
        .map(|i| ((i * 7919) % 2003) as f32 / 2003.0 - 0.5)
        .collect();
    let whole = run(&mut suppressor(), &x);
    let mut s = suppressor();
    let mut piece = Vec::new();
    for f in x.chunks(FRAME_SAMPLES) {
        piece.extend(run(&mut s, f));
    }
    assert_eq!(whole, piece);
}

#[test]
fn a_tone_in_the_band_passes_at_the_same_level() {
    let n = 100 * FRAME_SAMPLES;
    let x: Vec<f32> = (0..n)
        .map(|i| 0.5 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin())
        .collect();
    let mut s = suppressor();
    let y = run(&mut s, &x);
    let lat = s.latency_samples();
    let (a, b) = (&x[2000..n - lat], &y[2000 + lat..n]);
    let err = a
        .iter()
        .zip(b)
        .map(|(p, q)| (p - q).abs())
        .fold(0.0, f32::max);
    assert!(err < 0.02, "max error {err}");
}

#[test]
fn a_tone_above_the_model_band_is_kept() {
    let n = 100 * FRAME_SAMPLES;
    let x: Vec<f32> = (0..n)
        .map(|i| 0.5 * (2.0 * std::f32::consts::PI * 12_000.0 * i as f32 / 48_000.0).sin())
        .collect();
    let mut s = suppressor();
    let y = run(&mut s, &x);
    let lat = s.latency_samples();
    let (a, b) = (&x[4000..n - lat], &y[4000 + lat..n]);
    let err = a
        .iter()
        .zip(b)
        .map(|(p, q)| (p - q).abs())
        .fold(0.0, f32::max);
    assert!(err < 0.02, "max error {err}");
}

#[test]
fn reset_restores_the_start_state() {
    let x: Vec<f32> = (0..20 * FRAME_SAMPLES)
        .map(|i| (i % 97) as f32 / 97.0)
        .collect();
    let mut s = suppressor();
    let first = run(&mut s, &x);
    s.reset();
    assert_eq!(first, run(&mut s, &x));
}

/// A model that keeps a tenth of what it hears, so its energy ratio is -20 dB.
struct Tenth;

impl Denoiser for Tenth {
    fn sample_rate(&self) -> u32 {
        16_000
    }
    fn frame_len(&self) -> usize {
        256
    }
    fn latency(&self) -> Duration {
        Duration::ZERO
    }
    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        for (i, o) in input.iter().zip(output.iter_mut()) {
            *o = 0.1 * i;
        }
    }
    fn reset(&mut self) {}
}

/// Amplitude of the 12 kHz component (a period of four samples at 48 kHz) of `x`.
fn amp_12k(x: &[f32]) -> f32 {
    let (mut s, mut c) = (0.0f32, 0.0f32);
    for (i, v) in x.iter().enumerate() {
        match i % 4 {
            0 => c += v,
            1 => s += v,
            2 => c -= v,
            _ => s -= v,
        }
    }
    2.0 * (s * s + c * c).sqrt() / x.len() as f32
}

#[test]
fn the_band_above_the_model_follows_the_models_gain_down_by_about_20_db() {
    let n = 200 * FRAME_SAMPLES;
    let tau = 2.0 * std::f32::consts::PI;
    // 3 kHz speech stand-in inside the model band, a 12 kHz tone above it.
    let x: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / 48_000.0;
            0.3 * (tau * 3_000.0 * t).sin() + 0.3 * (tau * 12_000.0 * t).sin()
        })
        .collect();
    let mut s = Suppressor::new(Box::new(Tenth));
    let y = run(&mut s, &x);
    let lat = s.latency_samples();
    let (a, b) = (&x[n - 8000..n - lat], &y[n - 8000 + lat..n]);
    let drop_db = 20.0 * (amp_12k(a) / amp_12k(b)).log10();
    assert!(
        (17.0..=23.0).contains(&drop_db),
        "the 12 kHz tone dropped {drop_db:.1} dB"
    );
}
