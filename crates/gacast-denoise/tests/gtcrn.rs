//! The CPU GTCRN against the upstream streaming ONNX reference, and the whole suppressor on speech and noise.

use std::time::{Duration, Instant};

use gacast_denoise::signal::{
    best_lag, mix_at_snr, pink_noise, ratio_db, read_wav, rms, si_sdr, upsample_16k_to_48k,
};
use gacast_denoise::{Denoiser, Gtcrn, Suppressor};
use gacast_media::FRAME_SAMPLES;
use safetensors::SafeTensors;

const REFERENCE: &[u8] = include_bytes!("../testdata/gtcrn_reference.safetensors");
const SPEECH: &[u8] = include_bytes!("../testdata/speech.wav");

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

/// The speech clip at 48 kHz, trimmed to whole frames.
fn speech48() -> Vec<f32> {
    let (s, rate) = read_wav(SPEECH).unwrap();
    assert_eq!(rate, 16_000);
    let mut x = upsample_16k_to_48k(&s);
    x.truncate(x.len() / FRAME_SAMPLES * FRAME_SAMPLES);
    x
}

fn run(s: &mut Suppressor, x: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0; x.len()];
    s.process(x, &mut out);
    out
}

fn gtcrn_suppressor() -> Suppressor {
    Suppressor::new(Box::new(Gtcrn::new()))
}

#[test]
fn the_network_matches_the_onnx_streaming_model_frame_by_frame() {
    let st = SafeTensors::deserialize(REFERENCE).unwrap();
    let (spec_in, spec_out) = (tensor(&st, "spec_in"), tensor(&st, "spec_out"));
    let mut model = Gtcrn::new();
    let mut got = vec![0.0; spec_out.len()];
    for (i, o) in spec_in.chunks_exact(514).zip(got.chunks_exact_mut(514)) {
        model.step_spectrum(i, o);
    }
    let err = max_err(&got, &spec_out);
    assert!(err <= 1e-4, "max abs error {err}");
}

#[test]
fn the_time_domain_output_matches_the_onnx_reference() {
    let st = SafeTensors::deserialize(REFERENCE).unwrap();
    let (input, want) = (tensor(&st, "input"), tensor(&st, "output"));
    let mut model = Gtcrn::new();
    let mut got = vec![0.0; want.len()];
    for (i, o) in input.chunks_exact(256).zip(got.chunks_exact_mut(256)) {
        model.process(i, o);
    }
    let err = max_err(&got, &want);
    assert!(err <= 1e-4, "max abs error {err}");
}

#[test]
fn streaming_equals_whole_clip_processing() {
    let x = speech48();
    let whole = run(&mut gtcrn_suppressor(), &x);
    let mut s = gtcrn_suppressor();
    let mut piece = Vec::new();
    for f in x.chunks(FRAME_SAMPLES) {
        piece.extend(run(&mut s, f));
    }
    assert!(max_err(&whole, &piece) <= 1e-6);
}

#[test]
fn the_measured_impulse_delay_equals_the_reported_latency() {
    // With the mask off the network is its STFT and inverse STFT, and an impulse survives.
    let mut model = Gtcrn::new();
    model.set_mask_bypass(true);
    let mut s = Suppressor::new(Box::new(model));
    let at = 20 * FRAME_SAMPLES;
    let mut x = vec![0.0; 80 * FRAME_SAMPLES];
    x[at] = 1.0;
    let y = run(&mut s, &x);
    let peak = (0..y.len())
        .max_by(|a, b| y[*a].abs().total_cmp(&y[*b].abs()))
        .unwrap();
    assert_eq!(peak - at, s.latency_samples());
    assert!(
        s.latency() <= Duration::from_millis(40),
        "{:?}",
        s.latency()
    );
    println!(
        "latency {} samples at 48 kHz = {:?} (model {:?}, STFT 512 / hop 256 at 16 kHz)",
        s.latency_samples(),
        s.latency(),
        Gtcrn::new().latency()
    );
}

#[test]
fn the_real_model_delays_speech_by_the_reported_latency() {
    let x = speech48();
    let mut s = gtcrn_suppressor();
    let y = run(&mut s, &x);
    let lag = best_lag(&x, &y, 3 * s.latency_samples());
    assert!(lag.abs_diff(s.latency_samples()) <= 2, "lag {lag}");
}

#[test]
fn speech_in_pink_noise_at_5_db_gains_at_least_5_db_of_si_sdr() {
    // The gain depends on the noise realization, so the criterion is the mean over a fixed
    // set of seeds, not one hand-picked realization. The bar is a 5 dB mean over seeds 1 to
    // 8: the model matches the ONNX reference, and over these seeds the DNS3 checkpoint gives
    // a mean of 5.6 dB (min 4.65) and the VCTK one 5.7 dB (min 4.05).
    let speech = speech48();
    let seeds = 1..=8u64;
    let mut gains = Vec::new();
    for seed in seeds {
        let mix = mix_at_snr(&speech, &pink_noise(speech.len(), seed), 5.0);
        let mut s = gtcrn_suppressor();
        let out = run(&mut s, &mix);
        let max_lag = 2 * s.latency_samples();
        gains.push(si_sdr(&speech, &out, max_lag) - si_sdr(&speech, &mix, 0));
    }
    let mean = gains.iter().sum::<f32>() / gains.len() as f32;
    let min = gains.iter().cloned().fold(f32::MAX, f32::min);
    println!("SI-SDR gain: mean {mean:.2} dB, min {min:.2} dB");
    assert!(mean >= 5.0, "mean gain {mean:.2} dB (min {min:.2})");
}

#[test]
fn clean_speech_loses_at_most_1_db() {
    let speech = speech48();
    let mut s = gtcrn_suppressor();
    let out = run(&mut s, &speech);
    let lat = s.latency_samples();
    let level = ratio_db(rms(&out[lat..]), rms(&speech[..speech.len() - lat]));
    println!(
        "clean speech level change {level:.2} dB, SI-SDR {:.1} dB",
        si_sdr(&speech, &out, 2 * lat)
    );
    assert!(level >= -1.0, "level change {level:.2} dB");
}

#[test]
fn the_cpu_path_runs_at_least_5_times_faster_than_real_time() {
    let x = speech48();
    let mut s = gtcrn_suppressor();
    let start = Instant::now();
    let _ = run(&mut s, &x);
    let took = start.elapsed().as_secs_f64();
    let audio = x.len() as f64 / 48_000.0;
    println!(
        "{audio:.2} s of audio in {took:.3} s: {:.1}x real time",
        audio / took
    );
    assert!(audio / took >= 5.0);
}
