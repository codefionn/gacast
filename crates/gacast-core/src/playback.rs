//! Audio clips and videos in the timeline: which one plays, where it is, and which ones
//! failed.
//!
//! A pure state machine. Core holds no samples and no clock. The app's player reports when
//! a clip started, where it is and when it ended, and this module follows. Only one clip is
//! active at a time: playing another one replaces it. A video is a clip too: its sound sets
//! the clock and its picture follows.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::id::RoomId;
use crate::message::Message;
use crate::model::{MediaId, TimelineId};

/// A decoded clip: 48 kHz mono samples. Shared, so passing it on copies nothing.
#[derive(Clone, PartialEq, Eq)]
pub struct AudioClip {
    pub samples: Arc<[i16]>,
}

/// A downloaded video file, decrypted, as the sender uploaded it. Shared, so passing it on
/// copies nothing.
#[derive(Clone, PartialEq, Eq)]
pub struct VideoFile {
    pub bytes: Arc<[u8]>,
}

impl std::fmt::Debug for VideoFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoFile")
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

/// The message id of a clip that failed because the speakers did not open.
pub const OUTPUT_FAILED: &str = "err.audio_output";

/// Samples per second of an [`AudioClip`].
pub const CLIP_RATE: u64 = 48_000;

impl AudioClip {
    #[must_use]
    pub fn duration_ms(&self) -> u64 {
        self.samples.len() as u64 * 1000 / CLIP_RATE
    }
}

impl std::fmt::Debug for AudioClip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioClip")
            .field("samples", &self.samples.len())
            .finish()
    }
}

/// What the active clip is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipPhase {
    /// Downloading and decoding before it plays.
    Loading,
    Playing,
    Paused,
}

/// The clip the user played last, until it ends or another room opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveClip {
    pub room: RoomId,
    pub item: TimelineId,
    pub media: MediaId,
    pub phase: ClipPhase,
    /// Milliseconds from the start.
    pub position_ms: u64,
    /// From the event, or from the decoded file once it is known.
    pub duration_ms: Option<u64>,
}

/// What the app's player must do after a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerOrder {
    /// Play `media` from `from_ms`, loading it first when the player does not have it.
    Start {
        media: MediaId,
        from_ms: u64,
    },
    Pause,
    Seek(u64),
    Stop,
}

/// The audio of the open room.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Playback {
    pub clip: Option<ActiveClip>,
    /// Clips that did not decode or play, with why. They show the download row instead.
    pub failed: BTreeMap<MediaId, Message>,
    /// The sound of videos is off, while the app runs.
    pub video_muted: bool,
}

impl Playback {
    /// The active clip if it is `item`.
    #[must_use]
    pub fn clip_of(&self, item: &TimelineId) -> Option<&ActiveClip> {
        self.clip.as_ref().filter(|c| c.item == *item)
    }

    /// Play pressed on `item`: resumes it when it is the paused clip, else starts it from
    /// the beginning and replaces any other clip.
    pub fn play(
        &mut self,
        room: &RoomId,
        item: &TimelineId,
        media: &MediaId,
        duration_ms: Option<u64>,
    ) -> Option<PlayerOrder> {
        if self.failed.contains_key(media) {
            return None;
        }
        if let Some(c) = self.clip.as_mut().filter(|c| c.item == *item) {
            return match c.phase {
                ClipPhase::Paused => {
                    c.phase = ClipPhase::Playing;
                    Some(PlayerOrder::Start {
                        media: c.media.clone(),
                        from_ms: c.position_ms,
                    })
                }
                ClipPhase::Loading | ClipPhase::Playing => None,
            };
        }
        self.clip = Some(ActiveClip {
            room: room.clone(),
            item: item.clone(),
            media: media.clone(),
            phase: ClipPhase::Loading,
            position_ms: 0,
            duration_ms,
        });
        Some(PlayerOrder::Start {
            media: media.clone(),
            from_ms: 0,
        })
    }

    /// Pause pressed: holds the clip where it is, even while it still loads.
    pub fn pause(&mut self) -> Option<PlayerOrder> {
        let c = self.clip.as_mut()?;
        match c.phase {
            ClipPhase::Playing | ClipPhase::Loading => {
                c.phase = ClipPhase::Paused;
                Some(PlayerOrder::Pause)
            }
            ClipPhase::Paused => None,
        }
    }

    /// The seek bar of `item` moved to `ms`. Only the active clip seeks; the value is kept
    /// inside its length.
    pub fn seek(&mut self, item: &TimelineId, ms: u64) -> Option<PlayerOrder> {
        let c = self.clip.as_mut().filter(|c| c.item == *item)?;
        let ms = c.duration_ms.map_or(ms, |d| ms.min(d));
        c.position_ms = ms;
        Some(PlayerOrder::Seek(ms))
    }

    /// Stops and forgets the active clip.
    pub fn stop(&mut self) -> Option<PlayerOrder> {
        self.clip.take().map(|_| PlayerOrder::Stop)
    }

    /// Forgets the clips that failed because the speakers did not open, and returns them.
    /// Another output device, or the next Play, tries the speakers again. A clip that did not
    /// decode stays failed.
    pub fn clear_output_failures(&mut self) -> Vec<MediaId> {
        let gone: Vec<MediaId> = self
            .failed
            .iter()
            .filter(|(_, why)| why.id() == OUTPUT_FAILED)
            .map(|(m, _)| m.clone())
            .collect();
        for m in &gone {
            self.failed.remove(m);
        }
        gone
    }

    /// Another room opened: its clips start fresh.
    pub fn leave_room(&mut self) -> Option<PlayerOrder> {
        self.failed.clear();
        self.stop()
    }

    /// The player started `media`, which lasts `duration_ms`. Returns whether anything
    /// changed.
    pub fn started(&mut self, media: &MediaId, duration_ms: u64) -> bool {
        let Some(c) = self.clip.as_mut().filter(|c| c.media == *media) else {
            return false;
        };
        c.duration_ms = Some(duration_ms);
        if c.phase == ClipPhase::Loading {
            c.phase = ClipPhase::Playing;
        }
        true
    }

    /// The player says `media` is at `ms`. Only a playing clip moves: a report that was on
    /// its way when the user paused does not.
    pub fn progress(&mut self, media: &MediaId, ms: u64) -> bool {
        match self.clip.as_mut() {
            Some(c) if c.media == *media && c.phase == ClipPhase::Playing => {
                c.position_ms = c.duration_ms.map_or(ms, |d| ms.min(d));
                true
            }
            _ => false,
        }
    }

    /// `media` played to its end, or stopped with `error`. A clip that ended goes back to
    /// idle; one that failed shows its error.
    pub fn ended(&mut self, media: &MediaId, error: Option<Message>) -> bool {
        let active = self.clip.as_ref().is_some_and(|c| c.media == *media);
        if active {
            self.clip = None;
        }
        // A clip that failed after another one started still shows its error.
        let failed = error.is_some();
        if let Some(why) = error {
            self.failed.insert(media.clone(), why);
        }
        active || failed
    }
}
