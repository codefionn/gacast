//! Puts the frames of a film into a [`FrameSlot`] in step with its sound.
//!
//! The projector's thread reads the clock of the [`crate::Playback`] that plays the film's
//! sound, and keeps one FFmpeg running that writes frames from some point on. Each turn it
//! reads the frames that are due and pushes the newest; frames that came due while the thread
//! was late are read and skipped, never shown late. When the clock jumps back, or so far ahead
//! that decoding up to it would take longer than starting over, FFmpeg starts again at the
//! clock. A paused clock holds the picture where it is.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::{Child, Ffmpeg, y4m};
use crate::{FrameSlot, VideoFrame, playback::PlayClock};

/// How often the thread looks at the clock when no frame is due sooner.
const TICK: Duration = Duration::from_millis(15);
/// A jump back of more than this starts FFmpeg again.
const BACK_MS: u64 = 100;
/// A jump ahead of more than this starts FFmpeg again.
const AHEAD_MS: u64 = 1500;

/// A running projector. Dropping it stops the thread and its FFmpeg.
pub struct Projector {
    stop: Arc<AtomicBool>,
}

impl Drop for Projector {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// FFmpeg writing frames from `start_ms` on.
struct Decoder {
    reader: y4m::Reader<std::process::ChildStdout>,
    _child: Child,
    start_ms: u64,
    /// Frames read so far.
    read: u64,
    /// No frames left.
    done: bool,
}

impl Decoder {
    fn open(ffmpeg: &Ffmpeg, url: &str, from_ms: u64, fps: Option<f64>) -> std::io::Result<Self> {
        let mut child = ffmpeg.frames(url, from_ms, fps)?;
        let stdout = child
            .0
            .stdout
            .take()
            .ok_or_else(|| std::io::Error::other("FFmpeg has no output"))?;
        Ok(Self {
            reader: y4m::Reader::new(stdout)?,
            _child: child,
            start_ms: from_ms,
            read: 0,
            done: false,
        })
    }

    /// When frame `n` from the start is due.
    fn due(&self, n: u64) -> u64 {
        self.start_ms + (n as f64 * 1000.0 / self.reader.fps) as u64
    }

    fn next_due(&self) -> u64 {
        self.due(self.read)
    }
}

impl Projector {
    /// Shows the film at `url` in `slot`, at the place `clock` says, at `fps` frames a second
    /// at most. The thread ends when the projector is dropped or the clock's playback ends,
    /// and then leaves `rest` in the slot, or the last frame when it is `None`.
    #[must_use]
    pub fn start(
        ffmpeg: Ffmpeg,
        url: String,
        fps: Option<f64>,
        clock: PlayClock,
        slot: FrameSlot,
        rest: Option<VideoFrame>,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let spawned = std::thread::Builder::new()
            .name("gacast-projector".into())
            .spawn(move || {
                run(&ffmpeg, &url, fps, &clock, &slot, &stopped);
                if let Some(rest) = rest {
                    slot.push(rest);
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("the projector thread did not start: {e}");
        }
        Self { stop }
    }
}

fn run(
    ffmpeg: &Ffmpeg,
    url: &str,
    fps: Option<f64>,
    clock: &PlayClock,
    slot: &FrameSlot,
    stop: &AtomicBool,
) {
    let mut decoder: Option<Decoder> = None;
    // When the frame in the slot was due.
    let mut shown: Option<u64> = None;
    while !stop.load(Ordering::SeqCst) && !clock.is_finished() {
        let at = clock.position_ms();
        let restart = match &decoder {
            None => true,
            Some(d) => {
                let back = shown.is_some_and(|s| at + BACK_MS < s) || at + BACK_MS < d.start_ms;
                let ahead = !d.done && at > d.next_due() + AHEAD_MS;
                back || ahead
            }
        };
        if restart {
            decoder = match Decoder::open(ffmpeg, url, at, fps) {
                Ok(d) => Some(d),
                Err(e) => {
                    tracing::warn!("the film's frames did not start: {e}");
                    return;
                }
            };
            shown = None;
        }
        let Some(d) = decoder.as_mut() else { return };
        let mut newest = None;
        while !d.done && d.next_due() <= at {
            let due = d.next_due();
            match d.reader.next_frame() {
                Ok(Some(frame)) => {
                    d.read += 1;
                    newest = Some((due, frame));
                }
                Ok(None) => d.done = true,
                Err(e) => {
                    tracing::debug!("the film's frames broke off: {e}");
                    d.done = true;
                }
            }
            if stop.load(Ordering::SeqCst) {
                return;
            }
        }
        if let Some((due, frame)) = newest {
            slot.push(frame);
            shown = Some(due);
        }
        let wait = if d.done {
            TICK
        } else {
            Duration::from_millis(d.next_due().saturating_sub(at)).min(TICK)
        };
        std::thread::sleep(wait.max(Duration::from_millis(1)));
    }
}
