//! Test doubles: a camera and a screen that make [`PatternSource`] pictures.

use gacast_media::{PatternSource, VideoSource};

use super::{
    CameraBackend, CameraInfo, CaptureError, CaptureErrorKind, Result, ScreenBackend,
    ScreenSourceInfo,
};

/// A camera backend with one camera whose picture is a solid colour.
pub struct SyntheticCamera {
    colour: [u8; 4],
    denied: bool,
}

impl SyntheticCamera {
    pub fn new(colour: [u8; 4]) -> Self {
        Self {
            colour,
            denied: false,
        }
    }

    /// A camera that refuses to open, like one the user blocked.
    pub fn denied() -> Self {
        Self {
            colour: [0; 4],
            denied: true,
        }
    }
}

impl CameraBackend for SyntheticCamera {
    fn list(&self) -> Vec<CameraInfo> {
        vec![CameraInfo {
            id: "synthetic".into(),
            name: "Synthetic camera".into(),
        }]
    }

    fn open(&self, id: &str) -> Result<Box<dyn VideoSource>> {
        if self.denied {
            return Err(CaptureError::new(
                CaptureErrorKind::NoPermission,
                "camera access was denied",
            ));
        }
        if id != "synthetic" {
            return Err(CaptureError::new(
                CaptureErrorKind::Unavailable,
                format!("no camera {id:?}"),
            ));
        }
        Ok(Box::new(PatternSource::new(self.colour, (320, 180), 30)))
    }
}

/// A screen backend. With a list it offers one source and `open(None)` fails, like a
/// platform with gacast's own picker. Without a list `open(None)` works, like a portal.
pub struct SyntheticScreen {
    colour: [u8; 4],
    listed: bool,
}

impl SyntheticScreen {
    /// The OS shows its own picker (`sources` is `None`).
    pub fn new(colour: [u8; 4]) -> Self {
        Self {
            colour,
            listed: false,
        }
    }

    /// gacast shows the picker (`sources` is a list).
    pub fn with_list(colour: [u8; 4]) -> Self {
        Self {
            colour,
            listed: true,
        }
    }
}

impl ScreenBackend for SyntheticScreen {
    fn sources(&self) -> Option<Vec<ScreenSourceInfo>> {
        self.listed.then(|| {
            vec![ScreenSourceInfo {
                id: "synthetic-screen".into(),
                name: "Synthetic screen".into(),
            }]
        })
    }

    fn open(&self, choice: Option<&str>) -> Result<Box<dyn VideoSource>> {
        match (self.listed, choice) {
            (true, None) => Err(CaptureError::new(
                CaptureErrorKind::Cancelled,
                "no source was chosen",
            )),
            (true, Some(id)) if id != "synthetic-screen" => Err(CaptureError::new(
                CaptureErrorKind::Unavailable,
                format!("no screen {id:?}"),
            )),
            _ => Ok(Box::new(PatternSource::new(self.colour, (640, 360), 15))),
        }
    }
}
