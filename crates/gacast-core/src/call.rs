//! Voice call state as the UI sees it. Core keeps who is in the calls of each room (from room
//! state, whether or not the user joined) and the one call the user is in. The app runs the
//! media; these types carry what it reports.

use crate::id::{RoomId, UserId};
use crate::message::Message;

/// One device in a MatrixRTC session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallMember {
    pub user: UserId,
    pub device: String,
    pub display_name: Option<String>,
}

/// A room with a running MatrixRTC session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomCall {
    pub room: RoomId,
    pub members: Vec<CallMember>,
}

/// How many people a room for calls names under its name. The rest are a "…".
pub const CALL_ROW_PEOPLE: usize = 4;

/// The other people in the call of `room`, each once however many devices they joined with.
/// Those the user has a direct message with come first, so a row that names only a few of them
/// names the ones the user knows. Within each group the order is the call's.
pub fn call_people<'a>(s: &'a crate::AppState, room: &RoomId) -> Vec<&'a CallMember> {
    let Some(call) = s.calls.iter().find(|c| c.room == *room) else {
        return Vec::new();
    };
    let me = s.active_account.as_ref().map(|a| a.as_str());
    let mut people: Vec<&CallMember> = Vec::new();
    for member in &call.members {
        if Some(member.user.as_str()) != me && !people.iter().any(|p| p.user == member.user) {
            people.push(member);
        }
    }
    let known = |member: &CallMember| {
        s.rooms
            .iter()
            .any(|r| r.is_dm && r.dm_peer.as_ref() == Some(&member.user))
    };
    // Stable, so each group keeps the call's order.
    people.sort_by_key(|member| !known(member));
    people
}

/// Where the user's own call stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallPhase {
    Connecting,
    Connected,
    Reconnecting,
    /// The call is over or never started. The text says why, the kind says what to do about it.
    Failed(Message, CallFailure),
}

/// How safe a call server address is, checked before a Matrix OpenID token is sent to it or
/// a WebSocket is opened to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallServerSecurity {
    /// `wss://`/`https://`. Encrypted in transit. A non-loopback host is still checked for a
    /// public address at call time, so a token never goes to a private network address.
    Encrypted,
    /// `ws://`/`http://` to a loopback host (`127.0.0.0/8`, `::1`, `localhost`): plaintext, but
    /// only the user's own machine can listen there, so no token leaves it. Local test servers
    /// use this.
    LocalPlaintext,
    /// `ws://`/`http://` anywhere else: unencrypted over the network. Saving it asks the user
    /// to confirm, and a production build refuses to call through it.
    Plaintext,
    /// Unparseable, the wrong scheme for the kind of address, embedded credentials, or no host.
    Invalid,
}

/// Whether `host` is loopback: an IP in `127.0.0.0/8` or `::1`, or a `localhost` name.
pub fn is_loopback_host(host: &url::Host<&str>) -> bool {
    match host {
        url::Host::Ipv4(ip) => ip.octets()[0] == 127,
        url::Host::Ipv6(ip) => ip.is_loopback(),
        url::Host::Domain(domain) => {
            let lower = domain.to_ascii_lowercase();
            lower == "localhost" || lower.ends_with(".localhost")
        }
    }
}

/// Classifies a LiveKit JWT service address (`websocket` false, expects `http(s)://`) or an
/// SFU address (`websocket` true, expects `ws(s)://`).
#[must_use]
pub fn call_server_security(raw: &str, websocket: bool) -> CallServerSecurity {
    let Ok(url) = url::Url::parse(raw) else {
        return CallServerSecurity::Invalid;
    };
    if !url.username().is_empty() || url.password().is_some() {
        return CallServerSecurity::Invalid;
    }
    let encrypted_scheme = if websocket { "wss" } else { "https" };
    let plain_scheme = if websocket { "ws" } else { "http" };
    match url.scheme() {
        s if s == encrypted_scheme => CallServerSecurity::Encrypted,
        s if s == plain_scheme => match url.host() {
            Some(host) if is_loopback_host(&host) => CallServerSecurity::LocalPlaintext,
            Some(_) => CallServerSecurity::Plaintext,
            None => CallServerSecurity::Invalid,
        },
        _ => CallServerSecurity::Invalid,
    }
}

/// Why a call failed, for the parts that decide something from it. The text is for reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallFailure {
    /// The server refused because the user may not join (M_FORBIDDEN, HTTP 403). Joining again
    /// is pointless until the room's rules change.
    Forbidden,
    /// Anything else. Trying again may work.
    Other,
}

/// Someone in the LiveKit room of the call the user joined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallParticipant {
    pub user: UserId,
    pub device: String,
    pub display_name: Option<String>,
    pub speaking: bool,
    pub muted: bool,
    /// Whether the participant's media is end-to-end encrypted.
    pub encrypted: bool,
    /// Whether they publish a camera track.
    pub camera: bool,
    /// Whether they publish a screen share.
    pub screen: bool,
}

/// The call the user joined. There is at most one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveCall {
    pub room: RoomId,
    pub state: CallPhase,
    pub muted: bool,
    pub deafened: bool,
    /// Our own camera is on. Follows the click at once. A camera that fails to open turns it
    /// off again and leaves the reason in `errors`.
    pub camera_on: bool,
    /// We share a screen. Set when the capture started, not when the button was pressed.
    pub screen_sharing: bool,
    pub participants: Vec<CallParticipant>,
}

/// Which sound of a person in a call a [`Volume`] is for. Each has a setting of its own. The
/// microphone and the screen share play at their own volume times the person's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CallAudio {
    /// Everything the person sends: their microphone and the sound of their screen share.
    Person,
    /// Their microphone alone.
    Microphone,
    /// The sound of their screen share alone.
    Screen,
}

/// How loud the user hears one person or one screen share. It changes what this device
/// plays and nothing else: the others hear what they heard before. Saved for the account, per
/// Matrix user, where it is not the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume {
    /// In percent of what arrives, from [`Self::MIN_PERCENT`] to [`Self::MAX_PERCENT`].
    pub percent: u16,
    /// Silent, whatever `percent` says. Unmuting goes back to `percent`.
    pub muted: bool,
}

impl Volume {
    /// The quietest level short of muting: silence is what `muted` is for.
    pub const MIN_PERCENT: u16 = 10;
    pub const MAX_PERCENT: u16 = 200;
    pub const DEFAULT_PERCENT: u16 = 100;
    /// A tile's volume slider moves by this many percent, as [`Self::louder`] and
    /// [`Self::quieter`] do.
    pub const STEP_PERCENT: u16 = 10;

    /// One step louder, at most [`Self::MAX_PERCENT`].
    #[must_use]
    pub fn louder(self) -> Self {
        Self {
            percent: self.percent.saturating_add(Self::STEP_PERCENT),
            ..self
        }
        .clamped()
    }

    /// One step quieter, at least [`Self::MIN_PERCENT`].
    #[must_use]
    pub fn quieter(self) -> Self {
        Self {
            percent: self.percent.saturating_sub(Self::STEP_PERCENT),
            ..self
        }
        .clamped()
    }

    /// The same volume, muted or not.
    #[must_use]
    pub fn with_muted(self, muted: bool) -> Self {
        Self { muted, ..self }
    }

    /// The same volume with `percent` inside its range.
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            percent: self.percent.clamp(Self::MIN_PERCENT, Self::MAX_PERCENT),
            ..self
        }
    }

    /// What every sample is multiplied by: 0 while muted, 1 at 100 %.
    pub fn gain(self) -> f32 {
        if self.muted {
            0.0
        } else {
            f32::from(self.percent) / 100.0
        }
    }

    pub fn is_default(self) -> bool {
        self == Self::default()
    }

    /// What plays in the end when this volume is under `person`'s: the percents multiplied,
    /// muted when either is. Not clamped: 200 % under 200 % is 400 %.
    #[must_use]
    pub fn under(self, person: Volume) -> Volume {
        let percent =
            u32::from(self.percent) * u32::from(person.percent) / u32::from(Self::DEFAULT_PERCENT);
        Volume {
            percent: u16::try_from(percent).unwrap_or(u16::MAX),
            muted: self.muted || person.muted,
        }
    }
}

impl Default for Volume {
    fn default() -> Self {
        Self {
            percent: Self::DEFAULT_PERCENT,
            muted: false,
        }
    }
}

/// What sort of GPU a noise suppression device is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GpuKind {
    Integrated,
    Dedicated,
    Virtual,
    Other,
}

impl GpuKind {
    /// The kind in words, as the picker and the backend line show it.
    pub fn label(self) -> &'static str {
        match self {
            GpuKind::Integrated => "integrated",
            GpuKind::Dedicated => "dedicated",
            GpuKind::Virtual => "virtual",
            GpuKind::Other => "other",
        }
    }
}

/// A GPU that can run the noise suppression model. Name and kind together identify it: a
/// renamed or removed GPU no longer matches a saved choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GpuDevice {
    pub name: String,
    pub kind: GpuKind,
}

/// Where the noise suppression model runs, as the user chose it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DenoiseDevice {
    /// Integrated GPU, then dedicated GPU, then the CPU, each with a speed check.
    #[default]
    Automatic,
    Cpu,
    Gpu(GpuDevice),
}

/// How the voice gate decides that we are speaking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VoiceGateMode {
    /// Everything the microphone hears goes out.
    #[default]
    Off,
    /// Opens when our voice is clearly above the room's noise floor.
    Automatic,
    /// Opens when our voice reaches `threshold_db`.
    Manual,
}

/// The voice gate on our microphone: silence goes out while we are not speaking. Saved for
/// the account. The ranges match gacast-media's gate, which clamps again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceGate {
    pub mode: VoiceGateMode,
    /// The manual threshold, RMS in dBFS, from [`Self::MIN_THRESHOLD_DB`] to
    /// [`Self::MAX_THRESHOLD_DB`].
    pub threshold_db: i16,
    /// How long the gate stays open after we stop speaking, in ms, from
    /// [`Self::MIN_RELEASE_MS`] to [`Self::MAX_RELEASE_MS`].
    pub release_ms: u16,
}

impl VoiceGate {
    pub const MIN_THRESHOLD_DB: i16 = -60;
    pub const MAX_THRESHOLD_DB: i16 = -20;
    pub const DEFAULT_THRESHOLD_DB: i16 = -40;
    /// The threshold moves in steps of this many dB.
    pub const THRESHOLD_STEP_DB: i16 = 1;
    pub const MIN_RELEASE_MS: u16 = 100;
    pub const MAX_RELEASE_MS: u16 = 1000;
    pub const DEFAULT_RELEASE_MS: u16 = 250;
    /// The release moves in steps of this many ms.
    pub const RELEASE_STEP_MS: u16 = 50;

    /// The same gate with both numbers inside their ranges.
    pub fn clamped(self) -> Self {
        Self {
            mode: self.mode,
            threshold_db: self
                .threshold_db
                .clamp(Self::MIN_THRESHOLD_DB, Self::MAX_THRESHOLD_DB),
            release_ms: self
                .release_ms
                .clamp(Self::MIN_RELEASE_MS, Self::MAX_RELEASE_MS),
        }
    }
}

impl Default for VoiceGate {
    fn default() -> Self {
        Self {
            mode: VoiceGateMode::Off,
            threshold_db: Self::DEFAULT_THRESHOLD_DB,
            release_ms: Self::DEFAULT_RELEASE_MS,
        }
    }
}

/// How loud our microphone is at each step of its processing, for the meter of Settings,
/// Audio and calls. Every level is in percent of the meter: 0 is the floor of a quiet room,
/// 100 a loud voice close to the microphone. The app reads it from the microphone chain
/// every frame and hands it to the UI; it never passes through core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MicMeter {
    /// What the microphone picks up, before any processing.
    pub input: u8,
    /// After echo cancellation and noise suppression: what the voice gate judges.
    pub voice: u8,
    /// What the others hear, after the voice gate and gain control.
    pub output: u8,
    /// Whether the voice gate lets our voice through. Always true while it is off.
    pub open: bool,
    /// Where the voice gate opens, on the meter's scale. `None` while it is off.
    pub opens_at: Option<u8>,
    /// What the microphone test's replay does. `None` while no test runs.
    pub replay: Option<MicTestPhase>,
}

/// The microphone test records the user while they speak and plays it back once they stop,
/// as the others would hear it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicTestPhase {
    /// Waits for the user to speak.
    Listening,
    /// Records while the user speaks.
    Recording,
    /// Plays the recording back.
    Playing,
}

impl Default for MicMeter {
    /// Silence through a gate that is off.
    fn default() -> Self {
        Self {
            input: 0,
            voice: 0,
            output: 0,
            open: true,
            opens_at: None,
            replay: None,
        }
    }
}

/// Audio devices and the user's choice. `None` selects the system default. The three
/// processing switches are per account and on by default. The voice gate is per account
/// and off by default. The two levels are per account and at 100 % by default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioSettings {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub input: Option<String>,
    pub output: Option<String>,
    /// Removes background noise from our microphone.
    pub noise_suppression: bool,
    /// Removes what our speakers play from our microphone.
    pub echo_cancellation: bool,
    /// Brings our voice to a steady level.
    pub gain_control: bool,
    /// Sends silence while we are not speaking.
    pub voice_gate: VoiceGate,
    /// How loud our microphone goes out, in percent of what the processing makes, from
    /// [`Self::MIN_LEVEL`] to [`Self::MAX_LEVEL`]. On top of the system's own level.
    pub input_level: u16,
    /// How loud our speakers play calls and clips, in percent, in the same range. On top of
    /// the system's own volume.
    pub output_level: u16,
    /// What runs the noise suppression, as a message (`denoise.backend.cpu`, or
    /// `denoise.backend.gpu` with the GPU's `name` and `kind`) that the UI puts at the end of a
    /// sentence. `None` until the app has found out.
    pub denoise_backend: Option<Message>,
    /// Where the user wants it to run. Saved for the account, and kept when that GPU is
    /// missing, so it is tried again next start.
    pub denoise_device: DenoiseDevice,
    /// The GPUs the user can pick, integrated first. Empty until the app has looked.
    pub denoise_devices: Vec<GpuDevice>,
    /// Why the chosen device is not the one running, as a message the UI shows in a
    /// warning line (`call.fallback`). `None` when it is.
    pub denoise_fallback: Option<Message>,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            inputs: Vec::new(),
            outputs: Vec::new(),
            input: None,
            output: None,
            noise_suppression: true,
            echo_cancellation: true,
            gain_control: true,
            voice_gate: VoiceGate::default(),
            input_level: Self::DEFAULT_LEVEL,
            output_level: Self::DEFAULT_LEVEL,
            denoise_backend: None,
            denoise_device: DenoiseDevice::Automatic,
            denoise_devices: Vec::new(),
            denoise_fallback: None,
        }
    }
}

impl AudioSettings {
    pub const MIN_LEVEL: u16 = 50;
    pub const MAX_LEVEL: u16 = 150;
    pub const DEFAULT_LEVEL: u16 = 100;
    /// The sliders move in steps of this many percent.
    pub const LEVEL_STEP: u16 = 5;

    /// `percent` inside the range of a level.
    pub fn clamp_level(percent: u16) -> u16 {
        percent.clamp(Self::MIN_LEVEL, Self::MAX_LEVEL)
    }
}

/// Cameras and the user's choice. `None` selects the first camera. Names stand for the
/// cameras, as they do for audio devices.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VideoSettings {
    pub cameras: Vec<String>,
    pub camera: Option<String>,
}

/// A screen or window gacast offers in its own picker. Only platforms whose OS has no picker
/// of its own list these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenSource {
    pub id: ScreenSourceId,
    /// `video.source_named` with the `name` the OS gave (a window title), or
    /// `video.source_screen` with the `number` of a screen the OS did not name.
    pub name: Message,
}

/// What the capture backend calls a screen or window.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScreenSourceId(pub String);

/// What a camera view in the app is for: it decides where a scanned QR code goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QrPurpose {
    /// Verifying another session or user with the QR method.
    Verification,
    /// Signing in with the QR code a signed-in device shows.
    Login,
    /// Linking a new device by scanning the code it shows.
    LinkDevice,
}
