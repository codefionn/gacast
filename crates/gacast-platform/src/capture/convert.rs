//! Pixel formats a PipeWire stream or ScreenCaptureKit can deliver, turned into RGBA.

// macOS only needs BGRA.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use gacast_media::yuv_to_rgba;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pixels {
    Rgbx,
    Bgrx,
    Rgba,
    Bgra,
    Rgb,
    Bgr,
    Yuy2,
    I420,
    Nv12,
}

impl Pixels {
    /// Bytes per pixel of a packed format. `None` for planar ones.
    fn packed_bpp(self) -> Option<usize> {
        match self {
            Pixels::Rgbx | Pixels::Bgrx | Pixels::Rgba | Pixels::Bgra => Some(4),
            Pixels::Rgb | Pixels::Bgr => Some(3),
            Pixels::Yuy2 => Some(2),
            Pixels::I420 | Pixels::Nv12 => None,
        }
    }

    /// The row length in bytes when the producer does not say.
    pub fn default_stride(self, width: usize) -> usize {
        self.packed_bpp().map_or(width, |b| b * width)
    }
}

/// Converts one buffer to tightly packed RGBA. `stride` is the byte length of a row (of the
/// Y plane for planar formats). `None` when the buffer is too short for the size.
pub fn to_rgba(fmt: Pixels, w: usize, h: usize, stride: usize, data: &[u8]) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || stride < fmt.default_stride(w) {
        return None;
    }
    let mut out = Vec::with_capacity(w * h * 4);
    match fmt {
        Pixels::Rgbx | Pixels::Bgrx | Pixels::Rgba | Pixels::Bgra | Pixels::Rgb | Pixels::Bgr => {
            let bpp = fmt.packed_bpp()?;
            if data.len() < stride.saturating_mul(h - 1).saturating_add(w * bpp) {
                return None;
            }
            for row in 0..h {
                let line = &data[row * stride..row * stride + w * bpp];
                for px in line.chunks_exact(bpp) {
                    let (r, g, b) = match fmt {
                        Pixels::Rgbx | Pixels::Rgba | Pixels::Rgb => (px[0], px[1], px[2]),
                        _ => (px[2], px[1], px[0]),
                    };
                    out.extend_from_slice(&[r, g, b, 255]);
                }
            }
        }
        Pixels::Yuy2 => {
            if data.len()
                < stride
                    .saturating_mul(h - 1)
                    .saturating_add(w.div_ceil(2) * 4)
            {
                return None;
            }
            for row in 0..h {
                let line = &data[row * stride..];
                for col in 0..w {
                    let pair = (col / 2) * 4;
                    let y = line[pair + (col % 2) * 2];
                    out.extend_from_slice(&yuv_to_rgba(y, line[pair + 1], line[pair + 3]));
                }
            }
        }
        Pixels::I420 => {
            let (cstride, ch) = (stride.div_ceil(2), h.div_ceil(2));
            let (u0, v0) = (stride * h, stride * h + cstride * ch);
            if data.len() < v0 + cstride * ch {
                return None;
            }
            for row in 0..h {
                for col in 0..w {
                    let ci = (row / 2) * cstride + col / 2;
                    out.extend_from_slice(&yuv_to_rgba(
                        data[row * stride + col],
                        data[u0 + ci],
                        data[v0 + ci],
                    ));
                }
            }
        }
        Pixels::Nv12 => {
            let uv0 = stride * h;
            if data.len() < uv0 + stride * h.div_ceil(2) {
                return None;
            }
            for row in 0..h {
                for col in 0..w {
                    let ci = uv0 + (row / 2) * stride + (col / 2) * 2;
                    out.extend_from_slice(&yuv_to_rgba(
                        data[row * stride + col],
                        data[ci],
                        data[ci + 1],
                    ));
                }
            }
        }
    }
    Some(out)
}

/// One buffer of a multi-plane delivery. `stride` is `None` when the producer gave none.
pub struct Plane<'a> {
    pub data: &'a [u8],
    pub stride: Option<usize>,
}

/// Converts a buffer whose planes each sit in a block of their own, as some producers
/// (the libcamera plugin among them) deliver I420 and NV12. Other formats are packed, so
/// only the first block counts for them.
pub fn to_rgba_planes(fmt: Pixels, w: usize, h: usize, planes: &[Plane<'_>]) -> Option<Vec<u8>> {
    // A zero size would make the row counts below underflow. This runs in the PipeWire callback,
    // where a panic takes the stream down.
    if w == 0 || h == 0 {
        return None;
    }
    let first = planes.first()?;
    let ystride = first.stride.unwrap_or_else(|| fmt.default_stride(w));
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    // Repack into one tight block: the planes one after another, rows without padding.
    let mut tight = Vec::new();
    let mut copy = |p: &Plane<'_>, stride: usize, row_len: usize, rows: usize| -> Option<()> {
        if rows == 0 || row_len == 0 || stride < row_len {
            return None;
        }
        let needed = stride.checked_mul(rows - 1)?.checked_add(row_len)?;
        if p.data.len() < needed {
            return None;
        }
        for r in 0..rows {
            tight.extend_from_slice(&p.data[r * stride..r * stride + row_len]);
        }
        Some(())
    };
    match fmt {
        Pixels::I420 => {
            let [y, u, v, ..] = planes else {
                return to_rgba(fmt, w, h, ystride, first.data);
            };
            copy(y, ystride, w, h)?;
            copy(u, u.stride.unwrap_or(cw), cw, ch)?;
            copy(v, v.stride.unwrap_or(cw), cw, ch)?;
            to_rgba(fmt, w, h, w, &tight)
        }
        Pixels::Nv12 => {
            let [y, uv, ..] = planes else {
                return to_rgba(fmt, w, h, ystride, first.data);
            };
            let row = cw * 2;
            copy(y, ystride, w, h)?;
            copy(uv, uv.stride.unwrap_or(row), row, ch)?;
            // to_rgba reads NV12 chroma rows at the luma stride, so pad the luma to match.
            to_rgba_nv12_tight(w, h, &tight)
        }
        _ => to_rgba(fmt, w, h, ystride, first.data),
    }
}

/// NV12 with a luma row of `w` bytes and a chroma row of `w` rounded up to even.
fn to_rgba_nv12_tight(w: usize, h: usize, tight: &[u8]) -> Option<Vec<u8>> {
    let row = w.div_ceil(2) * 2;
    let ch = h.div_ceil(2);
    if row == w {
        return to_rgba(Pixels::Nv12, w, h, w, tight);
    }
    // Odd width: widen the luma rows by one byte so both planes share a stride.
    let mut padded = Vec::with_capacity(row * (h + ch));
    for r in 0..h {
        padded.extend_from_slice(&tight[r * w..(r + 1) * w]);
        padded.push(0);
    }
    padded.extend_from_slice(&tight[w * h..]);
    to_rgba(Pixels::Nv12, w, h, row, &padded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_formats_swap_channels_and_skip_padding() {
        // Two pixels, stride 12 (4 bytes of padding per row), 2 rows.
        let bgrx = [10, 20, 30, 0, 40, 50, 60, 0, 9, 9, 9, 9];
        let two = [bgrx, bgrx].concat();
        let out = to_rgba(Pixels::Bgrx, 2, 2, 12, &two).unwrap();
        assert_eq!(&out[..8], &[30, 20, 10, 255, 60, 50, 40, 255]);
        assert_eq!(out.len(), 16);
    }

    #[test]
    fn a_short_buffer_gives_none() {
        assert!(to_rgba(Pixels::Rgba, 4, 4, 16, &[0; 20]).is_none());
        assert!(to_rgba(Pixels::I420, 4, 4, 4, &[0; 20]).is_none());
    }

    #[test]
    fn planar_and_yuy2_red() {
        // BT.601 limited range red is Y 82, U 90, V 240.
        let (y, u, v) = (82, 90, 240);
        let i420 = [vec![y; 16], vec![u; 4], vec![v; 4]].concat();
        let nv12 = [vec![y; 16], [u, v].repeat(4)].concat();
        let yuy2 = [y, u, y, v].repeat(8);
        for (fmt, data, stride) in [
            (Pixels::I420, i420, 4),
            (Pixels::Nv12, nv12, 4),
            (Pixels::Yuy2, yuy2, 8),
        ] {
            let out = to_rgba(fmt, 4, 4, stride, &data).unwrap();
            let px = &out[..4];
            assert!(px[0] > 250 && px[1] < 6 && px[2] < 6, "{fmt:?}: {px:?}");
        }
    }

    #[test]
    fn separate_planes_with_padded_strides_match_one_block() {
        let (y, u, v) = (82, 90, 240);
        // 4x4 picture. Luma stride 6, chroma stride 4 (two bytes of padding each).
        let luma = [[y, y, y, y, 7, 7]; 4].concat();
        let cb = [[u, u, 7, 7]; 2].concat();
        let cr = [[v, v, 7, 7]; 2].concat();
        let planes = [
            Plane {
                data: &luma,
                stride: Some(6),
            },
            Plane {
                data: &cb,
                stride: Some(4),
            },
            Plane {
                data: &cr,
                stride: Some(4),
            },
        ];
        let split = to_rgba_planes(Pixels::I420, 4, 4, &planes).unwrap();
        let one = [vec![y; 16], vec![u; 4], vec![v; 4]].concat();
        assert_eq!(split, to_rgba(Pixels::I420, 4, 4, 4, &one).unwrap());

        let uv = [[u, v, u, v, 7, 7, 7, 7]; 2].concat();
        let nv = [
            Plane {
                data: &luma,
                stride: Some(6),
            },
            Plane {
                data: &uv,
                stride: Some(8),
            },
        ];
        let split = to_rgba_planes(Pixels::Nv12, 4, 4, &nv).unwrap();
        let one = [vec![y; 16], [u, v].repeat(4)].concat();
        assert_eq!(split, to_rgba(Pixels::Nv12, 4, 4, 4, &one).unwrap());
        // A missing chroma plane is refused.
        assert!(to_rgba_planes(Pixels::Nv12, 4, 4, &nv[..1]).is_none());
    }

    // The producer's numbers are not trusted: an empty picture or a stride of nothing gives
    // None and never a panic.
    #[test]
    fn zero_sizes_and_absurd_strides_give_none() {
        let data = [0u8; 64];
        let plane = |stride| Plane {
            data: &data,
            stride,
        };
        for fmt in [Pixels::I420, Pixels::Nv12, Pixels::Rgba, Pixels::Yuy2] {
            let planes = [plane(Some(4)), plane(Some(2)), plane(Some(2))];
            assert!(to_rgba_planes(fmt, 0, 4, &planes).is_none(), "{fmt:?} w=0");
            assert!(to_rgba_planes(fmt, 4, 0, &planes).is_none(), "{fmt:?} h=0");
            assert!(to_rgba(fmt, 4, 0, 4, &data).is_none());
        }
        let zero = [plane(Some(0)), plane(Some(0)), plane(Some(0))];
        assert!(to_rgba_planes(Pixels::I420, 4, 4, &zero).is_none());
        let huge = [plane(Some(usize::MAX)), plane(None), plane(None)];
        assert!(to_rgba_planes(Pixels::I420, 4, 4, &huge).is_none());
        assert!(to_rgba(Pixels::Rgba, 4, 4, usize::MAX, &data).is_none());
        assert!(to_rgba(Pixels::Yuy2, 4, 4, usize::MAX, &data).is_none());
    }
}
