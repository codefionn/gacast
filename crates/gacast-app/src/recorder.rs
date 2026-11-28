//! The voice message recorder of the composer: one recording at a time, from the chosen
//! microphone.
//!
//! Core decides when a recording starts, is sent or is thrown away, and sends
//! `StartRecording`, `SendRecording` and `CancelRecording`. The recorder opens the microphone
//! through the [`AudioBackend`] on a blocking thread, since a device can take a second to
//! open, and records on a thread of its own through gacast-media. It reports to core with
//! `RecordingStarted`, `RecordingProgress`, `RecordingFull` and `RecordingFailed`. On send it
//! encodes the samples to Ogg/Opus on a blocking thread and hands core a `SendVoice` for the
//! adapter. Nothing here blocks the UI or the engine's command loop.
//!
//! Every start, cancel and send moves a generation counter on. A microphone that finishes
//! opening after a cancel, a send or a newer start finds the counter moved and is closed
//! again: the later command wins.
//!
//! Picking another microphone while recording opens it on a blocking thread and moves the
//! recording over between two frames, through a [`DeviceSwitch`]. One that will not open
//! leaves the recording on the old microphone.

use std::sync::{Arc, Mutex};

use gacast_core::{Command, Event, MAX_RECORDING_MS, Message, PendingOp, RoomId};
use gacast_media::{
    AudioSource, DeviceSwitch, Level, LevelGauge, LeveledSource, RecordEvent, Recording,
    SwitchedSource,
};
use tokio::sync::mpsc::UnboundedSender;

use crate::bridge::Item;
use crate::calls::AudioBackend;

struct Current {
    room: RoomId,
    /// The open thread whose composer records it, if any.
    thread: Option<gacast_core::EventId>,
    recording: Recording,
    /// Hands the recording another microphone.
    switch: DeviceSwitch<dyn AudioSource>,
}

#[derive(Default)]
struct Slot {
    /// Moves on with every start, cancel and send.
    generation: u64,
    /// Moves on with every microphone picked while recording, so the latest pick wins.
    input_pick: u64,
    current: Option<Current>,
}

struct Shared {
    backend: Arc<dyn AudioBackend>,
    queue: UnboundedSender<Item>,
    slot: Mutex<Slot>,
    gauge: LevelGauge,
    /// The microphone's level, shared with the recording that runs.
    level: Level,
    /// The longest recording. [`MAX_RECORDING_MS`] outside tests.
    max_ms: u64,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn send(&self, event: Event) {
        let _ = self.queue.send(Item::Event(event));
    }

    /// Ends whatever runs or opens and returns the new generation. The recording is handed
    /// back so the caller drops it outside the lock.
    fn next_generation(&self) -> (u64, Option<Current>) {
        let mut slot = self.lock();
        slot.generation += 1;
        (slot.generation, slot.current.take())
    }

    /// Runs on a blocking thread: opens the microphone and starts recording, unless a later
    /// command moved the generation on meanwhile.
    fn open(
        &self,
        generation: u64,
        room: RoomId,
        thread: Option<gacast_core::EventId>,
        input: Option<String>,
    ) {
        let source = self.backend.source(input.as_deref());
        let mut slot = self.lock();
        if slot.generation != generation {
            // Cancelled or replaced while the device opened: close it again, quietly.
            drop(slot);
            drop(source);
            return;
        }
        let source = match source {
            Ok(source) => source,
            Err(e) => {
                drop(slot);
                tracing::warn!("no microphone for the voice message: {e}");
                self.send(Event::RecordingFailed {
                    error: Message::with_error("err.no_microphone", e),
                });
                return;
            }
        };
        self.gauge.set(0, false);
        let queue = self.queue.clone();
        let switch = DeviceSwitch::new();
        let source = Box::new(SwitchedSource::new(source, switch.clone()));
        let source = Box::new(LeveledSource::new(source, self.level.clone()));
        let recording = Recording::start(source, self.max_ms, self.gauge.clone(), move |e| {
            let event = match e {
                RecordEvent::Progress(elapsed_ms) => Event::RecordingProgress { elapsed_ms },
                RecordEvent::Full(elapsed_ms) => Event::RecordingFull { elapsed_ms },
            };
            let _ = queue.send(Item::Event(event));
        });
        slot.current = Some(Current {
            room,
            thread,
            recording,
            switch,
        });
        // Sent under the lock, so it reaches the queue before any progress report.
        self.send(Event::RecordingStarted);
    }
}

pub(crate) struct Recorder {
    shared: Arc<Shared>,
}

impl Recorder {
    pub(crate) fn new(backend: Arc<dyn AudioBackend>, queue: UnboundedSender<Item>) -> Self {
        Self {
            shared: Arc::new(Shared {
                backend,
                queue,
                slot: Mutex::new(Slot::default()),
                gauge: LevelGauge::new(),
                level: Level::default(),
                max_ms: MAX_RECORDING_MS,
            }),
        }
    }

    /// The level of the microphone while it records, in percent.
    pub(crate) fn level(&self) -> Option<u8> {
        self.shared
            .lock()
            .current
            .as_ref()
            .map(|_| self.shared.gauge.get().0)
    }

    /// Starts recording for `room` from `input`, or the default microphone for `None`. Any
    /// earlier recording is thrown away. Returns at once: the microphone opens on a blocking
    /// thread.
    #[cfg(test)]
    pub(crate) fn start(&self, room: RoomId, input: Option<&str>) {
        self.start_in(room, None, input);
    }

    /// As [`Recorder::start`], for the composer of the open thread `thread` of `room` when
    /// it is `Some`: the voice message goes into that thread.
    pub(crate) fn start_in(
        &self,
        room: RoomId,
        thread: Option<gacast_core::EventId>,
        input: Option<&str>,
    ) {
        let (generation, old) = self.shared.next_generation();
        let shared = self.shared.clone();
        let input = input.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            // Joining the old recording's thread waits at most one 10 ms frame.
            drop(old);
            shared.open(generation, room, thread, input);
        });
    }

    /// The microphone's level in percent. Applies at once to the recording that runs.
    pub(crate) fn set_level(&self, percent: u16) {
        self.shared.level.set(percent);
    }

    /// Moves a running recording over to the microphone `input`, or the default one for
    /// `None`. Without a recording nothing happens: the next one opens the chosen microphone.
    pub(crate) fn set_input(&self, input: Option<&str>) {
        let (generation, pick) = {
            let mut slot = self.shared.lock();
            if slot.current.is_none() {
                return;
            }
            slot.input_pick += 1;
            (slot.generation, slot.input_pick)
        };
        let shared = self.shared.clone();
        let input = input.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            let source = match shared.backend.source(input.as_deref()) {
                Ok(source) => source,
                Err(e) => {
                    return tracing::warn!(
                        "the new microphone did not open, recording on with the old: {e}"
                    );
                }
            };
            let stale = {
                let slot = shared.lock();
                match &slot.current {
                    Some(c) if slot.generation == generation && slot.input_pick == pick => {
                        c.switch.set(source)
                    }
                    _ => Some(source),
                }
            };
            drop(stale);
        });
    }

    /// Throws the recording away: Cancel, or another room opened. A microphone that is still
    /// opening is closed when it is ready.
    pub(crate) fn cancel(&self) {
        let (_, gone) = self.shared.next_generation();
        // Joining the thread waits at most one 10 ms frame.
        drop(gone);
    }

    /// Stops the recording, encodes it off this thread and queues `SendVoice` for core.
    pub(crate) fn finish(&self) {
        let (_, current) = self.shared.next_generation();
        let Some(Current {
            room,
            thread,
            recording,
            ..
        }) = current
        else {
            return;
        };
        let queue = self.shared.queue.clone();
        tokio::task::spawn_blocking(move || {
            let item = match encode(recording.finish()) {
                Ok((ogg, duration_ms, waveform)) => Item::Command(Command::SendVoice {
                    room,
                    ogg,
                    duration_ms,
                    waveform,
                    thread,
                }),
                Err(error) => Item::Event(Event::OpFinished {
                    op: PendingOp::SendVoice,
                    error: Some(error),
                }),
            };
            let _ = queue.send(item);
        });
    }
}

/// The Ogg/Opus file, its length and its waveform.
fn encode(samples: Vec<i16>) -> Result<(Vec<u8>, u64, Vec<u16>), Message> {
    let ogg = gacast_media::encode_ogg_opus(&samples)
        .map_err(|e| Message::with_error("err.voice_encode", e))?;
    Ok((
        ogg,
        gacast_media::encode::duration_ms(samples.len()),
        gacast_media::waveform(&samples),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use gacast_media::{AudioSink, AudioSource, RecordingSink, ToneSource};

    struct Mic(Option<f32>);

    /// A microphone that takes a while to open, like a busy Bluetooth headset.
    struct SlowMic;

    impl AudioBackend for SlowMic {
        fn inputs(&self) -> Vec<String> {
            Vec::new()
        }
        fn outputs(&self) -> Vec<String> {
            Vec::new()
        }
        fn source(&self, _: Option<&str>) -> Result<Box<dyn AudioSource>, String> {
            std::thread::sleep(Duration::from_millis(500));
            Ok(Box::new(ToneSource::new(440.0)))
        }
        fn sink(&self, _: Option<&str>) -> Result<Box<dyn AudioSink>, String> {
            Ok(Box::new(RecordingSink::new()))
        }
    }

    #[tokio::test]
    async fn start_returns_while_the_microphone_opens_and_a_cancel_meanwhile_wins() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let r = Recorder::new(Arc::new(SlowMic), tx);
        let asked = std::time::Instant::now();
        r.start(rid(), None);
        assert!(
            asked.elapsed() < Duration::from_millis(100),
            "{:?}",
            asked.elapsed()
        );
        assert_eq!(r.level(), None);
        r.cancel();
        // The microphone opens after the cancel and is closed again without a word.
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(r.level(), None);
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn a_newer_start_wins_over_one_still_opening() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let r = Recorder::new(Arc::new(SlowMic), tx);
        r.start(RoomId::new("!old:x").unwrap(), None);
        r.start(rid(), None);
        let first = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap();
        assert!(matches!(first, Some(Item::Event(Event::RecordingStarted))));
        tokio::time::sleep(Duration::from_millis(700)).await;
        let started = std::iter::from_fn(|| rx.try_recv().ok())
            .filter(|i| matches!(i, Item::Event(Event::RecordingStarted)))
            .count();
        assert_eq!(started, 0, "only one recording started");
        r.finish();
        let cmd = loop {
            match tokio::time::timeout(Duration::from_secs(10), rx.recv())
                .await
                .unwrap()
            {
                Some(Item::Command(c)) => break c,
                _ => continue,
            }
        };
        assert!(matches!(cmd, Command::SendVoice { room, .. } if room == rid()));
    }

    impl AudioBackend for Mic {
        fn inputs(&self) -> Vec<String> {
            Vec::new()
        }
        fn outputs(&self) -> Vec<String> {
            Vec::new()
        }
        fn source(&self, _: Option<&str>) -> Result<Box<dyn AudioSource>, String> {
            self.0
                .map(|hz| Box::new(ToneSource::new(hz)) as Box<dyn AudioSource>)
                .ok_or_else(|| "no device".to_owned())
        }
        fn sink(&self, _: Option<&str>) -> Result<Box<dyn AudioSink>, String> {
            Ok(Box::new(RecordingSink::new()))
        }
    }

    fn recorder(mic: Option<f32>) -> (Recorder, tokio::sync::mpsc::UnboundedReceiver<Item>) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        (Recorder::new(Arc::new(Mic(mic)), tx), rx)
    }

    fn rid() -> RoomId {
        RoomId::new("!r:x").unwrap()
    }

    #[tokio::test]
    async fn a_recording_is_encoded_and_handed_to_core_as_send_voice() {
        let (r, mut rx) = recorder(Some(440.0));
        r.start(rid(), None);
        assert!(matches!(
            rx.recv().await,
            Some(Item::Event(Event::RecordingStarted))
        ));
        // Wait for a few progress reports: about 300 ms.
        let mut reports = 0;
        while reports < 3 {
            if let Some(Item::Event(Event::RecordingProgress { .. })) = rx.recv().await {
                reports += 1;
            }
        }
        assert!(r.level().unwrap() > 50);
        r.finish();
        assert_eq!(r.level(), None);
        let cmd = loop {
            match tokio::time::timeout(Duration::from_secs(10), rx.recv())
                .await
                .unwrap()
            {
                Some(Item::Command(c)) => break c,
                _ => continue,
            }
        };
        let Command::SendVoice {
            room,
            ogg,
            duration_ms,
            waveform,
            thread,
        } = cmd
        else {
            panic!("{cmd:?}");
        };
        assert_eq!(room, rid());
        assert_eq!(thread, None);
        assert!(duration_ms >= 300, "{duration_ms}");
        assert!(!waveform.is_empty() && waveform.len() <= 100);
        let pcm = gacast_media::decode(ogg, Some("audio/ogg")).unwrap();
        assert!(pcm.duration_ms().abs_diff(duration_ms) <= 20);
    }

    #[tokio::test]
    async fn a_recording_in_a_thread_goes_to_that_thread() {
        let (r, mut rx) = recorder(Some(440.0));
        let root = gacast_core::EventId::new("$root:x").unwrap();
        r.start_in(rid(), Some(root.clone()), None);
        assert!(matches!(
            rx.recv().await,
            Some(Item::Event(Event::RecordingStarted))
        ));
        // Something recorded, so there is a message to send.
        while !matches!(
            rx.recv().await,
            Some(Item::Event(Event::RecordingProgress { .. }))
        ) {}
        r.finish();
        let cmd = loop {
            match tokio::time::timeout(Duration::from_secs(10), rx.recv())
                .await
                .unwrap()
            {
                Some(Item::Command(c)) => break c,
                _ => continue,
            }
        };
        assert!(matches!(cmd, Command::SendVoice { thread: Some(t), .. } if t == root));
    }

    #[tokio::test]
    async fn no_microphone_reports_a_failed_recording() {
        let (r, mut rx) = recorder(None);
        r.start(rid(), Some("gone"));
        let Some(Item::Event(Event::RecordingFailed { error })) = rx.recv().await else {
            panic!("the recording fails");
        };
        assert_eq!(error.id(), "err.no_microphone");
        assert_eq!(r.level(), None);
    }

    #[tokio::test]
    async fn cancel_sends_nothing() {
        let (r, mut rx) = recorder(Some(440.0));
        r.start(rid(), None);
        r.cancel();
        r.finish();
        tokio::time::sleep(Duration::from_millis(200)).await;
        while let Ok(item) = rx.try_recv() {
            assert!(!matches!(item, Item::Command(_)));
        }
    }
}
