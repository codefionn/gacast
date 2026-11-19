//! Tries the echo setup on real devices from the terminal and collects what a person hears,
//! so the setup can be tuned on real rooms.
//!
//! ```text
//! cargo run --release -p gacast-media --example echo_tune -- [options]
//!
//!   --list                 list the devices and stop
//!   --input NAME           the microphone (default: the system's)
//!   --output NAME          the speakers (default: the system's)
//!   --delays 60,150,300    the delays of the loopback tries, in ms (one try each)
//!   --compare              also try echo cancellation without the profile, blind
//!   --loop-gain 1.0        how loud the loopback plays the microphone back
//!   --no-gain-control      leave gain control off in the loopback
//!   --dir DIR              where the session goes (default ~/.cache/gacast/echo-tune/<time>)
//!   --replay DIR           run the setup again on a saved session's recordings, no devices
//!   --simulate             part 1 on a synthetic room instead of the devices, no part 2
//!   --reprocess DIR        run a session's loopback recordings through other tunings
//! ```
//!
//! A session runs in two parts.
//!
//! 1. The echo setup itself, as Settings runs it: the room, the left and the right speaker,
//!    and the check rounds. The profile is printed.
//! 2. Loopback tries. The microphone goes through the call's microphone chain with the
//!    profile, and what comes out plays on the speakers after a delay, the way the other
//!    side of a call plays your voice back to you in an echo test. You talk, then listen.
//!    When echo cancellation misses, the speakers' sound gets back into the microphone and
//!    goes around again: your voice repeats, rings, or builds up into a howl. One try per
//!    delay, from a nearby server to a call across the world. After each try you say what
//!    you heard.
//!
//! Everything lands in the session directory: each recording as a WAV file (48 kHz mono),
//! `echo-report.txt` for people and `feedback.tsv` for scripts. `--replay` runs the setup's
//! measuring and planning again over the saved recordings, so a change to them can be
//! checked against rooms people already judged.
//!
//! A guard mutes a try when the playback climbs toward a howl. Start with the speakers at
//! the volume you use in calls.

use std::collections::VecDeque;
use std::io::{BufRead as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gacast_media::calibrate::{self, Outcome, Step, Take};
use gacast_media::{
    AudioSink, AudioSource, CpalSink, CpalSource, EchoTuning, FRAME_SAMPLES, FarEnd, FarEndTee,
    MicChain, MicControls, SAMPLE_RATE, Side,
};

const TALK_S: u64 = 6;
const LISTEN_S: u64 = 4;
/// The guard mutes a try once 200 ms of playback averages above this, in dBFS: well over
/// speech in a call (about -20), well under a howl at full scale.
const GUARD_DBFS: f32 = -8.0;

type Error = Box<dyn std::error::Error>;

struct Options {
    list: bool,
    input: Option<String>,
    output: Option<String>,
    delays: Vec<u32>,
    compare: bool,
    loop_gain: f32,
    gain_control: bool,
    dir: Option<PathBuf>,
    replay: Option<PathBuf>,
    simulate: bool,
    reprocess: Option<PathBuf>,
}

fn options() -> Result<Options, Error> {
    let mut o = Options {
        list: false,
        input: None,
        output: None,
        delays: vec![60, 150, 300],
        compare: false,
        loop_gain: 1.0,
        gain_control: true,
        dir: None,
        replay: None,
        simulate: false,
        reprocess: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--list" => o.list = true,
            "--input" => o.input = Some(value()?),
            "--output" => o.output = Some(value()?),
            "--delays" => {
                o.delays = value()?
                    .split(',')
                    .map(|d| d.trim().parse())
                    .collect::<Result<_, _>>()?;
            }
            "--compare" => o.compare = true,
            "--loop-gain" => o.loop_gain = value()?.parse()?,
            "--no-gain-control" => o.gain_control = false,
            "--dir" => o.dir = Some(value()?.into()),
            "--replay" => o.replay = Some(value()?.into()),
            "--simulate" => o.simulate = true,
            "--reprocess" => o.reprocess = Some(value()?.into()),
            "-h" | "--help" => {
                println!("see the top of crates/gacast-media/examples/echo_tune.rs");
                std::process::exit(0);
            }
            _ => return Err(format!("unknown option {arg}").into()),
        }
    }
    Ok(o)
}

fn main() -> Result<(), Error> {
    let o = options()?;
    if o.list {
        return list();
    }
    if let Some(dir) = &o.replay {
        return replay(dir);
    }
    if let Some(dir) = &o.reprocess {
        return reprocess(dir);
    }
    let dir = o.dir.clone().unwrap_or_else(default_dir);
    if o.simulate {
        return simulate(&dir);
    }
    let input = o
        .input
        .clone()
        .or_else(gacast_media::default_input_name)
        .ok_or("no microphone")?;
    let output = o
        .output
        .clone()
        .or_else(gacast_media::default_output_name)
        .ok_or("no speakers")?;
    std::fs::create_dir_all(&dir)?;
    let mut report = Report::new(&dir)?;
    report.line(&format!("microphone: {input}"));
    report.line(&format!("speakers:   {output}"));
    report.line(&format!("session:    {}", dir.display()));
    println!();
    println!("Part 1: the echo setup. Keep the room quiet; it takes about 20 seconds.");
    wait_enter("Press Enter to start.")?;

    let cancel = AtomicBool::new(false);
    let (outcome, takes) = calibrate::run_recorded(
        Box::new(CpalSource::open(Some(&input))?),
        Box::new(CpalSink::open(Some(&output))?),
        true,
        &cancel,
        |step| println!("  {}", step_name(step)),
    )?;
    save_takes(&dir, &takes)?;
    describe(&mut report, &outcome);

    let mut tunings = vec![("profile", outcome.tuning)];
    if o.compare && outcome.tuning != EchoTuning::default() {
        tunings.push(("standard", EchoTuning::default()));
    }
    let mut tries: Vec<(usize, u32)> = (0..tunings.len())
        .flat_map(|t| o.delays.iter().map(move |&d| (t, d)))
        .collect();
    shuffle(&mut tries);
    let blind = tunings.len() > 1;

    println!();
    println!(
        "Part 2: {} loopback tries. Your voice comes back from the speakers after a delay, as \
         in an echo test call.",
        tries.len()
    );
    println!(
        "Talk for {TALK_S} seconds (count, read something), then stop and listen for \
         {LISTEN_S} seconds."
    );
    println!("Listen for your voice coming back more than once, ringing on, or a howl.");
    let mut tsv = std::fs::File::create(dir.join("feedback.tsv"))?;
    writeln!(
        tsv,
        "try\ttuning\tdelay_ms\ttuning_delay_ms\tlength_ms\techo_gain\tsuppression\t\
         removed_listening_db\tguard\trepeats\tchoppy\tnote"
    )?;
    let mut results = Vec::new();
    for (n, &(t, delay)) in tries.iter().enumerate() {
        let (label, tuning) = tunings[t];
        let shown = if blind {
            format!("tuning {}", (b'A' + t as u8) as char)
        } else {
            label.to_owned()
        };
        loop {
            println!();
            println!(
                "Try {} of {}: {delay} ms delay, {shown}.",
                n + 1,
                tries.len()
            );
            wait_enter("Press Enter, then talk.")?;
            let take = loopback(&input, &output, &tuning, delay, o.loop_gain, o.gain_control)?;
            let base = format!("try-{}-{delay}ms", n + 1);
            write_wav(&dir.join(format!("{base}-played.wav")), &take.played)?;
            write_wav(&dir.join(format!("{base}-mic.wav")), &take.mic)?;
            write_wav(&dir.join(format!("{base}-sent.wav")), &take.sent)?;
            if take.guard {
                println!("  The guard muted the speakers: the sound was building up.");
            }
            let Some(repeats) = ask("Did your voice come back more than once, ring on or howl?")?
            else {
                continue;
            };
            let Some(choppy) = ask("Did your voice sound cut up or choppy?")? else {
                continue;
            };
            let note = prompt("Anything else? (Enter to skip) ")?;
            let removed = take.removed_listening_db();
            writeln!(
                tsv,
                "{}\t{label}\t{delay}\t{}\t{}\t{:.2}\t{}\t{}\t{}\t{}\t{}\t{}",
                n + 1,
                tuning
                    .delay_ms
                    .map_or_else(|| "-".to_owned(), |d| d.to_string()),
                tuning.length_ms,
                tuning.echo_gain,
                tuning.suppression,
                removed.map_or_else(|| "-".to_owned(), |r| format!("{r:.1}")),
                u8::from(take.guard),
                yes_no(repeats),
                yes_no(choppy),
                note.replace(['\t', '\n'], " ")
            )?;
            results.push((label, delay, repeats, choppy, removed, take.guard));
            break;
        }
    }

    report.line("");
    report.line("loopback tries:");
    for (label, delay, repeats, choppy, removed, guard) in &results {
        report.line(&format!(
            "  {label:<8} {delay:>4} ms  echo again: {:<3}  choppy: {:<3}  removed while \
             listening: {}{}",
            yes_no(*repeats),
            yes_no(*choppy),
            removed.map_or_else(|| "-".to_owned(), |r| format!("{r:.1} dB")),
            if *guard { "  (guard muted)" } else { "" }
        ));
    }
    for (label, _) in &tunings {
        let mine: Vec<_> = results.iter().filter(|r| r.0 == *label).collect();
        let clean = mine.iter().filter(|r| !r.2 && !r.3).count();
        report.line(&format!(
            "{label}: {clean} of {} tries without echo or chopping",
            mine.len()
        ));
    }
    report.line("");
    report.line(&format!(
        "Saved in {}. Send that directory along with feedback.",
        dir.display()
    ));
    Ok(())
}

fn save_takes(dir: &Path, takes: &[Take]) -> Result<(), Error> {
    for take in takes {
        let name = take_name(take.step);
        write_wav(&dir.join(format!("setup-{name}-far.wav")), &take.far)?;
        write_wav(&dir.join(format!("setup-{name}-mic.wav")), &take.mic)?;
    }
    Ok(())
}

/// Part 1 on a synthetic room: two speakers at 35 and 60 ms, a little noise. For trying
/// the tool and `--replay` without devices.
fn simulate(dir: &Path) -> Result<(), Error> {
    use gacast_media::{EchoRoom, RoomPath};
    std::fs::create_dir_all(dir)?;
    let path = |delay_ms, gain| RoomPath {
        delay_ms,
        gain,
        reflection_ms: 10.0,
    };
    let room = EchoRoom::new(path(35.0, 0.3), path(60.0, 0.15), true).with_noise(2.0);
    let (outcome, takes) = calibrate::run_recorded(
        room.microphone(),
        room.speakers(),
        false,
        &AtomicBool::new(false),
        |step| println!("  {}", step_name(step)),
    )?;
    save_takes(dir, &takes)?;
    let mut report = Report::new(dir)?;
    report.line(&format!("simulated session: {}", dir.display()));
    describe(&mut report, &outcome);
    Ok(())
}

fn list() -> Result<(), Error> {
    let (di, dout) = (
        gacast_media::default_input_name(),
        gacast_media::default_output_name(),
    );
    println!("microphones:");
    for name in gacast_media::input_device_names() {
        let mark = if Some(&name) == di.as_ref() { "*" } else { " " };
        println!(" {mark} {name}");
    }
    println!("speakers:");
    for name in gacast_media::output_device_names() {
        let mark = if Some(&name) == dout.as_ref() {
            "*"
        } else {
            " "
        };
        println!(" {mark} {name}");
    }
    println!("(* the system's default)");
    Ok(())
}

/// The setup again over a session's recordings: what it measures and plans now, beside
/// what people said of the session's tries.
fn replay(dir: &Path) -> Result<(), Error> {
    let mut takes = Vec::new();
    let steps = [
        Step::Quiet,
        Step::Speaker(Side::Left),
        Step::Speaker(Side::Right),
        Step::Speaker(Side::Both),
        Step::Check(1),
        Step::Check(2),
        Step::Check(3),
    ];
    for step in steps {
        let name = take_name(step);
        let (far, mic) = (
            dir.join(format!("setup-{name}-far.wav")),
            dir.join(format!("setup-{name}-mic.wav")),
        );
        if far.exists() && mic.exists() {
            takes.push(Take {
                step,
                far: read_wav(&far)?,
                mic: read_wav(&mic)?,
            });
        }
    }
    let outcome = calibrate::replay(&takes)?;
    let mut report = Report::stdout();
    report.line(&format!("replay of {}", dir.display()));
    describe(&mut report, &outcome);
    if let Ok(tsv) = std::fs::read_to_string(dir.join("feedback.tsv")) {
        println!();
        println!("what people said of the session's tries:");
        for line in tsv.lines() {
            println!("  {line}");
        }
    }
    Ok(())
}

/// Runs each loopback try of a session through echo cancellation alone, with the tunings
/// worth comparing, and says what each does to the person's voice and to the echo. The far
/// end is what the try played; the microphone is what it heard.
fn reprocess(dir: &Path) -> Result<(), Error> {
    let mut takes = Vec::new();
    for step in [
        Step::Quiet,
        Step::Speaker(Side::Left),
        Step::Speaker(Side::Right),
        Step::Speaker(Side::Both),
        Step::Check(1),
        Step::Check(2),
        Step::Check(3),
    ] {
        let name = take_name(step);
        let (far, mic) = (
            dir.join(format!("setup-{name}-far.wav")),
            dir.join(format!("setup-{name}-mic.wav")),
        );
        if far.exists() && mic.exists() {
            takes.push(Take {
                step,
                far: read_wav(&far)?,
                mic: read_wav(&mic)?,
            });
        }
    }
    let now = calibrate::replay(&takes).ok().map(|o| o.tuning);
    let saved = std::fs::read_to_string(dir.join("feedback.tsv")).unwrap_or_default();
    let profile = saved
        .lines()
        .nth(1)
        .and_then(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            Some(EchoTuning {
                delay_ms: f.get(3)?.parse().ok(),
                length_ms: f.get(4)?.parse().ok()?,
                echo_gain: f.get(5)?.parse().ok()?,
                suppression: f.get(6)?.parse().ok()?,
            })
        })
        .unwrap_or_default();
    let mut tunings = vec![
        ("standard", EchoTuning::default()),
        ("saved profile", profile),
        (
            "profile, normal suppression",
            EchoTuning {
                suppression: 0,
                ..profile
            },
        ),
        (
            "profile, no delay",
            EchoTuning {
                delay_ms: None,
                ..profile
            },
        ),
    ];
    for (label, gain) in [
        ("standard, echo gain 0.3", 0.3),
        ("standard, echo gain 0.1", 0.1),
        ("standard, echo gain 0.03", 0.03),
    ] {
        tunings.push((
            label,
            EchoTuning {
                echo_gain: gain,
                ..EchoTuning::default()
            },
        ));
    }
    if let Some(now) = now {
        tunings.push(("setup now", now));
    }
    let mut tries: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("try-") && n.ends_with("-mic.wav"))
        })
        .collect();
    tries.sort();
    println!("voice cut: talk frames the canceller brought down by more than 15 dB");
    println!("echo left: what is left while listening, against the microphone");
    for mic_path in tries {
        let name = mic_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .trim_end_matches("-mic.wav")
            .to_owned();
        let mic = read_wav(&mic_path)?;
        let played = read_wav(&dir.join(format!("{name}-played.wav")))?;
        let said = saved
            .lines()
            .find(|l| {
                let n = name.trim_start_matches("try-");
                l.split('\t').next() == n.split('-').next()
            })
            .map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                format!(
                    "echo again: {}, choppy: {}",
                    f.get(9).unwrap_or(&"?"),
                    f.get(10).unwrap_or(&"?")
                )
            })
            .unwrap_or_default();
        println!();
        println!("{name}  ({said})");
        // What the canceller does to the voice with nothing playing: the floor of the count.
        let silent = vec![0i16; played.len()];
        let (cut, loud, _) = cancel_offline(&EchoTuning::default(), &silent, &mic);
        println!(
            "  {:<28} voice cut {cut:>3} of {loud:>3} frames",
            "nothing played"
        );
        for (label, tuning) in &tunings {
            let (cut, loud, left) = cancel_offline(tuning, &played, &mic);
            println!(
                "  {label:<28} voice cut {cut:>3} of {loud:>3} frames   echo left {left:>6.1} dB   \
                 {tuning:?}"
            );
        }
    }
    Ok(())
}

/// Echo cancellation alone over a recording: how many loud talk frames it cut by more than
/// 15 dB, of how many, and what it left while the person listened, in dB against the
/// microphone.
fn cancel_offline(tuning: &EchoTuning, far: &[i16], mic: &[i16]) -> (usize, usize, f32) {
    let mut aec = gacast_media::EchoCanceller::with_tuning(tuning);
    let frames = far.len().min(mic.len()) / FRAME_SAMPLES;
    let level = |x: &[i16]| {
        let e = x.iter().map(|&s| f64::from(s) * f64::from(s)).sum::<f64>() / x.len() as f64;
        10.0 * (e / (32768.0 * 32768.0) + 1e-12).log10()
    };
    let mut before = Vec::with_capacity(frames);
    let mut after = Vec::with_capacity(frames);
    let mut out = [0i16; FRAME_SAMPLES];
    for f in 0..frames {
        let span = f * FRAME_SAMPLES..(f + 1) * FRAME_SAMPLES;
        aec.push_far(&far[span.clone()]);
        out.copy_from_slice(&mic[span]);
        before.push(level(&out));
        aec.process(&mut out);
        after.push(level(&out));
    }
    let talk = 50..(TALK_S as usize * 100).min(frames);
    let top = talk.clone().map(|f| before[f]).fold(f64::MIN, f64::max);
    let loud: Vec<usize> = talk.filter(|&f| before[f] > top - 25.0).collect();
    let cut = loud
        .iter()
        .filter(|&&f| after[f] < before[f] - 15.0)
        .count();
    let listen = (TALK_S as usize * 100 + 50).min(frames)..frames;
    let power = |v: &[f64]| {
        10.0 * (listen.clone().map(|f| 10f64.powf(v[f] / 10.0)).sum::<f64>() + 1e-20).log10()
    };
    (cut, loud.len(), (power(&after) - power(&before)) as f32)
}

// ---------------------------------------------------------------------------------------
// The loopback
// ---------------------------------------------------------------------------------------

/// A microphone that keeps a copy of everything it delivers.
struct Tapped {
    inner: CpalSource,
    copy: Arc<Mutex<Vec<i16>>>,
}

impl AudioSource for Tapped {
    fn read(&mut self, frame: &mut [i16]) {
        self.inner.read(frame);
        lock(&self.copy).extend_from_slice(frame);
    }

    fn drain(&mut self, out: &mut Vec<i16>) -> bool {
        let start = out.len();
        let drained = self.inner.drain(out);
        lock(&self.copy).extend_from_slice(&out[start..]);
        drained
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Loopback {
    /// What the speakers were given.
    played: Vec<i16>,
    /// The microphone as it arrived.
    mic: Vec<i16>,
    /// What the microphone chain sent on: what the other side would hear.
    sent: Vec<i16>,
    guard: bool,
}

impl Loopback {
    /// How far the chain brought the microphone down while the person listened: then the
    /// microphone hears only the speakers, so this is the echo the chain removed.
    fn removed_listening_db(&self) -> Option<f32> {
        let from = (TALK_S as usize * 1000 + 500) * SAMPLE_RATE as usize / 1000;
        let energy = |x: &[i16]| {
            x.get(from..)
                .unwrap_or_default()
                .iter()
                .map(|&s| f64::from(s) * f64::from(s))
                .sum::<f64>()
        };
        let (mic, sent) = (energy(&self.mic), energy(&self.sent));
        (mic > 0.0).then(|| (10.0 * (mic / sent.max(1.0)).log10()) as f32)
    }
}

/// Talks through the call's microphone chain with `tuning` and plays what it sends on the
/// speakers `delay_ms` later, for [`TALK_S`] and [`LISTEN_S`] seconds.
fn loopback(
    input: &str,
    output: &str,
    tuning: &EchoTuning,
    delay_ms: u32,
    loop_gain: f32,
    gain_control: bool,
) -> Result<Loopback, Error> {
    let copy = Arc::new(Mutex::new(Vec::new()));
    let source = Tapped {
        inner: CpalSource::open(Some(input))?,
        copy: copy.clone(),
    };
    let far = FarEnd::new();
    let mut speakers = FarEndTee::new(Box::new(CpalSink::open(Some(output))?), far.clone());
    // Noise suppression stays off: it needs a denoiser this example does not load, and it
    // would hide what echo cancellation leaves.
    let controls = MicControls::new(false, true, gain_control);
    controls.set_echo_tuning(*tuning);
    let mut chain = MicChain::new(Box::new(source), far, controls);

    let delay = delay_ms as usize * SAMPLE_RATE as usize / 1000;
    let mut line: VecDeque<i16> = std::iter::repeat_n(0, delay).collect();
    let frames = ((TALK_S + LISTEN_S) * 100) as usize;
    let (mut played, mut sent) = (Vec::new(), Vec::new());
    let mut frame = [0i16; FRAME_SAMPLES];
    let mut out = [0i16; FRAME_SAMPLES];
    let mut recent: VecDeque<f64> = VecDeque::new();
    let mut guard = false;
    let start = Instant::now();
    let mut next = start;
    println!("  >>> talk now");
    for f in 0..frames {
        if f == TALK_S as usize * 100 {
            println!("  >>> stop and listen");
        }
        chain.read(&mut frame);
        sent.extend_from_slice(&frame);
        line.extend(
            frame
                .iter()
                .map(|&s| (f32::from(s) * loop_gain).clamp(-32768.0, 32767.0) as i16),
        );
        for o in &mut out {
            *o = line.pop_front().unwrap_or(0);
        }
        recent.push_back(out.iter().map(|&s| f64::from(s) * f64::from(s)).sum());
        if recent.len() > 20 {
            recent.pop_front();
        }
        let power = recent.iter().sum::<f64>() / (recent.len() * FRAME_SAMPLES) as f64;
        if 10.0 * (power / (32768.0 * 32768.0)).log10() > f64::from(GUARD_DBFS) {
            guard = true;
        }
        if guard {
            out.fill(0);
        }
        speakers.write(&out);
        played.extend_from_slice(&out);
        next += Duration::from_millis(10);
        if let Some(wait) = next.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
    }
    drop(chain);
    let mic = std::mem::take(&mut *lock(&copy));
    Ok(Loopback {
        played,
        mic,
        sent,
        guard,
    })
}

// ---------------------------------------------------------------------------------------
// Words, files and questions
// ---------------------------------------------------------------------------------------

fn step_name(step: Step) -> String {
    match step {
        Step::Quiet => "listening to the room".to_owned(),
        Step::Speaker(Side::Left) => "left speaker".to_owned(),
        Step::Speaker(Side::Right) => "right speaker".to_owned(),
        Step::Speaker(Side::Both) => "speakers".to_owned(),
        Step::Check(n) => format!("check {n}"),
    }
}

fn take_name(step: Step) -> String {
    match step {
        Step::Quiet => "quiet".to_owned(),
        Step::Speaker(Side::Left) => "left".to_owned(),
        Step::Speaker(Side::Right) => "right".to_owned(),
        Step::Speaker(Side::Both) => "both".to_owned(),
        Step::Check(n) => format!("check{n}"),
    }
}

fn describe(report: &mut Report, o: &Outcome) {
    report.line("");
    report.line(&format!("room noise: {:.1} dBFS", o.noise_dbfs));
    for (side, p) in &o.paths {
        let side = take_name(Step::Speaker(*side));
        if p.heard {
            report.line(&format!(
                "{side:<6} echo after {:.1} ms at {:.1} dB, rings {:.0} ms, distortion {:.1} dB, \
                 snr {:.1} dB",
                p.delay_ms, p.level_db, p.tail_ms, p.distortion_db, p.snr_db
            ));
        } else {
            report.line(&format!("{side:<6} not heard (snr {:.1} dB)", p.snr_db));
        }
    }
    let t = &o.tuning;
    report.line(&format!(
        "tuning: delay {}, length {} ms, echo gain {:.2}, suppression {}",
        t.delay_ms
            .map_or_else(|| "found by AEC3".to_owned(), |d| format!("{d} ms")),
        t.length_ms,
        t.echo_gain,
        t.suppression
    ));
    for (n, r) in o.rounds.iter().enumerate() {
        report.line(&format!(
            "check {}: removed {:.1} dB (ceiling {:.1}, AEC3 found {} ms){}",
            n + 1,
            r.check.removed_db,
            r.check.ceiling_db,
            r.check.found_delay_ms,
            match (r.check.good(), r.change, r.expected_db) {
                _ if !r.check.measurable() => " echo under the room noise".to_owned(),
                (true, _, _) => " good".to_owned(),
                (false, Some(c), Some(e)) => format!(" missed, {c:?} gives {e:.1} dB"),
                _ => " missed, no change helps".to_owned(),
            }
        ));
    }
}

/// What the session says, on the terminal and in `echo-report.txt`.
struct Report(Option<std::fs::File>);

impl Report {
    fn new(dir: &Path) -> Result<Self, Error> {
        Ok(Self(Some(std::fs::File::create(
            dir.join("echo-report.txt"),
        )?)))
    }

    fn stdout() -> Self {
        Self(None)
    }

    fn line(&mut self, text: &str) {
        println!("{text}");
        if let Some(f) = &mut self.0 {
            let _ = writeln!(f, "{text}");
        }
    }
}

fn default_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    base.join("gacast").join("echo-tune").join(secs.to_string())
}

fn prompt(text: &str) -> Result<String, Error> {
    print!("{text}");
    std::io::stdout().flush()?;
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line)? == 0 {
        return Err("stdin closed".into());
    }
    Ok(line.trim().to_owned())
}

fn wait_enter(text: &str) -> Result<(), Error> {
    prompt(&format!("{text} "))?;
    Ok(())
}

/// Yes or no; `None` asks for the try again.
fn ask(question: &str) -> Result<Option<bool>, Error> {
    loop {
        match prompt(&format!("  {question} [y/n, r to redo the try] "))?
            .to_lowercase()
            .as_str()
        {
            "y" | "yes" | "j" | "ja" => return Ok(Some(true)),
            "n" | "no" | "nein" => return Ok(Some(false)),
            "r" => return Ok(None),
            _ => {}
        }
    }
}

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

/// Shuffles in place, seeded by the clock: enough to keep the tries blind.
fn shuffle<T>(items: &mut [T]) {
    let mut x = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64)
        | 1;
    for i in (1..items.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        items.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

fn write_wav(path: &Path, samples: &[i16]) -> Result<(), Error> {
    let data = u32::try_from(samples.len() * 2)?;
    let mut bytes = Vec::with_capacity(44 + samples.len() * 2);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&1u16.to_le_bytes()); // mono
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

/// Reads a WAV file this tool wrote: 16-bit mono at 48 kHz, sample for sample.
fn read_wav(path: &Path) -> Result<Vec<i16>, Error> {
    let bytes = std::fs::read(path)?;
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len = u32::from_le_bytes(bytes[at + 4..at + 8].try_into()?) as usize;
        let body = bytes
            .get(at + 8..at + 8 + len)
            .ok_or_else(|| format!("{} is cut short", path.display()))?;
        if id == b"fmt " {
            let channels = u16::from_le_bytes(body[2..4].try_into()?);
            let rate = u32::from_le_bytes(body[4..8].try_into()?);
            let bits = u16::from_le_bytes(body[14..16].try_into()?);
            if (channels, rate, bits) != (1, SAMPLE_RATE, 16) {
                return Err(format!("{} is not 16-bit mono at 48 kHz", path.display()).into());
            }
        } else if id == b"data" {
            return Ok(body
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]))
                .collect());
        }
        at += 8 + len + len % 2;
    }
    Err(format!("{} has no audio", path.display()).into())
}
