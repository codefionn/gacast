//! Videos of the timeline, made ready for the player.
//!
//! A downloaded video becomes a [`Film`]: the file served to FFmpeg on the loopback
//! interface, its sound decoded whole as an [`AudioClip`] (silence for a film without sound),
//! and its first frame in a [`FrameSlot`] the UI draws. The player then plays the sound like
//! any clip and starts a [`Projector`] that follows it into the same slot.
//!
//! gacast carries no video codec. The FFmpeg is the user's own, found on every use, so one
//! installed while the app runs is picked up by the next Play.

use std::sync::Arc;

use gacast_core::{AudioClip, Message, VideoFile};
use gacast_media::film::{Ffmpeg, FilmError, FilmInfo, MAX_FILM_MS, Projector, Served, serve};
use gacast_media::{FrameSlot, PlayClock, VideoFrame};

/// A video ready to play.
pub(crate) struct Film {
    ffmpeg: Ffmpeg,
    served: Served,
    info: FilmInfo,
    pub(crate) clip: AudioClip,
    pub(crate) poster: VideoFrame,
    /// Where its pictures go. The UI reads it as the film's picture.
    pub(crate) slot: FrameSlot,
    /// The size of the file, for the cache.
    pub(crate) bytes: usize,
}

impl Film {
    /// Shows the film in its slot at the place `clock` says, until the projector is dropped
    /// or the clock's playback ends. A film that ends or stops shows its first frame again.
    pub(crate) fn project(&self, clock: PlayClock) -> Projector {
        Projector::start(
            self.ffmpeg.clone(),
            self.served.url().to_owned(),
            self.info.fps,
            clock,
            self.slot.clone(),
            Some(self.poster.clone()),
        )
    }
}

/// What the user reads when a film does not play.
fn message(e: &FilmError) -> Message {
    match e {
        FilmError::Missing => Message::new("err.video_ffmpeg_missing"),
        FilmError::Codec(why) => Message::new("err.video_decode").with("error", why.clone()),
        FilmError::NoVideo => Message::new("err.video_no_picture"),
        FilmError::NoAudio => Message::new("err.audio_decode"),
        FilmError::TooLong => {
            Message::new("err.video_too_long").with("minutes", (MAX_FILM_MS / 60_000).to_string())
        }
        FilmError::Io(why) => Message::new("err.video_ffmpeg").with("error", why.clone()),
    }
}

/// Serves `file`, reads it with the user's FFmpeg, decodes its sound and its first frame.
/// Blocks for as long as FFmpeg takes, so it runs on a blocking thread.
pub(crate) fn prepare(file: &VideoFile) -> Result<Film, Message> {
    let ffmpeg = Ffmpeg::system().ok_or_else(|| message(&FilmError::Missing))?;
    let served = serve(file.bytes.clone())
        .map_err(|e| Message::new("err.video_ffmpeg").with("error", e.to_string()))?;
    let info = ffmpeg.probe(served.url()).map_err(|e| message(&e))?;
    if !info.has_video {
        return Err(message(&FilmError::NoVideo));
    }
    // The picture first: a codec FFmpeg lacks fails before the sound is decoded.
    let poster = ffmpeg.poster(served.url()).map_err(|e| message(&e))?;
    let samples = ffmpeg
        .soundtrack(served.url(), &info)
        .map_err(|e| message(&e))?;
    let slot = FrameSlot::new();
    slot.push(poster.clone());
    Ok(Film {
        ffmpeg,
        served,
        info,
        clip: AudioClip {
            samples: Arc::from(samples),
        },
        poster,
        slot,
        bytes: file.bytes.len(),
    })
}
