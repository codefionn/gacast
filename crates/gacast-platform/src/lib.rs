//! Per-OS code behind traits: secrets, the system browser, camera and screen capture, and the
//! user verifier for the app lock, OS notifications, the file manager, helper programs that
//! open no window, and what the app's releases look like on this platform.
//!
//! The OS keyring is reached through [`KeyringSecretStore`]. When no keyring
//! exists, the app asks for a passphrase and calls [`derive_key`].

mod app_id;
mod audio;
mod autostart;
mod browser;
mod capture;
mod folder;
mod fs;
mod harden;
mod kdf;
mod locale;
mod notify;
mod picker;
mod process;
mod release;
mod secret;
mod verify;

pub use app_id::{is_packaged, set_process_app_id};
pub use audio::{
    AudioDefaults, AudioDefaultsWatch, audio_defaults, default_device_aliases,
    default_streams_follow,
};
pub use autostart::{BACKGROUND_ARG, XdgAutostart};
#[cfg(any(test, feature = "testing"))]
pub use browser::RecordingBrowser;
pub use browser::{Browser, BrowserError, SystemBrowser, is_web_page, may_open};
#[cfg(feature = "testing")]
pub use capture::pipewire_context_check;
pub use capture::{
    CameraBackend, CameraInfo, CaptureError, CaptureErrorKind, ScreenBackend, ScreenSourceInfo,
    SystemCamera, SystemScreen, set_pipewire_preinit, set_portal_app_id,
};
#[cfg(target_os = "linux")]
pub use capture::{PipeWireTarget, open_pipewire_fd, open_pipewire_socket, pipewire_cameras};
#[cfg(target_os = "linux")]
pub use capture::{
    PlaybackMonitor, open_pipewire_audio_input, open_pipewire_audio_output, pipewire_audio_inputs,
    pipewire_audio_outputs,
};
#[cfg(any(test, feature = "testing"))]
pub use capture::{SyntheticCamera, SyntheticScreen};
#[cfg(any(test, feature = "testing"))]
pub use folder::RecordingFileManager;
pub use folder::{FileManager, FileManagerError, SystemFileManager};
#[cfg(any(test, feature = "testing"))]
pub use fs::symlink;
pub use fs::{create_private, create_private_dir};

pub use harden::{HardeningReport, SealedBox, SealedBytes, SealedString, harden_process};

pub use kdf::{KdfParams, KdfParamsParseError, derive_key, new_account_key, new_salt};
pub use locale::system_locale;
#[cfg(target_os = "linux")]
pub use notify::DbusNotifier;
#[cfg(any(test, feature = "testing"))]
pub use notify::FakeNotifier;
#[cfg(target_os = "windows")]
pub use notify::ToastNotifier;
#[cfg(target_os = "macos")]
pub use notify::UserNotifier;
pub use notify::{
    ClickHandler, DesktopNotification, NoNotifier, NotificationHandle, Notifier, NotifyError,
    system_notifier,
};
#[cfg(any(test, feature = "testing"))]
pub use picker::FakeFilePicker;
pub use picker::{FilePicker, FilePickerError, NoFilePicker, PickRequest, SystemFilePicker};
pub use process::background_command;
pub use release::{RELEASE_PLATFORM, RELEASE_REPLACES_OWN_FILES};
#[cfg(any(test, feature = "testing"))]
pub use secret::MemorySecretStore;
pub use secret::{
    KeyringSecretStore, PassphrasePrompt, PromptReason, PromptReply, Result, SERVICE_NAME,
    SecretError, SecretStore,
};
#[cfg(target_os = "linux")]
pub use verify::FprintVerifier;
#[cfg(target_os = "windows")]
pub use verify::HelloVerifier;
#[cfg(target_os = "macos")]
pub use verify::LocalAuthVerifier;
#[cfg(any(test, feature = "testing"))]
pub use verify::ScriptedVerifier;
pub use verify::{
    NoVerifier, UserVerifier, VerifyError, VerifyMethod, hash_lock_passphrase, set_verify_window,
    system_verifier, verify_lock_passphrase,
};
