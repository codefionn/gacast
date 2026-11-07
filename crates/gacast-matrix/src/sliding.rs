//! The SDK's sliding sync service, and the kick that sends what the crypto machine queued.
//!
//! The service runs two connections. The room list one carries room events, the encryption one
//! carries to-device events and is the only one that sends the crypto machine's queued requests,
//! right before each of its requests. The steps of an in-room verification are room events, and
//! the SDK answers some of them on its own (its key after their accept, its key after theirs,
//! done after their mac) by queueing the answer. That answer waits until the encryption
//! connection's long poll ends, up to 30 seconds, and each step of the flow waits again.
//!
//! The SDK has no public way to send the queue. Stopping and starting the service ends the long
//! poll, and the encryption connection's first request sends the queue. Both connections keep
//! their positions, so nothing is synced twice. The verification flow asks for a kick after
//! each step it sees ([`Sliding::kick`]).

use std::sync::atomic::{AtomicBool, Ordering};

use matrix_sdk_ui::sync_service::{State, SyncService};

pub(crate) struct Sliding {
    service: SyncService,
    /// Held while the service stops or starts. `true` once [`Sliding::stop`] ran: neither a kick
    /// nor a restart after an error starts it again.
    stopped: tokio::sync::Mutex<bool>,
    /// A kick is restarting the service: the `Idle` in between is not news.
    kicking: AtomicBool,
}

impl Sliding {
    pub fn new(service: SyncService) -> Self {
        Self {
            service,
            stopped: tokio::sync::Mutex::new(false),
            kicking: AtomicBool::new(false),
        }
    }

    pub fn service(&self) -> &SyncService {
        &self.service
    }

    pub async fn start(&self) {
        let stopped = self.stopped.lock().await;
        if !*stopped {
            self.service.start().await;
        }
    }

    /// Stops the service for good.
    pub async fn stop(&self) {
        let mut stopped = self.stopped.lock().await;
        *stopped = true;
        self.service.stop().await;
    }

    /// Restarts the service, so the encryption connection sends the queued requests now.
    pub async fn kick(&self) {
        let stopped = self.stopped.lock().await;
        if *stopped || !matches!(self.service.state().get(), State::Running) {
            return;
        }
        self.kicking.store(true, Ordering::SeqCst);
        self.service.stop().await;
        self.service.start().await;
    }

    /// Whether `state` is the pause of a kick, which is not reported. The kick ends with the
    /// next state that is not `Idle`.
    pub fn hides(&self, state: &State) -> bool {
        if matches!(state, State::Idle) {
            return self.kicking.load(Ordering::SeqCst);
        }
        self.kicking.store(false, Ordering::SeqCst);
        false
    }
}
