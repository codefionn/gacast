//! Plays one decoded clip into an [`AudioSink`] in real time.
//!
//! [`Playback::start`] starts a thread that writes 10 ms frames at the pace the speakers
//! play them, a few frames ahead. The handle pauses, resumes, seeks and stops it without
//! blocking. Dropping the handle stops the clip. The thread reports its position about every
//! [`PROGRESS_FRAMES`] frames and once when the clip ends.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::{AudioSink, FRAME_SAMPLES, SAMPLE_RATE};

/// Frames between two progress reports: 100 ms.
pub const PROGRESS_FRAMES: usize = 10;
/// Frames written ahead of real time, so the device never runs dry.
const LEAD_FRAMES: u32 = 4;
const FRAME: Duration = Duration::from_millis(10);

/// What the playing thread reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerEvent {
    /// Where the clip is, in milliseconds from its start.
    Progress(u64),
    /// The clip played to its end. The thread is gone.
    Ended,
}

struct State {
    pos: usize,
    paused: bool,
    stopped: bool,
    /// Bumped by a seek or a resume so the thread restarts its clock.
    epoch: u64,
}

struct Control {
    state: Mutex<State>,
    wake: Condvar,
}

impl Control {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// A clip that is playing or paused.
pub struct Playback {
    control: Arc<Control>,
    len: usize,
}

fn ms_to_samples(ms: u64) -> usize {
    (ms * u64::from(SAMPLE_RATE) / 1000) as usize
}

fn samples_to_ms(n: usize) -> u64 {
    n as u64 * 1000 / u64::from(SAMPLE_RATE)
}

impl Playback {
    /// Plays `samples` (48 kHz mono) into `sink` from `from_ms`. `report` runs on the playing
    /// thread and must not block.
    pub fn start(
        samples: Arc<[i16]>,
        from_ms: u64,
        mut sink: Box<dyn AudioSink>,
        report: impl Fn(PlayerEvent) + Send + 'static,
    ) -> Self {
        let len = samples.len();
        let control = Arc::new(Control {
            state: Mutex::new(State {
                pos: ms_to_samples(from_ms).min(len),
                paused: false,
                stopped: false,
                epoch: 0,
            }),
            wake: Condvar::new(),
        });
        let c = control.clone();
        let spawned = std::thread::Builder::new()
            .name("gacast-playback".into())
            .spawn(move || {
                let mut frame = [0i16; FRAME_SAMPLES];
                let mut epoch = u64::MAX;
                let mut clock = Instant::now();
                let mut written = 0u32;
                let mut since_report = 0usize;
                loop {
                    let mut s = c.lock();
                    while s.paused && !s.stopped {
                        s = c.wake.wait(s).unwrap_or_else(|p| p.into_inner());
                    }
                    if s.stopped {
                        return;
                    }
                    if s.epoch != epoch {
                        epoch = s.epoch;
                        clock = Instant::now();
                        written = 0;
                    }
                    if s.pos >= len {
                        s.stopped = true;
                        drop(s);
                        report(PlayerEvent::Ended);
                        return;
                    }
                    let end = (s.pos + FRAME_SAMPLES).min(len);
                    let n = end - s.pos;
                    frame[..n].copy_from_slice(&samples[s.pos..end]);
                    frame[n..].fill(0);
                    s.pos = end;
                    let pos = s.pos;
                    drop(s);
                    sink.write(&frame);
                    written += 1;
                    since_report += 1;
                    if since_report >= PROGRESS_FRAMES {
                        since_report = 0;
                        report(PlayerEvent::Progress(samples_to_ms(pos)));
                    }
                    let due = clock + FRAME * written.saturating_sub(LEAD_FRAMES);
                    if let Some(wait) = due.checked_duration_since(Instant::now()) {
                        std::thread::sleep(wait);
                    }
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("the playback thread did not start: {e}");
        }
        Self { control, len }
    }

    /// Holds the clip where it is.
    pub fn pause(&self) {
        self.control.lock().paused = true;
    }

    /// Plays on from where it was held.
    pub fn resume(&self) {
        let mut s = self.control.lock();
        s.paused = false;
        s.epoch += 1;
        self.control.wake.notify_all();
    }

    /// Moves to `ms` from the start, playing or held as before.
    pub fn seek(&self, ms: u64) {
        let mut s = self.control.lock();
        s.pos = ms_to_samples(ms).min(self.len);
        s.epoch += 1;
    }

    /// Where the clip is, in milliseconds.
    #[must_use]
    pub fn position_ms(&self) -> u64 {
        samples_to_ms(self.control.lock().pos)
    }

    /// Whether the clip ended or was stopped.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.control.lock().stopped
    }

    /// A handle that reads where the clip is, for a picture that follows it.
    #[must_use]
    pub fn clock(&self) -> PlayClock {
        PlayClock {
            control: self.control.clone(),
        }
    }

    /// Ends the clip. The thread leaves within one frame.
    pub fn stop(&self) {
        self.control.lock().stopped = true;
        self.control.wake.notify_all();
    }
}

/// Where a [`Playback`] is, read from another thread. It outlives the playback and then says
/// it finished.
#[derive(Clone)]
pub struct PlayClock {
    control: Arc<Control>,
}

impl PlayClock {
    /// The place being heard, in milliseconds: the place written, less the frames written
    /// ahead of the speakers.
    #[must_use]
    pub fn position_ms(&self) -> u64 {
        let pos = self.control.lock().pos;
        samples_to_ms(pos.saturating_sub(LEAD_FRAMES as usize * FRAME_SAMPLES))
    }

    /// Whether the clip is held.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.control.lock().paused
    }

    /// Whether the clip ended or was stopped.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.control.lock().stopped
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::RecordingSink;

    fn tone(ms: u64) -> Arc<[i16]> {
        let n = ms_to_samples(ms);
        (0..n)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE as f32;
                ((t * 440.0 * std::f32::consts::TAU).sin() * 12000.0) as i16
            })
            .collect()
    }

    #[test]
    fn a_clip_plays_to_its_end_into_the_sink() {
        let sink = RecordingSink::default();
        let (tx, rx) = mpsc::channel();
        let p = Playback::start(tone(200), 0, Box::new(sink.clone()), move |e| {
            let _ = tx.send(e);
        });
        let mut events = vec![];
        while let Ok(e) = rx.recv_timeout(Duration::from_secs(2)) {
            events.push(e);
            if e == PlayerEvent::Ended {
                break;
            }
        }
        assert_eq!(events.last(), Some(&PlayerEvent::Ended));
        assert!(events.contains(&PlayerEvent::Progress(100)), "{events:?}");
        assert!(p.is_finished());
        assert_eq!(sink.total_samples(), 20 * FRAME_SAMPLES as u64);
        assert!(sink.hears(440.0));
    }

    #[test]
    fn pause_holds_and_seek_moves() {
        let sink = RecordingSink::default();
        let p = Playback::start(tone(5000), 0, Box::new(sink.clone()), |_| {});
        p.pause();
        std::thread::sleep(Duration::from_millis(60));
        let held = p.position_ms();
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(p.position_ms(), held);
        p.seek(3000);
        assert_eq!(p.position_ms(), 3000);
        p.resume();
        std::thread::sleep(Duration::from_millis(100));
        assert!(p.position_ms() > 3000);
        p.stop();
        assert!(p.is_finished());
    }

    #[test]
    fn a_start_past_the_end_ends_at_once() {
        let (tx, rx) = mpsc::channel();
        let _p = Playback::start(
            tone(100),
            900,
            Box::new(RecordingSink::default()),
            move |e| {
                let _ = tx.send(e);
            },
        );
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(1)),
            Ok(PlayerEvent::Ended)
        );
    }
}
