//! Windows capture: nokhwa (Media Foundation) for cameras, the Windows Graphics Capture
//! API through `windows-capture` for the screen. Neither asks the user: Windows only
//! shows a yellow border around what is being captured.

use std::time::Duration;

use gacast_media::{FrameSlot, VideoFrame, VideoSource};
use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;

use super::{
    CameraBackend, CameraInfo, CaptureError, CaptureErrorKind, Result, ScreenBackend,
    ScreenSourceInfo, nokhwa_camera,
};

/// The camera through Media Foundation.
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

/// Copies each frame into the slot. The frames are RGBA already.
struct Handler {
    slot: FrameSlot,
    scratch: Vec<u8>,
}

impl GraphicsCaptureApiHandler for Handler {
    type Flags = FrameSlot;
    type Error = String;

    fn new(ctx: Context<Self::Flags>) -> std::result::Result<Self, Self::Error> {
        Ok(Self {
            slot: ctx.flags,
            scratch: Vec::new(),
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        _control: InternalCaptureControl,
    ) -> std::result::Result<(), Self::Error> {
        let buffer = match frame.buffer() {
            Ok(buffer) => buffer,
            Err(e) => {
                // The capture stops on this error, so the slot must say so.
                self.slot.close(format!("could not read a frame: {e}"));
                return Err(e.to_string());
            }
        };
        let (w, h) = (buffer.width(), buffer.height());
        // One copy, from the mapped texture (or the rows without padding) into the frame.
        let data = buffer.as_nopadding_buffer(&mut self.scratch);
        if let Some(frame) = VideoFrame::new(w, h, data) {
            self.slot.push(frame);
        }
        Ok(())
    }

    fn on_closed(&mut self) -> std::result::Result<(), Self::Error> {
        self.slot.close("the shared window or screen closed");
        Ok(())
    }
}

/// The shortest time between two frames of a shared screen: 30 a second, as on the other
/// platforms. Without it Windows sends one per refresh of the monitor, 144 a second on some,
/// and each is read back from the GPU and copied, only for the call to drop most of them.
const FRAME_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 30);

/// Stops the capture thread when dropped.
struct Capture {
    control: Option<windows_capture::capture::CaptureControl<Handler, String>>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(c) = self.control.take() {
            let _ = c.stop();
        }
    }
}

fn start<T>(item: T) -> Result<Box<dyn VideoSource>>
where
    T: TryInto<windows_capture::settings::GraphicsCaptureItemType> + Send + 'static,
{
    let slot = FrameSlot::new();
    let settings = Settings::new(
        item,
        CursorCaptureSettings::WithCursor,
        DrawBorderSettings::Default,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Custom(FRAME_INTERVAL),
        DirtyRegionSettings::Default,
        ColorFormat::Rgba8,
        slot.clone(),
    );
    let control = Handler::start_free_threaded(settings).map_err(|e| {
        CaptureError::new(
            CaptureErrorKind::Unavailable,
            format!("cannot capture the screen: {e}"),
        )
    })?;
    Ok(Box::new(gacast_media::SlotSource::new(
        slot,
        Capture {
            control: Some(control),
        },
    )))
}

/// The screen through the Graphics Capture API.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemScreen;

impl ScreenBackend for SystemScreen {
    /// Monitors first, then visible windows with a title. Ids are `monitor:<n>` and
    /// `window:<n>`.
    fn sources(&self) -> Option<Vec<ScreenSourceInfo>> {
        let monitors = Monitor::enumerate()
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(i, m)| ScreenSourceInfo {
                id: format!("monitor:{i}"),
                // The app names a screen that has no name, in the language of the window.
                name: m.name().unwrap_or_default(),
            });
        let windows = Window::enumerate()
            .unwrap_or_default()
            .into_iter()
            .filter(Window::is_valid)
            .filter_map(|w| {
                let title = w.title().ok().filter(|t| !t.is_empty())?;
                Some(ScreenSourceInfo {
                    id: format!("window:{}", w.as_raw_hwnd() as usize),
                    name: title,
                })
            });
        Some(monitors.chain(windows).collect())
    }

    /// With `None`, shares the primary monitor.
    fn open(&self, choice: Option<&str>) -> Result<Box<dyn VideoSource>> {
        let gone = |what: &str| CaptureError::new(CaptureErrorKind::Unavailable, what.to_string());
        match choice.and_then(|c| c.split_once(':')) {
            Some(("window", id)) => {
                let hwnd: usize = id.parse().map_err(|_| gone("that window is gone"))?;
                let window = Window::from_raw_hwnd(hwnd as *mut std::ffi::c_void);
                if !window.is_valid() {
                    return Err(gone("that window is gone"));
                }
                start(window)
            }
            Some(("monitor", id)) => {
                let index: usize = id.parse().map_err(|_| gone("that screen is gone"))?;
                let monitor = Monitor::enumerate()
                    .ok()
                    .and_then(|m| m.into_iter().nth(index))
                    .ok_or_else(|| gone("that screen is gone"))?;
                start(monitor)
            }
            _ => start(Monitor::primary().map_err(|_| gone("there is no screen to share"))?),
        }
    }
}
