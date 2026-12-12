//! The short sounds of calls: the ring of a call someone else started, and the two notes when
//! someone joins or leaves the call the user is in. Core decides when one is due
//! ([`gacast_core::call_alert_for`], [`gacast_core::call_sound`]); this module makes the sound
//! and plays it once through the chosen speakers, at the output level.
//!
//! The sounds are made here, not read from files: soft sine notes with a short attack and a
//! long fade, like a small bell. The ring rises over three notes, a join rises over two, a leave
//! falls over two. Each is well under a second.

use std::sync::Arc;
use std::time::Duration;

use gacast_core::CallSound;
use gacast_media::{AudioSink, Level, LeveledSink, Playback, PlayerEvent, SAMPLE_RATE};

use crate::calls::AudioBackend;

/// The peak of one note, as a share of full scale. Gentle: a quarter of what a clip may reach.
const NOTE_PEAK: f32 = 0.2;
/// The rise of a note, in seconds: short enough to sound struck, long enough not to click.
const ATTACK_S: f32 = 0.008;
/// How fast a note fades: its level falls to about a third in this many seconds.
const DECAY_S: f32 = 0.12;
/// The last stretch of the sound, in seconds, fades to silence, so it ends without a click.
const TAIL_S: f32 = 0.03;

/// The notes of `sound` (frequency in Hz, start in seconds) and its length in seconds.
fn score(sound: CallSound) -> (&'static [(f32, f32)], f32) {
    match sound {
        // C5, E5, G5: a rising major chord, the "someone is calling" of many phones.
        CallSound::Ring => (&[(523.25, 0.0), (659.25, 0.14), (783.99, 0.28)], 0.8),
        // E5 then A5: up, someone came.
        CallSound::Join => (&[(659.25, 0.0), (880.0, 0.11)], 0.45),
        // A5 then E5: down, someone went.
        CallSound::Leave => (&[(880.0, 0.0), (659.25, 0.13)], 0.5),
    }
}

/// The sound as 48 kHz mono samples.
pub(crate) fn samples(sound: CallSound) -> Arc<[i16]> {
    let (notes, length) = score(sound);
    let rate = SAMPLE_RATE as f32;
    let n = (length * rate) as usize;
    let tail = (TAIL_S * rate) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / rate;
            let mut v = 0.0f32;
            for &(hz, start) in notes {
                let local = t - start;
                if local < 0.0 {
                    continue;
                }
                let envelope = (local / ATTACK_S).min(1.0) * (-local / DECAY_S).exp();
                let phase = std::f32::consts::TAU * hz * local;
                // A quiet octave above gives the sine a little of a bell.
                v += envelope * (phase.sin() + 0.15 * (2.0 * phase).sin());
            }
            let fade = if i + tail >= n {
                (n - i) as f32 / tail as f32
            } else {
                1.0
            };
            (v * fade * NOTE_PEAK * f32::from(i16::MAX)) as i16
        })
        .collect()
}

/// Plays `sound` once through the speakers `output` (the default ones for `None`) at
/// `level`. Returns at once: the speakers open on a thread of their own, which ends with the
/// sound. Speakers that will not open leave it unheard.
pub(crate) fn play(
    backend: Arc<dyn AudioBackend>,
    level: Level,
    sound: CallSound,
    output: Option<String>,
) {
    let spawned = std::thread::Builder::new()
        .name("gacast-chime".into())
        .spawn(move || {
            let sink = match backend.sink(output.as_deref()) {
                Ok(sink) => sink,
                Err(e) => return tracing::debug!("no speakers for the {sound:?} sound: {e}"),
            };
            let sink: Box<dyn AudioSink> = Box::new(LeveledSink::new(sink, level));
            let (done, ended) = std::sync::mpsc::channel();
            let playback = Playback::start(samples(sound), 0, sink, move |e| {
                if e == PlayerEvent::Ended {
                    let _ = done.send(());
                }
            });
            let _ = ended.recv_timeout(Duration::from_secs(3));
            // The last frames are still in the device's buffer when the clip ends.
            std::thread::sleep(Duration::from_millis(150));
            drop(playback);
        });
    if let Err(e) = spawned {
        tracing::warn!("no thread for the {sound:?} sound: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gacast_media::analysis::goertzel_ratio;
    use gacast_media::{AudioSource, RecordingSink};
    use std::sync::Mutex;

    const ALL: [CallSound; 3] = [CallSound::Ring, CallSound::Join, CallSound::Leave];

    /// The share of `hz` in the 60 ms of `samples` from `from_s`.
    fn at(samples: &[i16], from_s: f32, hz: f32) -> f32 {
        let start = (from_s * SAMPLE_RATE as f32) as usize;
        let end = start + SAMPLE_RATE as usize * 60 / 1000;
        goertzel_ratio(&samples[start..end], hz, SAMPLE_RATE)
    }

    #[test]
    fn each_sound_is_short_gentle_and_ends_in_silence() {
        for sound in ALL {
            let s = samples(sound);
            assert!(
                s.len() < SAMPLE_RATE as usize,
                "{sound:?} lasts a second or more"
            );
            let peak = s.iter().map(|v| v.unsigned_abs()).max().unwrap();
            assert!((3_000..16_000).contains(&peak), "{sound:?} peaks at {peak}");
            assert!(s[0].unsigned_abs() < 100, "{sound:?} starts with a click");
            assert!(
                s[s.len() - 1].unsigned_abs() < 100,
                "{sound:?} ends with a click"
            );
        }
    }

    #[test]
    fn the_ring_and_the_join_rise_and_the_leave_falls() {
        let ring = samples(CallSound::Ring);
        assert!(at(&ring, 0.04, 523.25) > at(&ring, 0.04, 783.99));
        assert!(at(&ring, 0.34, 783.99) > at(&ring, 0.34, 523.25));
        let join = samples(CallSound::Join);
        assert!(at(&join, 0.02, 659.25) > at(&join, 0.02, 880.0));
        assert!(at(&join, 0.2, 880.0) > at(&join, 0.2, 659.25));
        let leave = samples(CallSound::Leave);
        assert!(at(&leave, 0.02, 880.0) > at(&leave, 0.02, 659.25));
        assert!(at(&leave, 0.25, 659.25) > at(&leave, 0.25, 880.0));
        // The ring is the longest: it is the one that has to be noticed.
        assert!(ring.len() > join.len() && ring.len() > leave.len());
    }

    /// Speakers that note which device was asked for and record what they hear.
    #[derive(Default)]
    struct Speakers {
        asked: Mutex<Vec<Option<String>>>,
        heard: RecordingSink,
    }

    impl AudioBackend for Speakers {
        fn inputs(&self) -> Vec<String> {
            Vec::new()
        }
        fn outputs(&self) -> Vec<String> {
            vec!["Headset".into()]
        }
        fn source(&self, _: Option<&str>) -> Result<Box<dyn AudioSource>, String> {
            Err("no microphone".into())
        }
        fn sink(&self, device: Option<&str>) -> Result<Box<dyn AudioSink>, String> {
            self.asked.lock().unwrap().push(device.map(str::to_owned));
            Ok(Box::new(self.heard.clone()))
        }
    }

    #[test]
    fn a_sound_plays_once_through_the_chosen_speakers_at_the_level() {
        let speakers = Arc::new(Speakers::default());
        let level = Level::new(50);
        play(
            speakers.clone(),
            level,
            CallSound::Leave,
            Some("Headset".into()),
        );
        let until = std::time::Instant::now() + Duration::from_secs(5);
        let want = samples(CallSound::Leave).len() as u64;
        while speakers.heard.total_samples() < want && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            speakers.heard.total_samples() >= want,
            "the sound did not play to its end"
        );
        assert_eq!(
            *speakers.asked.lock().unwrap(),
            vec![Some("Headset".to_owned())]
        );
        // At half the level the speakers get half the sound: a little less over the window,
        // which holds some silence after it too.
        let full = gacast_media::analysis::rms(&samples(CallSound::Leave));
        let heard = speakers.heard.rms_last(1_000);
        assert!(
            heard > full * 0.25 && heard < full * 0.52,
            "{heard} of {full}"
        );
    }
}
