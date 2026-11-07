//! Classic `/sync` v2, for servers without simplified sliding sync.
//!
//! The SDK keeps room state, the event cache and the crypto machine current
//! from the sync loop. This module only runs the loop and reports its health;
//! the room list comes from [`crate::rooms::run_v2`] and the timeline from the
//! same `matrix_sdk_ui::Timeline` the sliding path uses.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::StreamExt;
use gacast_core::Message;
use gacast_core::{Event, SyncState};
use matrix_sdk::{Client, config::SyncSettings};
use tokio::task::JoinHandle;

use crate::service::EventSink;

/// The sync loop of one client. Dropping it stops the loop.
pub(crate) struct V2Sync {
    client: Client,
    sink: Arc<dyn EventSink>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl V2Sync {
    pub(crate) fn new(client: Client, sink: Arc<dyn EventSink>) -> Self {
        Self {
            client,
            sink,
            task: Mutex::new(None),
        }
    }

    /// Starts syncing in the background. Does nothing if it already runs.
    pub(crate) fn start(&self) {
        let Ok(mut task) = self.task.lock() else {
            return;
        };
        if task.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        *task = Some(tokio::spawn(Box::pin(run(
            self.client.clone(),
            self.sink.clone(),
        ))));
    }

    pub(crate) fn stop(&self) {
        if let Ok(mut task) = self.task.lock()
            && let Some(t) = task.take()
        {
            t.abort();
        }
    }
}

impl Drop for V2Sync {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Long-poll timeout of each request.
const POLL: Duration = Duration::from_secs(30);

async fn run(client: Client, sink: Arc<dyn EventSink>) {
    let stream = client
        .sync_stream(SyncSettings::default().timeout(POLL))
        .await;
    futures_util::pin_mut!(stream);
    let mut last = SyncState::Idle;
    while let Some(result) = stream.next().await {
        let state = match result {
            Ok(_) => SyncState::Syncing,
            Err(e) => {
                tracing::warn!("sync: {e}");
                SyncState::Error(Message::with_error("err.external", e))
            }
        };
        if state != last {
            last = state.clone();
            sink.send(Event::SyncStateChanged(state));
        }
    }
    sink.send(Event::SyncStateChanged(SyncState::Idle));
}
