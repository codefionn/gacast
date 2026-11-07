//! Converts the upstream GTCRN checkpoint to safetensors and writes reference vectors.
//!
//! Nothing from upstream is executed. The checkpoint is a zip with a pickle in it, read by
//! the restricted parser in `pickle.rs`. The reference vectors come from upstream's streaming
//! ONNX export, run with tract (pure Rust, the graph is data) one frame at a time.
//!
//!     gtcrn-convert --upstream <gtcrn checkout> \
//!         --weights crates/gacast-denoise/models/gtcrn/gtcrn.safetensors \
//!         --vectors crates/gacast-denoise/testdata/gtcrn_reference.safetensors
//!
//! `--start` (sample) and `--hops` pick the part of the upstream test mix the vectors cover.

mod pickle;

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use pickle::{Dtype, Value};
use safetensors::tensor::{Dtype as StDtype, TensorView};
use sha2::{Digest, Sha256};
use tract_onnx::prelude::*;

const CHECKPOINT: &str = "stream/onnx_models/model_trained_on_dns3.tar";
const ONNX: &str = "stream/onnx_models/gtcrn.onnx";
const MIX: &str = "stream/test_wavs/mix.wav";
const N_FFT: usize = 512;
const HOP: usize = 256;
const BINS: usize = N_FFT / 2 + 1;
/// The reference covers this many hops of the upstream test mix, from `START`.
const FRAMES: usize = 64;
const START: usize = 16_000;

type Res<T> = Result<T, Box<dyn std::error::Error>>;
/// A float tensor: its shape and its values, row-major.
type Floats = (Vec<usize>, Vec<f32>);
type NamedFloats = (String, Vec<usize>, Vec<f32>);

fn sha256(path: &Path) -> Res<String> {
    let mut h = Sha256::new();
    h.update(fs::read(path)?);
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The state dict of the offline model, as float tensors with their shapes.
fn read_checkpoint(path: &Path) -> Res<BTreeMap<String, Floats>> {
    let mut zip = zip::ZipArchive::new(fs::File::open(path)?)?;
    let mut read = |name: &str| -> Res<Vec<u8>> {
        let mut buf = Vec::new();
        zip.by_name(name)?.read_to_end(&mut buf)?;
        Ok(buf)
    };
    let root = parse_root(&read("archive/data.pkl")?)?;
    let mut out = BTreeMap::new();
    for (k, v) in root {
        let (Value::Str(name), Value::Tensor(t)) = (k, v) else {
            continue;
        };
        if t.dtype != Dtype::F32 {
            continue; // num_batches_tracked, not used for inference
        }
        let n: usize = t.shape.iter().product();
        let raw = read(&format!("archive/data/{}", t.key))?;
        // Gather by strides: some tensors (the ERB filter bank) are views into a bigger storage.
        let at = |i: usize| -> Res<f32> {
            let b = raw
                .get(i * 4..i * 4 + 4)
                .ok_or("tensor outside its storage")?;
            Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        let mut vals = Vec::with_capacity(n);
        for flat in 0..n {
            let (mut rest, mut idx) = (flat, t.offset);
            for (d, s) in t.shape.iter().zip(&t.stride).rev() {
                idx += rest % d * s;
                rest /= d;
            }
            vals.push(at(idx)?);
        }
        out.insert(name, (t.shape, vals));
    }
    Ok(out)
}

/// The `model` entry of the checkpoint dict.
fn parse_root(pkl: &[u8]) -> Res<Vec<(Value, Value)>> {
    let Value::Dict(top) = pickle::parse(pkl)? else {
        return Err("checkpoint is not a dict".into());
    };
    for (k, v) in top {
        if let (Value::Str(k), Value::Dict(m)) = (&k, v)
            && k == "model"
        {
            return Ok(m);
        }
    }
    Err("checkpoint has no model entry".into())
}

/// The layout of upstream `convert_to_stream` (StreamConvTranspose2d version 2): the stream
/// model wraps the depth-wise convolutions of the GT blocks, and the decoder ones are
/// transposed convolutions run as plain convolutions with flipped kernels.
fn to_stream(state: BTreeMap<String, Floats>) -> BTreeMap<String, Floats> {
    let mut out = BTreeMap::new();
    for (name, (shape, mut vals)) in state {
        let new = if let Some((prefix, rest)) = name.split_once(".depth_conv.") {
            let decoder = prefix.starts_with("decoder.");
            if decoder && rest == "weight" {
                // [C, 1, 3, 3] depth-wise: flip both kernel axes, i.e. reverse each 3x3.
                for k in vals.chunks_exact_mut(9) {
                    k.reverse();
                }
            }
            let wrap = if decoder { "ConvTranspose2d" } else { "Conv2d" };
            format!("{prefix}.depth_conv.{wrap}.{rest}")
        } else {
            name
        };
        out.insert(new, (shape, vals));
    }
    out
}

fn write_safetensors(
    path: &Path,
    tensors: &[NamedFloats],
    meta: BTreeMap<String, String>,
) -> Res<()> {
    let bytes: Vec<Vec<u8>> = tensors
        .iter()
        .map(|(_, _, v)| v.iter().flat_map(|x| x.to_le_bytes()).collect())
        .collect();
    let views = tensors
        .iter()
        .zip(&bytes)
        .map(|((n, s, _), b)| Ok((n.clone(), TensorView::new(StDtype::F32, s.clone(), b)?)))
        .collect::<Result<Vec<_>, safetensors::SafeTensorError>>()?;
    let data = safetensors::serialize(views, Some(meta.into_iter().collect()))?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, data)?;
    Ok(())
}

fn read_wav(path: &Path) -> Res<Vec<f32>> {
    let d = fs::read(path)?;
    let mut p = 12;
    while p + 8 <= d.len() {
        let size = u32::from_le_bytes([d[p + 4], d[p + 5], d[p + 6], d[p + 7]]) as usize;
        if &d[p..p + 4] == b"data" {
            let body = &d[p + 8..(p + 8 + size).min(d.len())];
            return Ok(body
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
                .collect());
        }
        p += 8 + size + (size & 1);
    }
    Err("no data chunk in wav".into())
}

/// Plain f64 DFT of one windowed frame. The reference does not share code with the crate.
fn rfft(frame: &[f64]) -> Vec<f32> {
    let mut out = Vec::with_capacity(BINS * 2);
    for k in 0..BINS {
        let (mut re, mut im) = (0.0, 0.0);
        for (n, x) in frame.iter().enumerate() {
            let a = -2.0 * PI * ((k * n) % N_FFT) as f64 / N_FFT as f64;
            re += x * a.cos();
            im += x * a.sin();
        }
        out.push(re as f32);
        out.push(im as f32);
    }
    out
}

fn irfft(spec: &[f32]) -> Vec<f64> {
    (0..N_FFT)
        .map(|n| {
            let mut s = 0.0;
            for k in 0..BINS {
                let a = 2.0 * PI * ((k * n) % N_FFT) as f64 / N_FFT as f64;
                let (re, im) = (spec[2 * k] as f64, spec[2 * k + 1] as f64);
                let w = if k == 0 || k == N_FFT / 2 { 1.0 } else { 2.0 };
                s += w * (re * a.cos() - im * a.sin());
            }
            s / N_FFT as f64
        })
        .collect()
}

fn reference(upstream: &Path, start: usize, frames: usize) -> Res<Vec<NamedFloats>> {
    let mix = read_wav(&upstream.join(MIX))?;
    let x = &mix[start..start + frames * HOP];
    let model = tract_onnx::onnx()
        .model_for_path(upstream.join(ONNX))?
        .into_optimized()?
        .into_runnable()?;
    let win: Vec<f64> = (0..N_FFT)
        .map(|n| (0.5 - 0.5 * (2.0 * PI * n as f64 / N_FFT as f64).cos()).sqrt())
        .collect();
    let mut conv = Tensor::zero::<f32>(&[2, 1, 16, 16, 33])?;
    let mut tra = Tensor::zero::<f32>(&[2, 3, 1, 1, 16])?;
    let mut inter = Tensor::zero::<f32>(&[2, 1, 33, 16])?;
    let mut buf = vec![0.0f64; N_FFT];
    let mut acc = vec![0.0f64; N_FFT];
    let (mut spec_in, mut spec_out, mut y) = (Vec::new(), Vec::new(), Vec::new());
    for hop in x.chunks_exact(HOP) {
        buf.drain(..HOP);
        buf.extend(hop.iter().map(|v| *v as f64));
        let windowed: Vec<f64> = buf.iter().zip(&win).map(|(a, b)| a * b).collect();
        let s = rfft(&windowed);
        let input = Tensor::from_shape(&[1, BINS, 1, 2], &s)?;
        let mut o = model.run(tvec!(
            input.into(),
            conv.clone().into(),
            tra.clone().into(),
            inter.clone().into()
        ))?;
        inter = o.remove(3).into_tensor();
        tra = o.remove(2).into_tensor();
        conv = o.remove(1).into_tensor();
        let enh: Vec<f32> = o[0].to_plain_array_view::<f32>()?.iter().copied().collect();
        assert_eq!(enh.len(), BINS * 2);
        for ((a, f), w) in acc.iter_mut().zip(irfft(&enh)).zip(&win) {
            *a += f * w;
        }
        y.extend(acc[..HOP].iter().map(|v| *v as f32));
        acc.drain(..HOP);
        acc.extend([0.0; HOP]);
        spec_in.extend(s);
        spec_out.extend(enh);
    }
    Ok(vec![
        ("input".into(), vec![x.len()], x.to_vec()),
        ("spec_in".into(), vec![frames, BINS, 2], spec_in),
        ("spec_out".into(), vec![frames, BINS, 2], spec_out),
        ("output".into(), vec![x.len()], y),
    ])
}

fn arg(args: &[String], name: &str) -> Res<PathBuf> {
    let i = args
        .iter()
        .position(|a| a == name)
        .ok_or(format!("missing {name}"))?;
    Ok(PathBuf::from(
        args.get(i + 1).ok_or(format!("{name} needs a value"))?,
    ))
}

/// An optional number argument, `default` when absent.
fn opt(args: &[String], name: &str, default: usize) -> Res<usize> {
    match args.iter().position(|a| a == name) {
        Some(i) => Ok(args
            .get(i + 1)
            .ok_or(format!("{name} needs a value"))?
            .parse()?),
        None => Ok(default),
    }
}

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().collect();
    let upstream = arg(&args, "--upstream")?;
    let weights = arg(&args, "--weights")?;
    let vectors = arg(&args, "--vectors")?;

    let ckpt = upstream.join(CHECKPOINT);
    let stream = to_stream(read_checkpoint(&ckpt)?);
    let tensors: Vec<_> = stream.into_iter().map(|(n, (s, v))| (n, s, v)).collect();
    let n_params: usize = tensors
        .iter()
        .filter(|(n, _, _)| !n.contains("running_"))
        .map(|(_, _, v)| v.len())
        .sum();
    let meta = BTreeMap::from([("checkpoint".to_string(), CHECKPOINT.to_string())]);
    write_safetensors(&weights, &tensors, meta)?;
    println!(
        "weights: {} tensors, {n_params} values -> {}",
        tensors.len(),
        weights.display()
    );

    let start = opt(&args, "--start", START)?;
    let frames = opt(&args, "--hops", FRAMES)?;
    let vecs = reference(&upstream, start, frames)?;
    // One metadata key: safetensors keeps metadata in a hash map, so several would make the
    // file bytes differ between runs.
    let meta = BTreeMap::from([(
        "source".to_string(),
        format!("{ONNX} over {MIX} from sample {start}, {frames} hops"),
    )]);
    write_safetensors(&vectors, &vecs, meta)?;
    println!("vectors: {frames} hops -> {}", vectors.display());
    for f in [CHECKPOINT, ONNX, MIX] {
        println!("sha256 {} {f}", sha256(&upstream.join(f))?);
    }
    println!("sha256 {} {}", sha256(&weights)?, weights.display());
    println!("sha256 {} {}", sha256(&vectors)?, vectors.display());
    Ok(())
}
