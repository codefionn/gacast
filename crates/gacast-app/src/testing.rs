//! Hooks for tests that must hold the app at one point to force an overlap.

use std::sync::{Mutex, mpsc};

use tokio::sync::oneshot;

type Hook = (mpsc::Sender<()>, oneshot::Receiver<()>);

static ACCOUNT_WRITE: Mutex<Option<Hook>> = Mutex::new(None);

/// A held account write: see [`pause_next_account_write`].
pub struct Pause {
    reached: mpsc::Receiver<()>,
    release: oneshot::Sender<()>,
}

impl Pause {
    /// Waits until a sign-in has read the storage key and is held. False after `timeout`.
    pub fn wait_reached(&self, timeout: std::time::Duration) -> bool {
        self.reached.recv_timeout(timeout).is_ok()
    }

    /// Lets the held write go on.
    pub fn release(self) {
        let _ = self.release.send(());
    }
}

/// Holds the next account write of a passphrase sign-in right after it has read the storage
/// key and before it wraps the account key, until [`Pause::release`]. One write only. Tests
/// that use it run one at a time.
#[must_use]
pub fn pause_next_account_write() -> Pause {
    let (reached_tx, reached) = mpsc::channel();
    let (release, release_rx) = oneshot::channel();
    *ACCOUNT_WRITE.lock().unwrap_or_else(|p| p.into_inner()) = Some((reached_tx, release_rx));
    Pause { reached, release }
}

/// Called by the account write at the held point.
pub(crate) async fn account_write_point() {
    let hook = ACCOUNT_WRITE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take();
    if let Some((reached, release)) = hook {
        let _ = reached.send(());
        let _ = release.await;
    }
}

/// No audio devices: silence for the microphone, and the speakers keep a bounded recording.
/// Test configs use it so no test lists or opens this machine's microphone or speakers.
#[derive(Debug, Default, Clone)]
pub struct NoAudio(pub gacast_media::RecordingSink);

impl crate::AudioBackend for NoAudio {
    fn inputs(&self) -> Vec<String> {
        vec![]
    }

    fn outputs(&self) -> Vec<String> {
        vec![]
    }

    fn source(&self, _device: Option<&str>) -> Result<Box<dyn gacast_media::AudioSource>, String> {
        Ok(Box::new(gacast_media::SilenceSource))
    }

    fn sink(&self, _device: Option<&str>) -> Result<Box<dyn gacast_media::AudioSink>, String> {
        Ok(Box::new(self.0.clone()))
    }
}
