//! Wakes the window once a second while the device code screen is up.
//!
//! The adapter sends no events while it polls for the token, and the window
//! host sleeps between events, so nothing else would redraw the "expires in"
//! line.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// How often the countdown line is refreshed.
pub(crate) const PERIOD: Duration = Duration::from_secs(1);

/// How often the window draws while a camera or a screen share shows. About 30 frames a second.
pub(crate) const VIDEO_PERIOD: Duration = Duration::from_millis(33);

/// How often the window draws while the microphone's level shows. Twenty times a second is
/// smooth for a level and far under the cost of video.
pub(crate) const LEVEL_PERIOD: Duration = Duration::from_millis(50);

/// How often the window checks whether a slider of the layout in use has come to rest, so
/// the whole window follows it without further input.
pub(crate) const SLIDER_PERIOD: Duration = Duration::from_millis(100);

/// Calls `wake` every `period` while `active` is set. Runs until dropped.
pub(crate) async fn tick(active: Arc<AtomicBool>, period: Duration, wake: impl Fn()) {
    let mut interval = tokio::time::interval(period);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        if active.load(Ordering::Relaxed) {
            wake();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    #[tokio::test]
    async fn wakes_without_input_only_while_active() {
        let active = Arc::new(AtomicBool::new(false));
        let wakes = Arc::new(AtomicUsize::new(0));
        let task = tokio::spawn(tick(active.clone(), Duration::from_millis(10), {
            let wakes = wakes.clone();
            move || {
                wakes.fetch_add(1, Ordering::Relaxed);
            }
        }));
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(wakes.load(Ordering::Relaxed), 0);
        active.store(true, Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(wakes.load(Ordering::Relaxed) >= 3);
        task.abort();
    }
}
