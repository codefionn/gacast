//! A capture that lives on a thread of its own, for the macOS and Windows backends.
//!
//! Camera and screen objects there are often not `Send`, so each is created, used and
//! dropped on one thread. The thread reports whether it started, pushes frames into a
//! [`FrameSlot`], and stops when the returned source is dropped.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;

use gacast_media::{FrameSlot, SlotSource, VideoSource};

use super::{CaptureError, CaptureErrorKind, Result};

/// Tells the starter whether setup worked. Call it once, before the capture loop.
pub type Ready = mpsc::Sender<Result<()>>;

struct StopOnDrop {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Runs `body` on a new thread. `body` reports through `ready`, then pushes frames until
/// `stop` is set. A `body` that returns earlier ends the source (`ended` reports it). A `body`
/// that returns without reporting counts as a failed start.
pub fn spawn_source<F>(name: &str, body: F) -> Result<Box<dyn VideoSource>>
where
    F: FnOnce(&FrameSlot, &AtomicBool, &Ready) + Send + 'static,
{
    let slot = FrameSlot::new();
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let thread = {
        let (slot, stop) = (slot.clone(), stop.clone());
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                body(&slot, &stop, &tx);
                // A body that returns before the owner asked it to has ended by itself.
                if !stop.load(Ordering::Acquire) {
                    slot.close("the capture ended");
                }
            })
            .map_err(|e| CaptureError::new(CaptureErrorKind::Other, e.to_string()))?
    };
    let guard = StopOnDrop {
        stop,
        thread: Some(thread),
    };
    match rx.recv() {
        Ok(Ok(())) => Ok(Box::new(SlotSource::new(slot, guard))),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(CaptureError::new(
            CaptureErrorKind::Other,
            "the capture thread ended before it started",
        )),
    }
}
