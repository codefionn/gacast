//! Where the pictures of video come from.
//!
//! The UI crate knows no capture or media code. The app implements [`Pictures`] over its frame
//! slots, and the views ask it for the newest picture of a place: a person's camera or screen,
//! our own camera, the QR scanner's camera, the preview in Profile, a video in the timeline.
//!
//! A picture arrives as shared bytes (`Arc<[u8]>`, RGBA) that the capture thread made. The view
//! asks for the revision first and reads the picture only when the revision moved, so frames
//! that the screen never shows are never touched. schnellui's dynamic image takes `Rc<[u8]>`,
//! which cannot wrap an `Arc` and is not `Send`, so each frame that is drawn is copied once
//! into an `Rc` on the UI thread. That copy is the only per-drawn-frame work of the UI. A
//! mirrored picture is flipped in the same pass.

use std::rc::Rc;
use std::sync::Arc;

use schnellui::widgets::{DynamicImageFrame, Image};

use crate::ui::Ui;

/// What a video track shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PictureKind {
    Camera,
    Screen,
}

/// A place a picture is shown.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PictureSpot {
    /// A camera or screen of another device in the call.
    Participant {
        user: String,
        device: String,
        kind: PictureKind,
    },
    /// What we send of our own camera or screen.
    Own(PictureKind),
    /// What the QR scanner's camera sees.
    Scanner,
    /// What the camera preview of Profile sees.
    Preview,
    /// A video in the timeline: its first frame once the player has it, then what plays.
    Clip(gacast_core::MediaId),
}

/// One picture: RGBA, `width * height * 4` bytes, rows top to bottom.
#[derive(Debug, Clone)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<[u8]>,
}

/// The source of pictures. Both calls are cheap and never block: they read what the capture
/// threads left.
pub trait Pictures {
    /// How many pictures the place has had. It moves whenever a new one arrives. A place with
    /// nothing is 0.
    fn revision(&self, spot: &PictureSpot) -> u64;

    /// The newest picture of the place.
    fn picture(&self, spot: &PictureSpot) -> Option<Picture>;
}

/// Maximum frame side uploaded to schnellui's shared 4096×4096 image atlas. Capping each live
/// video / fullscreen / screenshare frame at 1920 px keeps a 16:9 frame crisp at 1080p while
/// leaving room in the 4096×4096 atlas for multiple tiles, icons, and avatars at once (and
/// preventing letterboxed 4K frames from exceeding `ImageAtlas::MAX_DIM` and falling back to a
/// blank placeholder).
const MAX_FRAME_DIM: usize = 1920;

/// Copies `picture` into the shared form schnellui draws, scaled down when needed so that its
/// output (including any letterbox bars) stays within `target` pixel budget and
/// [`MAX_FRAME_DIM`]. A mirrored copy reads each row from its end. With `box_aspect` (width over
/// height of the place it is drawn in) a picture of another shape gets dark bars, so the place
/// scales it without stretching it.
fn to_frame(
    picture: &Picture,
    mirrored: bool,
    box_aspect: Option<f32>,
    max_target: Option<(usize, usize)>,
) -> DynamicImageFrame {
    let (src_w, src_h) = (picture.width as usize, picture.height as usize);
    if src_w == 0 || src_h == 0 || picture.pixels.len() < src_w * src_h * 4 {
        return DynamicImageFrame::new(
            picture.width,
            picture.height,
            Rc::<[u8]>::from(&picture.pixels[..]),
        );
    }
    let (cap_w, cap_h) = max_target.map_or((MAX_FRAME_DIM, MAX_FRAME_DIM), |(w, h)| {
        (w.clamp(1, MAX_FRAME_DIM), h.clamp(1, MAX_FRAME_DIM))
    });
    // Natural letterboxed dimensions at source resolution, or source dimensions without bars.
    let (nat_w, nat_h) = box_aspect.filter(|a| *a > 0.0).map_or((src_w, src_h), |a| {
        if src_w as f32 / src_h as f32 > a {
            (src_w, ((src_w as f32 / a).round() as usize).max(src_h))
        } else {
            (((src_h as f32 * a).round() as usize).max(src_w), src_h)
        }
    });
    // Downscale proportionally if either natural dimension exceeds the pixel budget.
    let scale = (cap_w as f32 / nat_w as f32)
        .min(cap_h as f32 / nat_h as f32)
        .min(1.0);
    let (draw_w, draw_h, out_w, out_h) = if scale < 1.0 {
        let dw = ((src_w as f32 * scale).round() as usize).clamp(1, cap_w);
        let dh = ((src_h as f32 * scale).round() as usize).clamp(1, cap_h);
        let (ow, oh) = if box_aspect.is_some() {
            (
                ((nat_w as f32 * scale).round() as usize).clamp(dw, cap_w),
                ((nat_h as f32 * scale).round() as usize).clamp(dh, cap_h),
            )
        } else {
            (dw, dh)
        };
        (dw, dh, ow, oh)
    } else {
        (src_w, src_h, nat_w, nat_h)
    };
    let scaled = draw_w != src_w || draw_h != src_h;
    let has_bars = out_w != draw_w || out_h != draw_h;
    let pixels: Rc<[u8]> = if scaled {
        let (left, top) = ((out_w - draw_w) / 2, (out_h - draw_h) / 2);
        let mut out = if has_bars {
            let mut v = Vec::with_capacity(out_w * out_h * 4);
            v.extend(std::iter::repeat_n([0u8, 0, 0, 255], out_w * out_h).flatten());
            v
        } else {
            vec![0u8; out_w * out_h * 4]
        };
        let step_x = src_w as f32 / draw_w as f32;
        let step_y = src_h as f32 / draw_h as f32;
        for y in 0..draw_h {
            let sy = (((y as f32 + 0.5) * step_y).floor() as usize).min(src_h - 1);
            let src_row = sy * src_w;
            let dst_row = (y + top) * out_w + left;
            for x in 0..draw_w {
                let sample_x = if mirrored { draw_w - 1 - x } else { x };
                let sx = (((sample_x as f32 + 0.5) * step_x).floor() as usize).min(src_w - 1);
                let src_at = (src_row + sx) * 4;
                let dst_at = (dst_row + x) * 4;
                out[dst_at..dst_at + 4].copy_from_slice(&picture.pixels[src_at..src_at + 4]);
            }
        }
        out.into()
    } else if mirrored || has_bars {
        let (left, top) = ((out_w - src_w) / 2, (out_h - src_h) / 2);
        let mut out = Vec::with_capacity(out_w * out_h * 4);
        if has_bars {
            out.extend(std::iter::repeat_n([0u8, 0, 0, 255], out_w * out_h).flatten());
        } else {
            out.resize(out_w * out_h * 4, 0);
        }
        for (y, line) in picture.pixels.chunks_exact((src_w * 4).max(4)).enumerate() {
            let start = ((y + top) * out_w + left) * 4;
            let dst = &mut out[start..start + src_w * 4];
            if mirrored {
                for (d, px) in dst.chunks_exact_mut(4).zip(line.chunks_exact(4).rev()) {
                    d.copy_from_slice(px);
                }
            } else {
                dst.copy_from_slice(line);
            }
        }
        out.into()
    } else {
        Rc::from(&picture.pixels[..])
    };
    DynamicImageFrame::new(out_w as u32, out_h as u32, pixels)
}

/// HiDPI pixel budget for a live image shown at logical `(width, height)`.
fn frame_budget(width: f32, height: f32) -> (usize, usize) {
    let w = (width.max(1.0) * 2.0).ceil() as usize;
    let h = (height.max(1.0) * 2.0).ceil() as usize;
    (w.clamp(1, MAX_FRAME_DIM), h.clamp(1, MAX_FRAME_DIM))
}

/// A live image of `spot`, named `alt`, `width` by `height` logical pixels. It redraws when the
/// spot's revision moves and shows nothing until a picture exists.
pub(crate) fn live_image(
    ui: &Ui,
    spot: PictureSpot,
    mirrored: bool,
    alt: String,
    width: f32,
    height: f32,
    letterbox: bool,
) -> Image {
    let (rev_ui, rev_spot) = (ui.clone(), spot.clone());
    let frame_ui = ui.clone();
    let aspect = (letterbox && height > 0.0).then(|| width / height);
    let budget = Some(frame_budget(width, height));
    Image::dynamic_rgba_versioned(
        move || rev_ui.picture_revision(&rev_spot),
        move || {
            frame_ui
                .picture(&spot)
                .map(|picture| to_frame(&picture, mirrored, aspect, budget))
        },
    )
    .alt(alt)
    .size(width, height)
}

/// [`live_image`] with its four corners cut round at `radius` logical pixels, for a tile of
/// a call. Only the pixels of the corners are touched, in the copy the frame needs anyway.
#[allow(clippy::too_many_arguments)]
pub(crate) fn live_image_rounded(
    ui: &Ui,
    spot: PictureSpot,
    mirrored: bool,
    alt: String,
    width: f32,
    height: f32,
    letterbox: bool,
    radius: f32,
) -> Image {
    let (rev_ui, rev_spot) = (ui.clone(), spot.clone());
    let frame_ui = ui.clone();
    let aspect = (letterbox && height > 0.0).then(|| width / height);
    let budget = Some(frame_budget(width, height));
    Image::dynamic_rgba_versioned(
        move || rev_ui.picture_revision(&rev_spot),
        move || {
            frame_ui.picture(&spot).map(|picture| {
                let mut frame = to_frame(&picture, mirrored, aspect, budget);
                // The radius in the pixels of the frame, which may be more than it is shown at.
                let cut = radius * frame.width as f32 / width.max(1.0);
                let (w, h) = (frame.width as usize, frame.height as usize);
                if let Some(pixels) = Rc::get_mut(&mut frame.pixels) {
                    cut_corners(pixels, (w, h), cut);
                }
                frame
            })
        },
    )
    .alt(alt)
    .size(width, height)
}

/// Thins the alpha of the straight-alpha `rgba` pixels of a picture `w` by `h` at its four
/// corners, so they are round at `radius` pixels of the picture.
fn cut_corners(rgba: &mut [u8], (w, h): (usize, usize), radius: f32) {
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return;
    }
    let radius = radius.min(w as f32 / 2.0).min(h as f32 / 2.0);
    let reach = radius.ceil() as usize;
    for y in 0..reach.min(h) {
        for x in 0..reach.min(w) {
            // How far the middle of this pixel is from the middle of the corner's circle.
            let (dx, dy) = (radius - x as f32 - 0.5, radius - y as f32 - 0.5);
            let cover = (radius - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            if cover >= 1.0 {
                continue;
            }
            for (px, py) in [
                (x, y),
                (w - 1 - x, y),
                (x, h - 1 - y),
                (w - 1 - x, h - 1 - y),
            ] {
                let at = (py * w + px) * 4 + 3;
                rgba[at] = (f32::from(rgba[at]) * cover) as u8;
            }
        }
    }
}

/// The straight-alpha `rgba` pixels of a picture `width` by `height`, ready to be drawn
/// `shown_w` by `shown_h` with its four corners cut round at `radius`. A picture with fewer
/// pixels than it is shown at is first scaled up, so the cut is as smooth on a thumbnail as
/// on a full picture. Returns the pixels with their width and height.
#[must_use]
pub fn rounded(
    rgba: &[u8],
    (width, height): (u32, u32),
    (shown_w, shown_h): (f32, f32),
    radius: f32,
) -> (Vec<u8>, u32, u32) {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return (rgba.to_vec(), width, height);
    }
    let (to_w, to_h) = (
        (shown_w.round() as usize).min(MAX_FRAME_DIM),
        (shown_h.round() as usize).min(MAX_FRAME_DIM),
    );
    let (mut out, w, h) = if to_w > w && to_h > h {
        (scale_up(rgba, (w, h), (to_w, to_h)), to_w, to_h)
    } else if w > MAX_FRAME_DIM || h > MAX_FRAME_DIM {
        let s = (MAX_FRAME_DIM as f32 / w as f32).min(MAX_FRAME_DIM as f32 / h as f32);
        let (dw, dh) = (
            ((w as f32 * s).round() as usize).clamp(1, MAX_FRAME_DIM),
            ((h as f32 * s).round() as usize).clamp(1, MAX_FRAME_DIM),
        );
        (scale_up(rgba, (w, h), (dw, dh)), dw, dh)
    } else {
        (rgba.to_vec(), w, h)
    };
    // The radius in the pixels of the picture, which may be more than it is shown at.
    let radius = (radius * w as f32 / shown_w.max(1.0))
        .min(w as f32 / 2.0)
        .min(h as f32 / 2.0);
    let reach = radius.ceil() as usize;
    for y in 0..reach.min(h) {
        for x in 0..reach.min(w) {
            // How far the middle of this pixel is from the middle of the corner's circle.
            let (dx, dy) = (radius - x as f32 - 0.5, radius - y as f32 - 0.5);
            let cover = (radius - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            if cover >= 1.0 {
                continue;
            }
            for (px, py) in [
                (x, y),
                (w - 1 - x, y),
                (x, h - 1 - y),
                (w - 1 - x, h - 1 - y),
            ] {
                let at = (py * w + px) * 4 + 3;
                out[at] = (f32::from(out[at]) * cover) as u8;
            }
        }
    }
    (out, w as u32, h as u32)
}

/// A round disc of `color`, `edge` logical pixels across, as straight-alpha pixels at twice
/// that resolution with their width and height. A panel's fill is drawn under pictures, so a
/// mark that must lie over a picture is a picture itself.
///
/// The outermost pixels of the picture stay clear: the disc is one picture pixel short of
/// each edge. The toolkit packs pictures and icons edge to edge, and an icon whose box starts
/// half a pixel in (a column centred in an odd width) picks its first column from the picture
/// packed left of it. Beside the rail's unread dot that drew a blue bar left of the header's
/// back arrow in the dark layout.
#[must_use]
pub fn disc(color: schnellui::scene::Color, edge: f32) -> (Vec<u8>, u32, u32) {
    let side = (edge * 2.0).round().max(3.0) as usize;
    let inner = side - 2;
    let solid: Vec<u8> = [color.r, color.g, color.b, color.a].repeat(inner * inner);
    let (round, _, _) = rounded(
        &solid,
        (inner as u32, inner as u32),
        (inner as f32, inner as f32),
        inner as f32 / 2.0,
    );
    let mut out = vec![0u8; side * side * 4];
    for row in 0..inner {
        let at = ((row + 1) * side + 1) * 4;
        out[at..at + inner * 4].copy_from_slice(&round[row * inner * 4..(row + 1) * inner * 4]);
    }
    (out, side as u32, side as u32)
}

/// `rgba` of `from` pixels scaled up to `to` pixels, each new pixel a blend of the four
/// around its place in the old picture.
fn scale_up(rgba: &[u8], (w, h): (usize, usize), (to_w, to_h): (usize, usize)) -> Vec<u8> {
    let mut out = vec![0; to_w * to_h * 4];
    let (step_x, step_y) = (w as f32 / to_w as f32, h as f32 / to_h as f32);
    for y in 0..to_h {
        let at_y = ((y as f32 + 0.5) * step_y - 0.5).clamp(0.0, (h - 1) as f32);
        let (y0, part_y) = (at_y as usize, at_y.fract());
        let y1 = (y0 + 1).min(h - 1);
        for x in 0..to_w {
            let at_x = ((x as f32 + 0.5) * step_x - 0.5).clamp(0.0, (w - 1) as f32);
            let (x0, part_x) = (at_x as usize, at_x.fract());
            let x1 = (x0 + 1).min(w - 1);
            for channel in 0..4 {
                let get = |px: usize, py: usize| f32::from(rgba[(py * w + px) * 4 + channel]);
                let top = get(x0, y0) + (get(x1, y0) - get(x0, y0)) * part_x;
                let bottom = get(x0, y1) + (get(x1, y1) - get(x0, y1)) * part_x;
                out[(y * to_w + x) * 4 + channel] = (top + (bottom - top) * part_y).round() as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_of_another_shape_gets_bars_and_keeps_its_pixels() {
        // 2x2 into a 4:1 box: two bars of one pixel width on each side.
        let picture = Picture {
            width: 2,
            height: 2,
            pixels: Arc::from(vec![9u8; 16]),
        };
        let framed = to_frame(&picture, false, Some(4.0), None);
        assert_eq!((framed.width, framed.height), (8, 2));
        let row = &framed.pixels[..8 * 4];
        assert_eq!(&row[..12], &[0, 0, 0, 255].repeat(3)[..]);
        assert_eq!(&row[12..20], &[9u8; 8]);
        // A picture of the box's shape is copied as it is.
        let fits = to_frame(&picture, false, Some(1.0), None);
        assert_eq!((fits.width, fits.height), (2, 2));
    }

    #[test]
    fn oversized_and_letterboxed_frames_scale_within_atlas_budget() {
        // A 4K screen share letterboxed into a wide fullscreen window would pad past 4096 px
        // without scaling, causing ImageAtlas::insert to fail and drop the frame.
        let picture = Picture {
            width: 3840,
            height: 2160,
            pixels: Arc::from(vec![42u8; 3840 * 2160 * 4]),
        };
        let full = to_frame(
            &picture,
            false,
            Some(2.2),
            Some(frame_budget(1600.0, 720.0)),
        );
        assert!(full.width <= MAX_FRAME_DIM as u32 && full.height <= MAX_FRAME_DIM as u32);
        assert_eq!(full.pixels.len(), (full.width * full.height * 4) as usize);
        // The middle pixel keeps the picture; the far left is a black letterbox bar.
        let mid = ((full.height / 2 * full.width + full.width / 2) * 4) as usize;
        assert_eq!(&full.pixels[mid..mid + 4], &[42, 42, 42, 42]);
        assert_eq!(&full.pixels[0..4], &[0, 0, 0, 255]);

        // A small tile downscales the 4K stream to its HiDPI display budget.
        let tile = to_frame(
            &picture,
            false,
            Some(16.0 / 9.0),
            Some(frame_budget(320.0, 180.0)),
        );
        assert!(
            tile.width <= 640 && tile.height <= 360,
            "{}x{}",
            tile.width,
            tile.height
        );
    }

    #[test]
    fn a_mirrored_copy_reads_each_row_from_its_end() {
        let picture = Picture {
            width: 2,
            height: 2,
            pixels: Arc::from(vec![
                1, 1, 1, 1, 2, 2, 2, 2, //
                3, 3, 3, 3, 4, 4, 4, 4,
            ]),
        };
        let flipped = to_frame(&picture, true, None, None);
        assert_eq!(
            &flipped.pixels[..],
            &[2, 2, 2, 2, 1, 1, 1, 1, 4, 4, 4, 4, 3, 3, 3, 3]
        );
        assert_eq!(
            &to_frame(&picture, false, None, None).pixels[..],
            &picture.pixels[..]
        );
    }

    #[test]
    fn a_small_picture_is_scaled_up_and_its_corners_are_cut() {
        let (rgba, width, height) = super::rounded(&[200; 4 * 4 * 4], (4, 4), (40.0, 40.0), 8.0);
        assert_eq!((width, height), (40, 40));
        // The corner is clear, the middle is as it was.
        assert_eq!(rgba[3], 0);
        let middle = (20 * 40 + 20) * 4;
        assert_eq!(&rgba[middle..middle + 4], &[200; 4]);
        // A picture with pixels to spare keeps them.
        let (_, width, _) = super::rounded(&[200; 64 * 64 * 4], (64, 64), (32.0, 32.0), 6.0);
        assert_eq!(width, 64);
    }
}
