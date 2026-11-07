//! Choosing a camera mode. Kept free of nokhwa types so it is tested on every OS.

/// One mode a camera offers. `rank` orders the pixel formats we can decode, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub rank: usize,
}

/// The mode closest to 1280x720 at 30 fps, as an index into `modes`. A camera with no
/// 1280x720 mode gets its nearest size, so a 640x480 webcam and a 1080p-only camera both
/// work. Size matters most, then the frame rate nearest 30, then the format rank.
pub fn pick(modes: &[Mode]) -> Option<usize> {
    const TARGET: (i64, i64, i64) = (1280, 720, 30);
    modes
        .iter()
        .enumerate()
        .min_by_key(|(_, m)| {
            let dw = i64::from(m.width) - TARGET.0;
            let dh = i64::from(m.height) - TARGET.1;
            (
                dw * dw + dh * dh,
                (i64::from(m.fps) - TARGET.2).abs(),
                m.rank,
            )
        })
        .map(|(i, _)| i)
}

/// A rectangle in points: x, y, width, height.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub type PointRect = (f64, f64, f64, f64);

/// The size in pixels of a window whose frame is `window` in points. ScreenCaptureKit sizes
/// a stream in pixels, and a window's frame is in points, so the frame is scaled by the backing
/// scale of the display that holds the window's centre. `displays` has each display's frame in
/// points and its width in pixels. With no display to tell, the scale is 1.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn window_pixels(window: PointRect, displays: &[(PointRect, u32)]) -> (u32, u32) {
    let (x, y, w, h) = window;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let holds = |&&((dx, dy, dw, dh), _): &&(PointRect, u32)| {
        cx >= dx && cx < dx + dw && cy >= dy && cy < dy + dh
    };
    let scale = displays
        .iter()
        .find(holds)
        .or_else(|| displays.first())
        .filter(|((_, _, dw, _), _)| *dw > 0.0)
        .map_or(1.0, |((_, _, dw, _), pixels)| f64::from(*pixels) / dw);
    let px = |points: f64| (points * scale).round().max(0.0) as u32;
    (px(w), px(h))
}

/// Whether the text of a camera error says the OS denied access (Media Foundation reports
/// E_ACCESSDENIED, 0x80070005, as "Access is denied").
pub fn access_denied(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    [
        "e_accessdenied",
        "0x80070005",
        "access is denied",
        "access denied",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(width: u32, height: u32, fps: u32, rank: usize) -> Mode {
        Mode {
            width,
            height,
            fps,
            rank,
        }
    }

    #[test]
    fn a_720p_mode_wins_when_there_is_one() {
        let modes = [
            mode(1920, 1080, 30, 0),
            mode(1280, 720, 15, 0),
            mode(640, 480, 30, 0),
        ];
        assert_eq!(pick(&modes), Some(1));
    }

    #[test]
    fn a_camera_without_720p_gets_its_nearest_mode() {
        let vga_only = [mode(640, 480, 30, 0), mode(320, 240, 30, 0)];
        assert_eq!(pick(&vga_only), Some(0));
        let fhd_only = [mode(1920, 1080, 30, 1), mode(1920, 1080, 30, 0)];
        assert_eq!(pick(&fhd_only), Some(1));
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn the_better_frame_rate_then_format_break_ties() {
        let modes = [
            mode(1280, 720, 60, 0),
            mode(1280, 720, 30, 2),
            mode(1280, 720, 30, 1),
        ];
        assert_eq!(pick(&modes), Some(2));
    }

    #[test]
    fn a_window_is_sized_in_pixels_by_the_display_that_holds_it() {
        // A retina display: 1440x900 points, 2880 pixels wide. A second one at 1x to its right.
        let displays = [
            ((0.0, 0.0, 1440.0, 900.0), 2880),
            ((1440.0, 0.0, 1920.0, 1080.0), 1920),
        ];
        assert_eq!(
            window_pixels((100.0, 100.0, 800.0, 600.0), &displays),
            (1600, 1200)
        );
        assert_eq!(
            window_pixels((1500.0, 100.0, 800.0, 600.0), &displays),
            (800, 600)
        );
        // A window that straddles both belongs to the one that holds its centre.
        assert_eq!(
            window_pixels((1000.0, 0.0, 800.0, 400.0), &displays),
            (1600, 800)
        );
        // Off every display: the first one's scale. With no display: points are pixels.
        assert_eq!(
            window_pixels((9000.0, 9000.0, 100.0, 50.0), &displays),
            (200, 100)
        );
        assert_eq!(window_pixels((0.0, 0.0, 100.5, 50.0), &[]), (101, 50));
    }

    #[test]
    fn access_denied_is_found_in_the_words_of_the_os() {
        assert!(access_denied("Failed to open: E_ACCESSDENIED"));
        assert!(access_denied("HRESULT 0x80070005"));
        assert!(access_denied("Access is denied."));
        assert!(!access_denied("the device is busy"));
    }
}
