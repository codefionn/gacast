//! Camera and screen capture behind two traits, one implementation per OS.
//!
//! [`CameraBackend`] lists cameras and opens one. [`ScreenBackend`] opens a screen or a
//! window. Both hand back a [`VideoSource`] from gacast-media that yields RGBA frames and
//! stops capturing when dropped. Code outside this crate never asks which OS it runs on.
//!
//! - Linux: the Camera and ScreenCast desktop portals give a PipeWire connection, and the
//!   frames come from a PipeWire stream. The portal draws its own consent dialog and source
//!   picker, so [`ScreenBackend::sources`] is `None` there. Where the desktop runs no portal
//!   (and the app is not sandboxed), the camera comes from the PipeWire daemon directly and
//!   every PipeWire camera is listed. The screen has no such way: only the compositor can
//!   hand out the screen, and it does so through the portal.
//! - macOS: `nokhwa` (AVFoundation) for cameras and `screencapturekit` for the screen. The
//!   app bundle needs `NSCameraUsageDescription` in its Info.plist, and the user must allow
//!   screen recording for it in System Settings. Packaging is not done in this crate.
//! - Windows: `nokhwa` (Media Foundation) for cameras and `windows-capture` for the screen.
//!
//! Every backend tells "no permission" ([`CaptureErrorKind::NoPermission`]) apart from
//! "the user cancelled" ([`CaptureErrorKind::Cancelled`]).
//!
//! `open` can block while the OS asks the user, so call it off the UI thread.

use std::fmt;

use gacast_media::VideoSource;

#[cfg(target_os = "linux")]
mod audio;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod convert;
#[cfg(target_os = "linux")]
pub(crate) mod defaults;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(test, target_os = "macos", target_os = "windows"))]
mod modes;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod nokhwa_camera;
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod other;
#[cfg(target_os = "linux")]
mod playback;
#[cfg(any(test, feature = "testing"))]
mod synthetic;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod worker;

#[cfg(target_os = "linux")]
pub use audio::{
    open_pipewire_audio_input, open_pipewire_audio_output, pipewire_audio_inputs,
    pipewire_audio_outputs,
};
#[cfg(target_os = "linux")]
pub use linux::{PipeWireTarget, open_pipewire_fd, open_pipewire_socket, pipewire_cameras};
#[cfg(target_os = "linux")]
pub use linux::{SystemCamera, SystemScreen};
#[cfg(target_os = "macos")]
pub use macos::{SystemCamera, SystemScreen};
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub use other::{SystemCamera, SystemScreen};
#[cfg(target_os = "linux")]
pub use playback::PlaybackMonitor;
#[cfg(any(test, feature = "testing"))]
pub use synthetic::{SyntheticCamera, SyntheticScreen};
#[cfg(target_os = "windows")]
pub use windows::{SystemCamera, SystemScreen};

/// Sets a function that runs once before the first PipeWire call and says whether the
/// PipeWire library can be used. A binary that links libwebrtc needs it: libwebrtc carries
/// its own `pw_init`, `pw_context_new` and `pw_stream_*` that call through pointers it
/// fills only when its own loader runs, and the linker binds the `pipewire` crate's calls
/// to those. Without the loader the first camera open jumps to address 0. Linux only.
pub fn set_pipewire_preinit(f: fn() -> bool) {
    #[cfg(target_os = "linux")]
    linux::set_pipewire_preinit(f);
    #[cfg(not(target_os = "linux"))]
    let _ = f;
}

/// Runs the PipeWire calls a capture makes first, without connecting to a daemon. A test
/// in a binary that links libwebrtc uses it to show [`set_pipewire_preinit`] is in place.
#[cfg(feature = "testing")]
pub fn pipewire_context_check() -> Result<()> {
    #[cfg(target_os = "linux")]
    return linux::pipewire_context_check();
    #[cfg(not(target_os = "linux"))]
    Ok(())
}

/// Tells the capture backends which app id the desktop portal keeps this process's
/// permissions under, once the app registered one (schnellui's `set_app_id`). Error
/// messages name it in the command that undoes a stored "no". Unset, they name the
/// empty id that unsandboxed apps share.
pub fn set_portal_app_id(id: &str) {
    #[cfg(target_os = "linux")]
    linux::set_portal_app_id(id);
    #[cfg(not(target_os = "linux"))]
    let _ = id;
}

/// Why a capture could not start or stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureErrorKind {
    /// The OS or the user's settings deny this app access.
    NoPermission,
    /// The user dismissed the picker or the consent dialog.
    Cancelled,
    /// There is no such device or source, or the OS cannot capture at all.
    Unavailable,
    Other,
}

/// A capture failure with a kind to branch on and a message for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureError {
    kind: CaptureErrorKind,
    msg: String,
}

impl CaptureError {
    pub fn new(kind: CaptureErrorKind, msg: impl Into<String>) -> Self {
        Self {
            kind,
            msg: msg.into(),
        }
    }

    pub fn kind(&self) -> CaptureErrorKind {
        self.kind
    }
}

impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.msg)
    }
}

impl std::error::Error for CaptureError {}

pub type Result<T> = std::result::Result<T, CaptureError>;

/// A camera the user can pick. `id` is what [`CameraBackend::open`] takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraInfo {
    pub id: String,
    pub name: String,
}

/// A screen or window the user can pick. `id` is what [`ScreenBackend::open`] takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenSourceInfo {
    pub id: String,
    pub name: String,
}

/// Cameras. `list` and `open` may block, so call them off the UI thread.
pub trait CameraBackend: Send + Sync {
    /// The cameras that are present. Empty when there is none or the list cannot be read.
    fn list(&self) -> Vec<CameraInfo>;
    /// Starts capturing from camera `id`. Dropping the source stops it.
    fn open(&self, id: &str) -> Result<Box<dyn VideoSource>>;
}

/// Screen sharing. `sources` and `open` may block, so call them off the UI thread.
pub trait ScreenBackend: Send + Sync {
    /// What can be shared, for gacast to show its own picker. `None` means the OS shows
    /// its own picker when [`open`](ScreenBackend::open) runs.
    fn sources(&self) -> Option<Vec<ScreenSourceInfo>>;
    /// Starts capturing `choice` (an id from `sources`). With `None`, the OS picks, or asks.
    /// Dropping the source stops it.
    fn open(&self, choice: Option<&str>) -> Result<Box<dyn VideoSource>>;
}
