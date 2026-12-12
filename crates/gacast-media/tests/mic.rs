//! gacast-media microphone chain: echo cancellation, gain control and the chain itself.
//!
//! Speech is the LibriSpeech utterance vendored for gacast-denoise (16 kHz, upsampled here
//! by linear interpolation, which is good enough for a level and echo test).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gacast_media::{
    AudioSink, AudioSource, Denoise, EchoCanceller, FRAME_SAMPLES, FarEnd, FarEndTee, GainControl,
    GateMode, GateSettings, MicChain, MicControls, MicReading, PlayedTap, RecordingSink,
    db_percent, level_percent, rms,
};

const WAV: &[u8] = include_bytes!("../../gacast-denoise/testdata/speech.wav");

/// The utterance at 48 kHz as i16, normalised to a peak of 0.5.
fn speech() -> Vec<i16> {
    let body = &WAV[WAV.windows(4).position(|w| w == b"data").unwrap() + 8..];
    let x: Vec<f32> = body
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32)
        .collect();
    let mut out = Vec::with_capacity(x.len() * 3);
    for i in 0..x.len() {
        let a = x[i];
        let b = *x.get(i + 1).unwrap_or(&a);
        for k in 0..3 {
            out.push(a + (b - a) * k as f32 / 3.0);
        }
    }
    let peak = out.iter().fold(1.0f32, |m, v| m.max(v.abs()));
    out.iter().map(|v| (v / peak * 16384.0) as i16).collect()
}

fn looped(x: &[i16], from: usize, len: usize) -> Vec<i16> {
    (0..len).map(|i| x[(from + i) % x.len()]).collect()
}

fn scale(x: &[i16], g: f32) -> Vec<i16> {
    x.iter()
        .map(|&v| (f32::from(v) * g).round().clamp(-32768.0, 32767.0) as i16)
        .collect()
}

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

struct Script {
    data: Vec<i16>,
    pos: usize,
}

impl AudioSource for Script {
    fn read(&mut self, frame: &mut [i16]) {
        for s in frame.iter_mut() {
            *s = self.data.get(self.pos).copied().unwrap_or(0);
            self.pos += 1;
        }
    }
}

/// Echo path: `main_ms` delay at -6 dB, plus a weak second reflection 30 ms later.
fn echo_with_delay(far: &[i16], main_ms: usize) -> Vec<i16> {
    let (d1, d2) = (main_ms * 48, (main_ms + 30) * 48);
    (0..far.len())
        .map(|i| {
            let a = if i >= d1 {
                f32::from(far[i - d1]) * 0.5
            } else {
                0.0
            };
            let b = if i >= d2 {
                f32::from(far[i - d2]) * 0.15
            } else {
                0.0
            };
            (a + b) as i16
        })
        .collect()
}

/// The 80 ms path, with its weak reflection at 110 ms.
fn echo_of(far: &[i16]) -> Vec<i16> {
    echo_with_delay(far, 80)
}

fn add(a: &[i16], b: &[i16]) -> Vec<i16> {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| x.saturating_add(y))
        .collect()
}

/// ERLE in dB from sample `from` on, over the frames the chain cleaned. A frame that comes out
/// exactly as it went in is one the chain passed through raw because its capture thread fell
/// over 100 ms behind (a loaded macOS runner does, and got 13.9 dB). That is the chain's stall
/// behaviour, which its own tests cover, not the canceller's. More than a quarter of the
/// frames raw still fails, so a chain that never cancels cannot pass.
fn erle_db(mic: &[i16], out: &[i16], from: usize) -> f32 {
    let (mut mic_e, mut out_e, mut cleaned, mut raw) = (0f64, 0f64, 0usize, 0usize);
    for (m, o) in mic[from..]
        .chunks_exact(FRAME_SAMPLES)
        .zip(out[from..].chunks_exact(FRAME_SAMPLES))
    {
        if m == o && m.iter().any(|&v| v != 0) {
            raw += 1;
            continue;
        }
        cleaned += 1;
        mic_e += m.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>();
        out_e += o.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>();
    }
    assert!(
        raw * 4 <= raw + cleaned,
        "{raw} of {} frames went out raw",
        raw + cleaned
    );
    if raw > 0 {
        println!(
            "{raw} of {} frames went out raw and are left out",
            raw + cleaned
        );
    }
    (10.0 * (mic_e.max(1e-9) / out_e.max(1e-9)).log10()) as f32
}

/// Plays `far` into the far end and `mic` into the chain, frame by frame. Returns the output.
fn run_aec(far: &[i16], mic: &[i16]) -> Vec<i16> {
    let far_end = FarEnd::new();
    let controls = MicControls::new(false, true, false);
    let mut chain = MicChain::new(
        Box::new(Script {
            data: mic.to_vec(),
            pos: 0,
        }),
        far_end.clone(),
        controls,
    );
    let mut out = Vec::with_capacity(mic.len());
    let mut frame = [0i16; FRAME_SAMPLES];
    for f in 0..mic.len() / FRAME_SAMPLES {
        far_end.push(&far[f * FRAME_SAMPLES..(f + 1) * FRAME_SAMPLES]);
        chain.read(&mut frame);
        out.extend_from_slice(&frame);
    }
    out
}

#[test]
fn aec_reaches_20_db_erle_after_two_seconds() {
    let sp = speech();
    let secs = 8;
    let far = looped(&sp, 0, 48_000 * secs);
    let mic = echo_of(&far);
    let out = run_aec(&far, &mic);
    let erle = erle_db(&mic, &out, 2 * 48_000);
    println!("ERLE after 2 s: {erle:.1} dB");
    assert!(erle >= 20.0, "ERLE {erle:.1} dB");
}

/// The spec's range of echo paths is 40 to 120 ms.
#[test]
fn aec_reaches_20_db_erle_on_the_40_and_120_ms_paths_too() {
    let sp = speech();
    let far = looped(&sp, 0, 48_000 * 8);
    let from = 2 * 48_000;
    for ms in [40, 120] {
        let mic = echo_with_delay(&far, ms);
        let out = run_aec(&far, &mic);
        let erle = erle_db(&mic, &out, from);
        println!("ERLE after 2 s on a {ms} ms path: {erle:.1} dB");
        assert!(erle >= 20.0, "{ms} ms path: ERLE {erle:.1} dB");
    }
}

#[test]
fn aec_keeps_near_end_speech_in_double_talk() {
    let sp = speech();
    let secs = 10;
    let n = 48_000 * secs;
    let far = looped(&sp, 0, n);
    let echo = echo_of(&far);
    // Near end talks from 5 s on, with other words than the far end.
    let mut near = vec![0i16; n];
    // A different voice: the same recording played 1.3 times faster (higher pitch and formants).
    let fast: Vec<i16> = (0..sp.len() * 10 / 13)
        .map(|i| {
            let t = i as f32 * 1.3;
            let (k, f) = (t as usize, t.fract());
            let (a, b) = (f32::from(sp[k]), f32::from(sp[(k + 1).min(sp.len() - 1)]));
            (a + (b - a) * f) as i16
        })
        .collect();
    let talk = looped(&fast, 3 * 48_000, n - 5 * 48_000);
    near[5 * 48_000..].copy_from_slice(&scale(&talk, 0.7));
    let out = run_aec(&far, &add(&echo, &near));
    // AEC3 delays the capture by about 9 ms (block framing, band splitting) and the delay
    // is not the same at every moment, so near end energy is found per 100 ms window: the
    // output is projected onto the near end signal at the best lag in 0..800 samples.
    let win = 4800;
    let (mut kept, mut total) = (0.0f64, 0.0f64);
    let mut w = 6 * 48_000;
    while w + win + 800 <= n {
        let nn: f64 = (w..w + win).map(|i| f64::from(near[i]).powi(2)).sum();
        let proj = |lag: usize| -> f64 {
            (w..w + win)
                .map(|i| f64::from(out[i + lag]) * f64::from(near[i]))
                .sum::<f64>()
        };
        let best = (0..800).map(proj).fold(0.0f64, f64::max);
        // Energy of the near end part that is left in the output.
        kept += best * best / nn.max(1.0);
        total += nn;
        w += win;
    }
    let loss = -10.0 * ((kept / total) as f32).max(1e-9).log10();
    println!("near end loss in double talk: {loss:.1} dB");
    assert!(loss <= 6.0, "near end lost {loss:.1} dB");
}

#[test]
fn the_canceller_alone_matches_the_chain() {
    // The same far end through EchoCanceller directly gives a quiet output too.
    let sp = speech();
    let far = looped(&sp, 0, 48_000 * 4);
    let mic = echo_of(&far);
    let mut aec = EchoCanceller::new();
    let mut out = mic.clone();
    for (f, chunk) in out.chunks_exact_mut(FRAME_SAMPLES).enumerate() {
        aec.push_far(&far[f * FRAME_SAMPLES..(f + 1) * FRAME_SAMPLES]);
        aec.process(chunk);
    }
    let from = 2 * 48_000;
    assert!(db(rms(&mic[from..])) - db(rms(&out[from..])) >= 20.0);
}

/// A microphone that delivers whatever its device callback recorded, in bursts.
struct Bursty(Arc<Mutex<VecDeque<i16>>>);

impl AudioSource for Bursty {
    fn read(&mut self, frame: &mut [i16]) {
        let mut q = self.0.lock().unwrap();
        for s in frame.iter_mut() {
            *s = q.pop_front().unwrap_or(0);
        }
    }

    fn drain(&mut self, out: &mut Vec<i16>) -> bool {
        out.extend(self.0.lock().unwrap().drain(..));
        true
    }
}

/// A call on simulated devices, with the clocks a real one has. The mixer writes a far end
/// frame every 10 ms but misses one tick in 37, as a busy async runtime does. The speakers
/// and the microphone run callbacks of 1024 samples (21.3 ms), so the speakers run dry
/// after each missed tick and play silence. The room echoes what the speakers play on an
/// 80 ms path. `at_device` records the far end in the speakers' callback, as `CpalSink`
/// does; otherwise the far end is recorded as the mixer writes it.
///
/// Returns the echo and what the chain sent.
fn simulated_call(at_device: bool) -> (Vec<i16>, Vec<i16>) {
    const CALLBACK: usize = 1024;
    const STEP: usize = 32;
    let far_end = FarEnd::new();
    let mic_queue = Arc::new(Mutex::new(VecDeque::new()));
    let mut chain = MicChain::new(
        Box::new(Bursty(mic_queue.clone())),
        far_end.clone(),
        MicControls::new(false, true, false),
    );
    let mut tap = PlayedTap::new(far_end.clone());
    let speech = speech();
    let n = 48_000 * 10;
    let mut speakers: VecDeque<i16> = VecDeque::new();
    let mut played: Vec<i16> = Vec::with_capacity(n + CALLBACK);
    let mut echo: Vec<i16> = Vec::with_capacity(n);
    let mut out = Vec::with_capacity(n);
    let mut frame = [0i16; FRAME_SAMPLES];
    let mut tick = 0usize;
    let mut next = 0usize;
    for t in (0..n).step_by(STEP) {
        if t % CALLBACK == 0 {
            // The microphone hands over what it recorded since its last callback.
            let heard = echo_with_delay(&played, 80);
            let fresh = &heard[echo.len().min(heard.len())..t.min(heard.len())];
            echo.extend_from_slice(fresh);
            mic_queue.lock().unwrap().extend(fresh.iter().copied());
            // The speakers take the next 1024 samples, silence where they ran dry.
            for _ in 0..CALLBACK {
                let s = speakers.pop_front().unwrap_or(0);
                if at_device {
                    tap.record(s);
                }
                played.push(s);
            }
        }
        if t % FRAME_SAMPLES == 0 {
            tick += 1;
            if !tick.is_multiple_of(37) {
                let far = &looped(&speech, next, FRAME_SAMPLES);
                next += FRAME_SAMPLES;
                if !at_device {
                    far_end.push(far);
                }
                speakers.extend(far.iter().copied());
            }
            chain.read(&mut frame);
            out.extend_from_slice(&frame);
        }
    }
    (echo, out)
}

/// ERLE in dB over the last four seconds of a simulated call.
fn simulated_erle(at_device: bool) -> f32 {
    let (echo, out) = simulated_call(at_device);
    let tail = 4 * 48_000;
    db(rms(&echo[echo.len() - tail..])) - db(rms(&out[out.len() - tail..]))
}

#[test]
fn aec_stays_converged_when_the_speakers_run_dry() {
    let at_device = simulated_erle(true);
    let at_mixer = simulated_erle(false);
    println!(
        "ERLE, far end recorded by the speakers: {at_device:.1} dB, by the mixer: {at_mixer:.1} dB"
    );
    assert!(at_device >= 20.0, "ERLE {at_device:.1} dB");
}

#[test]
fn a_bursty_microphone_reaches_the_chain_without_gaps() {
    // A ramp through a microphone that delivers 1024 samples every 21.3 ms, read every
    // 10 ms: every sample comes out, in order.
    let queue = Arc::new(Mutex::new(VecDeque::new()));
    let mut chain = MicChain::new(
        Box::new(Bursty(queue.clone())),
        FarEnd::new(),
        MicControls::new(false, false, false),
    );
    let ramp = |i: usize| (i % 30_000) as i16 + 1;
    let mut produced = 0usize;
    let mut out = Vec::new();
    let mut frame = [0i16; FRAME_SAMPLES];
    for t in (0..48_000 * 3).step_by(32) {
        if t % 1024 == 0 {
            queue
                .lock()
                .unwrap()
                .extend((produced..produced + 1024).map(ramp));
            produced += 1024;
        }
        if t % FRAME_SAMPLES == 0 {
            chain.read(&mut frame);
            if frame[0] != 0 {
                out.extend_from_slice(&frame);
            }
        }
    }
    assert!(
        out.len() > 48_000 * 2,
        "only {} samples came out",
        out.len()
    );
    for (i, w) in out.windows(2).enumerate() {
        let expected = if w[0] == 30_000 { 1 } else { w[0] + 1 };
        assert_eq!(w[1], expected, "a gap at sample {i}");
    }
}

#[test]
fn agc_does_not_raise_its_gain_on_echo() {
    // Quiet speech raises the gain. While the far end plays, the gain stops adapting and
    // comes down to ECHO_MAX_GAIN_DB.
    let sp = rms_dbfs_scale(&looped(&speech(), 0, 48_000 * 6), -45.0);
    let mut gc = GainControl::new();
    let mut buf = sp.clone();
    for c in buf.chunks_exact_mut(FRAME_SAMPLES) {
        gc.process(c);
    }
    assert!(gc.gain_db() > 20.0, "gain {:.1} dB", gc.gain_db());
    let mut buf = sp.clone();
    for c in buf.chunks_exact_mut(FRAME_SAMPLES) {
        gc.process_echo(c);
    }
    assert_eq!(gc.gain_db(), gacast_media::gain::ECHO_MAX_GAIN_DB);
    // Back to near end speech alone, the gain rises again.
    let mut buf = sp.clone();
    for c in buf.chunks_exact_mut(FRAME_SAMPLES) {
        gc.process(c);
    }
    assert!(gc.gain_db() > 20.0, "gain {:.1} dB", gc.gain_db());
}

/// RMS in dBFS over the frames of `x` whose RMS in `gate_of` is above -55 dBFS.
fn speech_level(x: &[i16], gate_of: &[i16]) -> f32 {
    let mut sum = 0.0f64;
    let mut n = 0usize;
    for (a, g) in x
        .chunks_exact(FRAME_SAMPLES)
        .zip(gate_of.chunks_exact(FRAME_SAMPLES))
    {
        if db(rms(g)) > -55.0 {
            sum += a
                .iter()
                .map(|&s| (f64::from(s) / 32768.0).powi(2))
                .sum::<f64>();
            n += a.len();
        }
    }
    10.0 * ((sum / n as f64) as f32).max(1e-12).log10()
}

fn through_agc(input: &[i16]) -> Vec<i16> {
    let mut gc = GainControl::new();
    let mut out = input.to_vec();
    for c in out.chunks_exact_mut(FRAME_SAMPLES) {
        gc.process(c);
    }
    out
}

fn rms_dbfs_scale(x: &[i16], target: f32) -> Vec<i16> {
    let level = speech_level(x, x);
    scale(x, 10f32.powf((target - level) / 20.0))
}

#[test]
fn agc_brings_quiet_and_loud_speech_to_the_target() {
    let sp = looped(&speech(), 0, 48_000 * 12);
    let tail = 6 * 48_000;
    let cases = [
        ("-40 dBFS rms", rms_dbfs_scale(&sp, -40.0)),
        ("-30 dBFS rms", rms_dbfs_scale(&sp, -30.0)),
        ("-12 dBFS rms", rms_dbfs_scale(&sp, -12.0)),
        // Peak at -6 dBFS.
        ("-6 dBFS peak", scale(&sp, 0.5 * 32768.0 / 16384.0 * 0.9999)),
    ];
    for (name, input) in cases {
        let out = through_agc(&input);
        let level = speech_level(&out[tail..], &input[tail..]);
        println!("{name}: {level:.1} dBFS");
        assert!((level + 18.0).abs() <= 3.0, "{name}: {level:.1} dBFS");
        let peak = out.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!(
            f32::from(peak as i16) <= 0.9 * 32768.0 + 2.0,
            "{name}: peak {peak}"
        );
    }
}

/// The output level over the frames `from..to` (samples) where the input speaks.
fn level_between(out: &[i16], input: &[i16], from: usize, to: usize) -> f32 {
    speech_level(&out[from..to], &input[from..to])
}

#[test]
fn agc_reaches_the_target_within_the_first_words() {
    // A quiet microphone used to start near silence and climb for seconds.
    for start in [-45.0, -40.0, -30.0] {
        let input = rms_dbfs_scale(&looped(&speech(), 0, 48_000 * 2), start);
        let out = through_agc(&input);
        let level = level_between(&out, &input, 48_000 / 2, 48_000);
        assert!(
            (level + 18.0).abs() <= 4.0,
            "{start} dBFS speech: {level:.1} dBFS at 0.5 to 1 s"
        );
    }
}

#[test]
fn agc_is_never_quieter_than_the_microphone_while_it_learns() {
    // A click before quiet speech used to pass for a loud voice and cut the gain for seconds.
    let speech = rms_dbfs_scale(&looped(&speech(), 0, 48_000 * 2), -40.0);
    let mut input = vec![0i16; FRAME_SAMPLES];
    for (i, s) in input.iter_mut().enumerate() {
        *s = if i % 2 == 0 { 16_000 } else { -16_000 };
    }
    input.extend_from_slice(&speech);
    let mut gc = GainControl::new();
    let mut out = input.clone();
    for (n, c) in out.chunks_exact_mut(FRAME_SAMPLES).enumerate() {
        gc.process(c);
        if n < 30 {
            assert!(
                gc.gain_db() >= 0.0,
                "frame {n}: gain {:.1} dB",
                gc.gain_db()
            );
        }
    }
    let level = level_between(&out, &input, 48_000 / 2, 48_000);
    assert!(
        (level + 18.0).abs() <= 4.0,
        "{level:.1} dBFS after the click"
    );
}

#[test]
fn agc_keeps_its_gain_through_a_pause_between_turns() {
    // After five seconds of listening the next words start at the gain the last ones had.
    let speech = rms_dbfs_scale(&looped(&speech(), 0, 48_000 * 3), -40.0);
    let mut gc = GainControl::new();
    let mut buf = speech.clone();
    for c in buf.chunks_exact_mut(FRAME_SAMPLES) {
        gc.process(c);
    }
    let before = gc.gain_db();
    assert!(before > 15.0, "gain {before:.1} dB");
    let mut quiet = vec![5i16; FRAME_SAMPLES];
    for _ in 0..500 {
        quiet.fill(5);
        gc.process(&mut quiet);
    }
    assert!(
        (gc.gain_db() - before).abs() <= 1.0,
        "{before:.1} dB before the pause, {:.1} dB after",
        gc.gain_db()
    );
}

#[test]
fn agc_is_back_at_its_gain_soon_after_the_far_end_stops() {
    let speech = rms_dbfs_scale(&looped(&speech(), 0, 48_000 * 3), -45.0);
    let mut gc = GainControl::new();
    let mut buf = speech.clone();
    for c in buf.chunks_exact_mut(FRAME_SAMPLES) {
        gc.process(c);
    }
    let learnt = gc.gain_db();
    let mut buf = speech.clone();
    for c in buf.chunks_exact_mut(FRAME_SAMPLES).take(100) {
        gc.process_echo(c);
    }
    assert_eq!(gc.gain_db(), gacast_media::gain::ECHO_MAX_GAIN_DB);
    // Ten frames, 100 ms, of the user's own voice again.
    let mut buf = speech.clone();
    for c in buf.chunks_exact_mut(FRAME_SAMPLES).take(10) {
        gc.process(c);
    }
    assert!(
        gc.gain_db() >= learnt - 1.0,
        "{:.1} dB of {learnt:.1} dB after 100 ms",
        gc.gain_db()
    );
}

#[test]
fn agc_does_not_amplify_silence() {
    // Digital silence stays silent, and very quiet noise comes out no louder.
    let mut gc = GainControl::new();
    let mut seed = 12345u32;
    let noise: Vec<i16> = (0..48_000 * 5)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((seed >> 16) as i32 % 21 - 10) as i16
        })
        .collect();
    let mut out = noise.clone();
    for c in out.chunks_exact_mut(FRAME_SAMPLES) {
        gc.process(c);
    }
    assert!(db(rms(&noise)) < -60.0);
    assert_eq!(out, noise);
    assert_eq!(gc.gain_db(), 0.0);
    let mut zeros = vec![0i16; FRAME_SAMPLES];
    gc.process(&mut zeros);
    assert!(zeros.iter().all(|&s| s == 0));
}

#[test]
fn agc_does_not_pump_in_pauses() {
    // Speech at -40 dBFS, then a pause with noise below the gate: the gain must not rise.
    let sp = rms_dbfs_scale(&looped(&speech(), 0, 48_000 * 6), -40.0);
    let mut gc = GainControl::new();
    let mut buf = sp.clone();
    for c in buf.chunks_exact_mut(FRAME_SAMPLES) {
        gc.process(c);
    }
    let g = gc.gain_db();
    let mut quiet = vec![5i16; FRAME_SAMPLES];
    for _ in 0..40 {
        quiet.fill(5);
        gc.process(&mut quiet);
        assert!(gc.gain_db() <= g + f32::EPSILON);
    }
}

struct Halve;

impl Denoise for Halve {
    fn process(&mut self, frame: &mut [i16]) {
        for s in frame {
            *s /= 2;
        }
    }
}

/// Quiet speech through the whole chain with automatic gain on, as a call starts: the far end
/// hears it at the target level from the first half second on, with the voice gate open or
/// off.
#[test]
fn the_chain_brings_a_quiet_voice_up_at_the_start_of_a_call() {
    let input = rms_dbfs_scale(&looped(&speech(), 0, 48_000 * 2), -42.0);
    for gate in [
        GateSettings::default(),
        GateSettings {
            mode: GateMode::Manual,
            threshold_db: -60.0,
            release_ms: 200,
        },
    ] {
        let controls = MicControls::new(false, false, true);
        controls.set_voice_gate(gate);
        let src = Script {
            data: input.clone(),
            pos: 0,
        };
        let mut chain = MicChain::new(Box::new(src), FarEnd::new(), controls);
        let mut out = Vec::with_capacity(input.len());
        let mut f = [0i16; FRAME_SAMPLES];
        for _ in 0..input.len() / FRAME_SAMPLES {
            chain.read(&mut f);
            out.extend_from_slice(&f);
        }
        let level = level_between(&out, &input, 48_000 / 2, 48_000);
        assert!(
            (level + 18.0).abs() <= 4.0,
            "{gate:?}: {level:.1} dBFS at 0.5 to 1 s"
        );
    }
}

#[test]
fn the_chain_switches_stages_live_and_installs_a_denoiser() {
    let controls = MicControls::new(false, false, false);
    let src = Script {
        data: vec![1000; FRAME_SAMPLES * 20],
        pos: 0,
    };
    let mut chain = MicChain::new(Box::new(src), FarEnd::new(), controls.clone());
    let mut f = [0i16; FRAME_SAMPLES];
    chain.read(&mut f);
    assert_eq!(f[100], 1000, "everything off passes audio through");
    controls.install_denoiser(Box::new(Halve));
    chain.read(&mut f);
    assert_eq!(f[100], 1000, "installed but switched off");
    controls.set_noise_suppression(true);
    chain.read(&mut f);
    assert_eq!(f[100], 500);
    controls.set_noise_suppression(false);
    chain.read(&mut f);
    assert_eq!(f[100], 1000);
}

#[test]
fn a_replaced_denoiser_is_never_dropped_on_the_capture_thread() {
    /// Records the name of the thread it drops on, and the name of the thread that ran it.
    struct Probe {
        ran_on: Arc<Mutex<Option<String>>>,
        dropped_on: std::sync::mpsc::Sender<Option<String>>,
    }
    impl Denoise for Probe {
        fn process(&mut self, _frame: &mut [i16]) {
            let name = std::thread::current().name().map(str::to_owned);
            *self.ran_on.lock().unwrap() = name;
        }
    }
    impl Drop for Probe {
        fn drop(&mut self) {
            let _ = self
                .dropped_on
                .send(std::thread::current().name().map(str::to_owned));
        }
    }

    let controls = MicControls::new(true, false, false);
    let src = Script {
        data: vec![1000; FRAME_SAMPLES * 20],
        pos: 0,
    };
    let mut chain = MicChain::new(Box::new(src), FarEnd::new(), controls.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    let ran_on = Arc::new(Mutex::new(None));
    controls.install_denoiser(Box::new(Probe {
        ran_on: ran_on.clone(),
        dropped_on: tx.clone(),
    }));
    let mut f = [0i16; FRAME_SAMPLES];
    chain.read(&mut f);
    let capture = ran_on.lock().unwrap().clone();
    assert_eq!(capture.as_deref(), Some("gacast-mic-chain"));
    controls.install_denoiser(Box::new(Halve));
    chain.read(&mut f);
    assert_eq!(f[100], 500, "the new stage is running");
    let dropped = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the old stage is dropped");
    assert_ne!(
        dropped, capture,
        "the old stage dropped on the capture thread"
    );
    assert!(dropped.is_some(), "it dropped on an unnamed thread");

    // The stage still installed when the chain ends goes the same way.
    controls.install_denoiser(Box::new(Probe {
        ran_on: ran_on.clone(),
        dropped_on: tx,
    }));
    chain.read(&mut f);
    drop(chain);
    let last = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the last stage is dropped");
    assert_ne!(last, capture);
}

#[test]
fn a_pending_denoiser_at_chain_end_is_never_dropped_on_the_capture_thread() {
    struct Probe(std::sync::mpsc::Sender<Option<String>>);
    impl Denoise for Probe {
        fn process(&mut self, _frame: &mut [i16]) {}
    }
    impl Drop for Probe {
        fn drop(&mut self) {
            let _ = self
                .0
                .send(std::thread::current().name().map(str::to_owned));
        }
    }

    let controls = MicControls::new(true, false, false);
    let src = Script {
        data: vec![1000; FRAME_SAMPLES * 2],
        pos: 0,
    };
    let chain = MicChain::new(Box::new(src), FarEnd::new(), controls.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    // No frame is read, so the chain never takes the stage.
    controls.install_denoiser(Box::new(Probe(tx)));
    // The chain's own handle is then the last one, so without a retire the
    // stage would drop with it on the capture thread.
    drop(controls);
    drop(chain);
    let dropped = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the pending stage is dropped");
    assert_ne!(dropped.as_deref(), Some("gacast-mic-chain"));
    assert!(dropped.is_some(), "it dropped on an unnamed thread");
}

#[test]
fn the_far_end_tee_plays_and_records() {
    let far = FarEnd::new();
    let mut tee = FarEndTee::new(Box::new(RecordingSink::new()), far.clone());
    tee.write(&[7i16; FRAME_SAMPLES]);
    let mut seen = 0;
    assert!(far.pop_with(|f| seen = f[0]));
    assert_eq!(seen, 7);
    assert!(!far.pop_with(|_| {}));
}

/// A sink that records the far end where it plays, as `CpalSink` does.
struct TappingSink(Option<FarEnd>);

impl AudioSink for TappingSink {
    fn write(&mut self, frame: &[i16]) {
        if let Some(far) = &self.0 {
            far.push(frame);
        }
    }

    fn tap(&mut self, far: &FarEnd) -> bool {
        self.0 = Some(far.clone());
        true
    }
}

#[test]
fn the_far_end_tee_leaves_recording_to_a_sink_that_taps() {
    let far = FarEnd::new();
    let mut tee = FarEndTee::new(Box::new(TappingSink(None)), far.clone());
    tee.write(&[7i16; FRAME_SAMPLES]);
    assert!(far.pop_with(|_| {}));
    assert!(!far.pop_with(|_| {}), "the frame was recorded once");
}

#[test]
fn the_played_tap_hands_over_whole_frames() {
    let far = FarEnd::new();
    let mut tap = PlayedTap::new(far.clone());
    for i in 0..FRAME_SAMPLES * 2 - 1 {
        tap.record(i as i16);
    }
    let mut first = 0;
    assert!(far.pop_with(|f| first = f[FRAME_SAMPLES - 1]));
    assert_eq!(first, FRAME_SAMPLES as i16 - 1);
    assert!(!far.pop_with(|_| {}), "the second frame is not whole yet");
    tap.record(0);
    assert!(far.pop_with(|_| {}));
}

#[test]
fn agc_does_not_raise_a_steady_noise_that_is_louder_than_the_gate() {
    // A noise suppressor can leave a steady residue around -35 dBFS. With no speech it must stay.
    let mut gc = GainControl::new();
    let mut seed = 99u32;
    let mut noise = |n: usize| -> Vec<i16> {
        (0..n)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (((seed >> 16) as i32 - 32768) as f32 * 0.045 * 0.6) as i16
            })
            .collect()
    };
    let x = noise(48_000 * 4);
    let level = db(rms(&x));
    assert!((-40.0..-30.0).contains(&level), "{level}");
    let mut out = x.clone();
    for c in out.chunks_exact_mut(FRAME_SAMPLES) {
        gc.process(c);
    }
    assert!(gc.gain_db().abs() < 1.0, "gain {} dB", gc.gain_db());
    assert!((db(rms(&out[48_000..])) - level).abs() < 1.0);
}

#[test]
fn agc_ignores_frames_the_noise_suppressor_took_most_of() {
    // The same loud-enough frames: speech when the suppressor kept them, noise when it did not.
    let sp = rms_dbfs_scale(&looped(&speech(), 0, 48_000 * 3), -30.0);
    let run = |removed: f32| {
        let mut gc = GainControl::new();
        let mut buf = sp.clone();
        for c in buf.chunks_exact_mut(FRAME_SAMPLES) {
            gc.process_with(c, Some(removed));
        }
        gc.gain_db()
    };
    assert!(
        run(1.0) > 5.0,
        "kept speech should be raised: {} dB",
        run(1.0)
    );
    assert_eq!(run(20.0), 0.0);
}

/// Halves frames, but the first one takes 500 ms: far past the chain's 100 ms wait even when a
/// loaded runner wakes that wait late (the macOS runner overshot a 150 ms stall).
struct SlowOnce {
    slept: bool,
}

impl Denoise for SlowOnce {
    fn process(&mut self, frame: &mut [i16]) {
        if !self.slept {
            self.slept = true;
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        for s in frame {
            *s /= 2;
        }
    }
}

#[test]
fn one_slow_frame_does_not_switch_the_chain_off_for_good() {
    let controls = MicControls::new(true, false, false);
    controls.install_denoiser(Box::new(SlowOnce { slept: false }));
    let src = Script {
        data: vec![1000; FRAME_SAMPLES * 400],
        pos: 0,
    };
    let mut chain = MicChain::new(Box::new(src), FarEnd::new(), controls);
    let mut f = [0i16; FRAME_SAMPLES];
    chain.read(&mut f);
    assert_eq!(f[100], 1000, "the stalled frame goes out raw");
    let mut processed = false;
    for _ in 0..300 {
        chain.read(&mut f);
        if f[100] == 500 {
            processed = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(processed, "frames are processed again after the stall");
    chain.read(&mut f);
    assert_eq!(f[100], 500);
}

fn energy(x: &[i16]) -> f64 {
    x.iter().map(|&s| f64::from(s).powi(2)).sum()
}

/// Runs `input` through a chain with only the voice gate on.
fn through_gate(input: &[i16], gate: GateSettings) -> Vec<i16> {
    let controls = MicControls::new(false, false, false);
    controls.set_voice_gate(gate);
    let mut chain = MicChain::new(
        Box::new(Script {
            data: input.to_vec(),
            pos: 0,
        }),
        FarEnd::new(),
        controls,
    );
    let mut out = Vec::with_capacity(input.len());
    let mut frame = [0i16; FRAME_SAMPLES];
    for _ in 0..input.len() / FRAME_SAMPLES {
        chain.read(&mut frame);
        out.extend_from_slice(&frame);
    }
    out
}

#[test]
fn the_voice_gate_keeps_speech_and_silences_the_pause_after_it() {
    // Four seconds of speech at -30 dBFS, then two of a far voice the gate should keep out.
    let near = rms_dbfs_scale(&looped(&speech(), 0, 48_000 * 4), -30.0);
    let far = rms_dbfs_scale(&looped(&speech(), 48_000, 48_000 * 2), -70.0);
    let input: Vec<i16> = near.iter().chain(far.iter()).copied().collect();
    let cases = [
        (
            "manual",
            GateSettings {
                mode: GateMode::Manual,
                threshold_db: -50.0,
                release_ms: 250,
            },
        ),
        (
            "automatic",
            GateSettings {
                mode: GateMode::Automatic,
                ..GateSettings::default()
            },
        ),
    ];
    for (name, gate) in cases {
        let out = through_gate(&input, gate);
        let n = near.len();
        let kept = energy(&out[..n]) / energy(&input[..n]);
        println!("{name}: kept {:.4} of the speech energy", kept);
        assert!(kept > 0.97, "{name}: kept only {kept:.4} of the speech");
        // Release and fade are over after 300 ms: the rest of the far voice is silence.
        let tail = &out[n + 48_000 * 3 / 10..];
        if name == "manual" {
            assert!(tail.iter().all(|&s| s == 0), "{name}: the far voice leaks");
        } else {
            let leak = energy(tail) / energy(&input[n + 48_000 * 3 / 10..]);
            assert!(leak < 0.2, "{name}: {leak:.3} of the far voice leaks");
        }
    }
}

#[test]
fn the_voice_gate_switches_live() {
    let controls = MicControls::new(false, false, false);
    let src = Script {
        data: vec![100; FRAME_SAMPLES * 20],
        pos: 0,
    };
    let mut chain = MicChain::new(Box::new(src), FarEnd::new(), controls.clone());
    let mut f = [0i16; FRAME_SAMPLES];
    chain.read(&mut f);
    assert_eq!(f[400], 100, "the gate is off by default");
    let gate = GateSettings {
        mode: GateMode::Manual,
        threshold_db: -30.0,
        release_ms: 100,
    };
    controls.set_voice_gate(gate);
    assert_eq!(controls.voice_gate(), gate);
    // 100 is about -50 dBFS: below the threshold, so the gate closes and fades out.
    for _ in 0..3 {
        chain.read(&mut f);
    }
    assert!(f.iter().all(|&s| s == 0));
    controls.set_voice_gate(GateSettings::default());
    chain.read(&mut f);
    assert_eq!(f[400], 100, "switched off again");
}

#[test]
fn agc_holds_its_gain_while_the_gate_is_closed() {
    // A voice the gate shuts out must not pull the gain towards itself.
    let voice = rms_dbfs_scale(&looped(&speech(), 0, 48_000 * 5), -45.0);
    let mut gc = GainControl::new();
    let mut buf = voice.clone();
    for c in buf.chunks_exact_mut(FRAME_SAMPLES) {
        gc.process_held(c);
    }
    assert_eq!(gc.gain_db(), 0.0);
    // The same voice, let through, is raised.
    let mut buf = voice.clone();
    for c in buf.chunks_exact_mut(FRAME_SAMPLES) {
        gc.process(c);
    }
    assert!(gc.gain_db() > 10.0, "gain {}", gc.gain_db());
}

#[test]
fn the_reading_shows_what_each_stage_did() {
    let controls = MicControls::new(true, false, false);
    assert_eq!(
        controls.reading(),
        MicReading::default(),
        "silent before a frame"
    );
    // 100 is about -50 dBFS, 1000 about -30.
    let src = Script {
        data: [
            vec![100; FRAME_SAMPLES * 10],
            vec![1000; FRAME_SAMPLES * 10],
        ]
        .concat(),
        pos: 0,
    };
    let mut chain = MicChain::new(Box::new(src), FarEnd::new(), controls.clone());
    controls.install_denoiser(Box::new(Halve));
    controls.set_voice_gate(GateSettings {
        mode: GateMode::Manual,
        threshold_db: -40.0,
        release_ms: 100,
    });
    let mut f = [0i16; FRAME_SAMPLES];
    for _ in 0..10 {
        chain.read(&mut f);
    }
    // The quiet part: the microphone hears it, the gate keeps it out.
    let quiet = controls.reading();
    assert_eq!(quiet.input, level_percent(rms(&[100; 4])).round() as u8);
    assert!(
        quiet.voice < quiet.input,
        "the denoiser halves it: {quiet:?}"
    );
    assert_eq!(quiet.output, 0, "{quiet:?}");
    assert!(!quiet.open);
    assert_eq!(quiet.opens_at, Some(db_percent(-40.0).round() as u8));
    assert!(quiet.voice < quiet.opens_at.unwrap());
    // The loud part goes through.
    for _ in 0..3 {
        chain.read(&mut f);
    }
    let loud = controls.reading();
    assert!(loud.open, "{loud:?}");
    assert!(loud.voice > loud.opens_at.unwrap(), "{loud:?}");
    assert_eq!(loud.output, loud.voice, "nothing after the gate changes it");
    // Off, the gate has no threshold to show and lets everything through.
    controls.set_voice_gate(GateSettings::default());
    chain.read(&mut f);
    let off = controls.reading();
    assert!(off.open);
    assert_eq!(off.opens_at, None);
}

#[test]
fn the_automatic_gate_shows_where_it_opens_above_the_floor() {
    let controls = MicControls::new(false, false, false);
    controls.set_voice_gate(GateSettings {
        mode: GateMode::Automatic,
        ..GateSettings::default()
    });
    let src = Script {
        data: vec![100; FRAME_SAMPLES * 10],
        pos: 0,
    };
    let mut chain = MicChain::new(Box::new(src), FarEnd::new(), controls.clone());
    let mut f = [0i16; FRAME_SAMPLES];
    for _ in 0..10 {
        chain.read(&mut f);
    }
    let reading = controls.reading();
    let floor = 20.0 * rms(&[100; 4]).log10();
    assert_eq!(
        reading.opens_at,
        Some(db_percent(floor + gacast_media::gate::AUTO_MARGIN_DB).round() as u8)
    );
    assert!(!reading.open, "a steady floor keeps it shut: {reading:?}");
}

#[test]
fn a_new_echo_tuning_rebuilds_the_canceller_and_it_still_cancels() {
    let sp = speech();
    let far = looped(&sp, 0, 48_000 * 8);
    let mic = echo_of(&far);
    let far_end = FarEnd::new();
    let controls = MicControls::new(false, true, false);
    let mut chain = MicChain::new(
        Box::new(Script {
            data: mic.clone(),
            pos: 0,
        }),
        far_end.clone(),
        controls.clone(),
    );
    let tuning = gacast_media::EchoTuning {
        delay_ms: Some(80),
        length_ms: 96,
        echo_gain: 1.0,
        suppression: 1,
    };
    let mut out = Vec::with_capacity(mic.len());
    let mut frame = [0i16; FRAME_SAMPLES];
    for f in 0..mic.len() / FRAME_SAMPLES {
        if f == 100 {
            controls.set_echo_tuning(tuning);
        }
        far_end.push(&far[f * FRAME_SAMPLES..(f + 1) * FRAME_SAMPLES]);
        chain.read(&mut frame);
        out.extend_from_slice(&frame);
    }
    assert_eq!(controls.echo_tuning(), tuning);
    let from = 4 * 48_000;
    let erle = db(rms(&mic[from..])) - db(rms(&out[from..]));
    assert!(erle >= 20.0, "ERLE {erle:.1} dB");
}

#[test]
fn gated_far_end_handles_take_turns_on_one_far_end() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use gacast_media::{FRAME_SAMPLES, FarEnd};

    let far = FarEnd::new();
    let system = Arc::new(AtomicBool::new(false));
    let tap = far.gated(system.clone(), false);
    let monitor = far.gated(system.clone(), true);
    let pop = || {
        let mut got = None;
        far.pop_with(|f| got = Some(f[0]));
        got
    };

    tap.push(&[1; FRAME_SAMPLES]);
    monitor.push(&[2; FRAME_SAMPLES]);
    assert_eq!(pop(), Some(1));
    assert_eq!(pop(), None);

    system.store(true, Ordering::Relaxed);
    tap.push(&[1; FRAME_SAMPLES]);
    monitor.push(&[2; FRAME_SAMPLES]);
    assert_eq!(pop(), Some(2));
    assert_eq!(pop(), None);
}
