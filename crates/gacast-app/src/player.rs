//! The audio clip and video player of the timeline: one at a time, through the chosen
//! speakers.
//!
//! Core decides what plays and sends `StartAudio` or `StartVideo`, `PauseAudio`, `SeekAudio`
//! and `StopAudio`. The player keeps the last few decoded clips, asks the adapter for one it
//! does not have (`LoadAudio`, `LoadVideo`), and plays it on a thread of its own through
//! gacast-media. It reports back to core with `AudioStarted`, `AudioProgress` and `AudioEnded`.
//!
//! A video is a clip whose sound comes from a [`Film`]: the player plays that sound like any
//! clip and starts the film's projector on the playback's clock, so the picture follows
//! pause, seek and the end of the sound. The film's pictures go to [`VideoFrames`] under its
//! media id. Nothing here blocks the UI
//! or the engine's command loop: the speakers open on a blocking thread, without the
//! player's lock.
//!
//! Every clip that begins, and every stop, moves a generation counter on. Speakers that
//! finish opening after a stop or after another clip began find the counter moved and are
//! closed again: the later command wins.
//!
//! Picking other speakers while a clip plays or is paused opens them on a blocking thread and
//! moves the clip over between two frames, through a [`DeviceSwitch`]. Speakers that will
//! not open leave the clip on the old ones.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use gacast_core::{AudioClip, Command, Event, MediaId, Message, RoomId, VideoFile};
use gacast_media::film::Projector;
use gacast_media::{
    AudioSink, DeviceSwitch, Level, LeveledSink, Playback, PlayerEvent, SwitchedSink,
};
use tokio::sync::mpsc::UnboundedSender;

use crate::bridge::Item;
use crate::calls::AudioBackend;
use crate::film::Film;
use crate::video::VideoFrames;

/// Decoded clips kept at most, newest last.
const CACHE_CLIPS: usize = 4;
/// Samples the kept clips hold together at most: about three minutes, 16 MB. The newest
/// clip stays even when it alone is longer. A voice message of a minute is about 5.5 MB.
const CACHE_SAMPLES: usize = 48_000 * 180;
/// Films kept ready at most, newest last. Each holds its file and its decoded sound.
const CACHE_FILMS: usize = 2;
/// Bytes the kept films' files hold together at most. The newest film stays even when it
/// alone is larger.
const CACHE_FILM_BYTES: usize = 512 << 20;

/// What core last asked for.
struct Want {
    media: MediaId,
    from_ms: u64,
    playing: bool,
}

#[derive(Default)]
struct State {
    cache: Vec<(MediaId, AudioClip)>,
    /// Videos ready to play, newest last.
    films: Vec<(MediaId, Arc<Film>)>,
    loading: HashSet<MediaId>,
    want: Option<Want>,
    playing: Option<(MediaId, Playback)>,
    /// Hands the clip that plays other speakers.
    switch: Option<DeviceSwitch<dyn AudioSink>>,
    /// Moves on with every clip that begins and every stop.
    generation: u64,
    /// Moves on with every pick of speakers while a clip plays, so the latest pick wins.
    output_pick: u64,
    /// The clip whose speakers are being opened.
    opening: Option<MediaId>,
    /// Shows the picture of the video that plays.
    projector: Option<Projector>,
}

impl State {
    fn cached(&self, media: &MediaId) -> Option<&AudioClip> {
        self.cache
            .iter()
            .find(|(m, _)| m == media)
            .map(|(_, c)| c)
            .or_else(|| self.film(media).map(|f| &f.clip))
    }

    fn film(&self, media: &MediaId) -> Option<&Arc<Film>> {
        self.films.iter().find(|(m, _)| m == media).map(|(_, f)| f)
    }

    /// Keeps `film` as the newest, then drops the oldest until the cache fits. A dropped film
    /// stops being served, and its picture goes from `frames`.
    fn keep_film(&mut self, media: MediaId, film: Arc<Film>, frames: &VideoFrames) {
        self.films.retain(|(m, _)| *m != media);
        frames.set_clip(&media, film.slot.clone());
        self.films.push((media, film));
        let mut bytes: usize = self.films.iter().map(|(_, f)| f.bytes).sum();
        while self.films.len() > 1 && (self.films.len() > CACHE_FILMS || bytes > CACHE_FILM_BYTES) {
            let (old, film) = self.films.remove(0);
            bytes -= film.bytes;
            frames.remove_clip(&old);
        }
    }

    /// Keeps `clip` as the newest, then drops the oldest until the cache fits.
    fn keep(&mut self, media: MediaId, clip: AudioClip) {
        self.cache.retain(|(m, _)| *m != media);
        self.cache.push((media, clip));
        let mut samples: usize = self.cache.iter().map(|(_, c)| c.samples.len()).sum();
        while self.cache.len() > 1 && (self.cache.len() > CACHE_CLIPS || samples > CACHE_SAMPLES) {
            let (_, old) = self.cache.remove(0);
            samples -= old.samples.len();
        }
    }

    /// Ends what plays and what opens. Returns the new generation.
    fn next_generation(&mut self) -> u64 {
        self.generation += 1;
        self.playing = None;
        self.switch = None;
        self.opening = None;
        self.projector = None;
        self.generation
    }
}

/// Clones share one player.
#[derive(Clone)]
pub(crate) struct Player {
    backend: Arc<dyn AudioBackend>,
    queue: UnboundedSender<Item>,
    state: Arc<Mutex<State>>,
    /// The speakers' level, shared with the clip that plays.
    level: Level,
    /// The level of a video's sound: 0 while videos are muted, else 100. Shared with the
    /// video that plays, so a mute takes at once.
    video_level: Level,
    /// Where the pictures of videos go.
    frames: VideoFrames,
}

fn lock(state: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|p| p.into_inner())
}

impl Player {
    pub(crate) fn new(
        backend: Arc<dyn AudioBackend>,
        queue: UnboundedSender<Item>,
        frames: VideoFrames,
    ) -> Self {
        Self {
            backend,
            queue,
            state: Arc::new(Mutex::new(State::default())),
            level: Level::default(),
            video_level: Level::default(),
            frames,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        lock(&self.state)
    }

    fn send(&self, event: Event) {
        let _ = self.queue.send(Item::Event(event));
    }

    /// Plays `media` from `from_ms` through `output`. Returns the command for the adapter when
    /// the clip, or the `video`, must be loaded first.
    pub(crate) fn start(
        &self,
        room: RoomId,
        media: MediaId,
        from_ms: u64,
        output: Option<&str>,
        video: bool,
    ) -> Option<Command> {
        let mut s = self.lock();
        s.want = Some(Want {
            media: media.clone(),
            from_ms,
            playing: true,
        });
        // The paused clip plays on from where core says.
        if let Some((m, p)) = &s.playing
            && *m == media
            && !p.is_finished()
        {
            p.seek(from_ms);
            p.resume();
            // Another item can share this clip (a forward reuses the mxc). Core may have
            // started that item afresh and waits for AudioStarted; on a plain resume it is
            // harmless.
            if let Some(duration_ms) = s.cached(&media).map(AudioClip::duration_ms) {
                self.send(Event::AudioStarted { media, duration_ms });
            }
            return None;
        }
        // Its speakers are opening: it plays from where `want` says once they are.
        if s.opening.as_ref() == Some(&media) {
            return None;
        }
        if let Some(clip) = s.cached(&media).cloned() {
            self.begin(&mut s, media, clip, output);
            return None;
        }
        s.next_generation();
        if !s.loading.insert(media.clone()) {
            return None;
        }
        Some(if video {
            Command::LoadVideo { room, media }
        } else {
            Command::LoadAudio { room, media }
        })
    }

    /// The adapter decoded `media`. It plays if core still wants it.
    pub(crate) fn loaded(&self, media: MediaId, clip: AudioClip, output: Option<&str>) {
        let mut s = self.lock();
        s.loading.remove(&media);
        s.keep(media.clone(), clip.clone());
        if !s
            .want
            .as_ref()
            .is_some_and(|w| w.media == media && w.playing)
        {
            return;
        }
        self.begin(&mut s, media, clip, output);
    }

    /// The adapter fetched the video `media`. FFmpeg reads it on a blocking thread; it plays
    /// if core still wants it then. A film FFmpeg cannot read ends with why.
    pub(crate) fn loaded_video(&self, media: MediaId, file: VideoFile, output: Option<String>) {
        let me = self.clone();
        tokio::task::spawn_blocking(move || {
            let film = crate::film::prepare(&file);
            let mut s = me.lock();
            s.loading.remove(&media);
            let film = match film {
                Ok(film) => Arc::new(film),
                Err(why) => {
                    tracing::info!("the video does not play: {why:?}");
                    if s.want.as_ref().is_some_and(|w| w.media == media) {
                        s.want = None;
                    }
                    me.send(Event::AudioEnded {
                        media,
                        error: Some(why),
                    });
                    return;
                }
            };
            let clip = film.clip.clone();
            s.keep_film(media.clone(), film, &me.frames);
            if s.want
                .as_ref()
                .is_some_and(|w| w.media == media && w.playing)
            {
                me.begin(&mut s, media, clip, output.as_deref());
            }
        });
    }

    /// The adapter could not load `media`. Core shows why.
    pub(crate) fn failed(&self, media: &MediaId) {
        let mut s = self.lock();
        s.loading.remove(media);
        if s.want.as_ref().is_some_and(|w| w.media == *media) {
            s.want = None;
        }
    }

    pub(crate) fn pause(&self) {
        let mut s = self.lock();
        if let Some(w) = &mut s.want {
            w.playing = false;
        }
        if let Some((_, p)) = &s.playing {
            p.pause();
        }
    }

    pub(crate) fn seek(&self, ms: u64) {
        let mut s = self.lock();
        if let Some(w) = &mut s.want {
            w.from_ms = ms;
        }
        if let Some((_, p)) = &s.playing {
            p.seek(ms);
        }
    }

    /// Ends the clip: another room opened, or core stopped it. Speakers still opening are
    /// closed when they are ready.
    pub(crate) fn stop(&self) {
        let mut s = self.lock();
        s.want = None;
        s.next_generation();
    }

    /// Stops playback and drops all cached media, including loopback HTTP video servers, so
    /// decrypted media is neither playing nor served on localhost while the app is locked.
    pub(crate) fn clear_for_lock(&self) {
        let mut s = self.lock();
        s.want = None;
        s.next_generation();
        for (media, _) in s.films.drain(..) {
            self.frames.remove_clip(&media);
        }
        s.cache.clear();
    }

    /// The speakers' level in percent. Applies at once to the clip that plays.
    pub(crate) fn set_level(&self, percent: u16) {
        self.level.set(percent);
    }

    /// Mutes or unmutes the sound of videos, at once for the one that plays. Other clips keep
    /// their sound.
    pub(crate) fn set_video_muted(&self, muted: bool) {
        self.video_level.set(if muted { 0 } else { 100 });
    }

    /// Plays a call's `sound` once through the speakers `output` at the speakers' level,
    /// beside whatever clip plays.
    pub(crate) fn chime(&self, sound: gacast_core::CallSound, output: Option<String>) {
        crate::chimes::play(self.backend.clone(), self.level.clone(), sound, output);
    }

    /// Moves the clip that plays, or is paused, over to the speakers `output`, or the default
    /// ones for `None`. Without one nothing happens: the next clip opens the chosen speakers.
    pub(crate) fn set_output(&self, output: Option<&str>) {
        let (generation, pick) = {
            let mut s = self.lock();
            if s.switch.is_none() {
                return;
            }
            s.output_pick += 1;
            (s.generation, s.output_pick)
        };
        let (backend, state) = (self.backend.clone(), self.state.clone());
        let output = output.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            let sink = match backend.sink(output.as_deref()) {
                Ok(sink) => sink,
                Err(e) => {
                    return tracing::warn!(
                        "the new speakers did not open, the clip plays on the old: {e}"
                    );
                }
            };
            let stale = {
                let s = lock(&state);
                match &s.switch {
                    Some(switch) if s.generation == generation && s.output_pick == pick => {
                        switch.set(sink)
                    }
                    _ => Some(sink),
                }
            };
            drop(stale);
        });
    }

    /// Opens the speakers for `media` on a blocking thread, then plays it from where core
    /// wants it, unless a later command moved the generation on.
    fn begin(&self, s: &mut State, media: MediaId, clip: AudioClip, output: Option<&str>) {
        let generation = s.next_generation();
        s.opening = Some(media.clone());
        let (backend, queue, state) =
            (self.backend.clone(), self.queue.clone(), self.state.clone());
        let level = self.level.clone();
        let video_level = self.video_level.clone();
        let output = output.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            let sink = backend.sink(output.as_deref());
            let mut s = lock(&state);
            if s.generation != generation {
                drop(s);
                drop(sink);
                return;
            }
            s.opening = None;
            let send = |event| {
                let _ = queue.send(Item::Event(event));
            };
            let sink = match sink {
                Ok(sink) => sink,
                Err(e) => {
                    tracing::warn!("no speakers for the audio clip: {e}");
                    s.want = None;
                    send(Event::AudioEnded {
                        media,
                        error: Some(Message::with_error(gacast_core::OUTPUT_FAILED, e)),
                    });
                    return;
                }
            };
            // Paused while the speakers opened: Play begins it again.
            let from_ms = match &s.want {
                Some(w) if w.media == media && w.playing => w.from_ms,
                _ => return,
            };
            let reports = queue.clone();
            let m = media.clone();
            let film = s.film(&media).cloned();
            let switch = DeviceSwitch::new();
            let sink = Box::new(SwitchedSink::new(sink, switch.clone()));
            let sink = Box::new(LeveledSink::new(sink, level));
            // A video's sound follows the mute; a voice message or clip does not.
            let sink: Box<dyn AudioSink> = if film.is_some() {
                Box::new(LeveledSink::new(sink, video_level))
            } else {
                sink
            };
            let playback = Playback::start(clip.samples.clone(), from_ms, sink, move |e| {
                let event = match e {
                    PlayerEvent::Progress(position_ms) => Event::AudioProgress {
                        media: m.clone(),
                        position_ms,
                    },
                    PlayerEvent::Ended => Event::AudioEnded {
                        media: m.clone(),
                        error: None,
                    },
                };
                let _ = reports.send(Item::Event(event));
            });
            s.projector = film.map(|f| f.project(playback.clock()));
            s.playing = Some((media.clone(), playback));
            s.switch = Some(switch);
            // Sent under the lock, so it reaches the queue before any progress report.
            send(Event::AudioStarted {
                media,
                duration_ms: clip.duration_ms(),
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::NoAudio;
    use std::time::Duration;

    use gacast_media::{AudioSink, AudioSource, RecordingSink};
    use tokio::sync::mpsc::UnboundedReceiver;

    fn clip(ms: u64) -> AudioClip {
        AudioClip {
            samples: (0..ms * 48)
                .map(|i| ((i as f32 * 0.0576).sin() * 9000.0) as i16)
                .collect(),
        }
    }

    fn events(rx: &mut UnboundedReceiver<Item>) -> Vec<Event> {
        let mut out = vec![];
        while let Ok(Item::Event(e)) = rx.try_recv() {
            out.push(e);
        }
        out
    }

    /// Waits for the first event `pick` takes. Panics after five seconds.
    async fn until(rx: &mut UnboundedReceiver<Item>, pick: impl Fn(&Event) -> bool) -> Event {
        loop {
            match tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
                Ok(Some(Item::Event(e))) if pick(&e) => return e,
                Ok(Some(_)) => {}
                Ok(None) => panic!("the queue closed"),
                Err(_) => panic!("no such event in five seconds"),
            }
        }
    }

    fn started(e: &Event) -> bool {
        matches!(e, Event::AudioStarted { .. })
    }

    /// Speakers that take a while to open, like a Bluetooth headset waking up.
    struct SlowSpeakers(RecordingSink);

    impl AudioBackend for SlowSpeakers {
        fn inputs(&self) -> Vec<String> {
            Vec::new()
        }
        fn outputs(&self) -> Vec<String> {
            Vec::new()
        }
        fn source(&self, _: Option<&str>) -> Result<Box<dyn AudioSource>, String> {
            Err("no microphone".into())
        }
        fn sink(&self, _: Option<&str>) -> Result<Box<dyn AudioSink>, String> {
            std::thread::sleep(Duration::from_millis(400));
            Ok(Box::new(self.0.clone()))
        }
    }

    #[tokio::test]
    async fn a_clip_loads_once_then_plays_into_the_speakers() {
        let speakers = NoAudio::default();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let p = Player::new(Arc::new(speakers.clone()), tx, VideoFrames::default());
        let room = RoomId::new("!r:x").unwrap();
        let a = MediaId::new("mxc://x/a");
        assert_eq!(
            p.start(room.clone(), a.clone(), 0, None, false),
            Some(Command::LoadAudio {
                room: room.clone(),
                media: a.clone(),
            })
        );
        // Asked again while it loads: no second download.
        assert_eq!(p.start(room.clone(), a.clone(), 0, None, false), None);
        p.loaded(a.clone(), clip(300), None);
        assert_eq!(
            until(&mut rx, |_| true).await,
            Event::AudioStarted {
                media: a.clone(),
                duration_ms: 300,
            }
        );
        until(&mut rx, |e| matches!(e, Event::AudioProgress { .. })).await;
        assert_eq!(
            until(&mut rx, |e| matches!(e, Event::AudioEnded { .. })).await,
            Event::AudioEnded {
                media: a.clone(),
                error: None,
            }
        );
        assert!(speakers.0.hears(440.0));
        // Played again, it comes from the cache.
        assert_eq!(p.start(room, a, 0, None, false), None);
        until(&mut rx, started).await;
    }

    #[tokio::test]
    async fn a_clip_paused_while_loading_waits() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let p = Player::new(Arc::new(NoAudio::default()), tx, VideoFrames::default());
        let room = RoomId::new("!r:x").unwrap();
        let a = MediaId::new("mxc://x/a");
        p.start(room, a.clone(), 0, None, false);
        p.pause();
        p.loaded(a, clip(100), None);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(events(&mut rx).is_empty());
    }

    #[tokio::test]
    async fn a_second_clip_replaces_the_first() {
        let speakers = NoAudio::default();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let p = Player::new(Arc::new(speakers.clone()), tx, VideoFrames::default());
        let room = RoomId::new("!r:x").unwrap();
        let (a, b) = (MediaId::new("mxc://x/a"), MediaId::new("mxc://x/b"));
        p.start(room.clone(), a.clone(), 0, None, false);
        p.loaded(a, clip(5000), None);
        until(&mut rx, started).await;
        p.start(room.clone(), b.clone(), 0, None, false);
        p.loaded(b.clone(), clip(100), None);
        let mut ended = vec![until(&mut rx, |e| matches!(e, Event::AudioEnded { .. })).await];
        tokio::time::sleep(Duration::from_millis(200)).await;
        ended.extend(
            events(&mut rx)
                .into_iter()
                .filter(|e| matches!(e, Event::AudioEnded { .. })),
        );
        // Only the second clip ran to its end; the first was dropped.
        assert_eq!(
            ended,
            vec![Event::AudioEnded {
                media: b,
                error: None
            }]
        );
        p.stop();
    }

    #[tokio::test]
    async fn a_second_item_with_the_same_clip_reports_its_start() {
        // A forward in the same room shares the mxc of the clip it copies.
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let p = Player::new(Arc::new(NoAudio::default()), tx, VideoFrames::default());
        let room = RoomId::new("!r:x").unwrap();
        let a = MediaId::new("mxc://x/a");
        p.start(room.clone(), a.clone(), 0, None, false);
        p.loaded(a.clone(), clip(5000), None);
        until(&mut rx, started).await;
        p.pause();
        events(&mut rx);
        assert_eq!(p.start(room, a.clone(), 0, None, false), None);
        assert!(events(&mut rx).contains(&Event::AudioStarted {
            media: a,
            duration_ms: 5000,
        }));
        p.stop();
    }

    #[tokio::test]
    async fn the_speakers_open_off_the_lock_and_a_stop_meanwhile_wins() {
        let speakers = SlowSpeakers(RecordingSink::new());
        let heard = speakers.0.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let p = Player::new(Arc::new(speakers), tx, VideoFrames::default());
        let room = RoomId::new("!r:x").unwrap();
        let a = MediaId::new("mxc://x/a");
        p.start(room.clone(), a.clone(), 0, None, false);
        let asked = std::time::Instant::now();
        p.loaded(a.clone(), clip(300), None);
        // Neither the call nor the next command waits for the speakers.
        p.pause();
        p.seek(10);
        assert!(
            asked.elapsed() < Duration::from_millis(100),
            "{:?}",
            asked.elapsed()
        );
        p.stop();
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert!(events(&mut rx).is_empty());
        assert!(!heard.hears(440.0));
    }

    #[tokio::test]
    async fn play_while_the_speakers_open_starts_the_clip_once() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let p = Player::new(
            Arc::new(SlowSpeakers(RecordingSink::new())),
            tx,
            VideoFrames::default(),
        );
        let room = RoomId::new("!r:x").unwrap();
        let a = MediaId::new("mxc://x/a");
        p.start(room.clone(), a.clone(), 0, None, false);
        p.loaded(a.clone(), clip(2000), None);
        p.pause();
        assert_eq!(p.start(room, a.clone(), 500, None, false), None);
        until(&mut rx, started).await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(!events(&mut rx).iter().any(started));
        p.stop();
    }

    /// The user's FFmpeg, or `None` to skip outside CI.
    fn ffmpeg() -> Option<gacast_media::film::Ffmpeg> {
        let found = gacast_media::film::Ffmpeg::find(gacast_media::film::plain);
        if found.is_none() {
            assert!(std::env::var_os("CI").is_none(), "CI must have ffmpeg");
            eprintln!("no ffmpeg on PATH, skipping");
        }
        found
    }

    /// Half a second of green with a 440 Hz tone, as MP4 with its index at the end.
    fn film(ffmpeg: &gacast_media::film::Ffmpeg) -> VideoFile {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("film.mp4");
        let status = std::process::Command::new(ffmpeg.path())
            .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i"])
            .arg("color=c=green:s=96x64:r=25:d=0.5")
            .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=0.5"])
            .args(["-c:v", "mpeg4", "-c:a", "aac", "-shortest"])
            .arg(&out)
            .status()
            .unwrap();
        assert!(status.success());
        VideoFile {
            bytes: std::fs::read(&out).unwrap().into(),
        }
    }

    #[tokio::test]
    async fn a_video_plays_its_sound_and_its_frames_go_to_its_picture() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let speakers = NoAudio::default();
        let frames = VideoFrames::default();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let p = Player::new(Arc::new(speakers.clone()), tx, frames.clone());
        let room = RoomId::new("!r:x").unwrap();
        let v = MediaId::new("mxc://x/v");
        assert_eq!(
            p.start(room.clone(), v.clone(), 0, None, true),
            Some(Command::LoadVideo {
                room: room.clone(),
                media: v.clone(),
            })
        );
        assert!(
            frames.clip(&v).is_none(),
            "no picture before the film is ready"
        );
        p.loaded_video(v.clone(), film(&ffmpeg), None);
        match until(&mut rx, started).await {
            Event::AudioStarted { media, duration_ms } => {
                assert_eq!(media, v);
                assert!((400..700).contains(&duration_ms), "{duration_ms} ms");
            }
            other => panic!("{other:?}"),
        }
        let slot = frames.clip(&v).expect("the film has a picture");
        let green = |f: gacast_media::VideoFrame| {
            let [r, g, b, _] = f.pixel(f.width / 2, f.height / 2);
            g > 100 && r < 60 && b < 60
        };
        assert!(slot.latest().is_some_and(green), "the first frame shows");
        assert_eq!(
            until(&mut rx, |e| matches!(e, Event::AudioEnded { .. })).await,
            Event::AudioEnded {
                media: v.clone(),
                error: None,
            }
        );
        assert!(slot.revision() > 2, "frames followed the first");
        assert!(speakers.0.hears(440.0));
        // Played again, the film is ready: no second download.
        assert_eq!(p.start(room, v, 0, None, true), None);
        until(&mut rx, started).await;
        p.stop();
    }

    #[tokio::test]
    async fn a_file_ffmpeg_cannot_read_ends_with_why() {
        if ffmpeg().is_none() {
            return;
        }
        let frames = VideoFrames::default();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let p = Player::new(Arc::new(NoAudio::default()), tx, frames.clone());
        let room = RoomId::new("!r:x").unwrap();
        let v = MediaId::new("mxc://x/v");
        p.start(room.clone(), v.clone(), 0, None, true);
        p.loaded_video(
            v.clone(),
            VideoFile {
                bytes: Arc::from(&b"no film"[..]),
            },
            None,
        );
        match until(&mut rx, |e| matches!(e, Event::AudioEnded { .. })).await {
            Event::AudioEnded {
                media,
                error: Some(why),
            } => {
                assert_eq!(media, v);
                assert_eq!(why.id(), "err.video_decode");
            }
            other => panic!("{other:?}"),
        }
        assert!(frames.clip(&v).is_none());
        // Asked again, it loads again: the next try may have a better FFmpeg.
        assert!(p.start(room, v, 0, None, true).is_some());
    }

    #[test]
    fn the_cache_keeps_clips_by_their_size() {
        let mut s = State::default();
        let id = |n: u32| MediaId::new(format!("mxc://x/{n}"));
        // Four short clips fit.
        for n in 0..4 {
            s.keep(id(n), clip(1000));
        }
        assert_eq!(s.cache.len(), 4);
        // Two minutes push out all but what fits in the cap.
        s.keep(id(10), clip(120_000));
        s.keep(id(11), clip(50_000));
        let total: usize = s.cache.iter().map(|(_, c)| c.samples.len()).sum();
        assert!(total <= CACHE_SAMPLES, "{total}");
        assert_eq!(s.cache.last().map(|(m, _)| m.clone()), Some(id(11)));
        // One clip longer than the cap stays while it is the newest.
        s.keep(id(12), clip(200_000));
        assert_eq!(s.cache.len(), 1);
        assert_eq!(s.cache[0].0, id(12));
    }
}
