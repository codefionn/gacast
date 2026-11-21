//! A LiveKit session for one call: publish the microphone, a camera and a screen share, play
//! everyone else, report who is there and who is speaking.
//!
//! This crate depends on gacast-core, gacast-media and livekit. It knows nothing of Matrix
//! events or matrix-sdk: it takes a URL and a JWT (from [`get_jwt`]), and media keys as plain
//! bytes, and it emits plain [`RtcEvent`] values. gacast-app joins it to the Matrix side.
//!
//! Choices:
//! - E2EE uses Element Call's `KeyProvider` options ([`element_call_key_options`]) so
//!   gacast and Element Call can share a room. Keys are per participant identity
//!   (`{mxid}:{device_id}`, or a hash where a homeserver gave the token) and index, set with
//!   [`RtcSession::set_key`].
//! - A call can span several SFUs: every member publishes on the one of its homeserver. The
//!   session publishes on one and listens on the others through [`RtcSession::attach`],
//!   which feeds the same mix, picture slots, events and keys. [`RtcSession::set_names`]
//!   says who is behind a hashed identity.
//! - Mute keeps the track published and mutes it. The session also sends silence while
//!   muted, so nothing leaks if the SDK keeps a frame in flight.
//! - Deafen keeps the remote tracks subscribed and writes silence to the sink.
//! - The user's volumes ([`RtcSession::set_gain`]) are per Matrix user, for all their devices:
//!   one for the person, times one for their microphone or one for their screen share sound. The mixer applies them before it sums. The
//!   speaking detector gets what arrived, so someone turned down or muted still lights up.
//! - Speaking comes from [`gacast_media::SpeakingDetector`] over each participant's own
//!   10 ms frames (what we send, and what we decode), not from the server's speaker list,
//!   so it follows the mute and deafen state exactly.
//! - Video is one camera track and one screen-share track per participant, with the same
//!   key provider as audio. We publish from a [`gacast_media::VideoSource`], converted to I420
//!   on a thread of its own. Remote video arrives as a [`gacast_media::FrameSlot`] per
//!   participant and [`VideoKind`]: only the newest frame is kept, so a slow reader drops
//!   frames. A track with the wrong key subscribes but never makes a frame.
//! - LiveKit's own echo cancellation, noise suppression and gain control are off on the
//!   published source: its audio processing never runs on frames pushed through
//!   `capture_frame`. The microphone is cleaned before it gets here, by the
//!   [`gacast_media::MicChain`] the app passes in as the source, and the far end it needs is
//!   taken from the sink this session plays into.

mod jwt;
mod session;

/// Lets libwebrtc load the PipeWire library. libwebrtc links its own `pw_init`,
/// `pw_context_new` and `pw_stream_*` stubs into the binary, and the `pipewire` crate's
/// calls bind to them; they jump through pointers that only `webrtc::InitializePipeWire`
/// fills. Call it before any PipeWire use (gacast-platform's `set_pipewire_preinit` takes
/// it). Says whether the library loaded. Elsewhere than Linux there is nothing to load.
// The one FFI call of this crate: libwebrtc has no Rust wrapper for its PipeWire loader.
#[allow(unsafe_code)]
pub fn load_pipewire() -> bool {
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" {
            // `bool webrtc::InitializePipeWire()` in libwebrtc's modules/portal. No
            // arguments and a bool result, so the C calling convention matches.
            #[link_name = "_ZN6webrtc18InitializePipeWireEv"]
            fn webrtc_initialize_pipewire() -> bool;
        }
        // SAFETY: the function takes nothing, loads libpipewire once behind a static and
        // returns whether that worked. It is safe to call from any thread.
        unsafe { webrtc_initialize_pipewire() }
    }
    #[cfg(not(target_os = "linux"))]
    true
}

pub use jwt::{OpenIdToken, SfuGrant, get_jwt, get_listener_jwt};
pub use livekit::e2ee::key_provider::{KeyDerivationAlgorithm, KeyProviderOptions};
pub use session::{
    Attached, ConnectionState, FIRST_FRAME_WAIT, Participant, RtcEvent, RtcSession, SinkFactory,
    VideoKind, element_call_key_options,
};

/// Errors from [`get_jwt`] and [`RtcSession`].
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the jwt service request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("the jwt service answered {status}: {body}")]
    Jwt { status: u16, body: String },
    #[error("could not connect to LiveKit: {0}")]
    Connect(String),
    #[error("LiveKit: {0}")]
    Room(String),
    /// A camera or screen source ended or made no picture.
    #[error("video: {0}")]
    Video(String),
}

pub type Result<T> = std::result::Result<T, Error>;
