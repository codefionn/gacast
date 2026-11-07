//! gacast links libwebrtc through gacast-rtc, and libwebrtc brings its own `pw_init`,
//! `pw_context_new` and `pw_stream_*`. The linker binds the `pipewire` crate's calls to
//! those, and they jump through pointers libwebrtc fills only when its loader runs. The
//! camera preview of the real app crashed there at address 0 (2026-11-10).
//!
//! `PlatformVideo::system` installs the loader. This test binary links libwebrtc the same
//! way the app does, so without the loader it dies with SIGSEGV instead of passing. It
//! connects to no daemon and opens no camera.
#![cfg(target_os = "linux")]

#[test]
fn pipewire_calls_reach_the_library_in_a_binary_with_libwebrtc() {
    let _video = gacast_app::PlatformVideo::system();
    gacast_platform::pipewire_context_check().expect("a PipeWire main loop and context");
}
