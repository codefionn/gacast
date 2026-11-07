//! Turns a QR payload into pixels for a schnellui image.
//!
//! The caller passes the two colors, which come from the theme module. They
//! are dark modules on a light ground with a quiet zone, whatever the window's
//! palette is: a scanner reads dark on light.

use qrcode::{Color, EcLevel, QrCode};
use schnellui::scene::Color as Rgb;

/// Pixels per module in the bitmap.
const MODULE_PX: usize = 8;
/// Modules of empty border on each side. The QR standard asks for four.
const QUIET_MODULES: usize = 4;

/// An RGBA bitmap: width, height and `width * height * 4` bytes.
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Encodes `payload` as a QR code with `dark` modules on a `light` ground.
/// `None` if it does not fit in one code, which a Matrix sign-in payload
/// never does.
pub fn bitmap(payload: &[u8], dark: Rgb, light: Rgb) -> Option<Bitmap> {
    let (dark, light) = (
        [dark.r, dark.g, dark.b, dark.a],
        [light.r, light.g, light.b, light.a],
    );
    // Level L: the payload is already long, and a screen shows it cleanly.
    let code = QrCode::with_error_correction_level(payload, EcLevel::L).ok()?;
    let modules = code.width();
    let colors = code.to_colors();
    let edge = (modules + 2 * QUIET_MODULES) * MODULE_PX;
    let mut rgba = Vec::with_capacity(edge * edge * 4);
    for y in 0..edge {
        for x in 0..edge {
            let (mx, my) = (x / MODULE_PX, y / MODULE_PX);
            let is_dark = mx >= QUIET_MODULES
                && my >= QUIET_MODULES
                && mx < modules + QUIET_MODULES
                && my < modules + QUIET_MODULES
                && colors[(my - QUIET_MODULES) * modules + (mx - QUIET_MODULES)] == Color::Dark;
            rgba.extend_from_slice(if is_dark { &dark } else { &light });
        }
    }
    let edge = u32::try_from(edge).ok()?;
    Some(Bitmap {
        width: edge,
        height: edge,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{QR_INK as INK, QR_PAPER as PAPER};

    #[test]
    fn a_matrix_payload_becomes_a_square_with_a_quiet_zone() {
        let payload = [
            b"MATRIX".as_slice(),
            &[2, 4],
            &[7u8; 32],
            b"\x00\x1Bhttps://rendezvous.example/abc",
        ]
        .concat();
        // Colors the theme would never pick, so the test sees them used.
        let (dark, light) = (Rgb::rgb(1, 2, 3), Rgb::rgb(250, 251, 252));
        let b = bitmap(&payload, dark, light).expect("fits");
        assert_eq!(b.width, b.height);
        assert_eq!(b.rgba.len(), (b.width * b.height * 4) as usize);
        // The corner is quiet (light), the first module row has dark finder pixels.
        assert_eq!(&b.rgba[..4], &[250, 251, 252, 255]);
        let edge = b.width as usize;
        let row = (QUIET_MODULES * MODULE_PX) * edge * 4;
        let first_dark = (QUIET_MODULES * MODULE_PX) * 4;
        assert_eq!(
            &b.rgba[row + first_dark..row + first_dark + 4],
            &[1, 2, 3, 255]
        );
    }

    #[test]
    fn a_payload_too_big_for_a_code_gives_none() {
        assert!(bitmap(&vec![0u8; 4000], INK, PAPER).is_none());
    }

    #[test]
    fn the_same_payload_gives_the_same_pixels() {
        let a = bitmap(b"MATRIX-ABC", INK, PAPER).unwrap();
        let b = bitmap(b"MATRIX-ABC", INK, PAPER).unwrap();
        assert_eq!(a.rgba, b.rgba);
    }
}
