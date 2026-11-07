//! The low-pass filter behind the 48 kHz to model rate conversion.

use std::f64::consts::PI;

/// Taps of the linear phase filter. The group delay is `(TAPS - 1) / 2` samples at 48 kHz.
pub const TAPS: usize = 95;
pub const DELAY: usize = (TAPS - 1) / 2;

fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let q = x * x / 4.0;
    for k in 1..50 {
        term *= q / (k * k) as f64;
        sum += term;
    }
    sum
}

/// Kaiser windowed sinc, cut off at `cutoff` (fraction of the 48 kHz rate), unit DC gain.
pub fn lowpass(cutoff: f64) -> Vec<f32> {
    let beta = 7.0;
    let mid = DELAY as f64;
    let mut h: Vec<f64> = (0..TAPS)
        .map(|i| {
            let t = i as f64 - mid;
            let sinc = if t == 0.0 {
                2.0 * cutoff
            } else {
                (2.0 * PI * cutoff * t).sin() / (PI * t)
            };
            let r = t / mid;
            sinc * bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / bessel_i0(beta)
        })
        .collect();
    let sum: f64 = h.iter().sum();
    for v in &mut h {
        *v /= sum;
    }
    h.into_iter().map(|v| v as f32).collect()
}
