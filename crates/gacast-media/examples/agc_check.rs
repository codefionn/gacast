//! Checks automatic gain control and noise suppression on a real microphone and a real voice,
//! from the terminal.
//!
//! ```text
//! cargo run --release -p gacast-media --example agc_check -- [options]
//!
//!   --input NAME      the microphone (default: the system's)
//!   --seconds 15      how long it records
//!   --dir DIR         where the recordings go (default ~/.cache/gacast/agc-check/<time>)
//!   --replay DIR      no recording: run DIR/mic.wav from an earlier check through again
//! ```
//!
//! Start talking at your normal call volume when it says GO, stop for about three seconds in
//! the middle, then talk again. The recording then goes through fresh microphone chains, as
//! when you join a call, and each result lands next to it as a WAV file (48 kHz mono):
//!
//! - `mic.wav`: what the microphone heard,
//! - `gain.wav`: gain control alone,
//! - `denoised.wav`: noise suppression alone (GTCRN on the CPU, as gacast falls back to),
//! - `sent.wav`: noise suppression and gain control, what a call sends with both on.
//!
//! It prints the levels every 250 ms while you speak and checks:
//!
//! - how long after your first word the sent level reaches the target (-18 dBFS, within 4 dB),
//! - the sent level 0.5 to 1 s after your first word,
//! - whether the words after the pause start at the gain the words before it ended on,
//! - how loud the noise between your words is in each file,
//! - the loudest sample, which the limiter keeps under 90% of full scale.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gacast_denoise::{Gtcrn, Suppressor};
use gacast_media::{
    AudioSource, CpalSource, Denoise, FRAME_SAMPLES, FarEnd, MicChain, MicControls, SAMPLE_RATE,
};

type Error = Box<dyn std::error::Error>;

/// The level gain control aims for, in dBFS.
const TARGET: f32 = -18.0;
/// A frame whose denoised level is above this counts as speech.
const SPEECH_DBFS: f32 = -50.0;
/// Frames per printed line: 250 ms.
const STEP: usize = 25;

/// A recording played back one frame per read, then silence.
struct Recording {
    samples: Vec<i16>,
    at: usize,
}

impl AudioSource for Recording {
    fn read(&mut self, frame: &mut [i16]) {
        for s in frame.iter_mut() {
            *s = self.samples.get(self.at).copied().unwrap_or(0);
            self.at += 1;
        }
    }
}

/// The GTCRN model adapted to the chain's frames, as gacast-app does it.
struct Stage(Suppressor);

impl Denoise for Stage {
    fn process(&mut self, frame: &mut [i16]) {
        let mut x = [0.0f32; FRAME_SAMPLES];
        let mut y = [0.0f32; FRAME_SAMPLES];
        for (d, s) in x.iter_mut().zip(frame.iter()) {
            *d = f32::from(*s) / 32768.0;
        }
        self.0.process(&x, &mut y);
        for (d, s) in frame.iter_mut().zip(&y) {
            *d = (s * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
        }
    }
}

fn main() -> Result<(), Error> {
    let mut input = None;
    let mut seconds = 15u64;
    let mut dir = None;
    let mut replay = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--input" => input = args.next(),
            "--seconds" => seconds = args.next().ok_or("--seconds needs a number")?.parse()?,
            "--dir" => dir = args.next().map(PathBuf::from),
            "--replay" => replay = args.next().map(PathBuf::from),
            other => return Err(format!("unknown option {other}").into()),
        }
    }
    let (dir, mic) = match replay {
        Some(dir) => {
            let mic = read_wav(&dir.join("mic.wav"))?;
            (dir, mic)
        }
        None => {
            let dir = match dir {
                Some(dir) => dir,
                None => {
                    let home = std::env::var_os("HOME").ok_or("no HOME")?;
                    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
                    PathBuf::from(home).join(format!(".cache/gacast/agc-check/{now}"))
                }
            };
            std::fs::create_dir_all(&dir)?;
            let mic = record(input.as_deref(), seconds)?;
            write_wav(&dir.join("mic.wav"), &mic)?;
            (dir, mic)
        }
    };
    let n = mic.len() / FRAME_SAMPLES * FRAME_SAMPLES;
    let mic = &mic[..n];

    println!("Running the recording through the chains...");
    let gain = through(mic, false, true);
    let denoised = through(mic, true, false);
    let sent = through(mic, true, true);
    write_wav(&dir.join("gain.wav"), &gain)?;
    write_wav(&dir.join("denoised.wav"), &denoised)?;
    write_wav(&dir.join("sent.wav"), &sent)?;

    let speaks: Vec<bool> = denoised
        .chunks_exact(FRAME_SAMPLES)
        .map(|f| dbfs(f) > SPEECH_DBFS)
        .collect();
    let Some(onset) = speaks.iter().position(|&s| s) else {
        println!(
            "No speech above {SPEECH_DBFS} dBFS after noise suppression. Is the microphone muted?"
        );
        return Ok(());
    };
    let at = |x: &[i16], from: usize, to: usize| level(x, &speaks, from, to, true);

    println!();
    println!("  time    mic   gain only   denoised   sent   gain dB");
    for from in (0..speaks.len()).step_by(STEP) {
        let to = from + STEP;
        let (Some(m), Some(g), Some(d), Some(s)) = (
            at(mic, from, to),
            at(&gain, from, to),
            at(&denoised, from, to),
            at(&sent, from, to),
        ) else {
            println!("{:5.2}s  (no speech)", from as f32 / 100.0);
            continue;
        };
        println!(
            "{:5.2}s  {m:5.1}   {g:9.1}   {d:8.1}  {s:5.1}   {:7.1}",
            from as f32 / 100.0,
            s - d
        );
    }

    println!();
    println!("First word at {:.2} s.", onset as f32 / 100.0);
    let reached = (onset..speaks.len())
        .step_by(5)
        .find(|&from| at(&sent, from, from + 10).is_some_and(|s| (s - TARGET).abs() <= 4.0));
    match reached {
        Some(from) => println!(
            "Sent reached {TARGET} dBFS (within 4 dB) {} ms after the first word.",
            (from - onset) * 10
        ),
        None => println!("Sent never reached {TARGET} dBFS (within 4 dB)."),
    }
    if let (Some(d), Some(s)) = (
        at(&denoised, onset + 50, onset + 100),
        at(&sent, onset + 50, onset + 100),
    ) {
        println!("0.5 to 1 s after the first word: denoised {d:.1} dBFS, sent {s:.1} dBFS.");
    }
    match around_pause(&speaks) {
        Some((before, after)) => {
            let gain_over =
                |from: usize, to: usize| Some(at(&sent, from, to)? - at(&denoised, from, to)?);
            if let (Some(b), Some(a)) = (
                gain_over(before.saturating_sub(50), before),
                gain_over(after, after + 50),
            ) {
                println!(
                    "Pause from {:.2} s to {:.2} s. Gain before it {b:.1} dB, after it {a:.1} dB.",
                    before as f32 / 100.0,
                    after as f32 / 100.0
                );
            }
        }
        None => println!("No pause of 1 s or more between words."),
    }
    // The noise between words, after the first one: before it gain control has nothing to go by.
    let noise = |x: &[i16]| level(x, &speaks, onset, speaks.len(), false);
    if let (Some(m), Some(g), Some(d), Some(s)) =
        (noise(mic), noise(&gain), noise(&denoised), noise(&sent))
    {
        println!(
            "Noise between words: mic {m:.1} dBFS, gain only {g:.1}, denoised {d:.1}, sent {s:.1}."
        );
    }
    let peak = sent.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    println!(
        "Loudest sent sample: {:.0}% of full scale.",
        f32::from(peak) / 32768.0 * 100.0
    );
    println!("Recordings: {}", dir.display());
    Ok(())
}

/// Records `seconds` from the microphone after a countdown.
fn record(input: Option<&str>, seconds: u64) -> Result<Vec<i16>, Error> {
    let mut source = CpalSource::open(input)?;
    println!("Talk at your normal call volume when it says GO. Pause for about 3 s in the middle.");
    for n in (1..=3).rev() {
        println!("  {n}");
        std::thread::sleep(Duration::from_secs(1));
    }
    // Drop what the device gave during the countdown.
    let mut old = Vec::new();
    source.drain(&mut old);
    println!("  GO");
    let mut mic = Vec::with_capacity(seconds as usize * SAMPLE_RATE as usize);
    let mut frame = [0i16; FRAME_SAMPLES];
    let start = Instant::now();
    let end = start + Duration::from_secs(seconds);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
        if !source.drain(&mut mic) {
            source.read(&mut frame);
            mic.extend_from_slice(&frame);
        }
    }
    println!("  stop");
    Ok(mic)
}

/// `mic` through a fresh chain with noise suppression and gain control as given.
fn through(mic: &[i16], noise_suppression: bool, gain_control: bool) -> Vec<i16> {
    let controls = MicControls::new(noise_suppression, false, gain_control);
    if noise_suppression {
        controls.install_denoiser(Box::new(Stage(Suppressor::new(Box::new(Gtcrn::new())))));
    }
    let source = Recording {
        samples: mic.to_vec(),
        at: 0,
    };
    let mut chain = MicChain::new(Box::new(source), FarEnd::new(), controls);
    let mut out = Vec::with_capacity(mic.len());
    let mut frame = [0i16; FRAME_SAMPLES];
    for _ in 0..mic.len() / FRAME_SAMPLES {
        chain.read(&mut frame);
        out.extend_from_slice(&frame);
    }
    out
}

/// The RMS of one frame in dBFS.
fn dbfs(frame: &[i16]) -> f32 {
    let power = frame
        .iter()
        .map(|&s| (f64::from(s) / 32768.0).powi(2))
        .sum::<f64>()
        / frame.len() as f64;
    10.0 * (power as f32).max(1e-12).log10()
}

/// The level of `x` in dBFS over the frames of `from..to` that are speech (`speech`) or
/// not, or `None` with none.
fn level(x: &[i16], speaks: &[bool], from: usize, to: usize, speech: bool) -> Option<f32> {
    let to = to.min(speaks.len());
    let (mut sum, mut n) = (0.0f64, 0usize);
    for (f, _) in speaks
        .iter()
        .enumerate()
        .take(to)
        .skip(from)
        .filter(|(_, s)| **s == speech)
    {
        let frame = &x[f * FRAME_SAMPLES..(f + 1) * FRAME_SAMPLES];
        sum += frame
            .iter()
            .map(|&s| (f64::from(s) / 32768.0).powi(2))
            .sum::<f64>();
        n += FRAME_SAMPLES;
    }
    (n > 0).then(|| 10.0 * ((sum / n as f64) as f32).max(1e-12).log10())
}

/// The longest run of at least one second without speech between two words: the first
/// frame of the pause and the first speech frame after it.
fn around_pause(speaks: &[bool]) -> Option<(usize, usize)> {
    let first = speaks.iter().position(|&s| s)?;
    let last = speaks.iter().rposition(|&s| s)?;
    let mut best: Option<(usize, usize)> = None;
    let mut f = first;
    while f < last {
        if speaks[f] {
            f += 1;
            continue;
        }
        let gap = f;
        while f < last && !speaks[f] {
            f += 1;
        }
        if f - gap >= 100 && best.is_none_or(|(b, a)| f - gap > a - b) {
            best = Some((gap, f));
        }
    }
    best
}

fn write_wav(path: &Path, samples: &[i16]) -> Result<(), Error> {
    let data = u32::try_from(samples.len() * 2)?;
    let mut bytes = Vec::with_capacity(44 + samples.len() * 2);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    bytes.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

/// Reads a WAV file this tool wrote: 16-bit mono at 48 kHz.
fn read_wav(path: &Path) -> Result<Vec<i16>, Error> {
    let bytes = std::fs::read(path)?;
    let at = bytes
        .windows(4)
        .position(|w| w == b"data")
        .ok_or("no data chunk")?
        + 8;
    Ok(bytes[at..]
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect())
}
