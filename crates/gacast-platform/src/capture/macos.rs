//! macOS capture: nokhwa for cameras, ScreenCaptureKit for the screen.
//!
//! The app bundle needs `NSCameraUsageDescription` in its Info.plist for the camera, and
//! the user has to allow screen recording for gacast in System Settings. Without the
//! latter, [`SystemScreen::open`] fails with [`CaptureErrorKind::NoPermission`].

use std::sync::atomic::{AtomicBool, Ordering};

use gacast_media::{FrameSlot, VideoFrame, VideoSource};
use screencapturekit::prelude::*;
use screencapturekit::stream::delegate_trait::StreamCallbacks;

use super::convert::{Pixels, to_rgba};
use super::modes::window_pixels;
use super::worker::{Ready, spawn_source};
use super::{
    CameraBackend, CameraInfo, CaptureError, CaptureErrorKind, Result, ScreenBackend,
    ScreenSourceInfo, nokhwa_camera,
};

/// The camera through AVFoundation.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCamera;

impl CameraBackend for SystemCamera {
    fn list(&self) -> Vec<CameraInfo> {
        nokhwa_camera::list()
    }

    fn open(&self, id: &str) -> Result<Box<dyn VideoSource>> {
        nokhwa_camera::open(id)
    }
}

fn sc_error(e: &SCError) -> CaptureError {
    match e {
        SCError::PermissionDenied(_) => CaptureError::new(
            CaptureErrorKind::NoPermission,
            "screen recording is not allowed for this app",
        ),
        other => CaptureError::new(CaptureErrorKind::Other, other.to_string()),
    }
}

/// The screen through ScreenCaptureKit.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemScreen;

impl ScreenBackend for SystemScreen {
    /// Displays first, then windows that are on screen. Ids are `display:<n>` and
    /// `window:<n>`.
    fn sources(&self) -> Option<Vec<ScreenSourceInfo>> {
        let content = SCShareableContent::get()
            .map_err(|e| log::warn!("listing screens: {e}"))
            .ok()?;
        let displays = content.displays().into_iter().map(|d| ScreenSourceInfo {
            id: format!("display:{}", d.display_id()),
            // The app names a screen that has no name, in the language of the window.
            name: String::new(),
        });
        let windows = content
            .windows()
            .into_iter()
            .filter(|w| w.is_on_screen() && w.window_layer() == 0)
            .filter_map(|w| {
                let title = w.title().filter(|t| !t.is_empty())?;
                let app = w.owning_application().map(|a| a.application_name());
                Some(ScreenSourceInfo {
                    id: format!("window:{}", w.window_id()),
                    name: match app {
                        Some(app) if !app.is_empty() => format!("{app}: {title}"),
                        _ => title,
                    },
                })
            });
        Some(displays.chain(windows).collect())
    }

    /// With `None`, shares the first display.
    fn open(&self, choice: Option<&str>) -> Result<Box<dyn VideoSource>> {
        let choice = choice.map(str::to_owned);
        spawn_source("gacast-screen", move |slot, stop, ready| {
            run(choice.as_deref(), slot, stop, ready);
        })
    }
}

/// The pixel width of a display. `SCDisplay::width` is in points, so ask CoreGraphics for the
/// current mode, which knows the backing size. Falls back to points when there is no mode.
fn pixel_width(d: &SCDisplay) -> u32 {
    core_graphics::display::CGDisplay::new(d.display_id())
        .display_mode()
        .map_or_else(|| d.width(), |m| m.pixel_width() as u32)
}

fn run(choice: Option<&str>, slot: &FrameSlot, stop: &AtomicBool, ready: &Ready) {
    let fail = |e: CaptureError| {
        let _ = ready.send(Err(e));
    };
    let content = match SCShareableContent::get() {
        Ok(c) => c,
        Err(e) => return fail(sc_error(&e)),
    };
    let (filter, width, height) = match choice.and_then(|c| c.split_once(':')) {
        Some(("window", id)) => {
            let Some(window) = content
                .windows()
                .into_iter()
                .find(|w| id.parse::<u32>().ok() == Some(w.window_id()))
            else {
                return fail(CaptureError::new(
                    CaptureErrorKind::Unavailable,
                    "that window is gone",
                ));
            };
            // The frame is in points and the stream is sized in pixels: scale it by the
            // backing scale of the display that holds the window. ScreenCaptureKit's own
            // display width is in points too, so the pixel width comes from CoreGraphics.
            let frame = window.frame();
            let displays: Vec<_> = content
                .displays()
                .iter()
                .map(|d| {
                    let f = d.frame();
                    (
                        (f.origin.x, f.origin.y, f.size.width, f.size.height),
                        pixel_width(d),
                    )
                })
                .collect();
            let (width, height) = window_pixels(
                (
                    frame.origin.x,
                    frame.origin.y,
                    frame.size.width,
                    frame.size.height,
                ),
                &displays,
            );
            let filter = SCContentFilter::create().with_window(&window).build();
            (filter, width, height)
        }
        other => {
            let wanted = other.and_then(|(_, id)| id.parse::<u32>().ok());
            let displays = content.displays();
            let Some(display) = displays
                .iter()
                .find(|d| wanted == Some(d.display_id()))
                .or_else(|| displays.first())
            else {
                return fail(CaptureError::new(
                    CaptureErrorKind::Unavailable,
                    "there is no display",
                ));
            };
            let filter = SCContentFilter::create()
                .with_display(display)
                .with_excluding_windows(&[])
                .build();
            let (w, h) = (display.width(), display.height());
            let pixels = pixel_width(display);
            // Keep the display's aspect ratio: pixels are points times the backing scale.
            let scale = if w > 0 {
                f64::from(pixels) / f64::from(w)
            } else {
                1.0
            };
            (filter, pixels, (f64::from(h) * scale).round() as u32)
        }
    };
    let filter = match filter {
        Ok(f) => f,
        Err(e) => return fail(sc_error(&e)),
    };
    let config = SCStreamConfiguration::new()
        .with_width(width.max(2))
        .with_height(height.max(2))
        .with_fps(30)
        .with_pixel_format(PixelFormat::BGRA);
    // The delegate hears about a stream the system stopped, such as the user ending the
    // share from the menu bar.
    let closer = slot.clone();
    let delegate = StreamCallbacks::new().on_stop(move |error| {
        closer.close(match error {
            Some(e) => format!("screen sharing stopped: {e}"),
            None => "screen sharing stopped".to_string(),
        });
    });
    let mut stream = match SCStream::new_with_delegate(&filter, &config, delegate) {
        Ok(s) => s,
        Err(e) => return fail(sc_error(&e)),
    };
    let sink = slot.clone();
    let handler = move |sample: CMSampleBuffer, kind: SCStreamOutputType| {
        if matches!(kind, SCStreamOutputType::Screen) {
            push_frame(&sample, &sink);
        }
    };
    if let Err(e) = stream.add_output_handler(handler, SCStreamOutputType::Screen) {
        return fail(sc_error(&e));
    }
    if let Err(e) = stream.start_capture() {
        return fail(sc_error(&e));
    }
    let _ = ready.send(Ok(()));
    while !stop.load(Ordering::Acquire) {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = stream.stop_capture();
}

/// Copies one BGRA sample into the slot as RGBA.
fn push_frame(sample: &CMSampleBuffer, slot: &FrameSlot) {
    let Some(buffer) = sample.pixel_buffer() else {
        return;
    };
    let Ok(guard) = buffer.lock_read_only() else {
        return;
    };
    let (w, h, stride) = (buffer.width(), buffer.height(), buffer.bytes_per_row());
    // SAFETY: the buffer stays locked for read while `guard` lives, and the slice is
    // copied into a new Vec before the guard drops. ScreenCaptureKit has no safe read
    // accessor for the pixels, and this is the only unsafe code in the crate.
    #[allow(unsafe_code)]
    let bytes = unsafe { guard.as_slice() };
    let Some(bytes) = bytes else {
        return;
    };
    if let Some(rgba) = to_rgba(Pixels::Bgra, w, h, stride, bytes)
        && let Some(frame) = VideoFrame::new(w as u32, h as u32, rgba)
    {
        slot.push(frame);
    }
}
