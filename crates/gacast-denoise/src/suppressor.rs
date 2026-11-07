//! The wrapper that makes any [`Denoiser`] speak gacast's 48 kHz, 10 ms frames.

use std::collections::VecDeque;
use std::time::Duration;

use gacast_media::{FRAME_SAMPLES, SAMPLE_RATE};

use crate::Denoiser;
use crate::fir;

/// Energy floor for the high band gain, so silence gives a gain of 1.
const ENERGY_FLOOR: f32 = 1e-9;

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Runs a [`Denoiser`] on 48 kHz audio in frames of [`FRAME_SAMPLES`] (10 ms).
///
/// A model below 48 kHz sees a low-passed, decimated copy of the signal. The band the model
/// cannot see (above its Nyquist) is kept, not dropped: it is the input minus its own
/// low-passed copy, and it is scaled by one gain per model hop. That gain is the energy ratio
/// of the model's output to the model's input, measured on the first difference of the
/// signal (a high-pass that favors the top of the model's band), as a square root and clamped
/// to 0..1. It falls at once to half way to a lower target and rises 10% of the way per hop,
/// and it moves linearly across a hop. So noise the model removes near its top edge is
/// removed above it too, and the band stays when the model leaves the speech alone.
///
/// The total latency is fixed and reported by [`Suppressor::latency`]: the model's own
/// latency, the output buffering that lets the model run on its own hop size, and the two
/// resampling filters (47 samples each at 48 kHz).
pub struct Suppressor {
    model: Box<dyn Denoiser>,
    ratio: usize,
    taps: Vec<f32>,
    // Decimator and high band: the last TAPS-1 input samples.
    x_hist: Vec<f32>,
    // Interpolator: the last TAPS-1 zero stuffed samples.
    v_hist: Vec<f32>,
    hb_delay: VecDeque<f32>,
    in_buf: Vec<f32>,
    out_fifo: VecDeque<f32>,
    gain_fifo: VecDeque<f32>,
    hop_in: Vec<f32>,
    hop_out: Vec<f32>,
    // Scratch for one frame, so a frame allocates nothing.
    z: Vec<f32>,
    y: Vec<f32>,
    g: Vec<f32>,
    prev_hop_energy: f32,
    gain: f32,
    prefill: usize,
    latency_samples: usize,
}

impl Suppressor {
    /// Wraps `model`. Its sample rate has to divide 48 kHz and be at most 48 kHz.
    pub fn new(model: Box<dyn Denoiser>) -> Self {
        let rate = model.sample_rate();
        assert!(
            rate <= SAMPLE_RATE && SAMPLE_RATE.is_multiple_of(rate),
            "model rate {rate} does not divide {SAMPLE_RATE}"
        );
        let ratio = (SAMPLE_RATE / rate) as usize;
        assert!(FRAME_SAMPLES.is_multiple_of(ratio));
        let chunk = FRAME_SAMPLES / ratio;
        let hop = model.frame_len();
        let prefill = hop - gcd(hop, chunk);
        let model_samples = (model.latency().as_secs_f64() * rate as f64).round() as usize;
        let d_model = model_samples + prefill;
        let latency_samples = if ratio == 1 {
            d_model
        } else {
            let p = fir::DELAY % ratio;
            (fir::DELAY - p) + fir::DELAY + ratio * d_model
        };
        let taps = if ratio == 1 {
            Vec::new()
        } else {
            fir::lowpass(0.45 / ratio as f64)
        };
        let mut s = Self {
            model,
            ratio,
            taps,
            x_hist: Vec::with_capacity(fir::TAPS - 1 + FRAME_SAMPLES),
            v_hist: Vec::with_capacity(fir::TAPS - 1 + FRAME_SAMPLES),
            hb_delay: VecDeque::with_capacity(latency_samples + 2 * FRAME_SAMPLES),
            in_buf: Vec::with_capacity(hop + FRAME_SAMPLES),
            out_fifo: VecDeque::with_capacity(prefill + 2 * (hop + chunk)),
            gain_fifo: VecDeque::with_capacity(prefill + 2 * (hop + chunk)),
            hop_in: vec![0.0; hop],
            hop_out: vec![0.0; hop],
            z: vec![0.0; FRAME_SAMPLES],
            y: vec![0.0; chunk],
            g: vec![0.0; chunk],
            prev_hop_energy: 0.0,
            gain: 1.0,
            prefill,
            latency_samples,
        };
        s.reset();
        s
    }

    /// Total delay in 48 kHz samples between an impulse going in and coming out.
    ///
    /// Exact for an input aligned to the resampling phase, for example a sample at a
    /// multiple of [`FRAME_SAMPLES`].
    pub fn latency_samples(&self) -> usize {
        self.latency_samples
    }

    /// The same as [`Suppressor::latency_samples`] as a duration.
    pub fn latency(&self) -> Duration {
        Duration::from_nanos(self.latency_samples as u64 * 1_000_000_000 / SAMPLE_RATE as u64)
    }

    /// The error that stopped the model, if it stopped. See [`Denoiser::failure`].
    pub fn failure(&mut self) -> Option<String> {
        self.model.failure()
    }

    /// Clears all state.
    pub fn reset(&mut self) {
        self.model.reset();
        self.x_hist.clear();
        self.x_hist.resize(fir::TAPS - 1, 0.0);
        self.v_hist.clear();
        self.v_hist.resize(fir::TAPS - 1, 0.0);
        self.hb_delay.clear();
        if self.ratio > 1 {
            let extra = self.latency_samples - fir::DELAY;
            self.hb_delay.extend(std::iter::repeat_n(0.0, extra));
        }
        self.in_buf.clear();
        self.out_fifo.clear();
        self.out_fifo.extend(std::iter::repeat_n(0.0, self.prefill));
        self.gain_fifo.clear();
        self.gain_fifo
            .extend(std::iter::repeat_n(1.0, self.prefill));
        self.prev_hop_energy = 0.0;
        self.gain = 1.0;
    }

    /// Processes whole frames. `input` and `output` have the same length, a multiple of
    /// [`FRAME_SAMPLES`]. Feeding frames one by one or all at once gives the same samples.
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) {
        assert_eq!(input.len(), output.len());
        assert_eq!(input.len() % FRAME_SAMPLES, 0);
        for (i, o) in input
            .chunks_exact(FRAME_SAMPLES)
            .zip(output.chunks_exact_mut(FRAME_SAMPLES))
        {
            self.frame(i, o);
        }
    }

    fn frame(&mut self, input: &[f32], output: &mut [f32]) {
        if self.ratio == 1 {
            self.in_buf.extend_from_slice(input);
            self.run_model();
            for o in output.iter_mut() {
                *o = self.out_fifo.pop_front().unwrap_or(0.0);
            }
            return;
        }
        let r = self.ratio;
        let p = fir::DELAY % r;
        let chunk = FRAME_SAMPLES / r;

        // Low-pass at 48 kHz. With the history in front, z[n] is the filtered sample n.
        self.x_hist.extend_from_slice(input);
        let z = &mut self.z;
        for (n, zn) in z.iter_mut().enumerate() {
            let win = &self.x_hist[n..n + fir::TAPS];
            *zn = win.iter().rev().zip(&self.taps).map(|(a, b)| a * b).sum();
        }
        // High band: the input at the filter's delay minus the filtered signal.
        for (n, zn) in z.iter().enumerate() {
            let hb = self.x_hist[n + fir::TAPS - 1 - fir::DELAY] - zn;
            self.hb_delay.push_back(hb);
        }
        drop_front(&mut self.x_hist, FRAME_SAMPLES);
        // Decimate.
        for j in 0..chunk {
            self.in_buf.push(z[j * r + p]);
        }
        self.run_model();

        // Interpolate the model's output back up.
        let (y, g) = (&mut self.y, &mut self.g);
        for j in 0..chunk {
            y[j] = self.out_fifo.pop_front().unwrap_or(0.0);
            g[j] = self.gain_fifo.pop_front().unwrap_or(1.0);
        }
        for v in y.iter() {
            self.v_hist.push(v * r as f32);
            for _ in 1..r {
                self.v_hist.push(0.0);
            }
        }
        for n in 0..FRAME_SAMPLES {
            let win = &self.v_hist[n..n + fir::TAPS];
            let low: f32 = win.iter().rev().zip(&self.taps).map(|(a, b)| a * b).sum();
            let hb = self.hb_delay.pop_front().unwrap_or(0.0);
            output[n] = low + hb * g[n / r];
        }
        drop_front(&mut self.v_hist, FRAME_SAMPLES);
    }

    /// Runs the model on every full hop in `in_buf`.
    fn run_model(&mut self) {
        let hop = self.hop_in.len();
        while self.in_buf.len() >= hop {
            self.hop_in.copy_from_slice(&self.in_buf[..hop]);
            drop_front(&mut self.in_buf, hop);
            self.model.process(&self.hop_in, &mut self.hop_out);
            self.out_fifo.extend(self.hop_out.iter().copied());

            // The output hop is the previous input hop, one overlap later. Compare the two.
            let e_out = diff_energy(&self.hop_out);
            let target = if self.ratio == 1 {
                1.0
            } else {
                (((e_out + ENERGY_FLOOR) / (self.prev_hop_energy + ENERGY_FLOOR)).sqrt()).min(1.0)
            };
            let new_gain = if target < self.gain {
                0.5 * (self.gain + target)
            } else {
                self.gain + 0.1 * (target - self.gain)
            };
            if self.ratio > 1 {
                for n in 0..hop {
                    let t = (n + 1) as f32 / hop as f32;
                    self.gain_fifo
                        .push_back(self.gain + (new_gain - self.gain) * t);
                }
            }
            self.gain = new_gain;
            self.prev_hop_energy = diff_energy(&self.hop_in);
        }
    }
}

/// Removes the first `n` elements without giving capacity back or allocating.
fn drop_front(v: &mut Vec<f32>, n: usize) {
    v.copy_within(n.., 0);
    v.truncate(v.len() - n);
}

fn diff_energy(x: &[f32]) -> f32 {
    x.windows(2).map(|w| (w[1] - w[0]) * (w[1] - w[0])).sum()
}
