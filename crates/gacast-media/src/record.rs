//! Records a voice message from an [`AudioSource`].
//!
//! [`Recording::start`] starts a thread that wakes every 10 ms, keeps the samples, and writes
//! the level into a [`LevelGauge`] for the composer's meter. A source that can drain
//! ([`AudioSource::drain`], a microphone) hands over all it delivered since the last wake, so
//! a device that delivers in bursts loses nothing and gets no gaps. Any other source is read
//! one 10 ms frame per wake. The thread reports the length about every 100 ms of audio and
//! stops by itself at the maximum length.
//! [`Recording::finish`] hands back the samples; dropping the handle discards them.
//! Encoding is not done here: see [`crate::encode`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::{AudioSource, FRAME_SAMPLES, LevelGauge, SAMPLE_RATE, rms};

const FRAME: Duration = Duration::from_millis(10);
/// Samples between two progress reports: 100 ms.
const PROGRESS_SAMPLES: usize = SAMPLE_RATE as usize / 10;

/// What the recording thread reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordEvent {
    /// How long the recording is, in milliseconds.
    Progress(u64),
    /// The maximum length was reached. The thread is gone; call [`Recording::finish`].
    Full(u64),
}

struct Shared {
    samples: Mutex<Vec<i16>>,
    stopped: AtomicBool,
}

/// A recording in progress.
pub struct Recording {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Recording {
    /// Records from `source` for at most `max_ms`. `report` runs on the recording thread and
    /// must not block.
    pub fn start(
        mut source: Box<dyn AudioSource>,
        max_ms: u64,
        gauge: LevelGauge,
        report: impl Fn(RecordEvent) + Send + 'static,
    ) -> Self {
        let max = (max_ms * u64::from(SAMPLE_RATE) / 1000) as usize;
        let shared = Arc::new(Shared {
            samples: Mutex::new(Vec::with_capacity(max.min(SAMPLE_RATE as usize * 60))),
            stopped: AtomicBool::new(false),
        });
        let s = shared.clone();
        let thread = std::thread::Builder::new()
            .name("gacast-record".into())
            .spawn(move || {
                let mut frame = [0i16; FRAME_SAMPLES];
                let mut fresh: Vec<i16> = Vec::with_capacity(SAMPLE_RATE as usize / 10);
                let clock = Instant::now();
                let mut wakes = 0u32;
                let mut reported = 0usize;
                loop {
                    let stopping = s.stopped.load(Ordering::Acquire);
                    fresh.clear();
                    if !source.drain(&mut fresh) {
                        if stopping {
                            return;
                        }
                        source.read(&mut frame);
                        fresh.extend_from_slice(&frame);
                    }
                    if !fresh.is_empty() {
                        gauge.push(rms(&fresh), false);
                    }
                    let len = {
                        let mut buf = s.samples.lock().unwrap_or_else(|p| p.into_inner());
                        let room = max.saturating_sub(buf.len()).min(fresh.len());
                        buf.extend_from_slice(&fresh[..room]);
                        buf.len()
                    };
                    // A drained source got its last samples in: the recording ends here.
                    if stopping {
                        return;
                    }
                    let ms = len as u64 * 1000 / u64::from(SAMPLE_RATE);
                    if len >= max {
                        s.stopped.store(true, Ordering::Release);
                        report(RecordEvent::Full(ms));
                        return;
                    }
                    if len / PROGRESS_SAMPLES > reported {
                        reported = len / PROGRESS_SAMPLES;
                        report(RecordEvent::Progress(ms));
                    }
                    wakes += 1;
                    let due = clock + FRAME * wakes;
                    if let Some(wait) = due.checked_duration_since(Instant::now()) {
                        std::thread::sleep(wait);
                    }
                }
            })
            .map_err(|e| tracing::warn!("the recording thread did not start: {e}"))
            .ok();
        Self { shared, thread }
    }

    /// Stops recording and returns the samples (48 kHz mono).
    #[must_use]
    pub fn finish(mut self) -> Vec<i16> {
        self.stop();
        std::mem::take(
            &mut *self
                .shared
                .samples
                .lock()
                .unwrap_or_else(|p| p.into_inner()),
        )
    }

    fn stop(&mut self) {
        self.shared.stopped.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ToneSource;
    use std::sync::mpsc;

    #[test]
    fn a_recording_keeps_the_tone_and_reports_progress_and_the_level() {
        let gauge = LevelGauge::new();
        let (tx, rx) = mpsc::channel();
        let rec = Recording::start(
            Box::new(ToneSource::new(440.0)),
            60_000,
            gauge.clone(),
            move |e| {
                let _ = tx.send(e);
            },
        );
        let first = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(first, RecordEvent::Progress(ms) if ms >= 100));
        assert!(gauge.get().0 > 50);
        let samples = rec.finish();
        assert!(samples.len() >= 4800);
        assert!(crate::goertzel_ratio(&samples[..4800], 440.0, SAMPLE_RATE) > 0.5);
    }

    /// A microphone that delivers 100 ms at once, ten times a second, and nothing in between:
    /// a counter, so a gap or a dropped sample shows.
    struct Bursty {
        start: Instant,
        given: usize,
    }

    const BURST: usize = SAMPLE_RATE as usize / 10;

    fn counter(i: usize) -> i16 {
        (i % 20_000) as i16 + 1
    }

    impl AudioSource for Bursty {
        fn read(&mut self, _: &mut [i16]) {
            panic!("a source that drains is not read frame by frame");
        }
        fn drain(&mut self, out: &mut Vec<i16>) -> bool {
            let bursts = (self.start.elapsed().as_millis() / 100) as usize;
            let ready = bursts * BURST;
            out.extend((self.given..ready).map(counter));
            self.given = ready.max(self.given);
            true
        }
    }

    #[test]
    fn a_microphone_that_delivers_in_bursts_loses_nothing() {
        let (tx, rx) = mpsc::channel();
        let rec = Recording::start(
            Box::new(Bursty {
                start: Instant::now(),
                given: 0,
            }),
            60_000,
            LevelGauge::new(),
            move |e| {
                let _ = tx.send(e);
            },
        );
        // Five bursts: half a second.
        loop {
            match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
                RecordEvent::Progress(ms) if ms >= 500 => break,
                _ => {}
            }
        }
        let samples = rec.finish();
        assert!(samples.len() >= 5 * BURST, "{}", samples.len());
        assert_eq!(samples.len() % BURST, 0, "only whole bursts came");
        let first_wrong = samples.iter().enumerate().find(|(i, s)| **s != counter(*i));
        assert_eq!(first_wrong, None, "a gap or a drop");
    }

    #[test]
    fn a_recording_stops_by_itself_at_the_maximum_length() {
        let (tx, rx) = mpsc::channel();
        let rec = Recording::start(
            Box::new(ToneSource::new(440.0)),
            150,
            LevelGauge::new(),
            move |e| {
                let _ = tx.send(e);
            },
        );
        let full = loop {
            if let RecordEvent::Full(ms) = rx.recv_timeout(Duration::from_secs(5)).unwrap() {
                break ms;
            }
        };
        assert_eq!(full, 150);
        assert_eq!(rec.finish().len(), 7200);
    }
}
