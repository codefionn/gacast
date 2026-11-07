//! GTCRN on the CPU, in pure Rust, one frame at a time.
//!
//! The network is defined by the upstream repository (github.com/Xiaobin-Rong/gtcrn): `stream/gtcrn.py`
//! and `stream/gtcrn_stream.py` for the layers, `gtcrn.py` for the STFT settings. The values
//! we use, read from that code:
//!
//! - sample rate 16 kHz, n_fft 512, hop 256, window sqrt of the periodic Hann window;
//! - 257 bins in, a complex ratio mask out (tanh, two channels), applied to the input bins;
//! - a frame is the last 512 samples, so a sample comes out 256 samples (16 ms) after it went
//!   in: the overlap-add of two frames. That is the model's whole algorithmic latency.
//!
//! This is the reference. Every other path (GPU, other hardware) is checked against it.

use std::collections::HashMap;
use std::f64::consts::PI;
use std::time::Duration;

use safetensors::{Dtype, SafeTensors};

use crate::fft::Fft;
use crate::{Denoiser, Error};

pub(crate) mod gpu;

pub(crate) const WEIGHTS: &[u8] = include_bytes!("../models/gtcrn/gtcrn.safetensors");

const RATE: u32 = 16_000;
const N_FFT: usize = 512;
const HOP: usize = 256;
const BINS: usize = N_FFT / 2 + 1; // 257
const ERB_LOW: usize = 65;
const ERB_HIGH: usize = 64;
const ERB_IN: usize = BINS - ERB_LOW; // 192
const ERB_BINS: usize = ERB_LOW + ERB_HIGH; // 129
const F1: usize = 65; // after the first strided conv
const F2: usize = 33; // after the second
const CH: usize = 16;
const BN_EPS: f32 = 1e-5;

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

struct Tensors(HashMap<String, Vec<f32>>);

impl Tensors {
    fn parse(bytes: &[u8]) -> Result<Self, Error> {
        let st = SafeTensors::deserialize(bytes).map_err(|e| Error::Weights(e.to_string()))?;
        let mut map = HashMap::new();
        for (name, view) in st.tensors() {
            if view.dtype() != Dtype::F32 {
                continue;
            }
            let v = view
                .data()
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect();
            map.insert(name, v);
        }
        Ok(Self(map))
    }

    fn get(&self, name: &str, len: usize) -> Result<Vec<f32>, Error> {
        let v = self
            .0
            .get(name)
            .ok_or_else(|| Error::MissingTensor(name.to_string()))?;
        if v.len() != len {
            return Err(Error::BadTensor {
                name: name.to_string(),
                found: v.len(),
                expected: len,
            });
        }
        Ok(v.clone())
    }

    /// Batch norm in inference mode as `y = x * scale + shift`.
    fn batch_norm(&self, prefix: &str, c: usize) -> Result<Affine, Error> {
        let g = self.get(&format!("{prefix}.weight"), c)?;
        let b = self.get(&format!("{prefix}.bias"), c)?;
        let m = self.get(&format!("{prefix}.running_mean"), c)?;
        let v = self.get(&format!("{prefix}.running_var"), c)?;
        let scale: Vec<f32> = (0..c).map(|i| g[i] / (v[i] + BN_EPS).sqrt()).collect();
        let shift = (0..c).map(|i| b[i] - m[i] * scale[i]).collect();
        Ok(Affine { scale, shift })
    }

    /// PReLU slopes: one for all channels, or one per channel of the `channels` it acts on.
    fn prelu(&self, name: &str, channels: usize) -> Result<Vec<f32>, Error> {
        let v = self
            .0
            .get(name)
            .ok_or_else(|| Error::MissingTensor(name.to_string()))?;
        if v.len() != 1 && v.len() != channels {
            return Err(Error::BadTensor {
                name: name.to_string(),
                found: v.len(),
                expected: channels,
            });
        }
        Ok(v.clone())
    }

    fn gru(&self, prefix: &str, suffix: &str, input: usize, hidden: usize) -> Result<Gru, Error> {
        Ok(Gru {
            wih: self.get(
                &format!("{prefix}.weight_ih_l0{suffix}"),
                3 * hidden * input,
            )?,
            whh: self.get(
                &format!("{prefix}.weight_hh_l0{suffix}"),
                3 * hidden * hidden,
            )?,
            bih: self.get(&format!("{prefix}.bias_ih_l0{suffix}"), 3 * hidden)?,
            bhh: self.get(&format!("{prefix}.bias_hh_l0{suffix}"), 3 * hidden)?,
            input,
            hidden,
        })
    }

    fn linear(&self, prefix: &str, n_in: usize, n_out: usize) -> Result<Linear, Error> {
        Ok(Linear {
            w: self.get(&format!("{prefix}.weight"), n_in * n_out)?,
            b: self.get(&format!("{prefix}.bias"), n_out)?,
            n_in,
            n_out,
        })
    }
}

struct Affine {
    scale: Vec<f32>,
    shift: Vec<f32>,
}

impl Affine {
    /// Applies the per channel affine map to `x` laid out as `[channel][freq]`.
    fn apply(&self, x: &mut [f32]) {
        let f = x.len() / self.scale.len();
        for (c, row) in x.chunks_exact_mut(f).enumerate() {
            for v in row {
                *v = *v * self.scale[c] + self.shift[c];
            }
        }
    }
}

fn prelu(x: &mut [f32], slopes: &[f32]) {
    if slopes.len() == 1 {
        for v in x {
            if *v < 0.0 {
                *v *= slopes[0];
            }
        }
    } else {
        let f = x.len() / slopes.len();
        for (c, row) in x.chunks_exact_mut(f).enumerate() {
            for v in row {
                if *v < 0.0 {
                    *v *= slopes[c];
                }
            }
        }
    }
}

struct Linear {
    w: Vec<f32>, // [out][in]
    b: Vec<f32>,
    n_in: usize,
    n_out: usize,
}

impl Linear {
    fn apply(&self, x: &[f32], out: &mut [f32]) {
        for (o, v) in out.iter_mut().enumerate().take(self.n_out) {
            let row = &self.w[o * self.n_in..(o + 1) * self.n_in];
            *v = self.b[o] + row.iter().zip(x).map(|(a, b)| a * b).sum::<f32>();
        }
    }
}

struct Gru {
    wih: Vec<f32>, // [3 hidden][input], gates r, z, n
    whh: Vec<f32>,
    bih: Vec<f32>,
    bhh: Vec<f32>,
    input: usize,
    hidden: usize,
}

impl Gru {
    /// One step. `h` is the previous state, `out` receives the new one.
    fn step(&self, x: &[f32], h: &[f32], out: &mut [f32]) {
        let dot = |w: &[f32], v: &[f32]| w.iter().zip(v).map(|(a, b)| a * b).sum::<f32>();
        for i in 0..self.hidden {
            let wi = |g: usize| {
                let r = (g * self.hidden + i) * self.input;
                dot(&self.wih[r..r + self.input], x) + self.bih[g * self.hidden + i]
            };
            let wh = |g: usize| {
                let r = (g * self.hidden + i) * self.hidden;
                dot(&self.whh[r..r + self.hidden], h) + self.bhh[g * self.hidden + i]
            };
            let r = sigmoid(wi(0) + wh(0));
            let z = sigmoid(wi(1) + wh(1));
            let n = (wi(2) + r * wh(2)).tanh();
            out[i] = (1.0 - z) * n + z * h[i];
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Prelu,
    Tanh,
}

/// A convolution over frequency only (kernel 1x5, stride 2, padding 2), plain or transposed.
struct FreqConv {
    w: Vec<f32>,
    cin: usize,
    cout: usize,
    groups: usize,
    transposed: bool,
    bn: Affine,
    act: Act,
    slopes: Vec<f32>,
}

impl FreqConv {
    fn load(
        t: &Tensors,
        prefix: &str,
        cin: usize,
        cout: usize,
        groups: usize,
        transposed: bool,
        act: Act,
    ) -> Result<Self, Error> {
        let w = t.get(&format!("{prefix}.conv.weight"), cin * cout / groups * 5)?;
        let mut bn = t.batch_norm(&format!("{prefix}.bn"), cout)?;
        let bias = t.get(&format!("{prefix}.conv.bias"), cout)?;
        fold_bias(&mut bn, &bias);
        let slopes = if act == Act::Prelu {
            t.prelu(&format!("{prefix}.act.weight"), cout)?
        } else {
            Vec::new()
        };
        Ok(Self {
            w,
            cin,
            cout,
            groups,
            transposed,
            bn,
            act,
            slopes,
        })
    }

    /// Writes `cout * fout` values to the front of `out`, which has to be big enough.
    fn forward(&self, x: &[f32], fin: usize, out: &mut [f32]) {
        let (cin_g, cout_g) = (self.cin / self.groups, self.cout / self.groups);
        let out_len;
        if !self.transposed {
            let fout = (fin - 1) / 2 + 1;
            out_len = self.cout * fout;
            let out = &mut out[..out_len];
            for oc in 0..self.cout {
                let g = oc / cout_g;
                for fo in 0..fout {
                    let mut s = 0.0;
                    for ic in 0..cin_g {
                        let xr = &x[(g * cin_g + ic) * fin..][..fin];
                        let wr = &self.w[(oc * cin_g + ic) * 5..][..5];
                        for (k, wk) in wr.iter().enumerate() {
                            let fi = (fo * 2 + k) as isize - 2;
                            if (0..fin as isize).contains(&fi) {
                                s += wk * xr[fi as usize];
                            }
                        }
                    }
                    out[oc * fout + fo] = s;
                }
            }
        } else {
            let fout = 2 * fin - 1;
            out_len = self.cout * fout;
            let out = &mut out[..out_len];
            out.fill(0.0);
            for ic in 0..self.cin {
                let g = ic / cin_g;
                for o in 0..cout_g {
                    let oc = g * cout_g + o;
                    let wr = &self.w[(ic * cout_g + o) * 5..][..5];
                    for f in 0..fin {
                        let v = x[ic * fin + f];
                        for (k, wk) in wr.iter().enumerate() {
                            let fo = (f * 2 + k) as isize - 2;
                            if (0..fout as isize).contains(&fo) {
                                out[oc * fout + fo as usize] += v * wk;
                            }
                        }
                    }
                }
            }
        }
        let out = &mut out[..out_len];
        self.bn.apply(out);
        match self.act {
            Act::Prelu => prelu(out, &self.slopes),
            Act::Tanh => out.iter_mut().for_each(|v| *v = v.tanh()),
        }
    }
}

/// Group temporal convolution block, with its streaming caches.
struct GtBlock {
    pc1: Vec<f32>, // [16][24]
    bn1: Affine,
    act1: Vec<f32>,
    dw: Vec<f32>, // [16][3][3], already flipped for the decoder by the converter
    dil: usize,
    bn_dw: Affine,
    act_dw: Vec<f32>,
    pc2: Vec<f32>, // [8][16]
    bn2: Affine,
    tra_gru: Gru,
    tra_fc: Linear,
    hist: Vec<f32>, // 2 * dil past depth conv inputs, oldest first, each [16][33]
    tra_h: Vec<f32>,
    // Scratch for one frame, made at load so a frame allocates nothing.
    sfe: Vec<f32>,
    h: Vec<f32>,
    d: Vec<f32>,
    h2: Vec<f32>,
    nh: Vec<f32>,
}

const HALF: usize = CH / 2;

fn fold_bias(bn: &mut Affine, bias: &[f32]) {
    for ((s, b), k) in bn.shift.iter_mut().zip(bias).zip(&bn.scale) {
        *s += b * k;
    }
}

fn transpose(w: &[f32], rows: usize, cols: usize) -> Vec<f32> {
    let mut o = vec![0.0; w.len()];
    for r in 0..rows {
        for c in 0..cols {
            o[c * rows + r] = w[r * cols + c];
        }
    }
    o
}

impl GtBlock {
    fn load(t: &Tensors, prefix: &str, dil: usize, deconv: bool) -> Result<Self, Error> {
        // Transposed 1x1 convolutions store [in][out], plain ones [out][in].
        let pc = |name: &str, n_in: usize, n_out: usize| -> Result<Vec<f32>, Error> {
            let w = t.get(&format!("{prefix}.{name}.weight"), n_in * n_out)?;
            Ok(if deconv {
                transpose(&w, n_in, n_out)
            } else {
                w
            })
        };
        let mut bn1 = t.batch_norm(&format!("{prefix}.point_bn1"), CH)?;
        fold_bias(&mut bn1, &t.get(&format!("{prefix}.point_conv1.bias"), CH)?);
        let dw_name = if deconv {
            format!("{prefix}.depth_conv.ConvTranspose2d")
        } else {
            format!("{prefix}.depth_conv.Conv2d")
        };
        let mut bn_dw = t.batch_norm(&format!("{prefix}.depth_bn"), CH)?;
        fold_bias(&mut bn_dw, &t.get(&format!("{dw_name}.bias"), CH)?);
        let mut bn2 = t.batch_norm(&format!("{prefix}.point_bn2"), HALF)?;
        fold_bias(
            &mut bn2,
            &t.get(&format!("{prefix}.point_conv2.bias"), HALF)?,
        );
        Ok(Self {
            pc1: pc("point_conv1", HALF * 3, CH)?,
            bn1,
            act1: t.prelu(&format!("{prefix}.point_act.weight"), CH)?,
            dw: t.get(&format!("{dw_name}.weight"), CH * 9)?,
            dil,
            bn_dw,
            act_dw: t.prelu(&format!("{prefix}.depth_act.weight"), CH)?,
            pc2: pc("point_conv2", CH, HALF)?,
            bn2,
            tra_gru: t.gru(&format!("{prefix}.tra.att_gru"), "", HALF, 2 * HALF)?,
            tra_fc: t.linear(&format!("{prefix}.tra.att_fc"), 2 * HALF, HALF)?,
            hist: vec![0.0; 2 * dil * CH * F2],
            tra_h: vec![0.0; 2 * HALF],
            sfe: vec![0.0; HALF * 3 * F2],
            h: vec![0.0; CH * F2],
            d: vec![0.0; CH * F2],
            h2: vec![0.0; HALF * F2],
            nh: vec![0.0; 2 * HALF],
        })
    }

    fn reset(&mut self) {
        self.hist.fill(0.0);
        self.tra_h.fill(0.0);
    }

    /// `x` and `out` hold `CH * F2` values.
    fn forward(&mut self, x: &[f32], out: &mut [f32]) {
        let (x1, x2) = x.split_at(HALF * F2);
        // Subband feature extraction: each bin with its two neighbours.
        self.sfe.fill(0.0);
        for c in 0..HALF {
            for k in 0..3 {
                for f in 0..F2 {
                    let fi = (f + k) as isize - 1;
                    if (0..F2 as isize).contains(&fi) {
                        self.sfe[(c * 3 + k) * F2 + f] = x1[c * F2 + fi as usize];
                    }
                }
            }
        }
        pointwise(&self.pc1, &self.sfe, HALF * 3, CH, &mut self.h);
        self.bn1.apply(&mut self.h);
        prelu(&mut self.h, &self.act1);

        // Causal depthwise convolution, 3 taps in time spaced `dil` frames apart.
        let frame = CH * F2;
        self.d.fill(0.0);
        for c in 0..CH {
            for kt in 0..3 {
                let src: &[f32] = if kt < 2 {
                    &self.hist[kt * self.dil * frame..][..frame]
                } else {
                    &self.h
                };
                let row = &src[c * F2..][..F2];
                for kf in 0..3 {
                    let w = self.dw[(c * 3 + kt) * 3 + kf];
                    for f in 0..F2 {
                        let fi = (f + kf) as isize - 1;
                        if (0..F2 as isize).contains(&fi) {
                            self.d[c * F2 + f] += w * row[fi as usize];
                        }
                    }
                }
            }
        }
        self.hist.copy_within(frame.., 0);
        let n = self.hist.len();
        self.hist[n - frame..].copy_from_slice(&self.h);
        self.bn_dw.apply(&mut self.d);
        prelu(&mut self.d, &self.act_dw);

        pointwise(&self.pc2, &self.d, CH, HALF, &mut self.h2);
        self.bn2.apply(&mut self.h2);

        // Temporal recurrent attention.
        let mut zt = [0.0f32; HALF];
        for (c, z) in zt.iter_mut().enumerate() {
            *z = self.h2[c * F2..][..F2].iter().map(|v| v * v).sum::<f32>() / F2 as f32;
        }
        self.tra_gru.step(&zt, &self.tra_h, &mut self.nh);
        self.tra_h.copy_from_slice(&self.nh);
        let mut at = [0.0f32; HALF];
        self.tra_fc.apply(&self.tra_h, &mut at);
        for (c, &att) in at.iter().enumerate() {
            let a = sigmoid(att);
            for v in &mut self.h2[c * F2..][..F2] {
                *v *= a;
            }
        }

        // Channel shuffle: h1 and x2 interleave.
        for c in 0..HALF {
            out[2 * c * F2..][..F2].copy_from_slice(&self.h2[c * F2..][..F2]);
            out[(2 * c + 1) * F2..][..F2].copy_from_slice(&x2[c * F2..][..F2]);
        }
    }
}

/// 1x1 convolution: `w` is `[out][in]`, `x` is `[in][freq]`.
fn pointwise(w: &[f32], x: &[f32], n_in: usize, n_out: usize, out: &mut [f32]) {
    let f = x.len() / n_in;
    let out = &mut out[..n_out * f];
    out.fill(0.0);
    for o in 0..n_out {
        for i in 0..n_in {
            let wv = w[o * n_in + i];
            for k in 0..f {
                out[o * f + k] += wv * x[i * f + k];
            }
        }
    }
}

fn layer_norm(x: &mut [f32], w: &[f32], b: &[f32]) {
    let n = x.len() as f32;
    let mean = x.iter().sum::<f32>() / n;
    let var = x.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n;
    let inv = 1.0 / (var + 1e-8).sqrt();
    for (i, v) in x.iter_mut().enumerate() {
        *v = (*v - mean) * inv * w[i] + b[i];
    }
}

/// Grouped dual path RNN over the 33 frequency positions of 16 channels.
struct DpGrnn {
    intra: [Gru; 4], // rnn1 forward, rnn1 backward, rnn2 forward, rnn2 backward
    intra_fc: Linear,
    intra_ln: (Vec<f32>, Vec<f32>),
    inter: [Gru; 2],
    inter_fc: Linear,
    inter_ln: (Vec<f32>, Vec<f32>),
    h: Vec<f32>, // [33][16]
    xt: Vec<f32>,
    y: Vec<f32>,
    fc: Vec<f32>,
    intra_out: Vec<f32>,
}

impl DpGrnn {
    fn load(t: &Tensors, prefix: &str) -> Result<Self, Error> {
        let ln = |name: &str| -> Result<(Vec<f32>, Vec<f32>), Error> {
            Ok((
                t.get(&format!("{prefix}.{name}.weight"), F2 * CH)?,
                t.get(&format!("{prefix}.{name}.bias"), F2 * CH)?,
            ))
        };
        let ig = |r: &str, sfx: &str| t.gru(&format!("{prefix}.intra_rnn.{r}"), sfx, HALF, 4);
        Ok(Self {
            intra: [
                ig("rnn1", "")?,
                ig("rnn1", "_reverse")?,
                ig("rnn2", "")?,
                ig("rnn2", "_reverse")?,
            ],
            intra_fc: t.linear(&format!("{prefix}.intra_fc"), CH, CH)?,
            intra_ln: ln("intra_ln")?,
            inter: [
                t.gru(&format!("{prefix}.inter_rnn.rnn1"), "", HALF, HALF)?,
                t.gru(&format!("{prefix}.inter_rnn.rnn2"), "", HALF, HALF)?,
            ],
            inter_fc: t.linear(&format!("{prefix}.inter_fc"), CH, CH)?,
            inter_ln: ln("inter_ln")?,
            h: vec![0.0; F2 * CH],
            xt: vec![0.0; F2 * CH],
            y: vec![0.0; F2 * CH],
            fc: vec![0.0; F2 * CH],
            intra_out: vec![0.0; F2 * CH],
        })
    }

    fn reset(&mut self) {
        self.h.fill(0.0);
    }

    /// `x` is `[channel][freq]`, the result too.
    fn forward(&mut self, x: &[f32], out: &mut [f32]) {
        // To [freq][channel].
        for c in 0..CH {
            for f in 0..F2 {
                self.xt[f * CH + c] = x[c * F2 + f];
            }
        }
        // Intra: a bidirectional GRU over frequency, one per half of the channels.
        for half in 0..2 {
            let (fw, bw) = (&self.intra[half * 2], &self.intra[half * 2 + 1]);
            let mut h = [0.0f32; 4];
            let mut nh = [0.0f32; 4];
            for f in 0..F2 {
                fw.step(&self.xt[f * CH + half * HALF..][..HALF], &h, &mut nh);
                h = nh;
                self.y[f * CH + half * HALF..][..4].copy_from_slice(&h);
            }
            let mut h = [0.0f32; 4];
            for f in (0..F2).rev() {
                bw.step(&self.xt[f * CH + half * HALF..][..HALF], &h, &mut nh);
                h = nh;
                self.y[f * CH + half * HALF + 4..][..4].copy_from_slice(&h);
            }
        }
        for f in 0..F2 {
            self.intra_fc
                .apply(&self.y[f * CH..][..CH], &mut self.fc[f * CH..][..CH]);
        }
        layer_norm(&mut self.fc, &self.intra_ln.0, &self.intra_ln.1);
        for ((o, a), b) in self.intra_out.iter_mut().zip(&self.xt).zip(&self.fc) {
            *o = a + b;
        }

        // Inter: one GRU per frequency position, stepping in time.
        for f in 0..F2 {
            let hf = &mut self.h[f * CH..][..CH];
            let mut nh = [0.0f32; CH];
            for half in 0..2 {
                let o = half * HALF;
                self.inter[half].step(
                    &self.intra_out[f * CH + o..][..HALF],
                    &hf[o..o + HALF],
                    &mut nh[o..o + HALF],
                );
            }
            hf.copy_from_slice(&nh);
            self.inter_fc.apply(&nh, &mut self.y[f * CH..][..CH]);
        }
        layer_norm(&mut self.y, &self.inter_ln.0, &self.inter_ln.1);
        for f in 0..F2 {
            for c in 0..CH {
                out[c * F2 + f] = self.intra_out[f * CH + c] + self.y[f * CH + c];
            }
        }
    }
}

/// The GTCRN speech enhancement network on the CPU.
pub struct Gtcrn {
    erb_fc: Vec<f32>,  // [64][192]
    ierb_fc: Vec<f32>, // [192][64]
    enc01: [FreqConv; 2],
    enc_gt: [GtBlock; 3],
    dp: [DpGrnn; 2],
    dec_gt: [GtBlock; 3],
    dec34: [FreqConv; 2],
    stft: Stft,
    bypass_mask: bool,
    bufs: Bufs,
}

/// Every intermediate of one frame, made once so a frame allocates nothing.
struct Bufs {
    spec: Vec<f32>,
    enh: Vec<f32>,
    feat: Vec<f32>,
    x: Vec<f32>,
    e0: Vec<f32>,
    e1: Vec<f32>,
    e2: Vec<f32>,
    e3: Vec<f32>,
    e4: Vec<f32>,
    d: Vec<f32>,
    d2: Vec<f32>,
    sum: Vec<f32>,
    m: Vec<f32>,
}

impl Bufs {
    fn new() -> Self {
        let z = |n: usize| vec![0.0; n];
        Self {
            spec: z(BINS * 2),
            enh: z(BINS * 2),
            feat: z(3 * ERB_BINS),
            x: z(9 * ERB_BINS),
            e0: z(CH * F1),
            e1: z(CH * F2),
            e2: z(CH * F2),
            e3: z(CH * F2),
            e4: z(CH * F2),
            d: z(CH * F1),
            d2: z(CH * F1),
            sum: z(CH * F1),
            m: z(2 * ERB_BINS),
        }
    }
}

fn add_into(out: &mut [f32], a: &[f32], b: &[f32]) {
    for ((o, x), y) in out.iter_mut().zip(a).zip(b) {
        *o = x + y;
    }
}

/// The STFT and its overlap-add inverse around the network, on the CPU for every backend.
pub(crate) struct Stft {
    fft: Fft,
    window: Vec<f32>,
    frame_in: Vec<f32>, // last 512 input samples
    acc: Vec<f32>,      // overlap-add buffer
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Stft {
    pub(crate) fn new() -> Self {
        let window = (0..N_FFT)
            .map(|n| (0.5 - 0.5 * (2.0 * PI * n as f64 / N_FFT as f64).cos()).sqrt() as f32)
            .collect();
        Self {
            fft: Fft::new(N_FFT),
            window,
            frame_in: vec![0.0; N_FFT],
            acc: vec![0.0; N_FFT],
            re: vec![0.0; N_FFT],
            im: vec![0.0; N_FFT],
        }
    }

    /// Pushes one hop of input and writes the spectrum of the last 512 samples to `spec`
    /// as 257 interleaved (re, im) pairs.
    pub(crate) fn analyse(&mut self, input: &[f32], spec: &mut [f32]) {
        assert_eq!(input.len(), HOP);
        assert_eq!(spec.len(), BINS * 2);
        self.frame_in.copy_within(HOP.., 0);
        self.frame_in[N_FFT - HOP..].copy_from_slice(input);
        for ((r, a), b) in self.re.iter_mut().zip(&self.frame_in).zip(&self.window) {
            *r = a * b;
        }
        self.im.fill(0.0);
        self.fft.run(&mut self.re, &mut self.im, false);
        for k in 0..BINS {
            spec[2 * k] = self.re[k];
            spec[2 * k + 1] = self.im[k];
        }
    }

    /// Inverse of one enhanced spectrum, overlap-added; writes the finished hop.
    pub(crate) fn synthesize(&mut self, enh: &[f32], output: &mut [f32]) {
        assert_eq!(output.len(), HOP);
        let (re, im) = (&mut self.re, &mut self.im);
        // Inverse real FFT through a Hermitian full spectrum.
        for k in 0..BINS {
            re[k] = enh[2 * k];
            im[k] = enh[2 * k + 1];
        }
        for k in BINS..N_FFT {
            re[k] = enh[2 * (N_FFT - k)];
            im[k] = -enh[2 * (N_FFT - k) + 1];
        }
        self.fft.run(re, im, true);
        let scale = 1.0 / N_FFT as f32;
        for ((a, r), w) in self.acc.iter_mut().zip(re.iter()).zip(&self.window) {
            *a += r * scale * w;
        }
        output.copy_from_slice(&self.acc[..HOP]);
        self.acc.copy_within(HOP.., 0);
        self.acc[N_FFT - HOP..].fill(0.0);
    }

    pub(crate) fn reset(&mut self) {
        self.frame_in.fill(0.0);
        self.acc.fill(0.0);
    }
}

impl Gtcrn {
    /// The model with the weights shipped in this crate (`models/gtcrn`).
    pub fn new() -> Self {
        Self::from_safetensors(WEIGHTS).expect("the embedded GTCRN weights are valid")
    }

    /// Builds the model from a safetensors file written by `tools/gtcrn-convert`.
    pub fn from_safetensors(bytes: &[u8]) -> Result<Self, Error> {
        let t = Tensors::parse(bytes)?;
        let gt = |p: &str, dil, de| GtBlock::load(&t, p, dil, de);
        Ok(Self {
            erb_fc: t.get("erb.erb_fc.weight", ERB_HIGH * ERB_IN)?,
            ierb_fc: t.get("erb.ierb_fc.weight", ERB_IN * ERB_HIGH)?,
            enc01: [
                FreqConv::load(&t, "encoder.en_convs.0", 9, CH, 1, false, Act::Prelu)?,
                FreqConv::load(&t, "encoder.en_convs.1", CH, CH, 2, false, Act::Prelu)?,
            ],
            enc_gt: [
                gt("encoder.en_convs.2", 1, false)?,
                gt("encoder.en_convs.3", 2, false)?,
                gt("encoder.en_convs.4", 5, false)?,
            ],
            dp: [DpGrnn::load(&t, "dpgrnn1")?, DpGrnn::load(&t, "dpgrnn2")?],
            dec_gt: [
                gt("decoder.de_convs.0", 5, true)?,
                gt("decoder.de_convs.1", 2, true)?,
                gt("decoder.de_convs.2", 1, true)?,
            ],
            dec34: [
                FreqConv::load(&t, "decoder.de_convs.3", CH, CH, 2, true, Act::Prelu)?,
                FreqConv::load(&t, "decoder.de_convs.4", CH, 2, 1, true, Act::Tanh)?,
            ],
            stft: Stft::new(),
            bypass_mask: false,
            bufs: Bufs::new(),
        })
    }

    /// Test aid: with `true` the mask is replaced by 1, so the model is only the STFT and
    /// its inverse. The delay of that is the model's latency.
    pub fn set_mask_bypass(&mut self, bypass: bool) {
        self.bypass_mask = bypass;
    }

    /// One spectrum frame through the network. `spec` and `out` hold 257 bins as
    /// interleaved (re, im) pairs. This is the streaming step of upstream `StreamGTCRN`.
    pub fn step_spectrum(&mut self, spec: &[f32], out: &mut [f32]) {
        assert_eq!(spec.len(), BINS * 2);
        assert_eq!(out.len(), BINS * 2);
        // Features: magnitude, real, imaginary; the high bins go through the ERB filter bank.
        let bf = &mut self.bufs;
        let mut chan = [[0.0f32; BINS]; 3];
        for k in 0..BINS {
            let (re, im) = (spec[2 * k], spec[2 * k + 1]);
            chan[0][k] = (re * re + im * im + 1e-12).sqrt();
            chan[1][k] = re;
            chan[2][k] = im;
        }
        for (c, ch) in chan.iter().enumerate() {
            bf.feat[c * ERB_BINS..][..ERB_LOW].copy_from_slice(&ch[..ERB_LOW]);
            for o in 0..ERB_HIGH {
                let w = &self.erb_fc[o * ERB_IN..][..ERB_IN];
                bf.feat[c * ERB_BINS + ERB_LOW + o] =
                    w.iter().zip(&ch[ERB_LOW..]).map(|(a, b)| a * b).sum();
            }
        }
        // Subband feature extraction over 129 bins.
        bf.x.fill(0.0);
        for c in 0..3 {
            for k in 0..3 {
                for f in 0..ERB_BINS {
                    let fi = (f + k) as isize - 1;
                    if (0..ERB_BINS as isize).contains(&fi) {
                        bf.x[(c * 3 + k) * ERB_BINS + f] = bf.feat[c * ERB_BINS + fi as usize];
                    }
                }
            }
        }

        self.enc01[0].forward(&bf.x, ERB_BINS, &mut bf.e0);
        self.enc01[1].forward(&bf.e0, F1, &mut bf.e1);
        self.enc_gt[0].forward(&bf.e1, &mut bf.e2);
        self.enc_gt[1].forward(&bf.e2, &mut bf.e3);
        self.enc_gt[2].forward(&bf.e3, &mut bf.e4);
        self.dp[0].forward(&bf.e4, &mut bf.d);
        self.dp[1].forward(&bf.d, &mut bf.d2);
        add_into(&mut bf.sum[..CH * F2], &bf.d2, &bf.e4);
        self.dec_gt[0].forward(&bf.sum[..CH * F2], &mut bf.d);
        add_into(&mut bf.sum[..CH * F2], &bf.d[..CH * F2], &bf.e3);
        self.dec_gt[1].forward(&bf.sum[..CH * F2], &mut bf.d2);
        add_into(&mut bf.sum[..CH * F2], &bf.d2, &bf.e2);
        self.dec_gt[2].forward(&bf.sum[..CH * F2], &mut bf.d);
        add_into(&mut bf.sum[..CH * F2], &bf.d[..CH * F2], &bf.e1);
        self.dec34[0].forward(&bf.sum[..CH * F2], F2, &mut bf.d2);
        add_into(&mut bf.sum[..CH * F1], &bf.d2[..CH * F1], &bf.e0);
        self.dec34[1].forward(&bf.sum[..CH * F1], F1, &mut bf.m);
        let m = &bf.m;

        // Back from the ERB bands to 257 bins, then the complex ratio mask.
        for k in 0..BINS {
            let (re, im) = (spec[2 * k], spec[2 * k + 1]);
            let (m0, m1) = if self.bypass_mask {
                (1.0, 0.0)
            } else if k < ERB_LOW {
                (m[k], m[ERB_BINS + k])
            } else {
                let w = &self.ierb_fc[(k - ERB_LOW) * ERB_HIGH..][..ERB_HIGH];
                let a: f32 = w
                    .iter()
                    .zip(&m[ERB_LOW..ERB_BINS])
                    .map(|(a, b)| a * b)
                    .sum();
                let b: f32 = w
                    .iter()
                    .zip(&m[ERB_BINS + ERB_LOW..2 * ERB_BINS])
                    .map(|(a, b)| a * b)
                    .sum();
                (a, b)
            };
            out[2 * k] = re * m0 - im * m1;
            out[2 * k + 1] = im * m0 + re * m1;
        }
    }
}

impl Default for Gtcrn {
    fn default() -> Self {
        Self::new()
    }
}

impl Denoiser for Gtcrn {
    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn frame_len(&self) -> usize {
        HOP
    }

    fn latency(&self) -> Duration {
        Duration::from_nanos(HOP as u64 * 1_000_000_000 / RATE as u64)
    }

    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        assert_eq!(output.len(), HOP);
        let mut spec = std::mem::take(&mut self.bufs.spec);
        let mut enh = std::mem::take(&mut self.bufs.enh);
        self.stft.analyse(input, &mut spec);
        self.step_spectrum(&spec, &mut enh);
        self.stft.synthesize(&enh, output);
        self.bufs.spec = spec;
        self.bufs.enh = enh;
    }

    fn reset(&mut self) {
        for b in &mut self.enc_gt {
            b.reset();
        }
        for b in &mut self.dec_gt {
            b.reset();
        }
        for d in &mut self.dp {
            d.reset();
        }
        self.stft.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tensors(name: &str, n: usize) -> Tensors {
        Tensors(HashMap::from([(name.to_string(), vec![0.25; n])]))
    }

    #[test]
    fn prelu_takes_one_slope_or_one_per_channel() {
        assert!(tensors("a", 1).prelu("a", 16).is_ok());
        assert!(tensors("a", 16).prelu("a", 16).is_ok());
    }

    #[test]
    fn prelu_with_any_other_slope_count_is_refused() {
        for n in [0, 2, 15, 17] {
            match tensors("a", n).prelu("a", 16) {
                Err(Error::BadTensor {
                    found, expected, ..
                }) => assert_eq!((found, expected), (n, 16)),
                other => panic!("{n} slopes gave {other:?}"),
            }
        }
        assert!(matches!(
            tensors("a", 1).prelu("b", 16),
            Err(Error::MissingTensor(_))
        ));
    }

    #[test]
    fn the_embedded_weights_pass_the_slope_check() {
        assert!(Gtcrn::from_safetensors(WEIGHTS).is_ok());
    }
}
