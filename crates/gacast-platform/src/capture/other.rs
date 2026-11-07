//! Capture on an OS gacast does not target: nothing is available.

use gacast_media::VideoSource;

use super::{
    CameraBackend, CameraInfo, CaptureError, CaptureErrorKind, Result, ScreenBackend,
    ScreenSourceInfo,
};

fn unavailable() -> CaptureError {
    CaptureError::new(
        CaptureErrorKind::Unavailable,
        "capture is not supported on this OS",
    )
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCamera;

impl CameraBackend for SystemCamera {
    fn list(&self) -> Vec<CameraInfo> {
        Vec::new()
    }
    fn open(&self, _id: &str) -> Result<Box<dyn VideoSource>> {
        Err(unavailable())
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemScreen;

impl ScreenBackend for SystemScreen {
    fn sources(&self) -> Option<Vec<ScreenSourceInfo>> {
        None
    }
    fn open(&self, _choice: Option<&str>) -> Result<Box<dyn VideoSource>> {
        Err(unavailable())
    }
}
