//! Audio and video for gacast calls.
//!
//! Everything speaks one format: 48 kHz, mono, signed 16 bit, in 10 ms frames of
//! [`FRAME_SAMPLES`] samples. [`AudioSource`] produces frames (a microphone), and
//! [`AudioSink`] consumes them (speakers). gacast-rtc moves frames between these traits
//! and LiveKit and knows nothing else about devices.
//!
//! Two kinds of backends:
//! - [`devices`] opens real hardware through cpal. cpal is portable, so this crate has no
//!   per-OS code. A device that runs at another rate or channel count is converted
//!   with a linear resampler and a downmix.
//! - [`synth`] has the synthetic backends the tests use: [`ToneSource`], [`SilenceSource`]
//!   and [`RecordingSink`].
//!
//! [`analysis`] holds the level meter, the speaking detector and the Goertzel detector that
//! `RecordingSink::hears` uses.
//!
//! The microphone chain is in [`chain`]: [`EchoCanceller`] ([`echo`]), a [`Denoise`] stage
//! and [`GainControl`] ([`gain`]) around any source, with an optional [`VoiceGate`]
//! ([`gate`]) that sends silence while the user is not speaking.
//!
//! Video lives in [`video`]: [`VideoFrame`], the [`VideoSource`] trait, the synthetic
//! [`PatternSource`] and the test sink [`FrameProbe`]. [`qr`] reads and draws QR codes. No
//! OS code here: real cameras and screens are in gacast-platform.
//!
//! [`decode`] turns audio files into PCM and [`playback`] plays a clip into a sink. [`film`]
//! plays video files through the FFmpeg the user installed: gacast carries no video codec.
//! [`record`] records a voice message and [`encode`] turns it into Ogg/Opus.
//!
//! [`calibrate`] runs the echo setup: quiet sine sweeps on each speaker, the echo path they
//! show, and an [`EchoTuning`] for the microphone chain.
//!
//! [`level`] has the user's own microphone and speaker level. [`switch`] lets a running
//! call, recording or clip move to another microphone or other speakers between two frames.
//!
//! Both audio traits are `Send` and non-blocking. cpal streams are not `Send`, so each real
//! device keeps its stream on a thread of its own and hands out a small handle that only
//! owns a ring buffer.

pub mod analysis;
pub mod calibrate;
pub mod chain;
pub mod decode;
pub mod devices;
pub mod echo;
pub mod encode;
pub mod film;
pub mod gain;
pub mod gate;
pub mod level;
pub mod playback;
pub mod qr;
pub mod record;
pub mod replay;
pub mod switch;
pub mod synth;
pub mod video;

pub use analysis::{
    LevelGauge, LevelMeter, SpeakingDetector, db_percent, goertzel_ratio, level_percent, rms,
};
pub use chain::{Denoise, MicChain, MicControls, MicReading, Retire};
pub use decode::{DecodeError, Pcm, decode};
pub use devices::{
    CpalSink, CpalSource, default_input_name, default_output_name, input_device_names,
    output_device_names,
};
pub use echo::{EchoCanceller, EchoReport, EchoTuning, FarEnd, FarEndTee, PlayedTap};
pub use encode::{EncodeError, encode_ogg_opus, waveform};
pub use gain::GainControl;
pub use gate::{GateMode, GateSettings, VoiceGate};
pub use level::{Level, LeveledSink, LeveledSource};
pub use playback::{PlayClock, Playback, PlayerEvent};
pub use record::{RecordEvent, Recording};
pub use replay::{Replay, ReplayPhase};
pub use switch::{DeviceSwitch, SwitchedSink, SwitchedSource};
pub use synth::{EchoRoom, RecordingSink, RoomPath, SilenceSource, ToneSource};
pub use video::{
    FrameProbe, FrameSlot, I420Frame, PatternSource, SlotSource, VideoFrame, VideoSource,
    yuv_to_rgba,
};

/// Samples per second of every frame in this crate.
pub const SAMPLE_RATE: u32 = 48_000;
/// Samples in one 10 ms frame.
pub const FRAME_SAMPLES: usize = 480;

/// Errors from opening a device.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no audio device named {0:?}")]
    NoSuchDevice(String),
    #[error("there is no default audio device")]
    NoDefaultDevice,
    #[error("audio device: {0}")]
    Device(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Where outgoing audio comes from. Called every 10 ms and must not block.
pub trait AudioSource: Send {
    /// Fills `frame` (always [`FRAME_SAMPLES`] long) with the next 10 ms. When the source
    /// has nothing yet, it writes silence.
    fn read(&mut self, frame: &mut [i16]);

    /// Moves every sample the source has ready into `out`: no silence for a gap, nothing
    /// dropped. A device that delivers on its own clock (a microphone) can, and returns
    /// `true`. A source that makes frames on demand returns `false` and adds nothing; it is
    /// read with [`read`](Self::read) on a 10 ms clock instead.
    fn drain(&mut self, out: &mut Vec<i16>) -> bool {
        let _ = out;
        false
    }
}

/// Where incoming audio goes. Called every 10 ms and must not block.
pub trait AudioSink: Send {
    /// Plays or stores one 10 ms frame ([`FRAME_SAMPLES`] samples).
    fn write(&mut self, frame: &[i16]);

    /// Asks the sink to hand everything it plays to `far`, at the moment the device plays
    /// it: silence where it ran dry, nothing of what it dropped. A sink that plays on a
    /// device clock does that and returns `true`. The default records nothing and returns
    /// `false`, and the caller records the frames it writes instead ([`FarEndTee`]).
    fn tap(&mut self, far: &FarEnd) -> bool {
        let _ = far;
        false
    }

    /// Plays the frames that follow on one side only, or on both again. Returns whether the
    /// sink can: one with a single channel, or one that is not a device, plays every side
    /// the same and only takes [`Side::Both`]. The echo setup uses it to hear each speaker
    /// on its own.
    fn route(&mut self, side: Side) -> bool {
        side == Side::Both
    }
}

/// Which speakers a sink plays on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Side {
    /// Every channel, the same signal. What calls and clips use.
    #[default]
    Both,
    /// The first channel only.
    Left,
    /// The second channel only.
    Right,
}
