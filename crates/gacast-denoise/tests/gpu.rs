//! The GPU path against the CPU path, on every adapter this machine has. CI has Mesa's
//! lavapipe, so the same tests run there. A machine with no adapter at all fails the first
//! test on purpose: the claim "the GPU path works" needs one.

use gacast_denoise::signal::{mix_at_snr, pink_noise, read_wav};
use gacast_denoise::{Denoiser, GpuLookup, Gtcrn, WgpuLookup, measure_hop};
use safetensors::SafeTensors;

const REFERENCE: &[u8] = include_bytes!("../testdata/gtcrn_reference.safetensors");
const SPEECH: &[u8] = include_bytes!("../testdata/speech.wav");
const HOPS_10S: usize = 625; // 10 s at 16 kHz in hops of 256

fn tensor(st: &SafeTensors, name: &str) -> Vec<f32> {
    st.tensor(name)
        .unwrap()
        .data()
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect()
}

fn max_err(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max)
}

fn run(m: &mut dyn Denoiser, x: &[f32]) -> Vec<f32> {
    let n = m.frame_len();
    let mut out = vec![0.0; x.len()];
    for (i, o) in x.chunks_exact(n).zip(out.chunks_exact_mut(n)) {
        m.process(i, o);
    }
    out
}

/// Ten seconds at 16 kHz: the speech clip repeated, in pink noise at 5 dB SNR.
fn clip_10s() -> Vec<f32> {
    let (speech, rate) = read_wav(SPEECH).unwrap();
    assert_eq!(rate, 16_000);
    let n = HOPS_10S * 256;
    let speech: Vec<f32> = speech.iter().cycle().take(n).copied().collect();
    mix_at_snr(&speech, &pink_noise(n, 3), 5.0)
}

/// Every adapter, with a freshly built model each time `build` is called.
fn gpus() -> Vec<(String, Box<dyn Denoiser>)> {
    let found: Vec<_> = WgpuLookup
        .candidates()
        .into_iter()
        .map(|c| (c.name, (c.build)().expect("the GPU model builds")))
        .collect();
    assert!(!found.is_empty(), "wgpu sees no adapter on this machine");
    found
}

#[test]
fn the_gpu_matches_the_cpu_on_the_reference_input() {
    let st = SafeTensors::deserialize(REFERENCE).unwrap();
    let (input, want) = (tensor(&st, "input"), tensor(&st, "output"));
    let cpu = run(&mut Gtcrn::new(), &input);
    for (name, mut gpu) in gpus() {
        let got = run(gpu.as_mut(), &input);
        let vs_cpu = max_err(&got, &cpu);
        let vs_onnx = max_err(&got, &want);
        println!(
            "{name}: reference input, max error {vs_cpu:.2e} to the CPU, {vs_onnx:.2e} to ONNX"
        );
        assert!(vs_cpu <= 1e-3, "{name}: {vs_cpu} to the CPU");
        assert!(vs_onnx <= 1e-3, "{name}: {vs_onnx} to the ONNX reference");
    }
}

#[test]
fn the_gpu_matches_the_cpu_on_ten_seconds_of_speech_and_noise() {
    let x = clip_10s();
    let cpu = run(&mut Gtcrn::new(), &x);
    for (name, mut gpu) in gpus() {
        let got = run(gpu.as_mut(), &x);
        let err = max_err(&got, &cpu);
        println!("{name}: 10 s speech and noise, max error {err:.2e} to the CPU");
        assert!(err <= 1e-3, "{name}: {err}");
    }
}

#[test]
fn a_reset_gpu_model_repeats_its_first_run() {
    let x = &clip_10s()[..100 * 256];
    for (name, mut gpu) in gpus() {
        let first = run(gpu.as_mut(), x);
        let _ = run(gpu.as_mut(), &x[..20 * 256]);
        gpu.reset();
        let again = run(gpu.as_mut(), x);
        let err = max_err(&first, &again);
        assert!(err <= 1e-6, "{name}: {err} after a reset");
    }
}

#[test]
fn the_per_hop_time_on_each_adapter() {
    for (name, mut gpu) in gpus() {
        let took = measure_hop(gpu.as_mut());
        let hop = gpu.latency();
        println!(
            "{name}: {:.2} ms per hop of {:.0} ms ({:.1}% of a hop)",
            took.as_secs_f64() * 1e3,
            hop.as_secs_f64() * 1e3,
            100.0 * took.as_secs_f64() / hop.as_secs_f64()
        );
        assert!(took.as_secs_f64() > 0.0);
    }
}

#[test]
fn a_lost_device_mid_stream_is_an_error_report_not_a_panic() {
    let mut gpu = gacast_denoise::GtcrnGpu::on_first_adapter().expect("the GPU model builds");
    let x = vec![0.01f32; 256];
    let mut y = vec![0.0f32; 256];
    for _ in 0..5 {
        gpu.process(&x, &mut y);
    }
    assert_eq!(gpu.failure(), None);
    gpu.lose_device();
    for _ in 0..3 {
        gpu.process(&x, &mut y);
    }
    let why = gpu.failure().expect("the loss is reported");
    println!("device lost: {why}");
    assert!(!why.is_empty());
    // A stopped model passes its input through and reports once.
    assert_eq!(y, x);
    assert_eq!(gpu.failure(), None);
}
