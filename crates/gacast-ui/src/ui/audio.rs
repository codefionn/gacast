//! Audio clips of the open room: play, pause and seek, and what their rows show.

use gacast_core::{
    ActiveClip, AudioAttachment, Command, MediaId, Message, TimelineId, WAVEFORM_MAX,
};

use super::Ui;

/// The ends of the seek bar: it runs over the share of the clip played.
pub(crate) const SEEK_START: f32 = 0.0;
pub(crate) const SEEK_END: f32 = 1.0;

/// One bar of a voice message's waveform: its height as a share of the tallest, and whether
/// the clip has played past it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WaveBar {
    pub(crate) height: f32,
    pub(crate) played: bool,
}

/// The waveform in `bars` bars, each the loudest value of its stretch, with the bars up to
/// `played` (a share of the clip) marked.
pub(crate) fn wave_bars(waveform: &[u16], bars: usize, played: f32) -> Vec<WaveBar> {
    if waveform.is_empty() || bars == 0 {
        return Vec::new();
    }
    (0..bars)
        .map(|i| {
            let from = i * waveform.len() / bars;
            let to = ((i + 1) * waveform.len() / bars).max(from + 1);
            let loudest = waveform[from..to.min(waveform.len())]
                .iter()
                .copied()
                .max()
                .unwrap_or(0);
            WaveBar {
                height: f32::from(loudest.min(WAVEFORM_MAX)) / f32::from(WAVEFORM_MAX),
                played: bar_played(i, bars, played),
            }
        })
        .collect()
}

/// Whether the clip has played past bar `i` of `bars`, at `played` (a share of the clip).
pub(crate) fn bar_played(i: usize, bars: usize, played: f32) -> bool {
    (i as f32 + 0.5) / bars as f32 <= played
}

impl Ui {
    /// Core reported on the clip `media`. A position report of the clip whose row shows its
    /// phase only moves the position signal; anything else builds the rows of `media` again.
    pub(crate) fn playback_changed(&self, media: &MediaId) {
        let clip = self.with_state(|s| s.playback.clip.clone());
        self.sync_clip_position();
        let shape = clip
            .as_ref()
            .map(|c| (c.item.clone(), c.phase, c.duration_ms));
        let same = clip.as_ref().is_some_and(|c| c.media == *media)
            && *self.inner.clip_shape.borrow() == shape;
        if !same {
            *self.inner.clip_shape.borrow_mut() = shape;
            self.refresh_media_rows(media);
        }
    }

    /// Puts the active clip's position into its signal.
    fn sync_clip_position(&self) {
        let at = self.with_state(|s| s.playback.clip.as_ref().map(|c| c.position_ms));
        if let Some(at) = at
            && self.inner.sig.clip_position.peek(|v| *v) != at
        {
            self.inner.sig.clip_position.set(at);
        }
    }

    /// The clip of the message `id` when it is the one playing, paused or loading.
    #[must_use]
    pub fn audio_clip(&self, id: &TimelineId) -> Option<ActiveClip> {
        self.with_state(|s| s.playback.clip_of(id).cloned())
    }

    /// Whether the sound of videos is off.
    #[must_use]
    pub fn video_muted(&self) -> bool {
        self.with_state(|s| s.playback.video_muted)
    }

    /// Turns the sound of videos off or on, at once for the one that plays. The rows of the
    /// video that plays show the new state.
    pub fn set_video_muted(&self, muted: bool) {
        let item = self.with_state(|s| s.playback.clip.as_ref().map(|c| c.item.clone()));
        self.dispatch(Command::SetVideoMuted(muted));
        if let Some(item) = item {
            self.refresh_message(&item);
        }
    }

    /// Why the clip `media` did not play, when it did not.
    #[must_use]
    pub fn audio_failed(&self, media: &MediaId) -> Option<Message> {
        self.with_state(|s| s.playback.failed.get(media).cloned())
    }

    /// Plays the clip of the message `id`, or resumes it. The clip that played before stops.
    pub fn play_audio(&self, id: &TimelineId) {
        let Some(room) = self.open_room() else { return };
        let before = self.with_state(|s| s.playback.clip.as_ref().map(|c| c.item.clone()));
        self.dispatch(Command::PlayAudio {
            room,
            item: id.clone(),
        });
        if let Some(before) = before.filter(|b| b != id) {
            self.refresh_message(&before);
        }
        self.sync_clip_position();
        self.refresh_message(id);
    }

    /// Pauses the clip that plays.
    pub fn pause_audio(&self) {
        let item = self.with_state(|s| s.playback.clip.as_ref().map(|c| c.item.clone()));
        self.dispatch(Command::PauseAudio);
        if let Some(item) = item {
            self.refresh_message(&item);
        }
    }

    /// Moves the clip of the message `id` to `share` of its length. A clip that is not the
    /// active one starts there. The row follows through the position signal, so the slider
    /// keeps the keyboard.
    pub fn seek_audio(&self, id: &TimelineId, share: f32) {
        if self.audio_clip(id).is_none() {
            self.play_audio(id);
        }
        let Some(duration) = self.audio_clip(id).and_then(|c| c.duration_ms) else {
            return;
        };
        let share = share.clamp(SEEK_START, SEEK_END);
        self.dispatch(Command::SeekAudio {
            item: id.clone(),
            position_ms: (duration as f32 * share) as u64,
        });
        self.sync_clip_position();
    }

    /// The room list's and the pinned bar's line for an audio clip.
    pub(crate) fn audio_preview(&self, audio: &AudioAttachment) -> String {
        if audio.voice {
            self.t("rooms.preview.voice")
        } else {
            self.f("rooms.preview.audio", &[("name", &audio.file.name)])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_take_the_loudest_of_their_stretch() {
        let bars = wave_bars(&[0, 1024, 512, 256], 2, 0.5);
        assert_eq!(
            bars,
            vec![
                WaveBar {
                    height: 1.0,
                    played: true
                },
                WaveBar {
                    height: 0.5,
                    played: false
                },
            ]
        );
    }

    #[test]
    fn a_short_waveform_spreads_over_the_bars() {
        let bars = wave_bars(&[1024], 3, 0.0);
        assert_eq!(bars.len(), 3);
        assert!(bars.iter().all(|b| b.height == 1.0 && !b.played));
        assert!(wave_bars(&[], 3, 0.0).is_empty());
    }
}
