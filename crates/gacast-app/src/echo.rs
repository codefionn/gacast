//! The echo setup on the app side: what the setup in gacast-media found turned into core's
//! [`EchoProfile`], the profile as text for the account database and back, and the tuning a
//! profile gives the microphone chain.
//!
//! The text is one line per fact, `name=value`, and starts with a version line:
//!
//! ```text
//! v1
//! noise=-62
//! tuning=40,64,100,0          delay ms or -, length ms, echo gain %, suppression -1 to 2
//! speaker=left,1,40,-12,30,-38   speaker, heard, delay ms, level dB, tail ms, distortion dB
//! round=31,1,-,-,0            removed dB, good, change or -, expected dB or -, below noise
//! ```

use gacast_core::{
    EchoChange, EchoProfile, EchoRound, EchoSetupStep, EchoTuning, Speaker, SpeakerEcho,
};
use gacast_media::Side;
use gacast_media::calibrate::{Change, Outcome, Step};

const VERSION: &str = "v1";

fn speaker(side: Side) -> Speaker {
    match side {
        Side::Left => Speaker::Left,
        Side::Right => Speaker::Right,
        Side::Both => Speaker::Both,
    }
}

fn change(c: Change) -> EchoChange {
    match c {
        Change::Longer => EchoChange::Longer,
        Change::Stronger => EchoChange::Stronger,
    }
}

/// A step of the setup, for core.
pub(crate) fn step(s: Step) -> EchoSetupStep {
    match s {
        Step::Quiet => EchoSetupStep::Quiet,
        Step::Speaker(side) => EchoSetupStep::Speaker(speaker(side)),
        Step::Check(n) => EchoSetupStep::Check(n),
    }
}

fn whole(x: f32) -> i16 {
    x.round().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16
}

fn ms(x: f32) -> u16 {
    x.round().clamp(0.0, f32::from(u16::MAX)) as u16
}

/// The tuning of a profile for the microphone chain.
pub(crate) fn tuning(t: &EchoTuning) -> gacast_media::EchoTuning {
    gacast_media::EchoTuning {
        delay_ms: t.delay_ms,
        length_ms: t.length_ms,
        echo_gain: f32::from(t.echo_gain_percent) / 100.0,
        suppression: t.suppression,
    }
    .clamped()
}

/// What the setup found for `input` and `output`, as core's profile.
pub(crate) fn profile(input: String, output: String, o: &Outcome) -> EchoProfile {
    let t = o.tuning.clamped();
    EchoProfile {
        input,
        output,
        noise_dbfs: whole(o.noise_dbfs),
        speakers: o
            .paths
            .iter()
            .map(|(side, p)| SpeakerEcho {
                speaker: speaker(*side),
                heard: p.heard,
                delay_ms: ms(p.delay_ms),
                level_db: whole(p.level_db),
                tail_ms: ms(p.tail_ms),
                distortion_db: whole(p.distortion_db),
            })
            .collect(),
        tuning: EchoTuning {
            delay_ms: t.delay_ms,
            length_ms: t.length_ms,
            echo_gain_percent: ms(t.echo_gain * 100.0),
            suppression: t.suppression,
        },
        rounds: o
            .rounds
            .iter()
            .map(|r| EchoRound {
                removed_db: whole(r.check.removed_db),
                good: r.check.good(),
                change: r.change.map(change),
                expected_db: r.expected_db.map(whole),
                below_noise: !r.check.measurable(),
            })
            .collect(),
    }
}

fn opt<T: ToString>(v: Option<T>) -> String {
    v.map_or_else(|| "-".to_owned(), |v| v.to_string())
}

/// The profile as text, without its device names: the database keeps those in columns.
pub(crate) fn encode(p: &EchoProfile) -> String {
    let t = &p.tuning;
    let mut out = vec![
        VERSION.to_owned(),
        format!("noise={}", p.noise_dbfs),
        format!(
            "tuning={},{},{},{}",
            opt(t.delay_ms),
            t.length_ms,
            t.echo_gain_percent,
            t.suppression
        ),
    ];
    for s in &p.speakers {
        out.push(format!(
            "speaker={},{},{},{},{},{}",
            s.speaker.as_str(),
            u8::from(s.heard),
            s.delay_ms,
            s.level_db,
            s.tail_ms,
            s.distortion_db
        ));
    }
    for r in &p.rounds {
        out.push(format!(
            "round={},{},{},{},{}",
            r.removed_db,
            u8::from(r.good),
            r.change.map_or("-", EchoChange::as_str),
            opt(r.expected_db),
            u8::from(r.below_noise)
        ));
    }
    out.join("\n")
}

fn parse_opt<T: std::str::FromStr>(s: &str) -> Option<Option<T>> {
    if s == "-" {
        Some(None)
    } else {
        s.parse().ok().map(Some)
    }
}

/// The profile of `input` and `output` from its text. `None` when the text is not one this
/// version wrote.
pub(crate) fn decode(input: String, output: String, text: &str) -> Option<EchoProfile> {
    let mut lines = text.lines();
    if lines.next()? != VERSION {
        return None;
    }
    let mut noise = None;
    let mut tuning = None;
    let mut speakers = Vec::new();
    let mut rounds = Vec::new();
    for line in lines {
        let (name, value) = line.split_once('=')?;
        let v: Vec<&str> = value.split(',').collect();
        match (name, v.as_slice()) {
            ("noise", [n]) => noise = Some(n.parse().ok()?),
            ("tuning", [delay, length, gain, suppression]) => {
                tuning = Some(EchoTuning {
                    delay_ms: parse_opt(delay)?,
                    length_ms: length.parse().ok()?,
                    echo_gain_percent: gain.parse().ok()?,
                    suppression: suppression.parse().ok()?,
                });
            }
            ("speaker", [side, heard, delay, level, tail, distortion]) => {
                speakers.push(SpeakerEcho {
                    speaker: Speaker::parse(side)?,
                    heard: *heard == "1",
                    delay_ms: delay.parse().ok()?,
                    level_db: level.parse().ok()?,
                    tail_ms: tail.parse().ok()?,
                    distortion_db: distortion.parse().ok()?,
                });
            }
            // Profiles from before the room's noise was told apart have no last value.
            ("round", [removed, good, change, expected, rest @ ..]) if rest.len() <= 1 => {
                rounds.push(EchoRound {
                    removed_db: removed.parse().ok()?,
                    good: *good == "1",
                    change: match *change {
                        "-" => None,
                        c => Some(EchoChange::parse(c)?),
                    },
                    expected_db: parse_opt(expected)?,
                    below_noise: rest.first() == Some(&"1"),
                });
            }
            _ => return None,
        }
    }
    Some(EchoProfile {
        input,
        output,
        noise_dbfs: noise?,
        speakers,
        tuning: tuning?,
        rounds,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> EchoProfile {
        EchoProfile {
            input: "Mic".into(),
            output: "Speakers".into(),
            noise_dbfs: -62,
            speakers: vec![
                SpeakerEcho {
                    speaker: Speaker::Left,
                    heard: true,
                    delay_ms: 40,
                    level_db: -12,
                    tail_ms: 30,
                    distortion_db: -38,
                },
                SpeakerEcho {
                    speaker: Speaker::Right,
                    heard: false,
                    delay_ms: 0,
                    level_db: -100,
                    tail_ms: 0,
                    distortion_db: -100,
                },
            ],
            tuning: EchoTuning {
                delay_ms: Some(40),
                length_ms: 64,
                echo_gain_percent: 150,
                suppression: 1,
            },
            rounds: vec![
                EchoRound {
                    removed_db: 18,
                    good: false,
                    change: Some(EchoChange::Stronger),
                    expected_db: Some(27),
                    below_noise: false,
                },
                EchoRound {
                    removed_db: 28,
                    good: true,
                    change: None,
                    expected_db: None,
                    below_noise: true,
                },
            ],
        }
    }

    #[test]
    fn a_profile_survives_its_text() {
        let p = sample();
        let text = encode(&p);
        assert_eq!(decode("Mic".into(), "Speakers".into(), &text), Some(p));
    }

    #[test]
    fn a_profile_without_a_delay_or_rounds_survives_too() {
        let mut p = sample();
        p.tuning.delay_ms = None;
        p.rounds.clear();
        let text = encode(&p);
        assert_eq!(decode("Mic".into(), "Speakers".into(), &text), Some(p));
    }

    #[test]
    fn a_round_written_before_the_noise_flag_reads_as_heard() {
        let text = "v1\nnoise=-60\ntuning=-,52,100,0\nround=28,1,-,-";
        let p = decode("Mic".into(), "S".into(), text).unwrap();
        assert!(!p.rounds[0].below_noise);
        assert_eq!(p.rounds[0].removed_db, 28);
    }

    #[test]
    fn text_of_another_version_or_broken_text_is_no_profile() {
        let text = encode(&sample());
        assert_eq!(
            decode("Mic".into(), "S".into(), &text.replace("v1", "v2")),
            None
        );
        assert_eq!(
            decode(
                "Mic".into(),
                "S".into(),
                &text.replace("tuning=", "tuning=x")
            ),
            None
        );
        assert_eq!(decode("Mic".into(), "S".into(), "v1\nnoise=-60"), None);
    }

    #[test]
    fn the_tuning_reaches_the_chain_in_its_range() {
        let t = tuning(&EchoTuning {
            delay_ms: Some(40),
            length_ms: 1000,
            echo_gain_percent: 150,
            suppression: 9,
        });
        assert_eq!(t.delay_ms, Some(40));
        assert_eq!(t.length_ms, gacast_media::EchoTuning::MAX_LENGTH_MS);
        assert!((t.echo_gain - 1.5).abs() < 1e-6);
        assert_eq!(t.suppression, gacast_media::EchoTuning::MAX_SUPPRESSION);
    }
}
