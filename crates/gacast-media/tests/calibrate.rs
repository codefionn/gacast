//! The echo setup on synthetic rooms: what it measures of each speaker, the tuning it plans,
//! and the check rounds.

use std::sync::atomic::AtomicBool;

use gacast_media::calibrate::{self, Change, Step, TARGET_DB};
use gacast_media::{EchoRoom, EchoTuning, RoomPath, Side};

fn path(delay_ms: f32, gain: f32) -> RoomPath {
    RoomPath {
        delay_ms,
        gain,
        reflection_ms: 12.0,
    }
}

fn run(room: &EchoRoom) -> (calibrate::Outcome, Vec<Step>) {
    let mut steps = Vec::new();
    let outcome = calibrate::run(
        room.microphone(),
        room.speakers(),
        false,
        &AtomicBool::new(false),
        |s| steps.push(s),
    )
    .expect("the setup runs");
    (outcome, steps)
}

#[test]
fn each_speaker_is_measured_on_its_own() {
    // Left close and loud, right further away and quieter.
    let room = EchoRoom::new(path(40.0, 0.3), path(65.0, 0.1), true).with_noise(3.0);
    let (outcome, steps) = run(&room);
    assert_eq!(
        &steps[..3],
        &[
            Step::Quiet,
            Step::Speaker(Side::Left),
            Step::Speaker(Side::Right)
        ]
    );
    let [(Side::Left, left), (Side::Right, right)] = outcome.paths.as_slice() else {
        panic!("left and right: {:?}", outcome.paths);
    };
    println!("left {left:?}\nright {right:?}");
    assert!(left.heard && right.heard);
    assert!(
        (left.delay_ms - 40.0).abs() <= 1.0,
        "left at {} ms",
        left.delay_ms
    );
    assert!(
        (right.delay_ms - 65.0).abs() <= 1.0,
        "right at {} ms",
        right.delay_ms
    );
    // 0.3 with a reflection at a third: 20 log10(0.3) and a bit.
    let expect = |g: f32| 10.0 * (g * g * (1.0 + 1.0 / 9.0)).log10();
    assert!(
        (left.level_db - expect(0.3)).abs() <= 1.5,
        "left {} dB",
        left.level_db
    );
    assert!(
        (right.level_db - expect(0.1)).abs() <= 1.5,
        "right {} dB",
        right.level_db
    );
    assert!(
        left.tail_ms >= 10.0 && left.tail_ms <= 40.0,
        "{} ms",
        left.tail_ms
    );
    assert!(left.distortion_db < -30.0, "{} dB", left.distortion_db);
}

#[test]
fn the_plan_spans_both_speakers() {
    let room = EchoRoom::new(path(40.0, 0.3), path(95.0, 0.2), true);
    let (outcome, _) = run(&room);
    let t = outcome.tuning;
    println!("{t:?}\n{:?}", outcome.paths);
    // The devices' buffering moves the echo between streams: AEC3 finds it in each call.
    assert_eq!(t.delay_ms, None);
    // 95 - 40 ms apart, plus the reflection and the margin.
    assert!(t.length_ms >= 70, "{} ms long", t.length_ms);
    assert_eq!(t.suppression, 0);
}

#[test]
fn a_clean_room_is_good_in_the_first_round() {
    let room = EchoRoom::new(path(50.0, 0.25), path(55.0, 0.25), true).with_noise(2.0);
    let (outcome, steps) = run(&room);
    assert_eq!(steps.last(), Some(&Step::Check(1)));
    let [round] = outcome.rounds.as_slice() else {
        panic!("one round: {:?}", outcome.rounds);
    };
    println!("{round:?}");
    assert!(round.check.good());
    assert!(round.check.removed_db >= TARGET_DB.min(round.check.ceiling_db - 3.0));
    assert_eq!(round.change, None);
}

#[test]
fn a_speaker_with_one_channel_is_measured_once() {
    let room = EchoRoom::new(path(30.0, 0.2), RoomPath::NONE, false);
    let (outcome, steps) = run(&room);
    assert_eq!(&steps[..2], &[Step::Quiet, Step::Speaker(Side::Both)]);
    assert_eq!(outcome.paths.len(), 1);
    assert!(outcome.paths[0].1.heard);
}

#[test]
fn no_echo_means_no_checks_and_the_default_tuning() {
    // Headphones: the microphone hears only the room.
    let room = EchoRoom::new(RoomPath::NONE, RoomPath::NONE, true).with_noise(20.0);
    let (outcome, steps) = run(&room);
    assert!(outcome.paths.iter().all(|(_, p)| !p.heard));
    assert!(outcome.rounds.is_empty());
    assert_eq!(outcome.tuning, EchoTuning::default());
    assert!(!steps.iter().any(|s| matches!(s, Step::Check(_))));
    assert!(outcome.noise_dbfs > -70.0 && outcome.noise_dbfs < -50.0);
}

#[test]
fn a_distorting_speaker_gets_stronger_suppression() {
    let room = EchoRoom::new(path(45.0, 0.5), path(45.0, 0.5), true)
        .with_distortion(0.3)
        .with_noise(1.0);
    let (outcome, _) = run(&room);
    let (_, left) = outcome.paths[0];
    println!("{left:?}\n{:?}\n{:?}", outcome.tuning, outcome.rounds);
    assert!(left.distortion_db > -25.0, "{} dB", left.distortion_db);
    assert!(outcome.tuning.suppression >= 1);
}

/// What the room's microphone hears while it plays a check round.
fn check_recording(room: &EchoRoom) -> (Vec<i16>, Vec<i16>) {
    let mut speakers = room.speakers();
    let mut mic = room.microphone();
    let signal = calibrate::check_signal();
    let mut heard = Vec::new();
    for f in signal.chunks(480) {
        speakers.write(f);
        mic.drain(&mut heard);
    }
    (signal, heard)
}

fn reverberant() -> EchoRoom {
    // An echo at 60 ms and a reflection 80 ms after it, past AEC3's own filter.
    EchoRoom::new(
        RoomPath {
            delay_ms: 60.0,
            gain: 0.4,
            reflection_ms: 80.0,
        },
        RoomPath::NONE,
        false,
    )
    .with_noise(1.0)
}

#[test]
fn a_check_judges_the_canceller_once_it_has_learned() {
    let (far, mic) = check_recording(&reverberant());
    let check = calibrate::evaluate(&EchoTuning::default(), &far, &mic, 1.0).unwrap();
    println!("{check:?}");
    assert!(check.good(), "{check:?}");
    assert!((52..=64).contains(&check.found_delay_ms), "{check:?}");
}

#[test]
fn a_round_that_misses_keeps_the_mildest_change_that_is_good() {
    let (far, mic) = check_recording(&reverberant());
    let start = EchoTuning::default();
    // A check that missed, with the delay AEC3 found.
    let missed = calibrate::Check {
        removed_db: 10.0,
        ceiling_db: 50.0,
        found_delay_ms: 56,
    };
    let (next, round) = calibrate::improve(start, missed, &far, &mic, 1.0);
    println!("{round:?}\n{next:?}");
    // A longer filter catches the late reflection, and it is the mildest change.
    assert_eq!(round.change, Some(Change::Longer));
    assert_eq!(next.length_ms, start.length_ms + 32);
    assert!(round.expected_db.unwrap() >= TARGET_DB);
    assert_eq!(next.suppression, 0);
}

#[test]
fn a_round_without_a_better_change_keeps_the_tuning() {
    let (far, mic) = check_recording(&reverberant());
    // Already at the found delay, the longest filter and the strongest suppression.
    let start = EchoTuning {
        delay_ms: Some(60),
        length_ms: EchoTuning::MAX_LENGTH_MS,
        echo_gain: 1.0,
        suppression: EchoTuning::MAX_SUPPRESSION,
    };
    let missed = calibrate::Check {
        removed_db: 70.0,
        ceiling_db: 200.0,
        found_delay_ms: 56,
    };
    let (next, round) = calibrate::improve(start, missed, &far, &mic, 1.0);
    assert_eq!(round.change, None);
    assert_eq!(next, start);
}

#[test]
fn a_cancelled_setup_stops() {
    let room = EchoRoom::new(path(40.0, 0.3), path(65.0, 0.1), true);
    let r = calibrate::run(
        room.microphone(),
        room.speakers(),
        false,
        &AtomicBool::new(true),
        |_| {},
    );
    assert_eq!(r, Err(calibrate::SetupError::Cancelled));
}

#[test]
fn a_silent_microphone_is_an_error() {
    let room = EchoRoom::new(path(40.0, 0.3), path(65.0, 0.1), true);
    let r = calibrate::run(
        Box::new(gacast_media::SilenceSource),
        room.speakers(),
        false,
        &AtomicBool::new(false),
        |_| {},
    );
    // A source that cannot drain is read frame by frame: silence, but audio.
    assert!(r.is_ok());
    let r = calibrate::run(
        Box::new(Empty),
        room.speakers(),
        false,
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(r, Err(calibrate::SetupError::NoMicrophone));
}

/// A device that delivers nothing at all.
struct Empty;

impl gacast_media::AudioSource for Empty {
    fn read(&mut self, frame: &mut [i16]) {
        frame.fill(0);
    }

    fn drain(&mut self, _out: &mut Vec<i16>) -> bool {
        true
    }
}

#[test]
fn a_replay_of_the_recordings_comes_to_the_same_outcome() {
    let room = EchoRoom::new(path(40.0, 0.3), path(65.0, 0.1), true).with_noise(3.0);
    let (outcome, takes) = calibrate::run_recorded(
        room.microphone(),
        room.speakers(),
        false,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let steps: Vec<_> = takes.iter().map(|t| t.step).collect();
    assert_eq!(
        &steps[..3],
        &[
            Step::Quiet,
            Step::Speaker(Side::Left),
            Step::Speaker(Side::Right)
        ]
    );
    assert_eq!(calibrate::replay(&takes).unwrap(), outcome);
    // Without the check recordings the replay stops before the checks.
    let measured: Vec<_> = takes
        .iter()
        .filter(|t| !matches!(t.step, Step::Check(_)))
        .cloned()
        .collect();
    let replayed = calibrate::replay(&measured).unwrap();
    assert_eq!(
        replayed.tuning,
        calibrate::plan(
            &[outcome.paths[0].1, outcome.paths[1].1],
            outcome.noise_dbfs
        )
    );
    assert!(replayed.rounds.is_empty());
    assert_eq!(
        calibrate::replay(&[]),
        Err(calibrate::SetupError::NoMicrophone)
    );
}

#[test]
fn a_quiet_echo_tells_aec3_to_expect_a_quiet_echo() {
    // Speakers 30 dB down at the microphone.
    let room = EchoRoom::new(path(40.0, 0.03), path(42.0, 0.03), true).with_noise(1.0);
    let (outcome, _) = run(&room);
    let t = outcome.tuning;
    println!("{t:?}\n{:?}", outcome.paths);
    // Two speakers of -30 dB and a bit, 10 dB of margin: about 0.15, far under AEC3's 1.
    assert!(t.echo_gain > 0.08 && t.echo_gain < 0.25, "{}", t.echo_gain);
}

#[test]
fn a_weak_echo_in_a_noisy_room_does_not_ring_into_the_noise() {
    let room = EchoRoom::new(path(40.0, 0.03), path(42.0, 0.03), true).with_noise(60.0);
    let (outcome, _) = run(&room);
    for (side, p) in &outcome.paths {
        println!("{side:?} {p:?}");
        if p.heard {
            assert!(p.tail_ms < 60.0, "{side:?} rings {} ms", p.tail_ms);
            assert!(
                p.distortion_db < -30.0,
                "{side:?} distorts {} dB",
                p.distortion_db
            );
        }
    }
    assert_eq!(outcome.tuning.suppression, 0);
}

#[test]
fn an_echo_under_the_room_noise_ends_the_checks_at_once() {
    // The sweeps still find the echo, but in the chords it hides under the room.
    let room = EchoRoom::new(path(40.0, 0.01), path(42.0, 0.01), true).with_noise(80.0);
    let (outcome, _) = run(&room);
    println!("{:?}\n{:?}", outcome.paths, outcome.rounds);
    assert!(outcome.paths.iter().any(|(_, p)| p.heard));
    let [round] = outcome.rounds.as_slice() else {
        panic!("one round: {:?}", outcome.rounds);
    };
    assert!(!round.check.measurable());
    assert_eq!(round.change, None);
}

#[test]
fn an_echo_close_to_the_room_noise_gets_light_suppression() {
    // One speaker 30 dB down: a far end at -20 dBFS comes back at about -50 dBFS.
    let path = calibrate::EchoPath {
        heard: true,
        delay_ms: 120.0,
        level_db: -30.0,
        tail_ms: 20.0,
        distortion_db: -120.0,
        snr_db: 30.0,
    };
    // A room at -54 dBFS: the echo stays within 10 dB of its noise.
    assert_eq!(
        calibrate::plan(&[path], -54.0).suppression,
        EchoTuning::LIGHT_SUPPRESSION
    );
    // A quiet room at -75 dBFS: the suppressor has echo to remove.
    assert_eq!(calibrate::plan(&[path], -75.0).suppression, 0);
    // A distorting speaker never gets light suppression.
    let distorting = calibrate::EchoPath {
        distortion_db: -20.0,
        ..path
    };
    assert_eq!(calibrate::plan(&[distorting], -54.0).suppression, 1);
    // A failed check makes it stronger from light: back to AEC3's own.
    let light = calibrate::plan(&[path], -54.0);
    let stronger = Change::Stronger.apply(light).unwrap();
    assert_eq!(stronger.suppression, 0);
}
