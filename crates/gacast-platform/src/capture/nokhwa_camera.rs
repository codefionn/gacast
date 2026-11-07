//! Cameras through nokhwa: AVFoundation on macOS, Media Foundation on Windows.

use gacast_media::{FrameSlot, VideoFrame, VideoSource};
use nokhwa::Camera;
use nokhwa::pixel_format::RgbAFormat;
use nokhwa::utils::{ApiBackend, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType};

use super::modes::{Mode, access_denied, pick};
use super::worker::{Ready, spawn_source};
use super::{CameraInfo, CaptureError, CaptureErrorKind, Result};

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Asks for camera access if the OS has not been asked yet. macOS shows its dialog here.
/// On Windows nokhwa reports access as granted.
fn ensure_access() -> Result<()> {
    if nokhwa::nokhwa_check() {
        return Ok(());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    nokhwa::nokhwa_initialize(move |granted| {
        let _ = tx.send(granted);
    });
    // The dialog waits for the user, so wait a long time.
    let granted = rx
        .recv_timeout(std::time::Duration::from_secs(120))
        .unwrap_or(false);
    if granted {
        Ok(())
    } else {
        Err(CaptureError::new(
            CaptureErrorKind::NoPermission,
            "camera access was refused",
        ))
    }
}

pub fn list() -> Vec<CameraInfo> {
    // Listing must never prompt: only opening asks for camera access. On macOS the query
    // uses a discovery session that needs no authorization.
    match nokhwa::query(ApiBackend::Auto) {
        Ok(found) => found
            .into_iter()
            .map(|c| CameraInfo {
                id: c.index().as_string(),
                name: c.human_name(),
            })
            .collect(),
        Err(e) => {
            log::warn!("listing cameras: {e}");
            Vec::new()
        }
    }
}

pub fn open(id: &str) -> Result<Box<dyn VideoSource>> {
    ensure_access()?;
    let index = id
        .parse::<u32>()
        .map_or_else(|_| CameraIndex::String(id.to_string()), CameraIndex::Index);
    spawn_source("gacast-camera", move |slot, stop, ready| {
        run(index, slot, stop, ready);
    })
}

/// Formats the RGBA decoder can read without an MJPEG codec, best first.
const FORMATS: [FrameFormat; 4] = [
    FrameFormat::YUYV,
    FrameFormat::NV12,
    FrameFormat::RAWRGB,
    FrameFormat::RAWBGR,
];

/// One frame time at 30 fps. A failing `frame()` waits this long before the next try.
const RETRY_WAIT: Duration = Duration::from_millis(30);
/// About two seconds of failures in a row mean the camera is gone.
const MAX_FAILURES: u32 = 66;

/// Opens the camera on its first decodable format, then moves it to the mode nearest
/// 1280x720 at 30 fps. Asking for 1280x720 outright would fail on a camera without it.
fn open_camera(index: CameraIndex) -> std::result::Result<Camera, nokhwa::NokhwaError> {
    let first = RequestedFormat::with_formats(RequestedFormatType::None, &FORMATS);
    let mut camera = Camera::new(index, first)?;
    let formats = camera.compatible_camera_formats()?;
    let modes: Vec<(usize, Mode)> = formats
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let rank = FORMATS.iter().position(|x| *x == f.format())?;
            Some((
                i,
                Mode {
                    width: f.resolution().width(),
                    height: f.resolution().height(),
                    fps: f.frame_rate(),
                    rank,
                },
            ))
        })
        .collect();
    let list: Vec<Mode> = modes.iter().map(|(_, m)| *m).collect();
    if let Some(best) = pick(&list).map(|i| formats[modes[i].0]) {
        let request = RequestedFormat::with_formats(RequestedFormatType::Exact(best), &FORMATS);
        if let Err(e) = camera.set_camera_requset(request) {
            log::warn!("keeping the default camera mode: {e}");
        }
    }
    Ok(camera)
}

/// The error for a camera that did not open. Windows says E_ACCESSDENIED when the privacy
/// settings keep apps from the camera, and that is a permission problem, not a missing device.
fn open_error(kind: CaptureErrorKind, what: &str, e: &nokhwa::NokhwaError) -> CaptureError {
    let text = e.to_string();
    if access_denied(&text) {
        CaptureError::new(CaptureErrorKind::NoPermission, "camera access was refused")
    } else {
        CaptureError::new(kind, format!("{what}: {text}"))
    }
}

fn run(index: CameraIndex, slot: &FrameSlot, stop: &AtomicBool, ready: &Ready) {
    let mut camera = match open_camera(index) {
        Ok(c) => c,
        Err(e) => {
            let _ = ready.send(Err(open_error(
                CaptureErrorKind::Unavailable,
                "cannot open the camera",
                &e,
            )));
            return;
        }
    };
    if let Err(e) = camera.open_stream() {
        let _ = ready.send(Err(open_error(
            CaptureErrorKind::Other,
            "cannot start the camera",
            &e,
        )));
        return;
    }
    let _ = ready.send(Ok(()));
    let mut failures = 0u32;
    while !stop.load(Ordering::Acquire) {
        // Blocks until the next frame, so the stop flag is seen within one frame time.
        let Ok(buffer) = camera.frame() else {
            failures += 1;
            if failures >= MAX_FAILURES {
                slot.close("the camera stopped delivering frames");
                break;
            }
            // An unplugged camera fails at once, so wait instead of spinning.
            std::thread::sleep(RETRY_WAIT);
            continue;
        };
        failures = 0;
        let Ok(image) = buffer.decode_image::<RgbAFormat>() else {
            continue;
        };
        let (w, h) = (image.width(), image.height());
        if let Some(frame) = VideoFrame::new(w, h, image.into_raw()) {
            slot.push(frame);
        }
    }
    let _ = camera.stop_stream();
}
