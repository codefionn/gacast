//! Test signals and metrics: WAV reading, resampling, noise, SI-SDR.
//!
//! Noise is generated here from a seed, so the tests need no noise recordings.

use std::f64::consts::PI;

use crate::Error;
use crate::fir;

/// Reads a mono 16-bit PCM WAV file. Returns the samples in -1..1 and the sample rate.
pub fn read_wav(bytes: &[u8]) -> Result<(Vec<f32>, u32), Error> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(Error::Wav("no RIFF/WAVE header"));
    }
    let mut pos = 12;
    let mut rate = 0;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = &bytes[pos + 8..(pos + 8 + len).min(bytes.len())];
        if id == b"fmt " {
            if body.len() < 16 {
                return Err(Error::Wav("short fmt chunk"));
            }
            let format = u16::from_le_bytes([body[0], body[1]]);
            let channels = u16::from_le_bytes([body[2], body[3]]);
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            let bits = u16::from_le_bytes([body[14], body[15]]);
            if format != 1 || channels != 1 || bits != 16 {
                return Err(Error::Wav("need mono 16-bit PCM"));
            }
        } else if id == b"data" {
            if rate == 0 {
                return Err(Error::Wav("data before fmt"));
            }
            let samples = body
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
                .collect();
            return Ok((samples, rate));
        }
        pos += 8 + len + (len & 1);
    }
    Err(Error::Wav("no data chunk"))
}

/// 16 kHz to 48 kHz, with the filter delay removed, so output `3 * i` lines up with input `i`.
pub fn upsample_16k_to_48k(x: &[f32]) -> Vec<f32> {
    let taps = fir::lowpass(0.45 / 3.0);
    let mut out = vec![0.0f32; x.len() * 3];
    for (n, o) in out.iter_mut().enumerate() {
        // Sample n of the zero stuffed signal, delayed by the filter's group delay.
        let center = n + fir::DELAY;
        let mut s = 0.0;
        for (k, t) in taps.iter().enumerate() {
            if center < k {
                break;
            }
            let m = center - k;
            if m.is_multiple_of(3) && m / 3 < x.len() {
                s += t * x[m / 3];
            }
        }
        *o = 3.0 * s;
    }
    out
}

/// A small deterministic random generator (xorshift64*).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform in (0, 1).
    pub fn uniform(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    /// Standard normal.
    pub fn gaussian(&mut self) -> f64 {
        let (a, b) = (self.uniform(), self.uniform());
        (-2.0 * a.ln()).sqrt() * (2.0 * PI * b).cos()
    }
}

/// White Gaussian noise with unit variance.
pub fn white_noise(len: usize, seed: u64) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    (0..len).map(|_| rng.gaussian() as f32).collect()
}

/// Pink (1/f) noise, white noise through Paul Kellet's filter. Scaled to unit RMS.
pub fn pink_noise(len: usize, seed: u64) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let mut b = [0.0f64; 7];
    let mut out: Vec<f32> = (0..len + 2000)
        .map(|_| {
            let w = rng.gaussian();
            b[0] = 0.99886 * b[0] + w * 0.0555179;
            b[1] = 0.99332 * b[1] + w * 0.0750759;
            b[2] = 0.96900 * b[2] + w * 0.1538520;
            b[3] = 0.86650 * b[3] + w * 0.3104856;
            b[4] = 0.55000 * b[4] + w * 0.5329522;
            b[5] = -0.7616 * b[5] - w * 0.0168980;
            let v = b[0] + b[1] + b[2] + b[3] + b[4] + b[5] + b[6] + w * 0.5362;
            b[6] = w * 0.115926;
            v as f32
        })
        .skip(2000)
        .collect();
    let r = rms(&out).max(1e-12);
    out.iter_mut().for_each(|v| *v /= r);
    out
}

/// Babble: copies of `speech`, each rotated by one of `shifts`, summed, unit RMS.
pub fn babble(speech: &[f32], len: usize, shifts: &[usize]) -> Vec<f32> {
    let mut out = vec![0.0f32; len];
    for &s in shifts {
        for (i, o) in out.iter_mut().enumerate() {
            *o += speech[(i + s) % speech.len()];
        }
    }
    let r = rms(&out).max(1e-12);
    out.iter_mut().for_each(|v| *v /= r);
    out
}

pub fn rms(x: &[f32]) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / x.len() as f64).sqrt() as f32
}

/// `20 log10(a / b)`.
pub fn ratio_db(a: f32, b: f32) -> f32 {
    20.0 * (a.max(1e-12) / b.max(1e-12)).log10()
}

/// `speech + noise` with the noise scaled to `snr_db` below the speech.
pub fn mix_at_snr(speech: &[f32], noise: &[f32], snr_db: f32) -> Vec<f32> {
    let g = rms(speech) / rms(noise).max(1e-12) / 10f32.powf(snr_db / 20.0);
    speech.iter().zip(noise).map(|(s, n)| s + g * n).collect()
}

/// The delay in samples, `0..=max_lag`, at which `est` best matches `reference`
/// (the peak of the cross-correlation). `est[i + lag]` lines up with `reference[i]`.
pub fn best_lag(reference: &[f32], est: &[f32], max_lag: usize) -> usize {
    let mut best = (0, f64::MIN);
    for lag in 0..=max_lag {
        let n = reference.len().min(est.len().saturating_sub(lag));
        let c: f64 = (0..n)
            .map(|i| reference[i] as f64 * est[i + lag] as f64)
            .sum();
        if c > best.1 {
            best = (lag, c);
        }
    }
    best.0
}

/// Scale invariant SDR of `est` against `reference`, in dB. The estimate is first shifted
/// by the lag that best aligns it (up to `max_lag` samples), then both are cut to the same
/// length.
pub fn si_sdr(reference: &[f32], est: &[f32], max_lag: usize) -> f32 {
    let lag = best_lag(reference, est, max_lag);
    let n = reference.len().min(est.len() - lag);
    let (r, e) = (&reference[..n], &est[lag..lag + n]);
    let dot =
        |a: &[f32], b: &[f32]| -> f64 { a.iter().zip(b).map(|(x, y)| *x as f64 * *y as f64).sum() };
    let alpha = dot(e, r) / dot(r, r).max(1e-20);
    let (mut st, mut sn) = (0.0f64, 0.0f64);
    for i in 0..n {
        let target = alpha * r[i] as f64;
        st += target * target;
        let d = e[i] as f64 - target;
        sn += d * d;
    }
    (10.0 * (st.max(1e-20) / sn.max(1e-20)).log10()) as f32
}
