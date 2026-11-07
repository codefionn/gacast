//! Reading and drawing QR codes in video frames.
//!
//! Matrix verification and sign-in payloads are binary (they start with `MATRIX`), so
//! [`scan`] decodes to bytes and never to a string. [`render`] makes a frame from bytes,
//! which tests use to put a code in front of the scanner.

use qrcode::{Color, EcLevel, QrCode};

use crate::VideoFrame;

/// Looks for a QR code in `frame` and returns its payload bytes. `None` if the frame
/// holds no readable code.
pub fn scan(frame: &VideoFrame) -> Option<Vec<u8>> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let mut img = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| {
        let i = (y * w + x) * 4;
        let (r, g, b) = (
            u32::from(frame.data[i]),
            u32::from(frame.data[i + 1]),
            u32::from(frame.data[i + 2]),
        );
        ((r * 77 + g * 150 + b * 29) >> 8) as u8
    });
    img.detect_grids().into_iter().find_map(|grid| {
        let mut out = Vec::new();
        grid.decode_to(&mut out).ok()?;
        Some(out)
    })
}

/// Draws `payload` as black modules on white with a four module border, `module_px`
/// pixels per module. `None` if the payload does not fit in one code.
pub fn render(payload: &[u8], module_px: u32) -> Option<VideoFrame> {
    const QUIET: usize = 4;
    let px = module_px.max(1) as usize;
    let code = QrCode::with_error_correction_level(payload, EcLevel::L).ok()?;
    let modules = code.width();
    let colors = code.to_colors();
    let edge = (modules + 2 * QUIET) * px;
    let mut data = Vec::with_capacity(edge * edge * 4);
    for y in 0..edge {
        for x in 0..edge {
            let (mx, my) = (x / px, y / px);
            let dark = mx >= QUIET
                && my >= QUIET
                && mx < modules + QUIET
                && my < modules + QUIET
                && colors[(my - QUIET) * modules + (mx - QUIET)] == Color::Dark;
            data.extend_from_slice(if dark {
                &[0, 0, 0, 255]
            } else {
                &[255, 255, 255, 255]
            });
        }
    }
    let edge = u32::try_from(edge).ok()?;
    VideoFrame::new(edge, edge, data)
}
