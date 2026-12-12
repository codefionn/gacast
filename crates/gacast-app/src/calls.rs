//! Voice calls: joins the Matrix side and the LiveKit side and keeps them together.
//!
//! One call at a time. `JoinCall` runs these steps, each of which can fail the call with a
//! reason the UI shows:
//!
//! 1. the call server: what the homeserver advertises, else the account's "Call server"
//!    setting (gacast-matrix),
//! 2. an OpenID token (gacast-matrix) and a LiveKit token for it from the jwt service
//!    (gacast-rtc),
//! 3. the LiveKit session with the chosen audio devices (gacast-rtc, gacast-media),
//! 4. the call membership and the media keys (gacast-matrix), whose keys go straight into the
//!    LiveKit session as they arrive.
//!
//! Leaving, signing out, switching account and exiting the app all end the call here, and the
//! Matrix side sends the leave event. A newer join or leave makes an older, still running join
//! stop at its next step and clean up what it built.
//!
//! Camera and screen sharing run beside the audio: a [`VideoBackend`] opens the source, and the
//! LiveKit session publishes it. Requests (`SetCamera`, `StartScreenShare`, `StopScreenShare`)
//! go through one worker task, so they run in the order they were made and a slow camera never
//! holds up leaving. A camera asked for while the call is still connecting starts when it is up.
//!
//! The microphone test of Settings, Audio and calls runs the chosen microphone through a
//! chain like the call's, so the page can show its level. It records the chain's output
//! while the user speaks and plays it back on the chosen speakers once they stop
//! ([`gacast_media::Replay`]), so they hear themselves as the others would. A call takes the
//! microphone over (core ends the test when one starts), and the page shows the call's
//! chain instead.
//!
//! The audio devices come from an [`AudioBackend`]. The default opens real hardware through
//! cpal; tests plug in synthetic ones. A call opens the chosen microphone and speakers when
//! it starts. A new choice during the call opens that device off the command loop and hands
//! it to the call's audio through a [`DeviceSwitch`], which moves over between two frames.
//! A device that will not open leaves the call on the one it had.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    },
    time::Duration,
};

use gacast_core::{
    CallAudio, CallFailure, CallParticipant, CallPhase, Command, DenoiseDevice, Event, Message,
    MicMeter, MicTestPhase, PendingOp, RoomId, ScreenSource, ScreenSourceId, UserId, VoiceGate,
    VoiceGateMode, Volume,
};
use gacast_matrix::{
    CallKey, CallPeer, CallSession, Focus, FocusAuth, JoinOptions, MatrixHandle, Rtc,
};
use gacast_media::FrameSlot;
use gacast_media::{
    AudioSink, AudioSource, CpalSink, CpalSource, DeviceSwitch, FRAME_SAMPLES, FarEnd, FarEndTee,
    GateMode, GateSettings, Level, LeveledSink, MicChain, MicControls, Replay, ReplayPhase,
    SilenceSource, SwitchedSink, SwitchedSource,
};
use gacast_rtc::{
    Attached, ConnectionState, OpenIdToken, RtcEvent, RtcSession, SfuGrant, SinkFactory, VideoKind,
    element_call_key_options, get_jwt, get_listener_jwt,
};
use tokio::{
    sync::{
        Mutex as AsyncMutex,
        mpsc::{UnboundedReceiver, UnboundedSender},
    },
    task::JoinHandle,
};

use crate::{
    bridge::Item,
    denoise::{DenoiseHost, to_choice},
    video::{Tee, Video, screen_error},
};

/// How long leaving may take before the app gives up waiting for the network.
pub(crate) const LEAVE_TIMEOUT: Duration = Duration::from_secs(5);

/// Told the input then the output device the system uses by default.
pub type DefaultsChanged = Box<dyn FnMut(Option<String>, Option<String>) + Send>;

/// Where call audio comes from and goes to.
pub trait AudioBackend: Send + Sync + 'static {
    /// Names of the input devices.
    fn inputs(&self) -> Vec<String>;
    /// Names of the output devices.
    fn outputs(&self) -> Vec<String>;
    /// Opens the microphone called `device`, or the default one for `None`.
    ///
    /// # Errors
    ///
    /// If the device cannot be opened. The call then goes on without a microphone.
    fn source(&self, device: Option<&str>) -> Result<Box<dyn AudioSource>, String>;
    /// Opens the speakers called `device`, or the default ones for `None`.
    ///
    /// # Errors
    ///
    /// If the device cannot be opened. The call then goes on without playback.
    fn sink(&self, device: Option<&str>) -> Result<Box<dyn AudioSink>, String>;
    /// The name of the input device the system uses by default, if there is one: the
    /// device's own name, not a name like "default" that stands for whatever it is.
    fn default_input(&self) -> Option<String> {
        None
    }
    /// The name of the output device the system uses by default, if there is one, as
    /// [`AudioBackend::default_input`] names it.
    fn default_output(&self) -> Option<String> {
        None
    }
    /// Both default devices, input then output, asking the system once.
    fn defaults(&self) -> (Option<String>, Option<String>) {
        (self.default_input(), self.default_output())
    }
    /// Names in [`AudioBackend::inputs`] and [`AudioBackend::outputs`] that stand for the
    /// system's default rather than one device, like "default" on Linux.
    fn default_aliases(&self) -> Vec<String> {
        Vec::new()
    }
    /// Whether a stream opened on the default moves to the new default by itself. When it
    /// does not, a call on the default opens the new one when the default changes.
    fn default_streams_follow(&self) -> bool {
        true
    }
    /// Calls `changed` with [`AudioBackend::defaults`] now and whenever they change, until
    /// what it returns drops. `None` when the backend cannot tell of changes.
    fn watch_defaults(&self, changed: DefaultsChanged) -> Option<Box<dyn Send>> {
        let _ = changed;
        None
    }
    /// Starts recording everything the system plays on the speakers called `output` into
    /// `far`, for echo cancellation: the sound of other apps and of another gacast on the
    /// same computer. `live` is on while it records. Dropping what it returns stops it.
    /// `None` when the backend cannot hear the system's playback on those speakers.
    fn system_playback(
        &self,
        output: Option<&str>,
        far: FarEnd,
        live: Arc<AtomicBool>,
    ) -> Option<Box<dyn Send>> {
        let _ = (output, far, live);
        None
    }
}

/// The machine's audio devices: PipeWire on Linux (when running, falling back to cpal/ALSA),
/// and cpal elsewhere.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemAudio;

impl AudioBackend for SystemAudio {
    fn inputs(&self) -> Vec<String> {
        #[cfg(target_os = "linux")]
        {
            gacast_platform::set_pipewire_preinit(gacast_rtc::load_pipewire);
            if let Some(list) = gacast_platform::pipewire_audio_inputs() {
                return list;
            }
        }
        gacast_media::input_device_names()
    }

    fn outputs(&self) -> Vec<String> {
        #[cfg(target_os = "linux")]
        {
            gacast_platform::set_pipewire_preinit(gacast_rtc::load_pipewire);
            if let Some(list) = gacast_platform::pipewire_audio_outputs() {
                return list;
            }
        }
        gacast_media::output_device_names()
    }

    fn source(&self, device: Option<&str>) -> Result<Box<dyn AudioSource>, String> {
        #[cfg(target_os = "linux")]
        {
            gacast_platform::set_pipewire_preinit(gacast_rtc::load_pipewire);
            if let Some(res) = gacast_platform::open_pipewire_audio_input(device) {
                return res;
            }
        }
        CpalSource::open(device)
            .map(|s| Box::new(s) as Box<dyn AudioSource>)
            .map_err(|e| e.to_string())
    }

    fn sink(&self, device: Option<&str>) -> Result<Box<dyn AudioSink>, String> {
        #[cfg(target_os = "linux")]
        {
            gacast_platform::set_pipewire_preinit(gacast_rtc::load_pipewire);
            if let Some(res) = gacast_platform::open_pipewire_audio_output(device) {
                return res;
            }
        }
        CpalSink::open(device)
            .map(|s| Box::new(s) as Box<dyn AudioSink>)
            .map_err(|e| e.to_string())
    }

    fn default_input(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        gacast_platform::set_pipewire_preinit(gacast_rtc::load_pipewire);
        gacast_platform::audio_defaults().input
    }

    fn default_output(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        gacast_platform::set_pipewire_preinit(gacast_rtc::load_pipewire);
        gacast_platform::audio_defaults().output
    }

    fn defaults(&self) -> (Option<String>, Option<String>) {
        #[cfg(target_os = "linux")]
        gacast_platform::set_pipewire_preinit(gacast_rtc::load_pipewire);
        let d = gacast_platform::audio_defaults();
        (d.input, d.output)
    }

    fn default_aliases(&self) -> Vec<String> {
        gacast_platform::default_device_aliases()
            .iter()
            .map(|&n| n.to_owned())
            .collect()
    }

    fn default_streams_follow(&self) -> bool {
        gacast_platform::default_streams_follow()
    }

    fn watch_defaults(&self, mut changed: DefaultsChanged) -> Option<Box<dyn Send>> {
        #[cfg(target_os = "linux")]
        gacast_platform::set_pipewire_preinit(gacast_rtc::load_pipewire);
        let watch = gacast_platform::AudioDefaultsWatch::start(move |d| changed(d.input, d.output));
        Some(Box::new(watch))
    }

    #[cfg(target_os = "linux")]
    fn system_playback(
        &self,
        output: Option<&str>,
        far: FarEnd,
        live: Arc<AtomicBool>,
    ) -> Option<Box<dyn Send>> {
        gacast_platform::set_pipewire_preinit(gacast_rtc::load_pipewire);
        Some(Box::new(gacast_platform::PlaybackMonitor::start_for(
            output, far, live,
        )))
    }
}

/// Plays nothing.
struct Discard;

/// Why joining failed: the words for the user and the kind core decides on.
struct JoinFailure {
    text: Message,
    kind: CallFailure,
}

impl JoinFailure {
    fn other(text: Message) -> Self {
        Self {
            text,
            kind: CallFailure::Other,
        }
    }

    fn from_matrix(e: gacast_matrix::Error) -> Self {
        tracing::warn!("joining the call failed on the Matrix side: {e}");
        Self {
            text: e.user_message(),
            kind: if e.is_forbidden() {
                CallFailure::Forbidden
            } else {
                CallFailure::Other
            },
        }
    }
}

/// The jwt service answers 403 when the user may not join this room's call. That is the
/// kind core shows as "not allowed", not a free-text guess.
fn jwt_failure(e: gacast_rtc::Error) -> JoinFailure {
    tracing::warn!("the call server gave no LiveKit token: {e}");
    JoinFailure {
        text: Message::with_error("call.refused", &e),
        kind: match e {
            gacast_rtc::Error::Jwt { status: 403, .. } => CallFailure::Forbidden,
            _ => CallFailure::Other,
        },
    }
}

impl AudioSink for Discard {
    fn write(&mut self, _frame: &[i16]) {}
}

/// What the user chose, for the next call and the running one.
#[derive(Debug, Clone)]
struct Settings {
    call_server: Option<String>,
    input: Option<String>,
    output: Option<String>,
    muted: bool,
    deafened: bool,
    noise_suppression: bool,
    echo_cancellation: bool,
    gain_control: bool,
    voice_gate: VoiceGate,
    /// The microphone's level in percent.
    input_level: u16,
    /// Whether the user wants the camera on. It starts when the call is up.
    camera: bool,
    /// How loud the user hears people, where it is not the default. Kept for the account,
    /// so it outlives a call.
    volumes: BTreeMap<(UserId, CallAudio), Volume>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            call_server: None,
            input: None,
            output: None,
            muted: false,
            deafened: false,
            // The microphone processing is on until the account says otherwise.
            noise_suppression: true,
            echo_cancellation: true,
            gain_control: true,
            voice_gate: VoiceGate::default(),
            input_level: gacast_core::AudioSettings::DEFAULT_LEVEL,
            camera: false,
            volumes: BTreeMap::new(),
        }
    }
}

/// What the video worker is asked to do, in order.
pub(crate) enum VideoCmd {
    Camera(bool),
    /// With `None` the platform decides how the user picks, or gacast's picker opens.
    Screen(Option<ScreenSourceId>),
    StopScreen,
    /// A capture of ours ended on its own: stop publishing it and say why.
    Ended(VideoKind, String),
}

/// A call that is up.
struct Live {
    session: Arc<RtcSession>,
    /// Live switches of the microphone chain.
    mic: MicControls,
    /// Hands the call another microphone.
    input_switch: DeviceSwitch<dyn AudioSource>,
    /// Hands the call other speakers.
    output_switch: DeviceSwitch<dyn AudioSink>,
    /// The devices the call opened when it connected, `None` for the default ones.
    opened_input: Option<String>,
    opened_output: Option<String>,
    /// What echo cancellation hears as played.
    reference: EchoReference,
    session_denoise: Option<JoinHandle<()>>,
    /// The denoise choice count the join settled the chain under.
    denoise_generation: u64,
    membership: Option<CallSession>,
    tasks: Vec<JoinHandle<()>>,
}

/// The far end of a call's echo cancellation: the system's playback while the backend
/// records it, and the call's own playback tap otherwise. Both write into one far end through
/// gated handles, and `system` picks the one that is heard.
struct EchoReference {
    far: FarEnd,
    system: Arc<AtomicBool>,
    /// Keeps the system's playback recording; `None` when the backend cannot record it.
    monitor: Option<Box<dyn Send>>,
}

impl EchoReference {
    fn new(audio: &dyn AudioBackend, output: Option<&str>) -> Self {
        let far = FarEnd::new();
        let system = Arc::new(AtomicBool::new(false));
        let monitor =
            audio.system_playback(output, far.gated(system.clone(), true), system.clone());
        if monitor.is_some() {
            tracing::info!("echo cancellation hears everything the system plays");
        }
        Self {
            far,
            system,
            monitor,
        }
    }

    /// The handle the call's own playback tap writes through.
    fn tap(&self) -> FarEnd {
        self.far.gated(self.system.clone(), false)
    }

    /// Follows a change of speakers: the system's playback only counts on speakers that
    /// play through it.
    fn follow(&mut self, audio: &dyn AudioBackend, output: Option<&str>) {
        let monitor = audio.system_playback(
            output,
            self.far.gated(self.system.clone(), true),
            self.system.clone(),
        );
        // The old monitor clears the switch as it goes; the new one sets it on its next tick.
        self.monitor = monitor;
    }
}

impl Live {
    /// Sends the leave event, then leaves LiveKit. Never fails; problems are logged.
    async fn close(mut self) {
        if let Some(t) = self.session_denoise.take() {
            t.abort();
        }
        for t in &self.tasks {
            t.abort();
        }
        for t in self.tasks.drain(..) {
            let _ = t.await;
        }
        if let Some(membership) = self.membership.take()
            && let Err(e) = membership.leave().await
        {
            tracing::warn!("sending the call leave event failed: {e}");
        }
        match Arc::try_unwrap(self.session) {
            Ok(session) => {
                if let Err(e) = session.close().await {
                    tracing::warn!("leaving LiveKit failed: {e}");
                }
            }
            // Dropping the last handle stops the media tasks.
            Err(shared) => drop(shared),
        }
    }
}

/// The microphone test of Settings while it runs: the chosen microphone through its own
/// chain, read every 10 ms on a thread of its own, and replayed on the chosen speakers.
/// Dropping it stops the thread, which drops the chain and the speakers and closes both.
struct MicTest {
    controls: MicControls,
    stop: Arc<AtomicBool>,
    /// What the replay does, as [`phase_code`] stores it.
    phase: Arc<AtomicU8>,
    /// Loads the noise model into the chain.
    denoise: Option<JoinHandle<()>>,
}

fn phase_code(phase: ReplayPhase) -> u8 {
    match phase {
        ReplayPhase::Listening => 0,
        ReplayPhase::Recording => 1,
        ReplayPhase::Playing => 2,
    }
}

fn test_phase(code: u8) -> MicTestPhase {
    match code {
        1 => MicTestPhase::Recording,
        2 => MicTestPhase::Playing,
        _ => MicTestPhase::Listening,
    }
}

impl Drop for MicTest {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.denoise.take() {
            t.abort();
        }
    }
}

/// Reads `chain` at the pace of the microphone until `stop` is set, and plays what the
/// replay hands back on `speakers`. Silence goes out between replays, so the speakers' stream
/// runs evenly and a replay starts without a gap.
fn run_mic_test(
    mut chain: MicChain,
    mut speakers: Box<dyn AudioSink>,
    stop: &AtomicBool,
    phase: &AtomicU8,
) {
    const FRAME: Duration = Duration::from_millis(10);
    // Frames a replay starts ahead of the clock, so a late tick does not run the speakers
    // dry. The sink keeps up to 250 ms.
    const LEAD_FRAMES: usize = 4;
    let mut frame = [0i16; FRAME_SAMPLES];
    let mut out = [0i16; FRAME_SAMPLES];
    let mut replay = Replay::new();
    let mut next = std::time::Instant::now();
    while !stop.load(Ordering::Relaxed) {
        chain.read(&mut frame);
        let was_playing = replay.phase() == ReplayPhase::Playing;
        replay.step(&frame, &mut out);
        speakers.write(&out);
        if !was_playing && replay.phase() == ReplayPhase::Playing {
            for _ in 0..LEAD_FRAMES {
                replay.step(&frame, &mut out);
                speakers.write(&out);
            }
        }
        phase.store(phase_code(replay.phase()), Ordering::Relaxed);
        next += FRAME;
        let now = std::time::Instant::now();
        match next.checked_duration_since(now) {
            Some(wait) => std::thread::sleep(wait),
            // Fell behind (the machine slept, a slow frame): carry on from now.
            None => next = now,
        }
    }
}

type JoinHook = Arc<dyn Fn() + Send + Sync>;

pub(crate) struct Calls {
    matrix: MatrixHandle,
    queue: UnboundedSender<Item>,
    audio: Arc<dyn AudioBackend>,
    video: Arc<Video>,
    video_tx: UnboundedSender<VideoCmd>,
    video_rx: Mutex<Option<UnboundedReceiver<VideoCmd>>>,
    http: reqwest::Client,
    /// Bumped by every join and leave, so an older join knows it was replaced.
    generation: AtomicU64,
    live: AsyncMutex<Option<Live>>,
    /// The microphone level of the call that is up. The UI thread reads it every frame, so
    /// it sits outside the async lock.
    mic_level: Mutex<Option<gacast_media::LevelGauge>>,
    /// The microphone chain of the call that is up, for the meter of Settings. Outside the
    /// async lock for the same reason.
    live_mic: Mutex<Option<MicControls>>,
    /// The microphone test, while it runs.
    mic_test: Mutex<Option<MicTest>>,
    /// Bumped by every start and stop of the test, so a start that opened the microphone
    /// after a later stop throws it away.
    mic_test_generation: AtomicU64,
    settings: Mutex<Settings>,
    /// The speakers' level, shared with every call's speakers, so a change applies at once.
    output_level: Level,
    denoise: Arc<DenoiseHost>,
    /// Runs when a join has connected and before it installs the live call. Tests use it to
    /// act in that window.
    before_install: Mutex<Option<JoinHook>>,
    /// The echo tuning of each microphone and speakers the echo setup made a profile for.
    echo_tunings: Mutex<HashMap<(String, String), gacast_media::EchoTuning>>,
    /// Stops the echo setup that runs.
    echo_cancel: Mutex<Option<Arc<AtomicBool>>>,
}

/// Makes the chain's switches match the settings.
/// Plays everyone at the user's volumes. Someone missing plays as they arrive.
fn apply_volumes(session: &RtcSession, volumes: &BTreeMap<(UserId, CallAudio), Volume>) {
    for ((user, audio), volume) in volumes {
        session.set_gain(user.as_str(), *audio, volume.gain());
    }
}

/// How a [`CallAudio`] is stored.
pub(crate) fn encode_audio(audio: CallAudio) -> &'static str {
    match audio {
        CallAudio::Person => "person",
        CallAudio::Microphone => "microphone",
        CallAudio::Screen => "screen",
    }
}

/// Reads what [`encode_audio`] wrote. Anything else is `None`.
pub(crate) fn decode_audio(stored: &str) -> Option<CallAudio> {
    match stored {
        "person" => Some(CallAudio::Person),
        "microphone" => Some(CallAudio::Microphone),
        "screen" => Some(CallAudio::Screen),
        _ => None,
    }
}

fn apply_mic_flags(mic: &MicControls, flags: &Settings) {
    mic.set_noise_suppression(flags.noise_suppression);
    mic.set_echo_cancellation(flags.echo_cancellation);
    mic.set_gain_control(flags.gain_control);
    mic.set_voice_gate(gate_settings(flags.voice_gate));
    mic.set_level(flags.input_level);
}

/// The account's voice gate as the microphone chain takes it.
pub(crate) fn gate_settings(gate: VoiceGate) -> GateSettings {
    GateSettings {
        mode: match gate.mode {
            VoiceGateMode::Off => GateMode::Off,
            VoiceGateMode::Automatic => GateMode::Automatic,
            VoiceGateMode::Manual => GateMode::Manual,
        },
        threshold_db: f32::from(gate.threshold_db),
        release_ms: u32::from(gate.release_ms),
    }
}

/// The voice gate as the account stores it: `mode:threshold:release`, such as
/// `manual:-40:250`.
pub(crate) fn encode_gate(gate: VoiceGate) -> String {
    let mode = match gate.mode {
        VoiceGateMode::Off => "off",
        VoiceGateMode::Automatic => "auto",
        VoiceGateMode::Manual => "manual",
    };
    format!("{mode}:{}:{}", gate.threshold_db, gate.release_ms)
}

/// Reads what [`encode_gate`] wrote. Anything else, or nothing, is the default gate (off).
/// A number that does not parse keeps its default; one out of range is clamped.
pub(crate) fn decode_gate(stored: Option<&str>) -> VoiceGate {
    let mut gate = VoiceGate::default();
    let Some(stored) = stored else { return gate };
    let mut parts = stored.split(':');
    gate.mode = match parts.next() {
        Some("auto") => VoiceGateMode::Automatic,
        Some("manual") => VoiceGateMode::Manual,
        _ => VoiceGateMode::Off,
    };
    if let Some(t) = parts.next().and_then(|t| t.parse().ok()) {
        gate.threshold_db = t;
    }
    if let Some(r) = parts.next().and_then(|r| r.parse().ok()) {
        gate.release_ms = r;
    }
    gate.clamped()
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Splits `{mxid}:{device_id}` at the last colon.
#[cfg(test)]
fn split_identity(identity: &str) -> (&str, &str) {
    identity.rsplit_once(':').unwrap_or((identity, ""))
}

/// One row of the participant list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    identity: String,
    speaking: bool,
    muted: bool,
    encrypted: bool,
    camera: bool,
    screen: bool,
    /// The identity showed it sends media: a track arrived, was muted, or spoke. A member
    /// who only listens on this SFU never does.
    media: bool,
}

#[cfg(test)]
fn participants(rows: &[Row]) -> Vec<CallParticipant> {
    participants_by(rows, &|identity| {
        let (user, device) = split_identity(identity);
        (user.to_owned(), device.to_owned())
    })
}

/// The rows as the UI lists them, one per Matrix user and device. `who` names the Matrix
/// user and device of a LiveKit identity. Someone it names no Matrix user for is left out.
///
/// With newer call servers every member publishes on the SFU of their own homeserver and
/// listens on the others' under a hashed name, which `who` knows from the membership. So
/// one device can be two identities: a listener on our SFU and a publisher on theirs. It is
/// listed once, as the identity that sends media, and speaks or shows a picture if either
/// does. The UI keys its rows by user and device and cannot hold the same one twice.
fn participants_by(rows: &[Row], who: &dyn Fn(&str) -> (String, String)) -> Vec<CallParticipant> {
    let mut out: Vec<(bool, CallParticipant)> = Vec::new();
    for r in rows {
        let (user, device) = who(&r.identity);
        let Ok(user) = UserId::new(&user) else {
            continue;
        };
        let p = CallParticipant {
            user,
            device,
            display_name: None,
            speaking: r.speaking,
            muted: r.muted,
            // LiveKit counts a participant with no tracks as not encrypted. A member of a call
            // across servers is such a listener on our SFU and sends their media on theirs:
            // what sends nothing leaks nothing.
            encrypted: r.encrypted || !r.media,
            camera: r.camera,
            screen: r.screen,
        };
        match out
            .iter_mut()
            .find(|(_, q)| q.user == p.user && q.device == p.device)
        {
            Some((media, q)) => {
                let (speaking, camera, screen) = (
                    q.speaking || p.speaking,
                    q.camera || p.camera,
                    q.screen || p.screen,
                );
                if r.media && !*media {
                    *media = true;
                    *q = p;
                }
                q.speaking = speaking;
                q.camera = camera;
                q.screen = screen;
            }
            None => out.push((r.media, p)),
        }
    }
    out.into_iter().map(|(_, p)| p).collect()
}

/// Applies one LiveKit event to the rows. True if the list changed.
fn apply_rtc(rows: &mut Vec<Row>, event: &RtcEvent) -> bool {
    let before = rows.clone();
    match event {
        RtcEvent::Joined(p) => match rows.iter_mut().find(|r| r.identity == p.identity) {
            Some(r) => {
                r.muted = p.muted;
                // A listener of the same identity on another SFU has no tracks: it does not
                // make the publisher's encrypted media read as plain.
                if p.encrypted || !r.media {
                    r.encrypted = p.encrypted;
                }
                r.media |= p.muted || p.encrypted;
            }
            None => rows.push(Row {
                identity: p.identity.clone(),
                speaking: false,
                muted: p.muted,
                encrypted: p.encrypted,
                camera: false,
                screen: false,
                media: p.muted || p.encrypted,
            }),
        },
        RtcEvent::Left { identity } => rows.retain(|r| r.identity != *identity),
        RtcEvent::Speaking { identity, speaking } => {
            if let Some(r) = rows.iter_mut().find(|r| r.identity == *identity) {
                r.speaking = *speaking;
                r.media |= *speaking;
            }
        }
        RtcEvent::Muted { identity, muted } => {
            if let Some(r) = rows.iter_mut().find(|r| r.identity == *identity) {
                r.muted = *muted;
                r.media = true;
                if *muted {
                    r.speaking = false;
                }
            }
        }
        RtcEvent::Encrypted {
            identity,
            encrypted,
        } => {
            if let Some(r) = rows.iter_mut().find(|r| r.identity == *identity) {
                r.encrypted = *encrypted;
                // The last track gone reads as not encrypted, which sends nothing either.
                r.media |= *encrypted;
            }
        }
        RtcEvent::VideoPublished { identity, kind } => set_video(rows, identity, *kind, true),
        RtcEvent::VideoUnpublished { identity, kind } => set_video(rows, identity, *kind, false),
        RtcEvent::State(_) | RtcEvent::VideoEnded { .. } | RtcEvent::Names => {}
    }
    *rows != before
}

fn set_video(rows: &mut [Row], identity: &str, kind: VideoKind, on: bool) {
    if let Some(r) = rows.iter_mut().find(|r| r.identity == identity) {
        r.media |= on;
        match kind {
            VideoKind::Camera => r.camera = on,
            VideoKind::Screen => r.screen = on,
        }
    }
}

impl Calls {
    pub(crate) fn new(
        matrix: MatrixHandle,
        queue: UnboundedSender<Item>,
        audio: Arc<dyn AudioBackend>,
        video: Arc<Video>,
    ) -> Arc<Self> {
        let denoise = DenoiseHost::new(queue.clone());
        Self::with_denoise(matrix, queue, audio, video, denoise)
    }

    /// Like [`Calls::new`] with the noise model host supplied, so tests can say which GPUs
    /// the machine has.
    pub(crate) fn with_denoise(
        matrix: MatrixHandle,
        queue: UnboundedSender<Item>,
        audio: Arc<dyn AudioBackend>,
        video: Arc<Video>,
        denoise: Arc<DenoiseHost>,
    ) -> Arc<Self> {
        let (video_tx, video_rx) = tokio::sync::mpsc::unbounded_channel();
        Arc::new(Self {
            matrix,
            queue,
            audio,
            video,
            video_tx,
            video_rx: Mutex::new(Some(video_rx)),
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(15))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            generation: AtomicU64::new(0),
            live: AsyncMutex::new(None),
            mic_level: Mutex::new(None),
            live_mic: Mutex::new(None),
            mic_test: Mutex::new(None),
            mic_test_generation: AtomicU64::new(0),
            settings: Mutex::default(),
            output_level: Level::default(),
            denoise,
            before_install: Mutex::new(None),
            echo_tunings: Mutex::default(),
            echo_cancel: Mutex::new(None),
        })
    }

    pub(crate) fn audio(&self) -> &Arc<dyn AudioBackend> {
        &self.audio
    }

    pub(crate) fn denoise(&self) -> &Arc<DenoiseHost> {
        &self.denoise
    }

    pub(crate) fn video(&self) -> &Arc<Video> {
        &self.video
    }

    /// Opens the camera again, for a new choice, when it is on.
    pub(crate) fn restart_camera(&self) {
        if lock(&self.settings).camera {
            let _ = self.video_tx.send(VideoCmd::Camera(true));
        }
    }

    /// Queues a camera or screen request for the worker.
    pub(crate) fn video_command(&self, cmd: VideoCmd) {
        if let VideoCmd::Camera(on) = &cmd {
            lock(&self.settings).camera = *on;
        }
        let _ = self.video_tx.send(cmd);
    }

    fn emit(&self, event: Event) {
        let _ = self.queue.send(Item::Event(event));
    }

    fn current(&self, generation: u64) -> bool {
        self.generation.load(Ordering::SeqCst) == generation
    }

    // --- settings ---

    pub(crate) fn set_call_server(&self, server: Option<String>) {
        lock(&self.settings).call_server = server;
    }

    /// The microphone for the running call and the next one. A test that runs switches over
    /// to it too.
    pub(crate) fn set_input(self: &Arc<Self>, name: Option<String>) {
        lock(&self.settings).input = name;
        if lock(&self.mic_test).is_some() {
            self.start_mic_test();
        }
        self.switch_live_input();
        self.retune_live();
    }

    /// The speakers for the running call and the next one. A test that runs replays on them
    /// too.
    pub(crate) fn set_output(self: &Arc<Self>, name: Option<String>) {
        lock(&self.settings).output = name;
        if lock(&self.mic_test).is_some() {
            self.start_mic_test();
        }
        self.switch_live_output();
        self.retune_live();
    }

    // --- echo setup ---

    /// The echo tuning for a microphone and speakers, `None` for the default ones: the one of
    /// their echo profile, or AEC3's own without one.
    fn echo_tuning_for(
        &self,
        input: Option<&str>,
        output: Option<&str>,
    ) -> gacast_media::EchoTuning {
        let (Some(input), Some(output)) = self.echo_devices(input, output) else {
            return gacast_media::EchoTuning::default();
        };
        lock(&self.echo_tunings)
            .get(&(input, output))
            .copied()
            .unwrap_or_default()
    }

    /// The devices behind the choices `input` and `output` by name, as core's
    /// `echo_devices` names them: a choice of the default, or of a name that stands for it,
    /// is the system's default device.
    fn echo_devices(
        &self,
        input: Option<&str>,
        output: Option<&str>,
    ) -> (Option<String>, Option<String>) {
        let aliases = self.audio.default_aliases();
        let is_default = |c: Option<&str>| c.is_none_or(|n| aliases.iter().any(|a| a == n));
        let (default_input, default_output) = if is_default(input) || is_default(output) {
            self.audio.defaults()
        } else {
            (None, None)
        };
        let resolve = |choice: Option<&str>, default: Option<String>| {
            if is_default(choice) {
                default.or_else(|| choice.map(str::to_owned))
            } else {
                choice.map(str::to_owned)
            }
        };
        (
            resolve(input, default_input),
            resolve(output, default_output),
        )
    }

    /// The system's default devices changed, the input when `input` and the output when
    /// `output`. A running call takes on the echo profile of the new ones. Where streams
    /// stay on the device they opened, a call and a microphone test on the default also
    /// open the new default.
    pub(crate) fn defaults_changed(self: &Arc<Self>, input: bool, output: bool) {
        if !self.audio.default_streams_follow() {
            let aliases = self.audio.default_aliases();
            let on_default =
                |c: &Option<String>| c.as_ref().is_none_or(|n| aliases.iter().any(|a| a == n));
            let (input_moved, output_moved) = {
                let s = lock(&self.settings);
                (
                    input && on_default(&s.input),
                    output && on_default(&s.output),
                )
            };
            if input_moved {
                self.switch_live_input();
            }
            if output_moved {
                self.switch_live_output();
            }
            if (input_moved || output_moved) && lock(&self.mic_test).is_some() {
                self.start_mic_test();
            }
        }
        self.retune_live();
    }

    /// Gives the running call the echo tuning of the devices chosen now. Off the caller's
    /// thread: finding the default devices asks the system.
    fn retune_live(self: &Arc<Self>) {
        let calls = self.clone();
        tokio::spawn(async move {
            let Some(mic) = lock(&calls.live_mic).clone() else {
                return;
            };
            let (input, output) = {
                let s = lock(&calls.settings);
                (s.input.clone(), s.output.clone())
            };
            let c = calls.clone();
            let tuning = tokio::task::spawn_blocking(move || {
                c.echo_tuning_for(input.as_deref(), output.as_deref())
            })
            .await;
            if let Ok(tuning) = tuning {
                mic.set_echo_tuning(tuning);
            }
        });
    }

    /// The account's echo profiles, in place of the ones known so far.
    pub(crate) fn set_echo_profiles(self: &Arc<Self>, profiles: &[gacast_core::EchoProfile]) {
        *lock(&self.echo_tunings) = profiles
            .iter()
            .map(|p| {
                (
                    (p.input.clone(), p.output.clone()),
                    crate::echo::tuning(&p.tuning),
                )
            })
            .collect();
        self.retune_live();
    }

    /// Adds or replaces the echo profile of its devices.
    pub(crate) fn set_echo_profile(self: &Arc<Self>, p: &gacast_core::EchoProfile) {
        lock(&self.echo_tunings).insert(
            (p.input.clone(), p.output.clone()),
            crate::echo::tuning(&p.tuning),
        );
        self.retune_live();
    }

    /// Forgets the echo profile of `input` and `output`.
    pub(crate) fn remove_echo_profile(self: &Arc<Self>, input: &str, output: &str) {
        lock(&self.echo_tunings).remove(&(input.to_owned(), output.to_owned()));
        self.retune_live();
    }

    /// Runs the echo setup on the microphone `input` and the speakers `output`, as the user
    /// chose them (`None` for the default), in real time on a thread of its own, and tells
    /// core of each step. Starting stops one that runs. `None` when it was stopped.
    pub(crate) async fn run_echo_setup(
        self: &Arc<Self>,
        input: Option<String>,
        output: Option<String>,
    ) -> Option<Result<gacast_media::calibrate::Outcome, Message>> {
        let cancel = Arc::new(AtomicBool::new(false));
        if let Some(old) = lock(&self.echo_cancel).replace(cancel.clone()) {
            old.store(true, Ordering::SeqCst);
        }
        let audio = self.audio.clone();
        let queue = self.queue.clone();
        let flag = cancel.clone();
        let ran = tokio::task::spawn_blocking(move || {
            let source = audio
                .source(input.as_deref())
                .map_err(|e| Message::with_error("echo.failed.microphone", e))?;
            let sink = audio
                .sink(output.as_deref())
                .map_err(|e| Message::with_error("echo.failed.speakers", e))?;
            gacast_media::calibrate::run(source, sink, true, &flag, |step| {
                let _ = queue.send(Item::Event(Event::EchoSetupProgress(crate::echo::step(
                    step,
                ))));
            })
            .map_err(|e| match e {
                gacast_media::calibrate::SetupError::NoMicrophone => {
                    Message::new("echo.failed.silent")
                }
                gacast_media::calibrate::SetupError::Cancelled => Message::new("echo.cancelled"),
            })
        })
        .await;
        {
            let mut slot = lock(&self.echo_cancel);
            if slot.as_ref().is_some_and(|c| Arc::ptr_eq(c, &cancel)) {
                *slot = None;
            }
        }
        if cancel.load(Ordering::SeqCst) {
            return None;
        }
        Some(match ran {
            Ok(r) => r,
            Err(e) => Err(Message::with_error("echo.stopped", e)),
        })
    }

    /// Stops the echo setup that runs, if one does.
    pub(crate) fn cancel_echo_setup(&self) {
        if let Some(cancel) = lock(&self.echo_cancel).take() {
            cancel.store(true, Ordering::SeqCst);
        }
    }

    /// Opens the chosen microphone off the command loop and moves the running call over to
    /// it. Nothing happens without a call: a call that is still connecting compares when it
    /// is up.
    fn switch_live_input(self: &Arc<Self>) {
        let calls = self.clone();
        tokio::spawn(async move {
            let Some(switch) = calls
                .live
                .lock()
                .await
                .as_ref()
                .map(|l| l.input_switch.clone())
            else {
                return;
            };
            let name = lock(&calls.settings).input.clone();
            let audio = calls.audio.clone();
            let want = name.clone();
            let opened = tokio::task::spawn_blocking(move || audio.source(want.as_deref())).await;
            let source = match opened {
                Ok(Ok(source)) => source,
                Ok(Err(e)) => {
                    return tracing::warn!("the new microphone did not open, keeping the old: {e}");
                }
                Err(e) => return tracing::warn!("opening the new microphone failed: {e}"),
            };
            // Under the settings lock, so a later pick that opened sooner is not undone.
            let stale = {
                let settings = lock(&calls.settings);
                if settings.input == name {
                    switch.set(source)
                } else {
                    Some(source)
                }
            };
            drop(stale);
        });
    }

    /// Like [`Calls::switch_live_input`], for the speakers.
    fn switch_live_output(self: &Arc<Self>) {
        let calls = self.clone();
        tokio::spawn(async move {
            let Some(switch) = calls
                .live
                .lock()
                .await
                .as_ref()
                .map(|l| l.output_switch.clone())
            else {
                return;
            };
            let name = lock(&calls.settings).output.clone();
            let audio = calls.audio.clone();
            let want = name.clone();
            let opened = tokio::task::spawn_blocking(move || audio.sink(want.as_deref())).await;
            let sink = match opened {
                Ok(Ok(sink)) => sink,
                Ok(Err(e)) => {
                    return tracing::warn!("the new speakers did not open, keeping the old: {e}");
                }
                Err(e) => return tracing::warn!("opening the new speakers failed: {e}"),
            };
            let (stale, current) = {
                let settings = lock(&calls.settings);
                if settings.output == name {
                    (switch.set(sink), true)
                } else {
                    (Some(sink), false)
                }
            };
            drop(stale);
            if current && let Some(live) = calls.live.lock().await.as_mut() {
                live.reference.follow(calls.audio.as_ref(), name.as_deref());
            }
        });
    }

    /// The microphone the user chose, `None` for the default one.
    pub(crate) fn input(&self) -> Option<String> {
        lock(&self.settings).input.clone()
    }

    /// The speakers the user chose, `None` for the default ones.
    pub(crate) fn output(&self) -> Option<String> {
        lock(&self.settings).output.clone()
    }

    /// Mutes or unmutes. Applies at once in a call and, in one that is still starting, when it
    /// connects.
    pub(crate) async fn set_muted(&self, muted: bool) {
        lock(&self.settings).muted = muted;
        if let Some(live) = self.live.lock().await.as_ref() {
            live.session.set_muted(muted);
        }
    }

    /// Sets the three processing switches for the next call, without touching a running one.
    pub(crate) fn set_processing(&self, noise_suppression: bool, echo: bool, gain: bool) {
        let mut s = lock(&self.settings);
        s.noise_suppression = noise_suppression;
        s.echo_cancellation = echo;
        s.gain_control = gain;
    }

    /// The voice gate for the next call, without touching a running one.
    pub(crate) fn set_voice_gate_choice(&self, gate: VoiceGate) {
        lock(&self.settings).voice_gate = gate;
    }

    /// The voice gate applies at once to the running call, and to the next one.
    pub(crate) async fn set_voice_gate(&self, gate: VoiceGate) {
        lock(&self.settings).voice_gate = gate;
        self.with_test_mic(|mic| mic.set_voice_gate(gate_settings(gate)));
        if let Some(live) = self.live.lock().await.as_ref() {
            live.mic.set_voice_gate(gate_settings(gate));
        }
    }

    /// The microphone's level for the next call, without touching a running one.
    pub(crate) fn set_input_level_choice(&self, percent: u16) {
        lock(&self.settings).input_level = percent;
    }

    /// The microphone's level applies at once to the running call and the test, and to the
    /// next call.
    pub(crate) async fn set_input_level(&self, percent: u16) {
        lock(&self.settings).input_level = percent;
        self.with_test_mic(|mic| mic.set_level(percent));
        if let Some(live) = self.live.lock().await.as_ref() {
            live.mic.set_level(percent);
        }
    }

    /// The speakers' level, for the running call and the next one.
    pub(crate) fn set_output_level(&self, percent: u16) {
        self.output_level.set(percent);
    }

    /// The three switches apply at once to the running call, and to the next one.
    pub(crate) async fn set_noise_suppression(&self, on: bool) {
        lock(&self.settings).noise_suppression = on;
        self.with_test_mic(|mic| mic.set_noise_suppression(on));
        if let Some(live) = self.live.lock().await.as_ref() {
            live.mic.set_noise_suppression(on);
        }
    }

    pub(crate) async fn set_echo_cancellation(&self, on: bool) {
        lock(&self.settings).echo_cancellation = on;
        self.with_test_mic(|mic| mic.set_echo_cancellation(on));
        if let Some(live) = self.live.lock().await.as_ref() {
            live.mic.set_echo_cancellation(on);
        }
    }

    pub(crate) async fn set_gain_control(&self, on: bool) {
        lock(&self.settings).gain_control = on;
        self.with_test_mic(|mic| mic.set_gain_control(on));
        if let Some(live) = self.live.lock().await.as_ref() {
            live.mic.set_gain_control(on);
        }
    }

    /// Where the noise model runs: kept for the next call and applied to the running one,
    /// which swaps its model between two hops once the new one is built.
    pub(crate) async fn set_denoise_device(self: &Arc<Self>, device: &DenoiseDevice) {
        self.denoise.set_choice(to_choice(device));
        if let Some(test) = lock(&self.mic_test).as_mut() {
            let old = test.denoise.replace(self.settle_mic(&test.controls, false));
            if let Some(old) = old {
                old.abort();
            }
        }
        match self.live.lock().await.as_ref() {
            Some(live) => {
                drop(self.settle_mic(&live.mic, false));
            }
            // No call to carry the probe: run it so Profile shows the result now.
            None => self.denoise.probe_in_background(),
        }
    }

    /// The account's stored volumes, in place of the ones held. Applies to the running call.
    pub(crate) async fn set_volumes(&self, volumes: &[(UserId, CallAudio, Volume)]) {
        let old = std::mem::replace(
            &mut lock(&self.settings).volumes,
            volumes
                .iter()
                .filter(|(_, _, v)| !v.is_default())
                .map(|(user, audio, v)| ((user.clone(), *audio), *v))
                .collect(),
        );
        // A join that installs its call after this reads the new settings itself.
        if let Some(live) = self.live.lock().await.as_ref() {
            // A volume the new set leaves out goes back to the default.
            for (user, audio) in old.keys() {
                live.session
                    .set_gain(user.as_str(), *audio, Volume::default().gain());
            }
            apply_volumes(&live.session, &lock(&self.settings).volumes);
        }
    }

    /// How loud the user hears `audio` of `user`, in this call and the next.
    pub(crate) async fn set_volume(&self, user: UserId, audio: CallAudio, volume: Volume) {
        {
            let mut s = lock(&self.settings);
            if volume.is_default() {
                s.volumes.remove(&(user.clone(), audio));
            } else {
                s.volumes.insert((user.clone(), audio), volume);
            }
        }
        if let Some(live) = self.live.lock().await.as_ref() {
            live.session.set_gain(user.as_str(), audio, volume.gain());
        }
    }

    pub(crate) async fn set_deafened(&self, deafened: bool) {
        lock(&self.settings).deafened = deafened;
        if let Some(live) = self.live.lock().await.as_ref() {
            live.session.set_deafened(deafened);
        }
    }

    // --- join and leave ---

    /// Joins the call of `room`, leaving any other call first. Reports the outcome as
    /// `CallState` events.
    /// Call from the command loop, before spawning [`Calls::join`], so command order decides.
    pub(crate) fn begin_join(&self) -> u64 {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let mut s = lock(&self.settings);
        s.muted = false;
        s.deafened = false;
        s.camera = false;
        generation
    }

    /// Call from the command loop, before spawning [`Calls::leave`].
    pub(crate) fn begin_leave(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub(crate) async fn join(self: &Arc<Self>, room: RoomId, generation: u64) {
        // A later command already replaced this one; it reports.
        if !self.current(generation) {
            return;
        }
        self.close_live().await;
        match self.connect(&room, generation).await {
            Ok(Some(live)) => {
                let hook = lock(&self.before_install).clone();
                if let Some(hook) = hook {
                    hook();
                }
                let mut slot = self.live.lock().await;
                if self.current(generation) {
                    // A switch flipped while connecting found no live call to tell.
                    // Read the settings again, under the lock the setters need.
                    let flags = lock(&self.settings).clone();
                    live.session.set_muted(flags.muted);
                    live.session.set_deafened(flags.deafened);
                    apply_volumes(&live.session, &flags.volumes);
                    apply_mic_flags(&live.mic, &flags);
                    self.catch_up_denoise(&live.mic, live.denoise_generation);
                    *lock(&self.mic_level) = Some(live.session.mic_level());
                    *lock(&self.live_mic) = Some(live.mic.clone());
                    // A device picked while connecting found no call to switch.
                    let (input_moved, output_moved) = (
                        flags.input != live.opened_input,
                        flags.output != live.opened_output,
                    );
                    *slot = Some(live);
                    drop(slot);
                    if input_moved {
                        self.switch_live_input();
                    }
                    if output_moved {
                        self.switch_live_output();
                    }
                    self.emit(Event::CallState {
                        room,
                        state: CallPhase::Connected,
                    });
                    // A camera asked for while connecting starts now.
                    if lock(&self.settings).camera {
                        self.video_command(VideoCmd::Camera(true));
                    }
                } else {
                    drop(slot);
                    live.close().await;
                }
            }
            // Replaced by a newer join or a leave. That one reports.
            Ok(None) => {}
            Err(why) => {
                tracing::info!("joining the call failed: {}", why.text.describe());
                if self.current(generation) {
                    // A camera asked for while connecting has nothing to start in.
                    if std::mem::take(&mut lock(&self.settings).camera) {
                        self.emit(Event::OpFinished {
                            op: PendingOp::Camera,
                            error: None,
                        });
                    }
                    self.emit(Event::CallState {
                        room,
                        state: CallPhase::Failed(why.text, why.kind),
                    });
                }
            }
        }
    }

    /// Ends the call, if any, and any join that is still running.
    pub(crate) async fn leave(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.close_live().await;
    }

    /// Like [`Calls::leave`], but gives up waiting after [`LEAVE_TIMEOUT`].
    pub(crate) async fn leave_within_timeout(&self) {
        let generation = self.begin_leave();
        self.finish_leave_within_timeout(generation).await;
    }

    /// Closes the call for a leave started with [`Calls::begin_leave`], unless a later command
    /// has replaced it.
    pub(crate) async fn finish_leave_within_timeout(&self, generation: u64) {
        let close = async {
            if self.current(generation) {
                self.close_live().await;
            }
        };
        if tokio::time::timeout(LEAVE_TIMEOUT, close).await.is_err() {
            tracing::warn!("leaving the call took too long, going on");
        }
    }

    /// How loud the microphone is in percent and whether the user is speaking. Silent with
    /// no call.
    pub(crate) fn mic_level(&self) -> (u8, bool) {
        lock(&self.mic_level)
            .as_ref()
            .map_or((0, false), gacast_media::LevelGauge::get)
    }

    /// How loud the microphone is at each step of its processing: the call's chain while one
    /// is up, else the test's, with what its replay does. `None` with neither.
    pub(crate) fn mic_meter(&self) -> Option<MicMeter> {
        let (mic, replay) = match lock(&self.live_mic).clone() {
            Some(mic) => (mic, None),
            None => {
                let test = lock(&self.mic_test);
                let test = test.as_ref()?;
                let phase = test_phase(test.phase.load(Ordering::Relaxed));
                (test.controls.clone(), Some(phase))
            }
        };
        let r = mic.reading();
        Some(MicMeter {
            input: r.input,
            voice: r.voice,
            output: r.output,
            open: r.open,
            opens_at: r.opens_at,
            replay,
        })
    }

    /// Starts or stops the microphone test. Core turns it off when a call starts, so a call
    /// and a test never hold the microphone at once.
    pub(crate) fn test_microphone(self: &Arc<Self>, on: bool) {
        if on {
            self.start_mic_test();
        } else {
            self.mic_test_generation.fetch_add(1, Ordering::SeqCst);
            let old = lock(&self.mic_test).take();
            drop(old);
        }
    }

    /// Opens the chosen microphone and speakers for the test, replacing a test that runs. The
    /// devices open off the command loop. A microphone that will not open ends the test and
    /// tells core why. Speakers that will not open leave the test without its replay.
    fn start_mic_test(self: &Arc<Self>) {
        let generation = self.mic_test_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let old = lock(&self.mic_test).take();
        drop(old);
        let calls = self.clone();
        tokio::spawn(async move {
            let (input, output) = {
                let s = lock(&calls.settings);
                (s.input.clone(), s.output.clone())
            };
            let audio = calls.audio.clone();
            let (inp, out) = (input.clone(), output.clone());
            let opened = tokio::task::spawn_blocking(move || {
                let source = audio.source(inp.as_deref())?;
                let sink = audio.sink(out.as_deref()).unwrap_or_else(|e| {
                    tracing::warn!("no speakers, testing the microphone without replay: {e}");
                    Box::new(Discard)
                });
                Ok::<_, String>((source, sink))
            })
            .await;
            let (source, sink) = match opened {
                Ok(Ok(devices)) => devices,
                Ok(Err(e)) => return calls.mic_test_failed(generation, &e),
                Err(e) => return calls.mic_test_failed(generation, &e.to_string()),
            };
            let flags = lock(&calls.settings).clone();
            let controls = MicControls::new(
                flags.noise_suppression,
                flags.echo_cancellation,
                flags.gain_control,
            );
            controls.set_echo_tuning(calls.echo_tuning_for(input.as_deref(), output.as_deref()));
            let mut slot = lock(&calls.mic_test);
            if calls.mic_test_generation.load(Ordering::SeqCst) != generation {
                // Stopped or restarted while the devices opened.
                return;
            }
            // Echo cancellation hears the replay through the tee, as it hears a call. The
            // level comes before the tee, as in a call.
            let far = FarEnd::new();
            let chain = MicChain::new(source, far.clone(), controls.clone());
            let speakers: Box<dyn AudioSink> = Box::new(LeveledSink::new(
                Box::new(FarEndTee::new(sink, far)),
                calls.output_level.clone(),
            ));
            let stop = Arc::new(AtomicBool::new(false));
            let phase = Arc::new(AtomicU8::new(phase_code(ReplayPhase::Listening)));
            let (thread_stop, thread_phase) = (stop.clone(), phase.clone());
            if let Err(e) = std::thread::Builder::new()
                .name("gacast-mic-test".into())
                .spawn(move || run_mic_test(chain, speakers, &thread_stop, &thread_phase))
            {
                drop(slot);
                return calls.mic_test_failed(generation, &e.to_string());
            }
            let denoise = Some(calls.settle_mic(&controls, true));
            *slot = Some(MicTest {
                controls,
                stop,
                phase,
                denoise,
            });
        });
    }

    fn mic_test_failed(&self, generation: u64, why: &str) {
        if self.mic_test_generation.load(Ordering::SeqCst) != generation {
            return;
        }
        tracing::info!("the microphone test could not open the microphone: {why}");
        self.emit(Event::OpFinished {
            op: PendingOp::MicTest,
            error: Some(Message::with_error("call.mic_test_failed", why)),
        });
        let _ = self
            .queue
            .send(Item::Command(Command::TestMicrophone(false)));
    }

    /// Runs `f` on the test's chain, if the test runs.
    fn with_test_mic(&self, f: impl FnOnce(&MicControls)) {
        if let Some(test) = lock(&self.mic_test).as_ref() {
            f(&test.controls);
        }
    }

    async fn close_live(&self) {
        *lock(&self.mic_level) = None;
        *lock(&self.live_mic) = None;
        let live = self.live.lock().await.take();
        if let Some(live) = live {
            live.close().await;
        }
        // Their pictures and ours are over with the call.
        self.video.frames().clear_remote();
        self.video.frames().set_own(VideoKind::Camera, None);
        self.video.frames().set_own(VideoKind::Screen, None);
    }

    /// Builds the call. `Ok(None)` if a newer join or a leave replaced this one while it ran.
    async fn connect(
        self: &Arc<Self>,
        room: &RoomId,
        generation: u64,
    ) -> Result<Option<Live>, JoinFailure> {
        let settings = lock(&self.settings).clone();
        let rtc = self.matrix.rtc().await.map_err(JoinFailure::from_matrix)?;
        let focus = rtc
            .focus(settings.call_server.as_deref(), room)
            .await
            .map_err(JoinFailure::from_matrix)?;
        if !self.current(generation) {
            return Ok(None);
        }
        tracing::info!(
            "joining the call of {room}: the call server is {}",
            focus.address()
        );
        let grant = self.grant(&rtc, &focus, room, false).await?;
        if !self.current(generation) {
            return Ok(None);
        }
        tracing::info!("the call server sent a token for LiveKit at {}", grant.url);

        let source = self
            .audio
            .source(settings.input.as_deref())
            .unwrap_or_else(|e| {
                tracing::warn!("no microphone, joining without one: {e}");
                Box::new(SilenceSource)
            });
        // The chain cleans the microphone: echo cancellation hears what the speakers play
        // through the far end tee, then noise suppression, then gain control. The speakers
        // record the far end in their stream callback, so it matches what they play. Where
        // the system's playback can be recorded, that replaces the tap, so other apps and
        // another gacast on the same computer are cancelled too.
        let reference = EchoReference::new(self.audio.as_ref(), settings.output.as_deref());
        let far = reference.far.clone();
        let tap = reference.tap();
        let mic = MicControls::new(
            settings.noise_suppression,
            settings.echo_cancellation,
            settings.gain_control,
        );
        // The echo profile of these devices, from the echo setup, if it made one.
        mic.set_echo_tuning(
            self.echo_tuning_for(settings.input.as_deref(), settings.output.as_deref()),
        );
        // The switches sit under the chain and the tee, so echo cancellation and noise
        // suppression carry on across a device change.
        let input_switch = DeviceSwitch::new();
        let output_switch = DeviceSwitch::new();
        let source = Box::new(SwitchedSource::new(source, input_switch.clone()));
        let source: Box<dyn AudioSource> =
            Box::new(MicChain::new(source, far.clone(), mic.clone()));
        let sink_factory: SinkFactory = {
            let audio = self.audio.clone();
            let output = settings.output.clone();
            let switch = output_switch.clone();
            let level = self.output_level.clone();
            Box::new(move || {
                let sink = audio.sink(output.as_deref()).unwrap_or_else(|e| {
                    tracing::warn!("no speakers, joining without playback: {e}");
                    Box::new(Discard)
                });
                let sink = Box::new(SwitchedSink::new(sink, switch));
                // The level comes before the tee, so echo cancellation hears what plays.
                let sink = Box::new(FarEndTee::new(sink, tap.clone()));
                Box::new(LeveledSink::new(sink, level))
            })
        };
        let (session, events) = RtcSession::connect(
            &grant.url,
            &grant.jwt,
            Some(element_call_key_options()),
            source,
            sink_factory,
        )
        .await
        .map_err(|e| {
            tracing::warn!("could not connect to LiveKit at {}: {e}", grant.url);
            JoinFailure::other(Message::with_error("call.connect_failed", e))
        })?;
        tracing::info!(
            "connected to LiveKit as {}, in the call of {room}",
            session.identity()
        );
        let session = Arc::new(session);
        // Our own name on LiveKit is a hash when the homeserver gave the token.
        if let Some(me) = own_name(&rtc) {
            session.set_names(HashMap::from([(session.identity().to_owned(), me)]));
        }
        if !self.current(generation) {
            if let Ok(s) = Arc::try_unwrap(session) {
                let _ = s.close().await;
            }
            return Ok(None);
        }
        // Mute and deafen as they stand now: a click while connecting counts.
        let flags = lock(&self.settings).clone();
        session.set_muted(flags.muted);
        session.set_deafened(flags.deafened);
        apply_volumes(&session, &flags.volumes);
        let denoise_generation = self.denoise.generation();
        let session_denoise = Some(self.settle_mic(&mic, true));

        let membership = match rtc.join(room, &focus, JoinOptions::default()).await {
            Ok(m) => m,
            Err(e) => {
                if let Ok(s) = Arc::try_unwrap(session) {
                    let _ = s.close().await;
                }
                return Err(JoinFailure::from_matrix(e));
            }
        };
        let mut membership = membership;
        let keys = std::mem::replace(
            &mut membership.keys,
            tokio::sync::mpsc::unbounded_channel().1,
        );

        let ready = Arc::new(AtomicBool::new(false));
        let tasks = vec![
            tokio::spawn(self.clone().pump_peers(
                room.clone(),
                rtc.clone(),
                session.clone(),
                focus.clone(),
                keys,
            )),
            tokio::spawn(self.clone().pump_events(
                generation,
                room.clone(),
                session.clone(),
                events,
                ready.clone(),
            )),
        ];
        ready.store(true, Ordering::SeqCst);
        Ok(Some(Live {
            mic,
            input_switch,
            output_switch,
            opened_input: settings.input,
            opened_output: settings.output,
            reference,
            session_denoise,
            denoise_generation,
            session,
            membership: Some(membership),
            tasks,
        }))
    }

    /// The last step of a join for the microphone chain: the switches as they stand now (a
    /// click while connecting counts), and the noise model. The model loads off the async
    /// threads and joins the chain between hops when it is ready. With `cpu_first`, the CPU
    /// model runs until a probe that is still going has found the right one, so a call
    /// never starts without noise suppression because a GPU is being timed.
    fn settle_mic(self: &Arc<Self>, mic: &MicControls, cpu_first: bool) -> JoinHandle<()> {
        let flags = lock(&self.settings).clone();
        apply_mic_flags(mic, &flags);
        let (host, mic) = (self.denoise.clone(), mic.clone());
        tokio::spawn(async move {
            if cpu_first && !host.is_ready() {
                let h = host.clone();
                if let Ok(cpu) = tokio::task::spawn_blocking(move || h.cpu_stage()).await {
                    mic.install_denoiser(cpu);
                }
            }
            if let Some(stage) = host.stage().await {
                mic.install_denoiser(stage);
            }
        })
    }

    /// A device picked while the call connected found no live call to tell. If the choice
    /// changed since the join settled the chain, settle it again under the new one.
    fn catch_up_denoise(self: &Arc<Self>, mic: &MicControls, settled_under: u64) {
        if self.denoise.generation() != settled_under {
            drop(self.settle_mic(mic, false));
        }
    }

    /// Runs `f` when a join has connected, before it installs the live call. For tests.
    pub(crate) fn set_join_hook(&self, f: JoinHook) {
        *lock(&self.before_install) = Some(f);
    }

    /// The switches of the live call's chain, if there is one. For tests.
    pub(crate) fn live_mic_flags(&self) -> Option<(bool, bool, bool)> {
        let live = self.live.try_lock().ok()?;
        live.as_ref().map(|l| {
            (
                l.mic.noise_suppression(),
                l.mic.echo_cancellation(),
                l.mic.gain_control(),
            )
        })
    }

    /// The voice gate of the live call's chain, if there is one. For tests.
    pub(crate) fn live_voice_gate(&self) -> Option<GateSettings> {
        let live = self.live.try_lock().ok()?;
        live.as_ref().map(|l| l.mic.voice_gate())
    }

    /// The switches the next call starts with. For tests.
    pub(crate) fn settings_mic_flags(&self) -> (bool, bool, bool) {
        let s = lock(&self.settings);
        (s.noise_suppression, s.echo_cancellation, s.gain_control)
    }

    /// Turns LiveKit's events into the participant list and the call state.
    async fn pump_events(
        self: Arc<Self>,
        generation: u64,
        room: RoomId,
        session: Arc<RtcSession>,
        mut events: tokio::sync::mpsc::UnboundedReceiver<RtcEvent>,
        ready: Arc<AtomicBool>,
    ) {
        let own = session.identity().to_owned();
        let mut rows = vec![Row {
            identity: session.identity().to_owned(),
            speaking: false,
            muted: session.is_muted(),
            encrypted: true,
            camera: false,
            screen: false,
            media: true,
        }];
        for p in session.participants() {
            apply_rtc(&mut rows, &RtcEvent::Joined(p));
        }
        self.emit(Event::CallParticipants {
            room: room.clone(),
            participants: participants_by(&rows, &|i| session.who(i)),
        });
        while let Some(event) = events.recv().await {
            if !self.current(generation) {
                return;
            }
            match &event {
                // Their pictures go where the UI can find them, ours stay with the preview.
                RtcEvent::VideoPublished { identity, kind } if *identity != own => {
                    let (user, device) = session.who(identity);
                    if let Some(slot) = session.video_slot(identity, *kind) {
                        self.video.frames().set_remote(&user, &device, *kind, slot);
                    }
                }
                RtcEvent::VideoUnpublished { identity, kind } if *identity != own => {
                    let (user, device) = session.who(identity);
                    self.video.frames().remove_remote(&user, &device, *kind);
                }
                // The same people under other names: the list is read again.
                RtcEvent::Names => self.emit(Event::CallParticipants {
                    room: room.clone(),
                    participants: participants_by(&rows, &|i| session.who(i)),
                }),
                RtcEvent::VideoEnded { kind, reason } => {
                    self.video_command(VideoCmd::Ended(*kind, reason.clone()));
                }
                RtcEvent::State(ConnectionState::Reconnecting) => self.emit(Event::CallState {
                    room: room.clone(),
                    state: CallPhase::Reconnecting,
                }),
                // The first Connected came with joining. A later one ends a reconnect.
                RtcEvent::State(ConnectionState::Connected) if ready.load(Ordering::SeqCst) => {
                    self.emit(Event::CallState {
                        room: room.clone(),
                        state: CallPhase::Connected,
                    });
                }
                RtcEvent::State(ConnectionState::Disconnected) => {
                    // The media connection is gone for good: leave the call as a whole.
                    self.emit(Event::CallState {
                        room: room.clone(),
                        state: CallPhase::Failed(Message::new("call.lost"), CallFailure::Other),
                    });
                    let calls = self.clone();
                    tokio::spawn(async move {
                        if calls.current(generation) {
                            calls.leave().await;
                        }
                    });
                    return;
                }
                _ => {}
            }
            if apply_rtc(&mut rows, &event) {
                match &event {
                    RtcEvent::VideoPublished { identity, .. }
                    | RtcEvent::VideoUnpublished { identity, .. } => {
                        let (user, device) = session.who(identity);
                        let row = rows.iter().find(|r| r.identity == *identity);
                        if let (Ok(user), Some(row)) = (UserId::new(&user), row) {
                            self.emit(Event::ParticipantVideo {
                                room: room.clone(),
                                user,
                                device,
                                camera: row.camera,
                                screen: row.screen,
                            });
                        }
                    }
                    _ => self.emit(Event::CallParticipants {
                        room: room.clone(),
                        participants: participants_by(&rows, &|i| session.who(i)),
                    }),
                }
            }
        }
    }
}

impl Calls {
    /// Runs camera and screen requests one after the other. Spawned once, from `build`.
    pub(crate) async fn run_video(self: Arc<Self>) {
        let Some(mut requests) = lock(&self.video_rx).take() else {
            return;
        };
        while let Some(cmd) = requests.recv().await {
            match cmd {
                VideoCmd::Camera(true) => self.start_camera().await,
                VideoCmd::Camera(false) => self.unpublish(VideoKind::Camera).await,
                VideoCmd::Screen(choice) => self.start_screen(choice).await,
                VideoCmd::StopScreen => self.unpublish(VideoKind::Screen).await,
                VideoCmd::Ended(kind, reason) => {
                    tracing::warn!("{kind:?} capture ended, unpublishing it: {reason}");
                    self.unpublish(kind).await;
                    match kind {
                        VideoKind::Screen => self.emit(Event::ScreenShareEnded(
                            Message::with_error("call.share_ended", reason),
                        )),
                        VideoKind::Camera => {
                            lock(&self.settings).camera = false;
                            self.emit(Event::OpFinished {
                                op: PendingOp::Camera,
                                error: Some(Message::with_error("call.camera_stopped", reason)),
                            });
                        }
                    }
                }
            }
        }
    }

    /// The session of the call that is up, if there is one.
    async fn session(&self) -> Option<Arc<RtcSession>> {
        self.live.lock().await.as_ref().map(|l| l.session.clone())
    }

    async fn start_camera(&self) {
        // Still connecting: the join asks again once it is up.
        let Some(session) = self.session().await else {
            return;
        };
        let result = async {
            let source = self.video.open_camera().await?;
            let slot = FrameSlot::new();
            session
                .set_camera(Some(Box::new(Tee::new(source, slot.clone()))))
                .await
                .map_err(|e| Message::with_error("call.camera_not_shared", e))?;
            Ok::<_, Message>(slot)
        }
        .await;
        let error = match result {
            Ok(slot) => {
                self.video.frames().set_own(VideoKind::Camera, Some(slot));
                None
            }
            Err(text) => {
                tracing::warn!("camera could not be turned on: {}", text.describe());
                lock(&self.settings).camera = false;
                Some(text)
            }
        };
        self.emit(Event::OpFinished {
            op: PendingOp::Camera,
            error,
        });
    }

    async fn start_screen(&self, choice: Option<ScreenSourceId>) {
        let finish = |error: Option<Message>| {
            self.emit(Event::OpFinished {
                op: PendingOp::ScreenShare,
                error,
            });
        };
        let Some(session) = self.session().await else {
            return finish(Some(Message::new("call.join_to_share")));
        };
        // gacast's own picker, where the OS has none: the choice comes back as a command.
        if choice.is_none()
            && let Some(sources) = self.video.screen_sources().await
        {
            // A source the OS gave no name is numbered, in the language of the window.
            let mut unnamed = 0_u32;
            let sources = sources
                .into_iter()
                .map(|s| ScreenSource {
                    id: ScreenSourceId(s.id),
                    name: if s.name.is_empty() {
                        unnamed += 1;
                        Message::new("video.source_screen").with("number", unnamed)
                    } else {
                        Message::new("video.source_named").with("name", s.name)
                    },
                })
                .collect();
            self.emit(Event::ScreenSources(Some(sources)));
            return;
        }
        let source = match self.video.open_screen(choice.map(|c| c.0)).await {
            Ok(source) => source,
            Err(e) => return finish(Some(screen_error(&e))),
        };
        let slot = FrameSlot::new();
        match session
            .set_screen_share(Some(Box::new(Tee::new(source, slot.clone()))))
            .await
        {
            Ok(()) => {
                self.video.frames().set_own(VideoKind::Screen, Some(slot));
                finish(None);
            }
            Err(e) => {
                tracing::warn!("screen sharing could not be published: {e}");
                finish(Some(Message::with_error("video.screen_failed", e)))
            }
        }
    }

    async fn unpublish(&self, kind: VideoKind) {
        self.video.frames().set_own(kind, None);
        let Some(session) = self.session().await else {
            return;
        };
        let result = match kind {
            VideoKind::Camera => session.set_camera(None).await,
            VideoKind::Screen => session.set_screen_share(None).await,
        };
        if let Err(e) = result {
            tracing::warn!("stopping the {kind:?} failed: {e}");
        }
    }
}

/// How often the members of the call are looked at again without news of them, so that an
/// SFU that could not be reached is tried again.
const PEER_CHECK: Duration = Duration::from_secs(20);
/// How many media keys are kept to hand to LiveKit again under another name.
const HELD_KEYS: usize = 64;

/// The Matrix user and device of the account.
fn own_name(rtc: &Rtc) -> Option<(String, String)> {
    Some((rtc.user_id().ok()?, rtc.device_id().ok()?))
}

/// Two addresses of one call server may differ in a trailing slash.
fn same_address(a: &str) -> &str {
    a.trim_end_matches('/')
}

/// The names `key` goes to LiveKit under. A key names its owner as `{mxid}:{device_id}`,
/// which is also the owner's LiveKit identity where a JWT service gave the token. Where a
/// homeserver gave it, the identity is a hash: the membership says which.
fn key_names(key: &CallKey, peers: &[CallPeer], own_identity: &str) -> Vec<String> {
    let mut names = vec![key.identity.clone()];
    if key.local {
        names.push(own_identity.to_owned());
    }
    for peer in peers {
        if format!("{}:{}", peer.user, peer.device) == key.identity {
            names.extend(peer.identities());
        }
    }
    names.sort();
    names.dedup();
    names
}

/// The SFUs to listen on: where the others publish, less the one we publish on ourselves.
fn other_transports(peers: &[CallPeer], me: Option<&(String, String)>, own: &Focus) -> Vec<Focus> {
    let mut out: Vec<Focus> = Vec::new();
    for peer in peers {
        if me.is_some_and(|(user, device)| *user == peer.user && *device == peer.device) {
            continue;
        }
        let Some(focus) = peer.transport() else {
            continue;
        };
        let address = same_address(focus.address());
        if address != same_address(own.address())
            && !out.iter().any(|f| same_address(f.address()) == address)
        {
            out.push(focus.clone());
        }
    }
    out
}

/// Maximum number of additional peer SFUs listened to concurrently in one call.
const MAX_LISTENERS: usize = 16;

/// Whether `ip` is a loopback, private, link-local, unspecified, or multicast address that a
/// peer-advertised call transport must not target in production builds.
#[cfg(not(any(test, feature = "testing")))]
fn is_non_public_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                // 100.64.0.0/10 (CGNAT / shared address space)
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64)
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_non_public_ip(std::net::IpAddr::V4(mapped));
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00 // ULA fc00::/7
                || (v6.segments()[0] & 0xffc0) == 0xfe80 // link-local fe80::/10
        }
    }
}

/// Validates a LiveKit JWT service or SFU URL before sending a Matrix OpenID token or opening a
/// WebSocket connection. Blocks non-HTTP(S)/WS(S) schemes, embedded credentials, and (outside
/// test builds) plaintext HTTP/WS to non-loopback hosts and private/link-local addresses, to
/// prevent SSRF and OpenID token exfiltration. Loopback is always allowed, plaintext included:
/// only the user's own machine can listen there, so a local test server costs no secrecy.
async fn validate_call_url(raw: &str, websocket: bool) -> Result<(), JoinFailure> {
    use gacast_core::{CallServerSecurity, call_server_security, is_loopback_host};
    let bad = |why: &str| JoinFailure::other(Message::with_error("err.external", why));
    let url = reqwest::Url::parse(raw).map_err(|_| bad("invalid call server URL"))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(bad("call server URL must not contain credentials"));
    }
    let Some(host) = url.host() else {
        return Err(bad("call server URL has no host"));
    };
    let loopback = is_loopback_host(&host);
    match call_server_security(raw, websocket) {
        // Plaintext to loopback: the dev/test servers run there (ws://127.0.0.1, …).
        CallServerSecurity::LocalPlaintext => return Ok(()),
        // Encrypted to loopback needs no address check either.
        CallServerSecurity::Encrypted if loopback => return Ok(()),
        CallServerSecurity::Encrypted => {}
        // Unencrypted to anywhere else: only test builds call through it.
        CallServerSecurity::Plaintext if cfg!(any(test, feature = "testing")) => return Ok(()),
        CallServerSecurity::Plaintext | CallServerSecurity::Invalid => {
            return Err(bad("call server URL scheme is not allowed"));
        }
    }
    #[cfg(not(any(test, feature = "testing")))]
    {
        match host {
            url::Host::Ipv4(ip) => {
                if is_non_public_ip(std::net::IpAddr::V4(ip)) {
                    return Err(bad("call server address is not public"));
                }
            }
            url::Host::Ipv6(ip) => {
                if is_non_public_ip(std::net::IpAddr::V6(ip)) {
                    return Err(bad("call server address is not public"));
                }
            }
            url::Host::Domain(domain) => {
                let lower = domain.to_ascii_lowercase();
                if lower == "localhost"
                    || lower.ends_with(".localhost")
                    || lower.ends_with(".local")
                {
                    return Err(bad("call server address is not public"));
                }
                let domain_owned = domain.to_owned();
                let port = url.port_or_known_default().unwrap_or(443);
                if let Ok(Ok(addrs)) = tokio::task::spawn_blocking(move || {
                    use std::net::ToSocketAddrs;
                    (domain_owned.as_str(), port)
                        .to_socket_addrs()
                        .map(|iter| iter.collect::<Vec<_>>())
                })
                .await
                {
                    for addr in addrs {
                        if is_non_public_ip(addr.ip()) {
                            return Err(bad("call server resolves to a non-public address"));
                        }
                    }
                }
            }
        }
    }
    #[cfg(any(test, feature = "testing"))]
    let _ = host;
    Ok(())
}

impl Calls {
    /// A LiveKit token for `focus`: from its JWT service for an OpenID token, or from our
    /// homeserver where the transport only names the SFU. `listen` asks for one to hear the
    /// others with on an SFU we do not publish on.
    async fn grant(
        &self,
        rtc: &Rtc,
        focus: &Focus,
        room: &RoomId,
        listen: bool,
    ) -> Result<SfuGrant, JoinFailure> {
        let grant = match focus.auth() {
            Some(FocusAuth::Service(service)) => {
                validate_call_url(&service, false).await?;
                let openid = rtc.openid_token().await.map_err(JoinFailure::from_matrix)?;
                let openid = OpenIdToken {
                    access_token: openid.access_token,
                    token_type: openid.token_type,
                    matrix_server_name: openid.matrix_server_name,
                    expires_in: openid.expires_in,
                };
                let device = rtc.device_id().map_err(JoinFailure::from_matrix)?;
                if listen {
                    let user = rtc.user_id().map_err(JoinFailure::from_matrix)?;
                    let member = rtc.member_id().map_err(JoinFailure::from_matrix)?;
                    get_listener_jwt(
                        &self.http,
                        &service,
                        &openid,
                        room.as_str(),
                        &user,
                        &device,
                        &member,
                    )
                    .await
                } else {
                    get_jwt(&self.http, &service, &openid, room.as_str(), &device).await
                }
                .map_err(jwt_failure)?
            }
            Some(FocusAuth::Homeserver(url)) => {
                validate_call_url(&url, true).await?;
                let member = rtc.member_id().map_err(JoinFailure::from_matrix)?;
                let jwt = rtc
                    .livekit_token(&url, focus.server_name.as_deref(), room, &member)
                    .await
                    .map_err(JoinFailure::from_matrix)?;
                SfuGrant { url, jwt }
            }
            None => return Err(JoinFailure::other(Message::new("err.no_call_server"))),
        };
        validate_call_url(&grant.url, true).await?;
        Ok(grant)
    }

    /// Follows the members of the call for the media side. Every member publishes on the
    /// call server of its own homeserver, so the others' SFUs are listened on as well as
    /// ours. Media keys go to LiveKit under every name their owner may have there, and the
    /// session learns who is behind the hashed names.
    async fn pump_peers(
        self: Arc<Self>,
        room: RoomId,
        rtc: Rtc,
        session: Arc<RtcSession>,
        own: Focus,
        mut keys: tokio::sync::mpsc::UnboundedReceiver<CallKey>,
    ) {
        let me = own_name(&rtc);
        let mut updates = rtc.member_updates();
        // The keys so far, each with the names LiveKit has it under.
        let mut held: Vec<(CallKey, Vec<String>)> = Vec::new();
        let mut listeners: HashMap<String, Attached> = HashMap::new();
        let mut tick = tokio::time::interval(PEER_CHECK);
        loop {
            tokio::select! {
                key = keys.recv() => {
                    let Some(key) = key else { break };
                    if key.local {
                        // A rotated local key supersedes earlier local keys so an older index is
                        // never re-applied to LiveKit's sender FrameCryptors.
                        held.retain(|(k, _)| !k.local);
                    } else {
                        held.retain(|(k, _)| !(k.identity == key.identity && k.index == key.index));
                    }
                    if held.len() >= HELD_KEYS {
                        held.remove(0);
                    }
                    held.push((key, Vec::new()));
                }
                update = updates.recv() => match update {
                    Ok(update) if update.room != room.as_str() => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    Ok(_) | Err(_) => {}
                },
                _ = tick.tick() => {}
            }
            let peers = rtc.peers(&room);
            let mut names: HashMap<String, (String, String)> = HashMap::new();
            for peer in &peers {
                for name in peer.identities() {
                    names.insert(name, (peer.user.clone(), peer.device.clone()));
                }
            }
            if let Some(me) = &me {
                names.insert(session.identity().to_owned(), me.clone());
            }
            session.set_names(names);
            for (key, given) in &mut held {
                for name in key_names(key, &peers, session.identity()) {
                    if given.contains(&name) {
                        continue;
                    }
                    if !session.set_key(&name, key.index, &key.key) {
                        tracing::warn!("LiveKit refused the media key of {}", key.identity);
                    }
                    given.push(name);
                }
            }
            let wanted = other_transports(&peers, me.as_ref(), &own);
            let gone: Vec<String> = listeners
                .iter()
                .filter(|(address, listener)| {
                    listener.is_closed()
                        || !wanted.iter().any(|f| same_address(f.address()) == *address)
                })
                .map(|(address, _)| address.clone())
                .collect();
            for address in gone {
                if let Some(listener) = listeners.remove(&address) {
                    tracing::info!("no longer listening on the call server {address}");
                    listener.close().await;
                }
            }
            for focus in wanted {
                if listeners.len() >= MAX_LISTENERS {
                    break;
                }
                let address = same_address(focus.address()).to_owned();
                if listeners.contains_key(&address) {
                    continue;
                }
                let grant = match self.grant(&rtc, &focus, &room, true).await {
                    Ok(grant) => grant,
                    // `grant` logged why.
                    Err(_) => continue,
                };
                match session.attach(&grant.url, &grant.jwt).await {
                    Ok(listener) => {
                        tracing::info!(
                            "listening on the call server {address} too, LiveKit at {}",
                            grant.url
                        );
                        listeners.insert(address, listener);
                    }
                    Err(e) => tracing::warn!(
                        "could not listen on the call server {address}, LiveKit at {}: {e}",
                        grant.url
                    ),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use gacast_rtc::Participant;

    use gacast_core::{GpuDevice, GpuKind};
    use gacast_denoise::{DeviceKind, GpuLookup, NoGpu};

    use super::*;
    use crate::denoise::testing::FakeGpus;
    use crate::video::PlatformVideo;

    #[tokio::test]
    async fn loopback_call_urls_are_allowed_plaintext_included() {
        // The dev/test servers: a jwt service and an SFU on the loopback, unencrypted.
        assert!(
            validate_call_url("http://127.0.0.1:8080", false)
                .await
                .is_ok()
        );
        assert!(validate_call_url("ws://127.0.0.1:7880", true).await.is_ok());
        assert!(validate_call_url("ws://[::1]:7880", true).await.is_ok());
        assert!(
            validate_call_url("http://localhost:8080", false)
                .await
                .is_ok()
        );
        // Encrypted loopback is fine too, and so are encrypted remote addresses.
        assert!(
            validate_call_url("wss://127.0.0.1:7880", true)
                .await
                .is_ok()
        );
        assert!(
            validate_call_url("https://jwt.example.com", false)
                .await
                .is_ok()
        );
        // Wrong scheme for the kind of address, credentials, junk: refused.
        assert!(
            validate_call_url("https://sfu.example.com", true)
                .await
                .is_err()
        );
        assert!(
            validate_call_url("ws://user:pw@127.0.0.1:7880", true)
                .await
                .is_err()
        );
        assert!(validate_call_url("not a url", true).await.is_err());
    }

    /// The UI puts the gate's meter on the threshold slider's scale from the gauge's ends, so
    /// they must be the media chain's.
    #[test]
    fn the_ui_knows_the_ends_of_the_gauge() {
        assert_eq!(
            gacast_media::db_percent(gacast_ui::theme::GAUGE_FLOOR_DB),
            0.0
        );
        assert_eq!(
            gacast_media::db_percent(gacast_ui::theme::GAUGE_FULL_DB),
            100.0
        );
        assert!(gacast_media::db_percent(gacast_ui::theme::GAUGE_FULL_DB - 1.0) < 100.0);
    }

    fn p(identity: &str, muted: bool) -> Participant {
        let (user, device) = split_identity(identity);
        Participant {
            identity: identity.into(),
            user: user.into(),
            device: device.into(),
            muted,
            encrypted: true,
        }
    }

    fn peer(user: &str, device: &str, transport: Option<Focus>) -> CallPeer {
        CallPeer {
            user: user.into(),
            device: device.into(),
            member_id: format!("{user}:{device}"),
            began: 0,
            transports: transport.into_iter().collect(),
        }
    }

    #[test]
    fn the_sfus_of_the_others_are_listened_on_and_ours_is_not() {
        let own = Focus::service("https://jwt.home/");
        let me = ("@me:home".to_owned(), "ME".to_owned());
        let service = |url: &str| Some(Focus::service(url));
        let sfu = Focus {
            kind: "m.livekit".to_owned(),
            service_url: None,
            url: Some("wss://sfu.new".to_owned()),
            server_name: None,
        };
        let peers = [
            peer("@me:home", "ME", service("https://jwt.home")),
            // Same server as ours, written without the slash.
            peer("@a:home", "A", service("https://jwt.home")),
            peer("@b:far", "B", service("https://jwt.far")),
            peer("@c:far", "C", service("https://jwt.far/")),
            peer("@d:new", "D", Some(sfu)),
            // No transport named: it is on ours, or nowhere we can find.
            peer("@e:old", "E", None),
        ];
        let found = other_transports(&peers, Some(&me), &own);
        let addresses: Vec<&str> = found.iter().map(Focus::address).collect();
        assert_eq!(addresses, ["https://jwt.far", "wss://sfu.new"]);
        // Someone else's device of ours on another server is listened on too.
        let mine = [peer("@me:home", "OTHER", service("https://jwt.far"))];
        assert_eq!(other_transports(&mine, Some(&me), &own).len(), 1);
    }

    #[test]
    fn a_media_key_goes_to_every_name_its_owner_may_have() {
        let key = |identity: &str, local| CallKey {
            identity: identity.into(),
            index: 0,
            key: vec![1; 16].into(),
            local,
        };
        let peers = [peer("@b:far", "B", None)];
        let names = key_names(&key("@b:far:B", false), &peers, "own-hash");
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(names.contains(&"@b:far:B".to_owned()));
        assert!(!names.contains(&"own-hash".to_owned()));
        // Before the membership is known, the key's own name is all there is.
        assert_eq!(
            key_names(&key("@x:far:X", false), &peers, "own-hash"),
            ["@x:far:X"]
        );
        // Ours also goes under the name LiveKit gave us.
        let names = key_names(&key("@me:home:ME", true), &peers, "own-hash");
        assert_eq!(names, ["@me:home:ME", "own-hash"]);
    }

    #[test]
    fn a_listener_under_a_hashed_name_is_no_participant() {
        let rows = vec![
            Row {
                identity: "0hMfNcnI2D7jCotI6EdGGpdAEhEIQcKpDMGZu4PyeOM".into(),
                speaking: false,
                muted: false,
                encrypted: true,
                camera: false,
                screen: false,
                media: true,
            },
            Row {
                identity: "hash-of-bob".into(),
                speaking: false,
                muted: false,
                encrypted: true,
                camera: false,
                screen: false,
                media: true,
            },
        ];
        let out = participants_by(&rows, &|identity| match identity {
            "hash-of-bob" => ("@bob:far".to_owned(), "B".to_owned()),
            other => (other.to_owned(), String::new()),
        });
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].user.as_str(), "@bob:far");
        assert_eq!(out[0].device, "B");
    }

    // The status is the kind, not the body: a 500 that mentions "403" stays a plain failure.
    #[test]
    fn only_a_403_from_the_jwt_service_is_forbidden() {
        let jwt = |status, body: &str| gacast_rtc::Error::Jwt {
            status,
            body: body.to_owned(),
        };
        let f = jwt_failure(jwt(403, "not allowed"));
        assert_eq!(f.kind, CallFailure::Forbidden);
        assert!(f.text.is("call.refused"));
        assert_eq!(jwt_failure(jwt(500, "403")).kind, CallFailure::Other);
        assert_eq!(jwt_failure(jwt(401, "")).kind, CallFailure::Other);
        let connect = gacast_rtc::Error::Connect("x".into());
        assert_eq!(jwt_failure(connect).kind, CallFailure::Other);
    }

    /// White noise with an energy of about 5.6 million, so a model that removes noise shows in the energy.
    struct Noise(u32);

    impl AudioSource for Noise {
        fn read(&mut self, frame: &mut [i16]) {
            for s in frame {
                self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *s = ((self.0 >> 16) as i16) / 8;
            }
        }
    }

    fn energy(f: &[i16]) -> f64 {
        f.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / f.len() as f64
    }

    /// Reads frames until `done` is true for the energy of the last 20 frames, or five
    /// seconds pass. The model joins the chain from a task, so how long it takes varies.
    fn read_until(chain: &mut MicChain, done: impl Fn(f64) -> bool) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut recent = std::collections::VecDeque::new();
        let mut frame = [0i16; gacast_media::FRAME_SAMPLES];
        while std::time::Instant::now() < deadline {
            chain.read(&mut frame);
            recent.push_back(energy(&frame));
            if recent.len() > 20 {
                recent.pop_front();
            }
            if recent.len() == 20 && done(recent.iter().sum::<f64>() / 20.0) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn the_sound_of_a_volume_round_trips_through_its_stored_form() {
        for audio in [CallAudio::Person, CallAudio::Microphone, CallAudio::Screen] {
            assert_eq!(decode_audio(encode_audio(audio)), Some(audio));
        }
        assert_eq!(decode_audio("voice"), None);
    }

    #[test]
    fn the_voice_gate_round_trips_through_its_stored_form() {
        let gate = VoiceGate {
            mode: VoiceGateMode::Manual,
            threshold_db: -33,
            release_ms: 450,
        };
        assert_eq!(encode_gate(gate), "manual:-33:450");
        assert_eq!(decode_gate(Some(&encode_gate(gate))), gate);
        let auto = VoiceGate {
            mode: VoiceGateMode::Automatic,
            ..VoiceGate::default()
        };
        assert_eq!(decode_gate(Some(&encode_gate(auto))), auto);
        assert_eq!(decode_gate(None), VoiceGate::default());
        assert_eq!(decode_gate(Some("garbage")), VoiceGate::default());
        // A bad number keeps its default, one out of range is clamped.
        let read = decode_gate(Some("manual:x:9000"));
        assert_eq!(read.mode, VoiceGateMode::Manual);
        assert_eq!(read.threshold_db, VoiceGate::DEFAULT_THRESHOLD_DB);
        assert_eq!(read.release_ms, VoiceGate::MAX_RELEASE_MS);
    }

    // Core and gacast-media keep their own copies of the ranges: they must agree.
    #[test]
    fn the_gate_ranges_of_core_and_media_agree() {
        use gacast_media::gate;
        assert_eq!(
            f32::from(VoiceGate::MIN_THRESHOLD_DB),
            gate::MIN_THRESHOLD_DB
        );
        assert_eq!(
            f32::from(VoiceGate::MAX_THRESHOLD_DB),
            gate::MAX_THRESHOLD_DB
        );
        assert_eq!(
            f32::from(VoiceGate::DEFAULT_THRESHOLD_DB),
            gate::DEFAULT_THRESHOLD_DB
        );
        assert_eq!(u32::from(VoiceGate::MIN_RELEASE_MS), gate::MIN_RELEASE_MS);
        assert_eq!(u32::from(VoiceGate::MAX_RELEASE_MS), gate::MAX_RELEASE_MS);
        assert_eq!(
            u32::from(VoiceGate::DEFAULT_RELEASE_MS),
            gate::DEFAULT_RELEASE_MS
        );
    }

    // A gate changed while connecting reaches the chain when the join settles it.
    #[test]
    fn a_gate_changed_while_connecting_reaches_the_chain() {
        let (calls, _dir, rt, _rx) = calls_with(NoGpu);
        let mic = MicControls::new(true, true, true);
        let gate = VoiceGate {
            mode: VoiceGateMode::Manual,
            threshold_db: -45,
            release_ms: 300,
        };
        rt.block_on(async {
            calls.set_voice_gate(gate).await;
            calls.settle_mic(&mic, true).await.unwrap();
        });
        assert_eq!(mic.voice_gate(), gate_settings(gate));
    }

    // A switch flipped while connecting only reaches the settings. The join applies them
    // again once the call is live, so the chain ends up matching what the account shows.
    // This runs the join's own last step (`settle_mic`), not a copy of it.
    #[test]
    fn a_switch_flipped_while_connecting_reaches_the_chain() {
        let (calls, _dir, rt, _rx) = calls_with(NoGpu);
        let mic = MicControls::new(true, true, true);
        // The connect read the flags, then the user flips two switches before the join ends.
        rt.block_on(async {
            calls.set_noise_suppression(false).await;
            calls.set_gain_control(false).await;
            calls.settle_mic(&mic, true).await.unwrap();
        });
        assert!(!mic.noise_suppression());
        assert!(mic.echo_cancellation());
        assert!(!mic.gain_control());
    }

    // A device picked while the call connects finds no live call. The join settles the chain
    // again when it installs the call, so the chain ends on the model Profile announces.
    #[test]
    fn a_device_picked_while_connecting_reaches_the_chain() {
        let gpus = FakeGpus::new(vec![("Pass Card", DeviceKind::Integrated, None)]);
        let (calls, _dir, rt, _rx) = calls_with(gpus);
        let mic = MicControls::new(true, false, false);
        let mut chain = MicChain::new(Box::new(Noise(1)), FarEnd::new(), mic.clone());
        let started = calls.denoise.generation();
        rt.block_on(async {
            // The join's settle runs under Automatic, which is the pass-through card.
            calls.settle_mic(&mic, true).await.unwrap();
            // The user picks the CPU before the live call exists.
            calls.set_denoise_device(&DenoiseDevice::Cpu).await;
            // The join's install step.
            calls.catch_up_denoise(&mic, started);
        });
        assert!(
            read_until(&mut chain, |e| e < 100_000.0),
            "the chain kept the model the join chose"
        );
        // And it stays there: no late install of the old model.
        std::thread::sleep(Duration::from_millis(300));
        assert!(read_until(&mut chain, |e| e < 100_000.0));
    }

    #[test]
    fn the_join_starts_noise_suppression_on_the_cpu_and_a_device_change_swaps_the_model_live() {
        let gpus = FakeGpus::new(vec![("Pass Card", DeviceKind::Integrated, None)]);
        let (calls, _dir, rt, mut rx) = calls_with(gpus);
        let mic = MicControls::new(true, false, false);
        let mut chain = MicChain::new(Box::new(Noise(1)), FarEnd::new(), mic.clone());
        // The user chose the CPU before the call: the chain removes the noise.
        rt.block_on(calls.set_denoise_device(&DenoiseDevice::Cpu));
        rt.block_on(async { calls.settle_mic(&mic, true).await.unwrap() });
        assert!(
            read_until(&mut chain, |e| e < 100_000.0),
            "the CPU model did not take the noise out"
        );
        // Picking the GPU in the running call swaps the model: the fake one passes audio
        // through, so the noise is back, and the call never restarted.
        let live = DenoiseDevice::Gpu(GpuDevice {
            name: "Pass Card".into(),
            kind: GpuKind::Integrated,
        });
        calls.denoise.set_choice(to_choice(&live));
        rt.block_on(async { calls.settle_mic(&mic, false).await.unwrap() });
        assert!(
            read_until(&mut chain, |e| e > 3_000_000.0),
            "the new model never reached the chain"
        );
        let mut backends = Vec::new();
        while let Ok(item) = rx.try_recv() {
            if let Item::Event(Event::DenoiseBackend(b)) = item {
                backends.push(b);
            }
        }
        assert_eq!(
            backends,
            [
                Message::new("denoise.backend.cpu"),
                Message::new("denoise.backend.gpu")
                    .with("name", "Pass Card")
                    .with("kind", Message::new("denoise.kind.integrated")),
            ],
            "the UI is told about each device"
        );
    }

    struct NoEvents;

    impl gacast_matrix::EventSink for NoEvents {
        fn send(&self, _: Event) {}
    }

    fn calls_with(
        lookup: impl GpuLookup + Send + Sync + 'static,
    ) -> (
        Arc<Calls>,
        tempfile::TempDir,
        tokio::runtime::Runtime,
        tokio::sync::mpsc::UnboundedReceiver<Item>,
    ) {
        calls_with_audio(lookup, Arc::new(SystemAudio))
    }

    fn calls_with_audio(
        lookup: impl GpuLookup + Send + Sync + 'static,
        audio: Arc<dyn AudioBackend>,
    ) -> (
        Arc<Calls>,
        tempfile::TempDir,
        tokio::runtime::Runtime,
        tokio::sync::mpsc::UnboundedReceiver<Item>,
    ) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let matrix = gacast_matrix::MatrixService::spawn(
            rt.handle().clone(),
            dir.path(),
            Arc::new(NoEvents),
        );
        let (queue, rx) = tokio::sync::mpsc::unbounded_channel();
        let video = Video::new(Arc::new(PlatformVideo::system()), queue.clone());
        let denoise = DenoiseHost::with_lookup(queue.clone(), Arc::new(lookup));
        (
            Calls::with_denoise(matrix, queue, audio, video, denoise),
            dir,
            rt,
            rx,
        )
    }

    fn calls() -> (Arc<Calls>, tempfile::TempDir, tokio::runtime::Runtime) {
        let (calls, dir, rt, _rx) = calls_with(NoGpu);
        (calls, dir, rt)
    }

    /// Microphones for the test: "tone" plays a loud tone, "slow" the same after a pause,
    /// anything else will not open.
    struct TestMics;

    impl AudioBackend for TestMics {
        fn inputs(&self) -> Vec<String> {
            vec!["tone".into(), "slow".into()]
        }
        fn outputs(&self) -> Vec<String> {
            Vec::new()
        }
        fn source(&self, device: Option<&str>) -> Result<Box<dyn AudioSource>, String> {
            match device {
                Some("tone") => Ok(Box::new(gacast_media::ToneSource::new(440.0))),
                Some("slow") => {
                    std::thread::sleep(Duration::from_millis(300));
                    Ok(Box::new(gacast_media::ToneSource::new(440.0)))
                }
                _ => Err("no such microphone".into()),
            }
        }
        fn sink(&self, _device: Option<&str>) -> Result<Box<dyn AudioSink>, String> {
            Ok(Box::new(Discard))
        }
    }

    /// Microphones that count how often each opens. Streams follow the default when
    /// `follow` is on, as PipeWire's do; otherwise they stay where they opened, as on
    /// Windows.
    struct CountedMics {
        follow: bool,
        opened: Arc<Mutex<Vec<Option<String>>>>,
    }

    impl AudioBackend for CountedMics {
        fn inputs(&self) -> Vec<String> {
            vec!["tone".into()]
        }
        fn outputs(&self) -> Vec<String> {
            Vec::new()
        }
        fn source(&self, device: Option<&str>) -> Result<Box<dyn AudioSource>, String> {
            lock(&self.opened).push(device.map(str::to_owned));
            Ok(Box::new(gacast_media::ToneSource::new(440.0)))
        }
        fn sink(&self, _device: Option<&str>) -> Result<Box<dyn AudioSink>, String> {
            Ok(Box::new(Discard))
        }
        fn default_streams_follow(&self) -> bool {
            self.follow
        }
    }

    #[test]
    fn a_new_default_reopens_what_runs_on_the_default_where_streams_stay_put() {
        let opened = Arc::new(Mutex::new(Vec::new()));
        let mics = CountedMics {
            follow: false,
            opened: opened.clone(),
        };
        let (calls, _dir, rt, _rx) = calls_with_audio(NoGpu, Arc::new(mics));
        let _guard = rt.enter();
        let count = || lock(&opened).len();
        calls.test_microphone(true);
        wait_for("the test's microphone", || count() == 1);
        calls.defaults_changed(true, false);
        wait_for("the new default microphone", || count() == 2);
        assert_eq!(*lock(&opened), vec![None, None]);
        // A microphone chosen by name stays.
        calls.set_input(Some("tone".into()));
        wait_for("the chosen microphone", || count() == 3);
        calls.defaults_changed(true, false);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(count(), 3);
        // The test plays back on the default speakers, so a new one starts it over.
        calls.defaults_changed(false, true);
        wait_for("the test on the new speakers", || count() == 4);
        assert_eq!(lock(&opened)[3].as_deref(), Some("tone"));
    }

    #[test]
    fn a_new_default_reopens_nothing_where_streams_follow_it() {
        let opened = Arc::new(Mutex::new(Vec::new()));
        let mics = CountedMics {
            follow: true,
            opened: opened.clone(),
        };
        let (calls, _dir, rt, _rx) = calls_with_audio(NoGpu, Arc::new(mics));
        let _guard = rt.enter();
        calls.test_microphone(true);
        wait_for("the test's microphone", || lock(&opened).len() == 1);
        calls.defaults_changed(true, true);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(lock(&opened).len(), 1);
    }

    /// Waits up to five seconds for `done`.
    fn wait_for(what: &str, done: impl Fn() -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(
                std::time::Instant::now() < end,
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_microphone_test_meters_the_chosen_microphone_and_follows_the_settings() {
        let (calls, _dir, rt, _rx) = calls_with_audio(NoGpu, Arc::new(TestMics));
        let _guard = rt.enter();
        assert_eq!(calls.mic_meter(), None, "nothing to read without a test");
        calls.set_input(Some("tone".into()));
        calls.test_microphone(true);
        wait_for("the tone on the meter", || {
            calls.mic_meter().is_some_and(|m| m.input > 50)
        });
        assert_eq!(calls.mic_meter().unwrap().opens_at, None, "the gate is off");
        // The switches and the gate reach the test's chain as they reach a call's.
        rt.block_on(async {
            calls.set_noise_suppression(false).await;
            calls.set_gain_control(false).await;
            calls
                .set_voice_gate(VoiceGate {
                    mode: VoiceGateMode::Manual,
                    threshold_db: -30,
                    release_ms: 250,
                })
                .await;
        });
        let mut flags = None;
        calls.with_test_mic(|mic| {
            flags = Some((
                mic.noise_suppression(),
                mic.gain_control(),
                mic.voice_gate(),
            ));
        });
        let (ns, agc, gate) = flags.expect("the test runs");
        assert!(!ns && !agc);
        assert_eq!(gate.mode, GateMode::Manual);
        // A tone at a quarter of full scale is far over -30 dBFS: the gate is open, and with
        // nothing else on the others hear what the microphone picks up.
        let mark = gacast_media::db_percent(-30.0).round() as u8;
        wait_for("the mark of the manual gate", || {
            calls
                .mic_meter()
                .is_some_and(|m| m.opens_at == Some(mark) && m.open && m.output == m.input)
        });
        // The level turns down what the others hear, and the meter shows it.
        rt.block_on(calls.set_input_level(50));
        wait_for("the lower level on the meter", || {
            calls
                .mic_meter()
                .is_some_and(|m| m.open && m.output < m.input)
        });
        calls.test_microphone(false);
        assert_eq!(calls.mic_meter(), None, "stopping ends the meter");
    }

    /// Half a second of silence, then 600 ms of a tone, then silence: someone saying a word.
    struct Word {
        frames: usize,
        tone: gacast_media::ToneSource,
    }

    impl AudioSource for Word {
        fn read(&mut self, frame: &mut [i16]) {
            self.frames += 1;
            if (50..110).contains(&self.frames) {
                self.tone.read(frame);
            } else {
                frame.fill(0);
            }
        }
    }

    /// A microphone that says one word, and speakers that record what they play.
    struct WordAndSpeakers(gacast_media::RecordingSink);

    impl AudioBackend for WordAndSpeakers {
        fn inputs(&self) -> Vec<String> {
            vec!["word".into()]
        }
        fn outputs(&self) -> Vec<String> {
            vec!["speakers".into()]
        }
        fn source(&self, _device: Option<&str>) -> Result<Box<dyn AudioSource>, String> {
            Ok(Box::new(Word {
                frames: 0,
                tone: gacast_media::ToneSource::new(440.0),
            }))
        }
        fn sink(&self, _device: Option<&str>) -> Result<Box<dyn AudioSink>, String> {
            Ok(Box::new(self.0.clone()))
        }
    }

    #[test]
    fn the_microphone_test_plays_a_word_back_once_it_is_said() {
        let speakers = gacast_media::RecordingSink::new();
        let (calls, _dir, rt, _rx) =
            calls_with_audio(NoGpu, Arc::new(WordAndSpeakers(speakers.clone())));
        let _guard = rt.enter();
        // A tone is not a voice: the noise model would take it out.
        rt.block_on(async {
            calls.set_noise_suppression(false).await;
            calls.set_gain_control(false).await;
            calls.set_echo_cancellation(false).await;
        });
        calls.test_microphone(true);
        let phase = || calls.mic_meter().and_then(|m| m.replay);
        wait_for("the recording", || phase() == Some(MicTestPhase::Recording));
        assert!(
            !speakers.hears_in_last(440.0, 300),
            "nothing plays while it records"
        );
        wait_for("the replay", || phase() == Some(MicTestPhase::Playing));
        wait_for("the word on the speakers", || {
            speakers.hears_in_last(440.0, 300)
        });
        wait_for("the end of the replay", || {
            phase() == Some(MicTestPhase::Listening)
        });
        assert!(speakers.silent_for(300), "the replay played once");
        calls.test_microphone(false);
    }

    #[test]
    fn a_microphone_that_will_not_open_ends_the_test_and_says_why() {
        let (calls, _dir, rt, mut rx) = calls_with_audio(NoGpu, Arc::new(TestMics));
        let _guard = rt.enter();
        calls.set_input(Some("gone".into()));
        calls.test_microphone(true);
        let (mut failed, mut ended) = (false, false);
        rt.block_on(async {
            while !(failed && ended) {
                let item = tokio::time::timeout(Duration::from_secs(5), rx.recv())
                    .await
                    .expect("no word from the test")
                    .expect("the queue closed");
                match item {
                    Item::Event(Event::OpFinished {
                        op: PendingOp::MicTest,
                        error: Some(why),
                    }) => {
                        assert!(why.is("call.mic_test_failed"));
                        failed = true;
                    }
                    Item::Command(Command::TestMicrophone(false)) => ended = true,
                    _ => {}
                }
            }
        });
        assert_eq!(calls.mic_meter(), None);
    }

    // A stop that comes while the microphone still opens wins: the late microphone closes.
    // A new choice of microphone restarts a test that runs.
    #[test]
    fn the_last_word_on_the_test_wins() {
        let (calls, _dir, rt, _rx) = calls_with_audio(NoGpu, Arc::new(TestMics));
        let _guard = rt.enter();
        calls.set_input(Some("slow".into()));
        calls.test_microphone(true);
        calls.test_microphone(false);
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(calls.mic_meter(), None);
        calls.test_microphone(true);
        wait_for("the slow microphone", || calls.mic_meter().is_some());
        calls.set_input(Some("tone".into()));
        // The restart drops the old test at once and opens the new microphone.
        wait_for("the new microphone", || {
            calls.mic_meter().is_some_and(|m| m.input > 50)
        });
    }

    #[test]
    fn the_later_command_wins_however_the_tasks_run() {
        let (calls, _dir, _rt) = calls();
        // Join then leave: the leave's generation is the current one, the join's is stale.
        let join = calls.begin_join();
        let leave = calls.begin_leave();
        assert!(calls.current(leave));
        assert!(!calls.current(join));
        // Join A then join B: only B may connect.
        let a = calls.begin_join();
        let b = calls.begin_join();
        assert!(!calls.current(a));
        assert!(calls.current(b));
        // A mute right after a join survives: the reset happened in begin_join.
        let _ = calls.begin_join();
        lock(&calls.settings).muted = true;
        assert!(lock(&calls.settings).muted);
    }

    #[test]
    fn identities_split_at_the_last_colon() {
        assert_eq!(split_identity("@a:x.test:DEV"), ("@a:x.test", "DEV"));
        assert_eq!(split_identity("nodevice"), ("nodevice", ""));
    }

    #[test]
    fn rows_follow_the_events() {
        let mut rows = vec![Row {
            identity: "@a:x:A".into(),
            speaking: false,
            muted: false,
            encrypted: true,
            camera: false,
            screen: false,
            media: true,
        }];
        assert!(apply_rtc(&mut rows, &RtcEvent::Joined(p("@b:x:B", true))));
        assert_eq!(rows.len(), 2);
        assert!(rows[1].muted);
        // The same state again is no change.
        assert!(!apply_rtc(&mut rows, &RtcEvent::Joined(p("@b:x:B", true))));
        assert!(apply_rtc(
            &mut rows,
            &RtcEvent::Speaking {
                identity: "@a:x:A".into(),
                speaking: true
            }
        ));
        assert!(rows[0].speaking);
        // Muting stops the speaking flag.
        assert!(apply_rtc(
            &mut rows,
            &RtcEvent::Muted {
                identity: "@a:x:A".into(),
                muted: true
            }
        ));
        assert!(!rows[0].speaking);
        assert!(apply_rtc(
            &mut rows,
            &RtcEvent::Encrypted {
                identity: "@b:x:B".into(),
                encrypted: false
            }
        ));
        assert!(!rows[1].encrypted);
        assert!(apply_rtc(
            &mut rows,
            &RtcEvent::Left {
                identity: "@b:x:B".into()
            }
        ));
        assert_eq!(rows.len(), 1);
        // Unknown identities change nothing.
        assert!(!apply_rtc(
            &mut rows,
            &RtcEvent::Speaking {
                identity: "@z:x:Z".into(),
                speaking: true
            }
        ));
    }

    /// A member of a call across servers who only listens on our SFU has no tracks there.
    /// LiveKit calls that not encrypted, but nothing of theirs is sent in the plain.
    #[test]
    fn a_listener_with_no_tracks_does_not_read_as_unencrypted() {
        let mut rows = Vec::new();
        let quiet = |identity: &str| Participant {
            encrypted: false,
            ..p(identity, false)
        };
        apply_rtc(&mut rows, &RtcEvent::Joined(quiet("@b:far:B")));
        let who = |identity: &str| {
            let (user, device) = split_identity(identity);
            (user.to_owned(), device.to_owned())
        };
        assert!(participants_by(&rows, &who)[0].encrypted);
        // Losing the last track says "not encrypted" and still sends nothing.
        apply_rtc(
            &mut rows,
            &RtcEvent::Encrypted {
                identity: "@b:far:B".into(),
                encrypted: false,
            },
        );
        assert!(participants_by(&rows, &who)[0].encrypted);
    }

    /// Someone who sends media without encryption still reads as such.
    #[test]
    fn a_publisher_without_encryption_reads_as_unencrypted() {
        let mut rows = Vec::new();
        let quiet = |identity: &str| Participant {
            encrypted: false,
            ..p(identity, false)
        };
        apply_rtc(&mut rows, &RtcEvent::Joined(quiet("@c:x:C")));
        for event in [
            RtcEvent::Muted {
                identity: "@c:x:C".into(),
                muted: false,
            },
            RtcEvent::Encrypted {
                identity: "@c:x:C".into(),
                encrypted: false,
            },
        ] {
            apply_rtc(&mut rows, &event);
        }
        let who = |identity: &str| {
            let (user, device) = split_identity(identity);
            (user.to_owned(), device.to_owned())
        };
        assert!(!participants_by(&rows, &who)[0].encrypted);
    }

    /// Both SFUs of a call across servers can give a device the same identity. The listener
    /// joining on ours, with no tracks, leaves the publisher's encryption alone.
    #[test]
    fn a_listener_of_the_same_identity_keeps_the_publisher_encrypted() {
        let mut rows = Vec::new();
        apply_rtc(&mut rows, &RtcEvent::Joined(p("@b:far:B", true)));
        apply_rtc(
            &mut rows,
            &RtcEvent::Encrypted {
                identity: "@b:far:B".into(),
                encrypted: true,
            },
        );
        apply_rtc(
            &mut rows,
            &RtcEvent::Joined(Participant {
                encrypted: false,
                ..p("@b:far:B", true)
            }),
        );
        assert!(rows[0].encrypted, "{rows:?}");
    }

    /// Bob publishes on his SFU as `@b:far:B` and listens on ours under a hash. Both are
    /// him: he is listed once, as he publishes. Twice made the UI panic.
    #[test]
    fn a_member_on_two_sfus_is_listed_once_as_the_publisher() {
        let mut rows = vec![Row {
            identity: "@a:x:A".into(),
            speaking: false,
            muted: false,
            encrypted: true,
            camera: false,
            screen: false,
            media: true,
        }];
        let who = |identity: &str| match identity {
            "hash-of-bob" => ("@b:far".to_owned(), "B".to_owned()),
            other => {
                let (user, device) = split_identity(other);
                (user.to_owned(), device.to_owned())
            }
        };
        // Nothing arrived from either yet: not muted, not encrypted.
        let quiet = |identity: &str| Participant {
            encrypted: false,
            ..p(identity, false)
        };
        // The listener on our SFU comes first, then the publisher on his.
        apply_rtc(&mut rows, &RtcEvent::Joined(quiet("hash-of-bob")));
        apply_rtc(&mut rows, &RtcEvent::Joined(quiet("@b:far:B")));
        let bobs = |rows: &[Row]| {
            participants_by(rows, &who)
                .into_iter()
                .filter(|p| p.user.as_str() == "@b:far")
                .collect::<Vec<_>>()
        };
        assert_eq!(bobs(&rows).len(), 1, "{:?}", participants_by(&rows, &who));
        // His tracks arrive on his SFU: muted, encrypted, with his camera.
        for event in [
            RtcEvent::Muted {
                identity: "@b:far:B".into(),
                muted: true,
            },
            RtcEvent::Encrypted {
                identity: "@b:far:B".into(),
                encrypted: true,
            },
            RtcEvent::VideoPublished {
                identity: "@b:far:B".into(),
                kind: VideoKind::Camera,
            },
        ] {
            apply_rtc(&mut rows, &event);
        }
        let listed = bobs(&rows);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed[0].device, "B");
        assert!(listed[0].muted && listed[0].encrypted && listed[0].camera);
        assert_eq!(participants_by(&rows, &who).len(), 2);
    }

    #[test]
    fn participants_skip_identities_that_are_not_user_ids() {
        let rows = vec![
            Row {
                identity: "@a:x:A".into(),
                speaking: true,
                muted: false,
                encrypted: true,
                camera: false,
                screen: false,
                media: true,
            },
            Row {
                identity: "garbage:Z".into(),
                speaking: false,
                muted: false,
                encrypted: true,
                camera: false,
                screen: false,
                media: true,
            },
        ];
        let out = participants(&rows);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].device, "A");
        assert!(out[0].speaking);
    }
}
