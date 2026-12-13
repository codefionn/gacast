//! [`RtcSession`]: one LiveKit room connection with a published microphone and a mixed sink.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use gacast_media::{
    AudioSink, AudioSource, FRAME_SAMPLES, FrameSlot, I420Frame, SAMPLE_RATE, SpeakingDetector,
    VideoFrame, VideoSource,
};
use livekit::e2ee::key_provider::{KeyDerivationAlgorithm, KeyProvider, KeyProviderOptions};
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::options::{DegradationPreference, TrackPublishOptions};
use livekit::prelude::*;
use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::AudioSourceOptions;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit::webrtc::native::frame_cryptor::EncryptionState;
use livekit::webrtc::video_frame::native::VideoFrameBufferExt;
use livekit::webrtc::video_frame::{
    I420Buffer, VideoBuffer, VideoFormatType, VideoFrame as RtcVideoFrame, VideoRotation,
};
use livekit::webrtc::video_source::native::NativeVideoSource;
use livekit::webrtc::video_source::{RtcVideoSource, VideoResolution};
use livekit::webrtc::video_stream::native::NativeVideoStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;

use crate::{Error, Result};
use gacast_core::CallAudio;

/// Builds the sink. Runs once, inside [`RtcSession::connect`], on the thread that polls
/// `connect`. The sink then moves into a task on the runtime and may be called from any of its
/// threads, so a backend that needs one particular thread must hand the work to that thread
/// itself. That is why the sink is `Send`.
pub type SinkFactory = Box<dyn FnOnce() -> Box<dyn AudioSink> + Send>;

/// Element Call's `KeyProvider` options: HKDF, ratchet window 10, 256 keys.
///
/// `failure_tolerance` is `-1` (unlimited, matching LiveKit's default) so that encrypted frames
/// arriving before Matrix to-device key delivery or across a key rotation never permanently lock
/// out a participant's decryptor.
pub fn element_call_key_options() -> KeyProviderOptions {
    KeyProviderOptions {
        ratchet_window_size: 10,
        key_ring_size: 256,
        failure_tolerance: -1,
        ratchet_salt: b"LKFrameEncryptionKey".to_vec(),
        key_derivation_algorithm: KeyDerivationAlgorithm::HKDF,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    Connected,
    Reconnecting,
    /// The room closed, from our side ([`RtcSession::close`]) or the server's. It is sent once
    /// and carries no reason.
    Disconnected,
}

/// Someone in the LiveKit room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Participant {
    /// The LiveKit identity, `{mxid}:{device_id}`.
    pub identity: String,
    /// The part before the last `:`, normally the Matrix user id.
    pub user: String,
    /// The part after the last `:`, normally the device id.
    pub device: String,
    pub muted: bool,
    /// Whether the participant's media is end-to-end encrypted.
    pub encrypted: bool,
}

impl Participant {
    fn new(identity: &str, muted: bool, encrypted: bool) -> Self {
        let (user, device) = split_identity(identity);
        Self {
            identity: identity.to_owned(),
            user: user.to_owned(),
            device: device.to_owned(),
            muted,
            encrypted,
        }
    }
}

/// `{mxid}:{device_id}` split at the last colon. An identity without one is all user.
fn split_identity(identity: &str) -> (&str, &str) {
    identity.rsplit_once(':').unwrap_or((identity, ""))
}

/// Which of a participant's two video tracks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoKind {
    Camera,
    Screen,
}

impl VideoKind {
    fn source(self) -> TrackSource {
        match self {
            Self::Camera => TrackSource::Camera,
            Self::Screen => TrackSource::Screenshare,
        }
    }

    fn of(source: TrackSource) -> Option<Self> {
        match source {
            TrackSource::Camera => Some(Self::Camera),
            TrackSource::Screenshare => Some(Self::Screen),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Screen => "screen",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RtcEvent {
    State(ConnectionState),
    Joined(Participant),
    Left {
        identity: String,
    },
    /// Who the identities belong to changed ([`RtcSession::set_names`]): the list of
    /// participants reads differently now.
    Names,
    Speaking {
        identity: String,
        speaking: bool,
    },
    Muted {
        identity: String,
        muted: bool,
    },
    Encrypted {
        identity: String,
        encrypted: bool,
    },
    /// A video track arrived, or we published one of ours (then `identity` is our own and
    /// there is no slot). [`RtcSession::video_slot`] now has the slot of a remote one. Frames
    /// may take a moment, and never come when the key is wrong.
    VideoPublished {
        identity: String,
        kind: VideoKind,
    },
    /// A video track went away, or its participant left. A remote slot is closed.
    VideoUnpublished {
        identity: String,
        kind: VideoKind,
    },
    /// Our own camera or screen capture ended on its own (the user pressed Stop sharing, the
    /// camera was unplugged). The track is still published until the caller passes `None` to
    /// [`RtcSession::set_camera`] or [`RtcSession::set_screen_share`].
    VideoEnded {
        kind: VideoKind,
        reason: String,
    },
}

/// How many frames to hold before a remote starts playing, and the most it may hold.
const PRIME_FRAMES: usize = 3;
const MAX_FRAMES: usize = 50;

/// One subscribed audio track's jitter buffer.
#[derive(Default)]
struct TrackBuf {
    buf: VecDeque<i16>,
    primed: bool,
    /// The sound of a screen share: it takes the screen's gain. Anything else takes the
    /// microphone's.
    screen: bool,
}

/// How loud the user hears one person: every sample of theirs is multiplied by `person`, and
/// by `microphone` or `screen` as well, by the track it came on. Only the sink hears it; the
/// speaking detector gets what arrived.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Gains {
    person: f32,
    microphone: f32,
    screen: f32,
}

impl Default for Gains {
    fn default() -> Self {
        Self {
            person: 1.0,
            microphone: 1.0,
            screen: 1.0,
        }
    }
}

/// One remote's 10 ms: what arrived, for the speaking detector, and what the user hears.
struct Mixed {
    arrived: [i16; FRAME_SAMPLES],
    heard: [i32; FRAME_SAMPLES],
}

impl TrackBuf {
    /// The next frame, or silence while the buffer fills.
    fn frame(&mut self) -> [i16; FRAME_SAMPLES] {
        let mut frame = [0i16; FRAME_SAMPLES];
        if !self.primed && self.buf.len() >= FRAME_SAMPLES * PRIME_FRAMES {
            self.primed = true;
        }
        if self.primed {
            for s in frame.iter_mut() {
                match self.buf.pop_front() {
                    Some(v) => *s = v,
                    None => {
                        self.primed = false;
                        break;
                    }
                }
            }
        }
        frame
    }
}

impl Remote {
    /// The next frame of every track summed: as it arrived, saturating at the i16 range, and
    /// at the user's `gains`, not yet saturated, for the mix.
    fn frame(&mut self, gains: Gains) -> Mixed {
        let mut sum = [0i32; FRAME_SAMPLES];
        let mut heard = [0i32; FRAME_SAMPLES];
        for track in self.tracks.values_mut() {
            let gain = gains.person
                * if track.screen {
                    gains.screen
                } else {
                    gains.microphone
                };
            for ((m, h), s) in sum.iter_mut().zip(heard.iter_mut()).zip(track.frame()) {
                *m += i32::from(s);
                *h += scaled(s, gain);
            }
        }
        let mut arrived = [0i16; FRAME_SAMPLES];
        for (f, m) in arrived.iter_mut().zip(sum) {
            *f = saturate(m);
        }
        Mixed { arrived, heard }
    }
}

/// `sample` times `gain`, rounded. A gain of exactly 1 leaves it as it is.
fn scaled(sample: i16, gain: f32) -> i32 {
    if gain == 1.0 {
        i32::from(sample)
    } else {
        // At most 2 × i16::MAX after the clamp of `Volume`: far inside i32.
        (f32::from(sample) * gain).round() as i32
    }
}

/// How far an audio clock may fall behind before it gives up the missed frames.
const AUDIO_MAX_LAG: Duration = Duration::from_millis(50);

/// A clock for the 10 ms audio frames: one tick per frame, however coarse the timer.
///
/// Windows wakes timers every 15.6 ms unless a process asks for more, so a 10 ms interval
/// that skips missed ticks fires 64 times a second, and a third of the audio is lost. This
/// one fires a missed tick right away instead, so the count matches the wall clock. After a
/// longer stall (the machine slept, a debugger stopped it) it starts again from now: catching
/// up would fill the queues downstream, and that delay would stay for the rest of the call.
fn audio_clock() -> tokio::time::Interval {
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    tick.set_missed_tick_behavior(MissedTickBehavior::Burst);
    tick
}

/// Waits for the next frame of [`audio_clock`].
async fn next_frame(tick: &mut tokio::time::Interval) {
    let due = tick.tick().await;
    if due.elapsed() > AUDIO_MAX_LAG {
        tick.reset();
    }
}

fn saturate(sum: i32) -> i16 {
    sum.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

/// A remote participant: every subscribed audio track, keyed by track SID, and one speaking
/// detector over the sum of their frames.
#[derive(Default)]
struct Remote {
    tracks: HashMap<String, TrackBuf>,
    detector: SpeakingDetector,
}

struct Shared {
    muted: AtomicBool,
    deafened: AtomicBool,
    /// Set when the room is gone. The microphone and mixer tasks end at their next tick.
    closed: AtomicBool,
    /// Set when `Disconnected` went out, so it goes out once.
    disconnect_sent: AtomicBool,
    /// How loud our microphone is, after muting. Written every frame.
    level: gacast_media::LevelGauge,
    remotes: Mutex<HashMap<String, Remote>>,
    /// How loud the user hears each person, by Matrix user id: all their devices alike.
    /// Someone missing plays as they arrive.
    gains: Mutex<HashMap<String, Gains>>,
    /// The Matrix user and device behind a LiveKit identity that does not say them.
    names: Mutex<HashMap<String, (String, String)>>,
    /// Reader tasks by track SID.
    streams: Mutex<HashMap<String, JoinHandle<()>>>,
    /// Remote video by participant and kind.
    video: Mutex<HashMap<(String, VideoKind), RemoteVideo>>,
}

/// One subscribed remote video track: where its frames go and the task that reads them.
struct RemoteVideo {
    sid: String,
    slot: FrameSlot,
    task: JoinHandle<()>,
}

/// One of our own published video tracks. Dropping it stops the capture thread. The track
/// itself goes away with [`RtcSession::set_camera`] or the room.
struct LocalVideo {
    sid: TrackSid,
    stop: Arc<AtomicBool>,
}

impl Drop for LocalVideo {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A connected call. Dropping it stops the media tasks; call [`RtcSession::close`] to leave
/// the room cleanly.
pub struct RtcSession {
    room: Arc<Room>,
    shared: Arc<Shared>,
    key_provider: Option<KeyProvider>,
    /// Key index currently active for our own outgoing tracks. LiveKit's `KeyProvider::set_key`
    /// stores the key in the ring without moving sender `FrameCryptor`s off index 0, so we track
    /// and apply it on rotation and whenever a new local track is published.
    local_key_index: AtomicI32,
    publication: LocalTrackPublication,
    local_video: Mutex<HashMap<VideoKind, LocalVideo>>,
    events: mpsc::UnboundedSender<RtcEvent>,
    local_identity: String,
    tasks: Vec<JoinHandle<()>>,
}

impl RtcSession {
    /// Connects to `url` with `jwt`, publishes one microphone track fed by `source` and
    /// plays everyone else through the sink `sink_factory` builds.
    ///
    /// `key_options` turns on end-to-end encryption (use [`element_call_key_options`]).
    /// Without keys set through [`RtcSession::set_key`] nobody can decrypt anyone.
    ///
    /// The receiver gets events from now on. Participants already in the room arrive as
    /// `Joined` first.
    pub async fn connect(
        url: &str,
        jwt: &str,
        key_options: Option<KeyProviderOptions>,
        source: Box<dyn AudioSource>,
        sink_factory: SinkFactory,
    ) -> Result<(Self, mpsc::UnboundedReceiver<RtcEvent>)> {
        let key_provider = key_options.map(KeyProvider::new);
        let mut options = RoomOptions::default();
        options.auto_subscribe = true;
        options.encryption = key_provider.clone().map(|key_provider| E2eeOptions {
            encryption_type: EncryptionType::Gcm,
            key_provider,
        });
        install_crypto_provider();
        let (room, mut room_events) = Room::connect(url, jwt, options)
            .await
            .map_err(|e| Error::Connect(e.to_string()))?;
        let room = Arc::new(room);
        let local_identity = room.local_participant().identity().as_str().to_owned();

        let (tx, rx) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            muted: AtomicBool::new(false),
            deafened: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            disconnect_sent: AtomicBool::new(false),
            level: gacast_media::LevelGauge::new(),
            remotes: Mutex::default(),
            gains: Mutex::default(),
            names: Mutex::default(),
            streams: Mutex::default(),
            video: Mutex::default(),
        });

        let native = NativeAudioSource::new(AudioSourceOptions::default(), SAMPLE_RATE, 1, 100);
        let track = LocalAudioTrack::create_audio_track(
            "microphone",
            RtcAudioSource::Native(native.clone()),
        );
        let publication = room
            .local_participant()
            .publish_track(
                LocalTrack::Audio(track),
                TrackPublishOptions {
                    source: TrackSource::Microphone,
                    ..Default::default()
                },
            )
            .await
            .map_err(|e| Error::Room(e.to_string()))?;

        let mut tasks = Vec::new();

        // Microphone: one frame every 10 ms.
        tasks.push(tokio::spawn({
            let shared = shared.clone();
            let tx = tx.clone();
            let identity = local_identity.clone();
            async move {
                let mut tick = audio_clock();
                let mut detector = SpeakingDetector::new();
                let mut samples = [0i16; FRAME_SAMPLES];
                let mut source = Some(source);
                loop {
                    next_frame(&mut tick).await;
                    if shared.closed.load(Ordering::Relaxed) {
                        break;
                    }
                    // The microphone chain waits for its capture thread, so the read
                    // runs on a blocking thread and never holds up an async worker.
                    let Some(mut src) = source.take() else { break };
                    let read = tokio::task::spawn_blocking(move || {
                        src.read(&mut samples);
                        (src, samples)
                    })
                    .await;
                    match read {
                        Ok((src, frame)) => {
                            source = Some(src);
                            samples = frame;
                        }
                        Err(e) => {
                            tracing::warn!(
                                "microphone read failed, leaving the call without audio: {e}"
                            );
                            break;
                        }
                    }
                    if shared.muted.load(Ordering::Relaxed) {
                        samples.fill(0);
                    }
                    if let Some(speaking) = detector.push(&samples) {
                        let _ = tx.send(RtcEvent::Speaking {
                            identity: identity.clone(),
                            speaking,
                        });
                    }
                    shared
                        .level
                        .push(gacast_media::rms(&samples), detector.is_speaking());
                    let frame = AudioFrame {
                        data: samples.as_slice().into(),
                        sample_rate: SAMPLE_RATE,
                        num_channels: 1,
                        samples_per_channel: FRAME_SAMPLES as u32,
                    };
                    if let Err(e) = native.capture_frame(&frame).await {
                        tracing::warn!("capturing a frame failed: {e}");
                    }
                }
            }
        }));

        // Mixer: every 10 ms, one frame from each remote, summed into the sink.
        let mut sink = sink_factory();
        tasks.push(tokio::spawn({
            let shared = shared.clone();
            let tx = tx.clone();
            async move {
                let mut tick = audio_clock();
                let mut mix = [0i32; FRAME_SAMPLES];
                let mut out = [0i16; FRAME_SAMPLES];
                loop {
                    next_frame(&mut tick).await;
                    if shared.closed.load(Ordering::Relaxed) {
                        break;
                    }
                    mix.fill(0);
                    {
                        let gains = lock(&shared.gains).clone();
                        let names = lock(&shared.names).clone();
                        let mut remotes = lock(&shared.remotes);
                        for (identity, remote) in remotes.iter_mut() {
                            let user = match names.get(identity) {
                                Some((user, _)) => user.as_str(),
                                None => split_identity(identity).0,
                            };
                            let frame = remote.frame(gains.get(user).copied().unwrap_or_default());
                            // Someone the user turned down or muted still lights up when
                            // they speak.
                            if let Some(speaking) = remote.detector.push(&frame.arrived) {
                                let _ = tx.send(RtcEvent::Speaking {
                                    identity: identity.clone(),
                                    speaking,
                                });
                            }
                            for (m, s) in mix.iter_mut().zip(frame.heard) {
                                *m += s;
                            }
                        }
                    }
                    let deaf = shared.deafened.load(Ordering::Relaxed);
                    for (o, m) in out.iter_mut().zip(mix) {
                        *o = if deaf { 0 } else { saturate(m) };
                    }
                    sink.write(&out);
                }
            }
        }));

        let mut announced = announce_present(&room, &shared, &tx);
        tasks.push(tokio::spawn({
            let shared = shared.clone();
            let tx = tx.clone();
            async move {
                while let Some(event) = room_events.recv().await {
                    handle_room_event(&shared, &tx, &mut announced, event);
                }
            }
        }));

        Ok((
            Self {
                room,
                shared,
                key_provider,
                local_key_index: AtomicI32::new(0),
                publication,
                local_video: Mutex::default(),
                events: tx,
                local_identity,
                tasks,
            },
            rx,
        ))
    }

    /// Our own LiveKit identity: `{mxid}:{device_id}` from a JWT service, a hash from a
    /// homeserver.
    pub fn identity(&self) -> &str {
        &self.local_identity
    }

    /// Connects to another SFU of the same call to hear and see who publishes there, without
    /// publishing anything. Their sound joins this session's mix, their pictures its slots
    /// and their events its receiver, and they are decrypted with the keys set here. It ends
    /// with [`Attached::close`], or when it is dropped.
    ///
    /// # Errors
    ///
    /// If the SFU cannot be reached or refuses the token.
    pub async fn attach(&self, url: &str, jwt: &str) -> Result<Attached> {
        let mut options = RoomOptions::default();
        options.auto_subscribe = true;
        options.encryption = self.key_provider.clone().map(|key_provider| E2eeOptions {
            encryption_type: EncryptionType::Gcm,
            key_provider,
        });
        install_crypto_provider();
        let (room, mut room_events) = Room::connect(url, jwt, options)
            .await
            .map_err(|e| Error::Connect(e.to_string()))?;
        let room = Arc::new(room);
        let closed = Arc::new(AtomicBool::new(false));
        let mut announced = announce_present(&room, &self.shared, &self.events);
        let task = tokio::spawn({
            let shared = self.shared.clone();
            let tx = self.events.clone();
            let closed = closed.clone();
            async move {
                while let Some(event) = room_events.recv().await {
                    match event {
                        // The call is the room we publish in. This one comes and goes.
                        RoomEvent::Reconnecting | RoomEvent::Reconnected => {}
                        RoomEvent::Disconnected { .. } => {
                            for identity in announced.drain() {
                                forget_participant(&shared, &tx, &identity);
                            }
                            closed.store(true, Ordering::Relaxed);
                            break;
                        }
                        event => handle_room_event(&shared, &tx, &mut announced, event),
                    }
                }
            }
        });
        Ok(Attached {
            room,
            shared: self.shared.clone(),
            events: self.events.clone(),
            closed,
            task,
        })
    }

    /// Says who is behind the LiveKit identities that do not name their Matrix user and
    /// device: those a homeserver hashed. The volumes of a user reach such a participant
    /// through it. Sends [`RtcEvent::Names`] when something changed.
    pub fn set_names(&self, names: HashMap<String, (String, String)>) {
        let mut held = lock(&self.shared.names);
        if *held != names {
            *held = names;
            let _ = self.events.send(RtcEvent::Names);
        }
    }

    /// The Matrix user and device of `identity`: what [`RtcSession::set_names`] said, else
    /// the identity split at its last colon.
    pub fn who(&self, identity: &str) -> (String, String) {
        if let Some(name) = lock(&self.shared.names).get(identity) {
            return name.clone();
        }
        let (user, device) = split_identity(identity);
        (user.to_owned(), device.to_owned())
    }

    /// Everyone else in the room right now.
    pub fn participants(&self) -> Vec<Participant> {
        self.room
            .remote_participants()
            .values()
            .map(remote_info)
            .collect()
    }

    /// Sets the media key of `identity` (use [`RtcSession::identity`] for our own) at
    /// `index`. Returns false when the session has no encryption or LiveKit refused the key.
    pub fn set_key(&self, identity: &str, index: u32, key: &[u8]) -> bool {
        let Some(kp) = &self.key_provider else {
            return false;
        };
        let idx = index as i32;
        let ok = kp.set_key(&identity.into(), idx, key.to_vec());
        if ok && identity == self.local_identity {
            self.local_key_index.store(idx, Ordering::SeqCst);
            self.apply_local_key_index();
        }
        ok
    }

    /// Points every sender `FrameCryptor` for our local participant at `local_key_index`.
    fn apply_local_key_index(&self) {
        let index = self.local_key_index.load(Ordering::SeqCst);
        for ((participant, _), cryptor) in self.room.e2ee_manager().frame_cryptors() {
            if participant.as_str() == self.local_identity && cryptor.key_index() != index {
                cryptor.set_key_index(index);
            }
        }
    }

    /// Mutes or unmutes the microphone. The track stays published.
    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Relaxed);
        if muted {
            self.publication.mute();
        } else {
            self.publication.unmute();
        }
        let _ = self.events.send(RtcEvent::Muted {
            identity: self.local_identity.clone(),
            muted,
        });
    }

    pub fn is_muted(&self) -> bool {
        self.shared.muted.load(Ordering::Relaxed)
    }

    /// Deafens or undeafens: remote audio still arrives but the sink gets silence.
    pub fn set_deafened(&self, deafened: bool) {
        self.shared.deafened.store(deafened, Ordering::Relaxed);
    }

    pub fn is_deafened(&self) -> bool {
        self.shared.deafened.load(Ordering::Relaxed)
    }

    /// Plays `audio` of the Matrix user `user` (every device of theirs) at `gain`: 0 is
    /// silent, 1 as it arrives. Only our sink hears the change; nothing goes to the room.
    pub fn set_gain(&self, user: &str, audio: CallAudio, gain: f32) {
        let gain = gain.max(0.0);
        let mut gains = lock(&self.shared.gains);
        let entry = gains.entry(user.to_owned()).or_default();
        match audio {
            CallAudio::Person => entry.person = gain,
            CallAudio::Microphone => entry.microphone = gain,
            CallAudio::Screen => entry.screen = gain,
        }
        if *entry == Gains::default() {
            gains.remove(user);
        }
    }

    /// Publishes the camera, fed by `source`, or unpublishes it with `None`. A camera that is
    /// already published is replaced.
    ///
    /// The track is sized from the first frame, so this waits up to [`FIRST_FRAME_WAIT`] for it.
    ///
    /// # Errors
    ///
    /// If the source ends or gives no picture, or LiveKit refuses the track.
    pub async fn set_camera(&self, source: Option<Box<dyn VideoSource>>) -> Result<()> {
        self.set_video(VideoKind::Camera, source).await
    }

    /// Publishes a screen share, fed by `source`, or stops it with `None`. Like
    /// [`RtcSession::set_camera`], and the encoder keeps the resolution over the frame rate.
    ///
    /// # Errors
    ///
    /// As [`RtcSession::set_camera`].
    pub async fn set_screen_share(&self, source: Option<Box<dyn VideoSource>>) -> Result<()> {
        self.set_video(VideoKind::Screen, source).await
    }

    /// Whether our own track of `kind` is published.
    pub fn is_publishing(&self, kind: VideoKind) -> bool {
        lock(&self.local_video).contains_key(&kind)
    }

    /// Where the frames of `identity`'s `kind` track land. `None` until the track arrived
    /// (see [`RtcEvent::VideoPublished`]) and after it went away. The slot only keeps the
    /// newest frame, so a slow reader drops frames and never falls behind.
    /// How loud our microphone is and whether we count as speaking. Empty while muted.
    pub fn mic_level(&self) -> gacast_media::LevelGauge {
        self.shared.level.clone()
    }

    pub fn video_slot(&self, identity: &str, kind: VideoKind) -> Option<FrameSlot> {
        lock(&self.shared.video)
            .get(&(identity.to_owned(), kind))
            .map(|v| v.slot.clone())
    }

    async fn set_video(&self, kind: VideoKind, source: Option<Box<dyn VideoSource>>) -> Result<()> {
        // Replace: the old track goes first, whatever happens to the new one.
        let old = lock(&self.local_video).remove(&kind);
        if let Some(old) = old {
            let sid = old.sid.clone();
            drop(old);
            self.room
                .local_participant()
                .unpublish_track(&sid)
                .await
                .map_err(|e| Error::Room(e.to_string()))?;
            let _ = self.events.send(RtcEvent::VideoUnpublished {
                identity: self.local_identity.clone(),
                kind,
            });
        }
        let Some(mut source) = source else {
            return Ok(());
        };
        let first = first_frame(source.as_mut()).await?;
        let native = NativeVideoSource::new(
            VideoResolution {
                width: first.width,
                height: first.height,
            },
            kind == VideoKind::Screen,
        );
        let track = LocalVideoTrack::create_video_track(
            kind.name(),
            RtcVideoSource::Native(native.clone()),
        );
        let publication = self
            .room
            .local_participant()
            .publish_track(
                LocalTrack::Video(track),
                TrackPublishOptions {
                    source: kind.source(),
                    degradation_preference: (kind == VideoKind::Screen)
                        .then_some(DegradationPreference::MaintainResolution),
                    ..Default::default()
                },
            )
            .await
            .map_err(|e| Error::Room(e.to_string()))?;
        // A video track published after a key rotation starts with LiveKit's default index 0;
        // move its sender cryptor to the currently active local key index immediately.
        self.apply_local_key_index();
        let stop = Arc::new(AtomicBool::new(false));
        let events = self.events.clone();
        let thread_stop = stop.clone();
        std::thread::Builder::new()
            .name(format!("gacast-{}-capture", kind.name()))
            .spawn(move || capture_loop(kind, source, first, native, thread_stop, events))
            .map_err(|e| Error::Video(e.to_string()))?;
        lock(&self.local_video).insert(
            kind,
            LocalVideo {
                sid: publication.sid(),
                stop,
            },
        );
        let _ = self.events.send(RtcEvent::VideoPublished {
            identity: self.local_identity.clone(),
            kind,
        });
        Ok(())
    }

    /// Leaves the room and stops all media tasks.
    ///
    /// The event receiver gets `State(Disconnected)` once the room is closed, unless the server
    /// closed it first and that event already went out.
    pub async fn close(mut self) -> Result<()> {
        self.stop_tasks();
        let result = self
            .room
            .close()
            .await
            .map_err(|e| Error::Room(e.to_string()));
        send_disconnected(&self.shared, &self.events);
        result
    }

    fn stop_tasks(&mut self) {
        self.shared.closed.store(true, Ordering::Relaxed);
        for t in self.tasks.drain(..) {
            t.abort();
        }
        for (_, t) in lock(&self.shared.streams).drain() {
            t.abort();
        }
        close_all_video(&self.shared);
        lock(&self.local_video).clear();
    }
}

/// A second SFU of the call, listened to through an [`RtcSession`].
pub struct Attached {
    room: Arc<Room>,
    shared: Arc<Shared>,
    events: mpsc::UnboundedSender<RtcEvent>,
    closed: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

impl Attached {
    /// Whether the SFU ended the connection. Its participants are gone from the session
    /// then.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    /// Leaves the SFU. Its participants leave the session.
    pub async fn close(self) {
        self.forget();
        let _ = self.room.close().await;
    }

    fn forget(&self) {
        self.task.abort();
        if self.closed.swap(true, Ordering::Relaxed) {
            return;
        }
        for p in self.room.remote_participants().values() {
            forget_participant(&self.shared, &self.events, p.identity().as_str());
        }
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        if self.is_closed() {
            return;
        }
        self.forget();
        // Nobody waits for it: the room is left in the background.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let room = self.room.clone();
            runtime.spawn(async move {
                let _ = room.close().await;
            });
        }
    }
}

impl Drop for RtcSession {
    fn drop(&mut self) {
        self.stop_tasks();
    }
}

/// Reports everyone who is in `room` already, and reads what they publish. A participant
/// can show up twice, here and as a queued `ParticipantConnected`, so the identities
/// reported come back to be remembered.
fn announce_present(
    room: &Room,
    shared: &Arc<Shared>,
    tx: &mpsc::UnboundedSender<RtcEvent>,
) -> HashSet<String> {
    let mut announced = HashSet::new();
    for (_, p) in room.remote_participants() {
        announced.insert(p.identity().as_str().to_owned());
        let _ = tx.send(RtcEvent::Joined(remote_info(&p)));
        for (_, publication) in p.track_publications() {
            if let Some(RemoteTrack::Audio(track)) = publication.track() {
                start_stream(
                    shared,
                    p.identity().as_str(),
                    publication.sid().as_str(),
                    publication.source(),
                    track,
                );
            }
            if let Some(RemoteTrack::Video(track)) = publication.track()
                && let Some(kind) = VideoKind::of(publication.source())
            {
                start_video(
                    shared,
                    tx,
                    p.identity().as_str(),
                    kind,
                    publication.sid().as_str(),
                    track,
                );
            }
        }
    }
    announced
}

/// Takes a participant who left out of the mix and the pictures, and says so.
fn forget_participant(shared: &Arc<Shared>, tx: &mpsc::UnboundedSender<RtcEvent>, identity: &str) {
    for (identity, kind) in drop_video(shared, Some(identity)) {
        let _ = tx.send(RtcEvent::VideoUnpublished { identity, kind });
    }
    let removed = lock(&shared.remotes).remove(identity);
    if let Some(r) = &removed {
        let mut streams = lock(&shared.streams);
        for sid in r.tracks.keys() {
            if let Some(task) = streams.remove(sid) {
                task.abort();
            }
        }
    }
    if removed.is_some_and(|r| r.detector.is_speaking()) {
        let _ = tx.send(RtcEvent::Speaking {
            identity: identity.to_owned(),
            speaking: false,
        });
    }
    let _ = tx.send(RtcEvent::Left {
        identity: identity.to_owned(),
    });
}

fn remote_info(p: &RemoteParticipant) -> Participant {
    // No audio publication yet (ParticipantConnected fires before they arrive) is not muted.
    let pubs = p.track_publications();
    let mut audio = pubs
        .values()
        .filter(|t| t.kind() == TrackKind::Audio)
        .peekable();
    let muted = audio.peek().is_some() && audio.all(|t| t.is_muted());
    Participant::new(p.identity().as_str(), muted, p.is_encrypted())
}

/// Reads a remote audio track into its own buffer until the track ends.
fn start_stream(
    shared: &Arc<Shared>,
    identity: &str,
    sid: &str,
    source: TrackSource,
    track: RemoteAudioTrack,
) {
    lock(&shared.remotes)
        .entry(identity.to_owned())
        .or_default()
        .tracks
        .insert(
            sid.to_owned(),
            TrackBuf {
                screen: source == TrackSource::ScreenshareAudio,
                ..TrackBuf::default()
            },
        );
    let task = tokio::spawn({
        let shared = shared.clone();
        let identity = identity.to_owned();
        let sid = sid.to_owned();
        async move {
            let mut stream = NativeAudioStream::new(track.rtc_track(), SAMPLE_RATE as i32, 1);
            while let Some(frame) = stream.next().await {
                let mut remotes = lock(&shared.remotes);
                let Some(track) = remotes
                    .get_mut(&identity)
                    .and_then(|r| r.tracks.get_mut(&sid))
                else {
                    break;
                };
                track.buf.extend(frame.data.iter().copied());
                let over = track.buf.len().saturating_sub(FRAME_SAMPLES * MAX_FRAMES);
                track.buf.drain(..over);
            }
        }
    });
    if let Some(old) = lock(&shared.streams).insert(sid.to_owned(), task) {
        old.abort();
    }
}

/// Stops one track. The participant and their other tracks stay.
fn stop_stream(shared: &Shared, identity: &str, sid: &str) {
    if let Some(task) = lock(&shared.streams).remove(sid) {
        task.abort();
    }
    if let Some(remote) = lock(&shared.remotes).get_mut(identity) {
        remote.tracks.remove(sid);
    }
}

/// How long [`RtcSession::set_camera`] waits for a source's first picture.
pub const FIRST_FRAME_WAIT: Duration = Duration::from_secs(5);

/// Polls `source` until it makes a picture.
async fn first_frame(source: &mut dyn VideoSource) -> Result<VideoFrame> {
    let end = Instant::now() + FIRST_FRAME_WAIT;
    loop {
        if let Some(frame) = source.poll() {
            return Ok(frame);
        }
        if let Some(reason) = source.ended() {
            return Err(Error::Video(reason));
        }
        if Instant::now() >= end {
            return Err(Error::Video("the source made no picture".into()));
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Copies `frame` into an I420 buffer, row by row, because the buffer has its own strides.
fn i420_buffer(frame: &I420Frame) -> I420Buffer {
    let mut buf = I420Buffer::new(frame.width, frame.height);
    let (stride_y, stride_u, stride_v) = buf.strides();
    let (cw, ch) = (
        frame.width.div_ceil(2) as usize,
        frame.height.div_ceil(2) as usize,
    );
    let (dy, du, dv) = buf.data_mut();
    for (row, src) in frame.y.chunks(frame.width as usize).enumerate() {
        let at = row * stride_y as usize;
        dy[at..at + src.len()].copy_from_slice(src);
    }
    for (row, src) in frame.u.chunks(cw).take(ch).enumerate() {
        let at = row * stride_u as usize;
        du[at..at + cw].copy_from_slice(src);
    }
    for (row, src) in frame.v.chunks(cw).take(ch).enumerate() {
        let at = row * stride_v as usize;
        dv[at..at + cw].copy_from_slice(src);
    }
    buf
}

/// Feeds a published track from `source` until told to stop or the source ends. Runs on a
/// thread of its own: the colour conversion is not cheap and `poll` may touch a device.
fn capture_loop(
    kind: VideoKind,
    mut source: Box<dyn VideoSource>,
    first: VideoFrame,
    native: NativeVideoSource,
    stop: Arc<AtomicBool>,
    events: mpsc::UnboundedSender<RtcEvent>,
) {
    let start = Instant::now();
    let mut next = Some(first);
    while !stop.load(Ordering::Relaxed) {
        let frame = next.take().or_else(|| source.poll());
        match frame {
            // A source can hand out an empty picture, say of a minimized window. It has
            // no rows to copy, and an empty I420 buffer would split its planes by zero.
            Some(frame) if frame.width == 0 || frame.height == 0 => {
                std::thread::sleep(Duration::from_millis(8));
            }
            Some(frame) => {
                let mut rtc = RtcVideoFrame::new(
                    VideoRotation::VideoRotation0,
                    i420_buffer(&frame.to_i420()),
                );
                rtc.timestamp_us = start.elapsed().as_micros() as i64;
                native.capture_frame(&rtc);
            }
            None => {
                if let Some(reason) = source.ended() {
                    let _ = events.send(RtcEvent::VideoEnded { kind, reason });
                    return;
                }
                std::thread::sleep(Duration::from_millis(8));
            }
        }
    }
}

/// Maximum accepted remote video frame dimension in pixels per side (guards against OOM and
/// integer overflow in `w * h * 4` / `to_argb` stride).
const MAX_VIDEO_SIDE: u32 = 8192;

/// An I420 buffer as RGBA, or `None` for a buffer type this does not know or invalid dimensions.
fn rgba_of(buffer: &dyn VideoBuffer) -> Option<VideoFrame> {
    let converted;
    let i420 = match buffer.as_i420() {
        Some(b) => b,
        None => {
            converted = buffer.as_native()?.to_i420();
            &converted
        }
    };
    let (w, h) = (i420.width(), i420.height());
    if w == 0 || h == 0 || w > MAX_VIDEO_SIDE || h > MAX_VIDEO_SIDE {
        return None;
    }
    let stride = w.checked_mul(4)?;
    let byte_len = usize::try_from(w)
        .ok()?
        .checked_mul(usize::try_from(h).ok()?)?
        .checked_mul(4)?;
    let mut data = vec![0u8; byte_len];
    i420.to_argb(RGBA_FORMAT, &mut data, stride, w as i32, h as i32);
    VideoFrame::new(w, h, data)
}

/// The libyuv name whose bytes in memory are R, G, B, A.
const RGBA_FORMAT: VideoFormatType = VideoFormatType::ABGR;

/// Subscribes a remote video track: a slot, a task that fills it, and the event.
fn start_video(
    shared: &Arc<Shared>,
    tx: &mpsc::UnboundedSender<RtcEvent>,
    identity: &str,
    kind: VideoKind,
    sid: &str,
    track: RemoteVideoTrack,
) {
    let slot = FrameSlot::new();
    let task = tokio::spawn({
        let slot = slot.clone();
        async move {
            // A queue of one: LiveKit itself drops what we are too slow for.
            let mut stream = NativeVideoStream::new(track.rtc_track());
            while let Some(frame) = stream.next().await {
                if let Some(rgba) = rgba_of(frame.buffer.as_ref()) {
                    slot.push(rgba);
                }
            }
        }
    });
    let old = lock(&shared.video).insert(
        (identity.to_owned(), kind),
        RemoteVideo {
            sid: sid.to_owned(),
            slot,
            task,
        },
    );
    if let Some(old) = old {
        old.task.abort();
        old.slot.close("replaced");
    }
    let _ = tx.send(RtcEvent::VideoPublished {
        identity: identity.to_owned(),
        kind,
    });
}

/// Ends the remote video track `sid` of `identity`, if we have it.
fn stop_video(shared: &Shared, tx: &mpsc::UnboundedSender<RtcEvent>, identity: &str, sid: &str) {
    let mut gone = Vec::new();
    lock(&shared.video).retain(|(who, kind), v| {
        let hit = who == identity && v.sid == sid;
        if hit {
            v.task.abort();
            v.slot.close("the track ended");
            gone.push(*kind);
        }
        !hit
    });
    for kind in gone {
        let _ = tx.send(RtcEvent::VideoUnpublished {
            identity: identity.to_owned(),
            kind,
        });
    }
}

/// Ends all video of one participant, or of everyone with `None`. No events.
fn drop_video(shared: &Shared, identity: Option<&str>) -> Vec<(String, VideoKind)> {
    let mut gone = Vec::new();
    lock(&shared.video).retain(|(who, kind), v| {
        let hit = identity.is_none_or(|i| i == who);
        if hit {
            v.task.abort();
            v.slot.close("the participant left");
            gone.push((who.clone(), *kind));
        }
        !hit
    });
    gone
}

fn close_all_video(shared: &Shared) {
    drop_video(shared, None);
}

/// Tells the receiver the room is gone, once.
fn send_disconnected(shared: &Shared, tx: &mpsc::UnboundedSender<RtcEvent>) {
    if !shared.disconnect_sent.swap(true, Ordering::SeqCst) {
        let _ = tx.send(RtcEvent::State(ConnectionState::Disconnected));
    }
}

fn handle_room_event(
    shared: &Arc<Shared>,
    tx: &mpsc::UnboundedSender<RtcEvent>,
    announced: &mut HashSet<String>,
    event: RoomEvent,
) {
    match event {
        RoomEvent::ParticipantConnected(p) => {
            if announced.insert(p.identity().as_str().to_owned()) {
                let _ = tx.send(RtcEvent::Joined(remote_info(&p)));
            }
        }
        RoomEvent::ParticipantDisconnected(p) => {
            let identity = p.identity().as_str().to_owned();
            announced.remove(&identity);
            forget_participant(shared, tx, &identity);
        }
        RoomEvent::TrackSubscribed {
            track: RemoteTrack::Audio(track),
            publication,
            participant,
        } => {
            start_stream(
                shared,
                participant.identity().as_str(),
                publication.sid().as_str(),
                publication.source(),
                track,
            );
            let _ = tx.send(RtcEvent::Muted {
                identity: participant.identity().as_str().to_owned(),
                muted: publication.is_muted(),
            });
            let _ = tx.send(RtcEvent::Encrypted {
                identity: participant.identity().as_str().to_owned(),
                encrypted: participant.is_encrypted(),
            });
        }
        RoomEvent::TrackSubscribed {
            track: RemoteTrack::Video(track),
            publication,
            participant,
        } => {
            if let Some(kind) = VideoKind::of(publication.source()) {
                start_video(
                    shared,
                    tx,
                    participant.identity().as_str(),
                    kind,
                    publication.sid().as_str(),
                    track,
                );
            }
        }
        RoomEvent::TrackUnsubscribed {
            track: RemoteTrack::Video(_),
            publication,
            participant,
        } => stop_video(
            shared,
            tx,
            participant.identity().as_str(),
            publication.sid().as_str(),
        ),
        RoomEvent::TrackPublished {
            participant,
            publication,
        } if publication.kind() == TrackKind::Audio => {
            let _ = tx.send(RtcEvent::Muted {
                identity: participant.identity().as_str().to_owned(),
                muted: publication.is_muted(),
            });
        }
        RoomEvent::TrackUnsubscribed {
            track: RemoteTrack::Audio(_),
            publication,
            participant,
        } => stop_stream(
            shared,
            participant.identity().as_str(),
            publication.sid().as_str(),
        ),
        RoomEvent::TrackMuted {
            participant: Participant_::Remote(p),
            publication,
        } if publication.kind() == TrackKind::Audio => {
            let _ = tx.send(RtcEvent::Muted {
                identity: p.identity().as_str().to_owned(),
                muted: true,
            });
        }
        RoomEvent::TrackUnmuted {
            participant: Participant_::Remote(p),
            publication,
        } if publication.kind() == TrackKind::Audio => {
            let _ = tx.send(RtcEvent::Muted {
                identity: p.identity().as_str().to_owned(),
                muted: false,
            });
        }
        RoomEvent::E2eeStateChanged { participant, state } => match state {
            EncryptionState::New | EncryptionState::Ok => {
                tracing::debug!("E2EE state for {}: {:?}", participant.identity(), state);
            }
            EncryptionState::KeyRatcheted => {
                tracing::info!("E2EE key ratcheted for {}", participant.identity());
            }
            other => {
                tracing::warn!("E2EE state for {}: {:?}", participant.identity(), other);
            }
        },
        RoomEvent::ParticipantEncryptionStatusChanged {
            participant,
            is_encrypted,
        } => {
            let _ = tx.send(RtcEvent::Encrypted {
                identity: participant.identity().as_str().to_owned(),
                encrypted: is_encrypted,
            });
        }
        RoomEvent::Reconnecting => {
            let _ = tx.send(RtcEvent::State(ConnectionState::Reconnecting));
        }
        RoomEvent::Reconnected => {
            let _ = tx.send(RtcEvent::State(ConnectionState::Connected));
        }
        RoomEvent::Disconnected { .. } => {
            // The server ended it: stop the microphone and the mixer, and the readers.
            shared.closed.store(true, Ordering::Relaxed);
            for (_, t) in lock(&shared.streams).drain() {
                t.abort();
            }
            close_all_video(shared);
            send_disconnected(shared, tx);
        }
        _ => {}
    }
}

use livekit::prelude::Participant as Participant_;

/// Makes aws-lc-rs the process's rustls crypto backend, once. LiveKit's signaling
/// connection asks rustls for the process default, and with both ring and aws-lc-rs
/// compiled in rustls panics instead of choosing. A backend installed earlier, by gacast
/// or a library, stays.
fn install_crypto_provider() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wakes every 15.6 ms, like a Windows timer nobody asked to speed up.
    async fn coarse_wake() {
        tokio::time::sleep(Duration::from_micros(15_625)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn the_audio_clock_keeps_one_tick_per_frame_on_a_coarse_timer() {
        let mut tick = audio_clock();
        let start = tokio::time::Instant::now();
        let mut frames = 0;
        while start.elapsed() < Duration::from_secs(1) {
            coarse_wake().await;
            // Every frame that came due since the last wake.
            while tokio::time::timeout(Duration::ZERO, next_frame(&mut tick))
                .await
                .is_ok()
            {
                frames += 1;
            }
        }
        assert!((99..=101).contains(&frames), "{frames} frames in a second");
    }

    #[tokio::test(start_paused = true)]
    async fn the_audio_clock_drops_a_long_stall_instead_of_catching_up() {
        let mut tick = audio_clock();
        next_frame(&mut tick).await;
        tokio::time::advance(Duration::from_secs(2)).await;
        let mut burst = 0;
        while tokio::time::timeout(Duration::ZERO, next_frame(&mut tick))
            .await
            .is_ok()
        {
            burst += 1;
        }
        assert!(burst <= 1, "{burst} frames at once after a stall");
    }

    fn track(value: i16) -> TrackBuf {
        TrackBuf {
            buf: std::iter::repeat_n(value, FRAME_SAMPLES * PRIME_FRAMES).collect(),
            primed: false,
            screen: false,
        }
    }

    fn screen(value: i16) -> TrackBuf {
        TrackBuf {
            screen: true,
            ..track(value)
        }
    }

    fn heard(r: &mut Remote, gains: Gains) -> Vec<i16> {
        r.frame(gains).heard.iter().map(|&s| saturate(s)).collect()
    }

    #[test]
    fn two_tracks_of_one_participant_are_both_heard() {
        let mut r = Remote::default();
        r.tracks.insert("TR_mic".into(), track(100));
        r.tracks.insert("TR_screen".into(), track(250));
        assert!(heard(&mut r, Gains::default()).iter().all(|&s| s == 350));
        // Dropping one track leaves the other playing.
        r.tracks.remove("TR_screen");
        assert!(heard(&mut r, Gains::default()).iter().all(|&s| s == 100));
    }

    /// libyuv names its formats by little-endian word, so the one whose bytes are R, G, B, A
    /// is easy to get wrong. A picture goes through our I420 buffer and back.
    #[test]
    fn a_picture_survives_the_trip_through_a_webrtc_buffer() {
        for (colour, width, height) in [
            ([255, 0, 0, 255], 64, 48),
            ([0, 0, 255, 255], 64, 48),
            ([0, 200, 0, 255], 33, 17),
        ] {
            let frame = VideoFrame::solid(width, height, colour);
            let buffer = i420_buffer(&frame.to_i420());
            let back = rgba_of(&buffer).expect("an I420 buffer converts");
            assert_eq!((back.width, back.height), (width, height));
            let px = back.pixel(width / 2, height / 2);
            for (got, want) in px.iter().zip(colour) {
                assert!(got.abs_diff(want) <= 3, "{px:?} is not {colour:?}");
            }
        }
    }

    #[test]
    fn summed_tracks_saturate() {
        let mut r = Remote::default();
        r.tracks.insert("a".into(), track(30000));
        r.tracks.insert("b".into(), track(30000));
        assert!(
            r.frame(Gains::default())
                .arrived
                .iter()
                .all(|&s| s == i16::MAX)
        );
        assert!(
            heard(&mut r, Gains::default())
                .iter()
                .all(|&s| s == i16::MAX)
        );
    }

    #[test]
    fn the_gains_change_what_is_heard_and_not_what_arrived() {
        let fresh = || {
            let mut r = Remote::default();
            r.tracks.insert("TR_mic".into(), track(1000));
            r.tracks.insert("TR_screen".into(), screen(400));
            r
        };
        // Half the person: their voice and their screen at half.
        let half = Gains {
            person: 0.5,
            ..Gains::default()
        };
        let mixed = fresh().frame(half);
        assert!(mixed.arrived.iter().all(|&s| s == 1400));
        assert!(mixed.heard.iter().all(|&s| s == 700));
        // The screen muted: the voice alone.
        let no_screen = Gains {
            screen: 0.0,
            ..Gains::default()
        };
        assert!(heard(&mut fresh(), no_screen).iter().all(|&s| s == 1000));
        // The microphone muted and the screen at half: half the screen alone.
        let screen_only = Gains {
            microphone: 0.0,
            screen: 0.5,
            ..Gains::default()
        };
        assert!(heard(&mut fresh(), screen_only).iter().all(|&s| s == 200));
        // The person muted: nothing, also of the screen at double.
        let muted = Gains {
            person: 0.0,
            microphone: 2.0,
            screen: 2.0,
        };
        let mixed = fresh().frame(muted);
        assert!(mixed.heard.iter().all(|&s| s == 0));
        assert!(mixed.arrived.iter().all(|&s| s == 1400));
        // Twice as loud saturates in the mix.
        let mut r = Remote::default();
        r.tracks.insert("TR_mic".into(), track(20000));
        let double = Gains {
            microphone: 2.0,
            ..Gains::default()
        };
        assert!(heard(&mut r, double).iter().all(|&s| s == i16::MAX));
    }
}
