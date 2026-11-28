//! The voice message the composer records: for which room, how long it is, and whether the
//! microphone failed.
//!
//! A pure state machine. Core holds no samples and no clock. The app's recorder reports when
//! it started, how long the recording is and when it hit the maximum length; this module
//! follows. Cancel, a room switch and sign-out drop the recording.

use crate::id::RoomId;
use crate::message::Message;

/// The longest voice message: 15 minutes. The recorder stops by itself there.
pub const MAX_RECORDING_MS: u64 = 15 * 60 * 1000;

/// What the recording is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordPhase {
    /// The microphone is being opened.
    Starting,
    Recording,
    /// The maximum length was reached. Send or Cancel is left.
    Full,
    /// The microphone could not be opened. Cancel dismisses it.
    Failed(Message),
}

/// The composer's recording in the open room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceRecording {
    pub room: RoomId,
    /// The root of the open thread whose composer records it; `None` for the room's.
    pub thread: Option<crate::EventId>,
    pub phase: RecordPhase,
    /// Milliseconds recorded.
    pub elapsed_ms: u64,
}

impl VoiceRecording {
    #[must_use]
    pub fn new(room: RoomId) -> Self {
        Self {
            room,
            thread: None,
            phase: RecordPhase::Starting,
            elapsed_ms: 0,
        }
    }

    /// The same recording, made in the composer of the open thread `root`.
    #[must_use]
    pub fn in_thread(mut self, root: Option<crate::EventId>) -> Self {
        self.thread = root;
        self
    }

    /// Whether samples are coming in or are kept: Send has something to send.
    #[must_use]
    pub fn can_send(&self) -> bool {
        matches!(self.phase, RecordPhase::Recording | RecordPhase::Full)
    }

    /// Follows a report from the recorder. Returns whether anything changed.
    pub fn started(&mut self) -> bool {
        if self.phase != RecordPhase::Starting {
            return false;
        }
        self.phase = RecordPhase::Recording;
        true
    }

    pub fn progress(&mut self, elapsed_ms: u64) -> bool {
        if !matches!(self.phase, RecordPhase::Starting | RecordPhase::Recording) {
            return false;
        }
        let changed = self.elapsed_ms != elapsed_ms || self.phase == RecordPhase::Starting;
        self.phase = RecordPhase::Recording;
        self.elapsed_ms = elapsed_ms;
        changed
    }

    pub fn full(&mut self, elapsed_ms: u64) -> bool {
        if !matches!(self.phase, RecordPhase::Starting | RecordPhase::Recording) {
            return false;
        }
        self.phase = RecordPhase::Full;
        self.elapsed_ms = elapsed_ms;
        true
    }

    pub fn failed(&mut self, error: Message) -> bool {
        self.phase = RecordPhase::Failed(error);
        true
    }
}

/// Elapsed time as the bar shows it: `m:ss`.
#[must_use]
pub fn elapsed_label(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}
