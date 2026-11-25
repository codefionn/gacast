//! YUV4MPEG2, the plain frame stream FFmpeg writes to a pipe.
//!
//! A header line names the size (`W640 H360`) and the frame rate (`F30:1`). Each frame is a
//! `FRAME` line and then the Y, U and V planes, 4:2:0. FFmpeg is asked for BT.601 limited
//! range, so [`crate::yuv_to_rgba`] turns it into RGBA. The header tells the size after FFmpeg
//! turned and scaled the picture, which nothing else does without a second probe.

use std::io::{self, BufRead, BufReader, Read};

use crate::{VideoFrame, yuv_to_rgba};

/// The longest header or frame line read before the stream counts as broken.
const MAX_LINE: usize = 1024;

pub(crate) struct Reader<R> {
    input: BufReader<R>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Frames a second, from the header.
    pub(crate) fps: f64,
    plane: Vec<u8>,
}

fn broken(why: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.into())
}

/// One line without its newline. `None` at the end of the stream.
fn line<R: Read>(input: &mut BufReader<R>) -> io::Result<Option<String>> {
    let mut bytes = Vec::new();
    let n = input
        .by_ref()
        .take(MAX_LINE as u64)
        .read_until(b'\n', &mut bytes)?;
    if n == 0 {
        return Ok(None);
    }
    if bytes.pop() != Some(b'\n') {
        return Err(broken("a line of the stream did not end"));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| broken("the stream is not YUV4MPEG"))
}

impl<R: Read> Reader<R> {
    /// Reads the header.
    pub(crate) fn new(input: R) -> io::Result<Self> {
        let mut input = BufReader::with_capacity(1 << 16, input);
        let header = line(&mut input)?.ok_or_else(|| broken("the stream is empty"))?;
        let mut parts = header.split(' ');
        if parts.next() != Some("YUV4MPEG2") {
            return Err(broken("the stream is not YUV4MPEG"));
        }
        let (mut width, mut height, mut fps) = (0u32, 0u32, 25.0);
        for part in parts {
            let (tag, value) = part.split_at(part.len().min(1));
            match tag {
                "W" => width = value.parse().map_err(|_| broken("bad width"))?,
                "H" => height = value.parse().map_err(|_| broken("bad height"))?,
                "F" => {
                    if let Some((n, d)) = value.split_once(':')
                        && let (Ok(n), Ok(d)) = (n.parse::<f64>(), d.parse::<f64>())
                        && n > 0.0
                        && d > 0.0
                    {
                        fps = n / d;
                    }
                }
                // Only 4:2:0 is read; FFmpeg is asked for it.
                "C" if !value.starts_with("420") => {
                    return Err(broken(format!("chroma {value} is not 4:2:0")));
                }
                _ => {}
            }
        }
        /// Maximum frame side accepted from a YUV4MPEG2 stream.
        const MAX_Y4M_SIDE: u32 = 4096;

        if width == 0 || height == 0 || width > MAX_Y4M_SIDE || height > MAX_Y4M_SIDE {
            return Err(broken("the stream has an invalid size"));
        }
        Ok(Self {
            input,
            width,
            height,
            fps,
            plane: Vec::new(),
        })
    }

    /// The next frame in RGBA. `None` at the end of the stream.
    pub(crate) fn next_frame(&mut self) -> io::Result<Option<VideoFrame>> {
        let Some(marker) = line(&mut self.input)? else {
            return Ok(None);
        };
        if !marker.starts_with("FRAME") {
            return Err(broken("a frame did not start with FRAME"));
        }
        let (w, h) = (self.width as usize, self.height as usize);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        self.plane.resize(w * h + 2 * cw * ch, 0);
        self.input.read_exact(&mut self.plane)?;
        let (y, chroma) = self.plane.split_at(w * h);
        let (u, v) = chroma.split_at(cw * ch);
        let mut rgba = Vec::with_capacity(w * h * 4);
        for row in 0..h {
            let (luma, at) = (&y[row * w..(row + 1) * w], (row / 2) * cw);
            for (col, yy) in luma.iter().enumerate() {
                let c = at + col / 2;
                rgba.extend_from_slice(&yuv_to_rgba(*yy, u[c], v[c]));
            }
        }
        Ok(VideoFrame::new(self.width, self.height, rgba))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(frames: usize) -> Vec<u8> {
        let mut s = b"YUV4MPEG2 W4 H2 F30000:1001 Ip A1:1 C420jpeg XYSCSS=420JPEG\n".to_vec();
        for _ in 0..frames {
            s.extend_from_slice(b"FRAME\n");
            // White luma, neutral chroma: 8 Y, 2 U, 2 V.
            s.extend_from_slice(&[235; 8]);
            s.extend_from_slice(&[128; 4]);
        }
        s
    }

    #[test]
    fn frames_come_out_as_rgba_of_the_header_size() {
        let data = stream(2);
        let mut r = Reader::new(data.as_slice()).unwrap();
        assert_eq!((r.width, r.height), (4, 2));
        assert!((r.fps - 29.97).abs() < 0.01);
        let f = r.next_frame().unwrap().unwrap();
        assert_eq!((f.width, f.height), (4, 2));
        assert_eq!(f.pixel(3, 1), [255, 255, 255, 255]);
        assert!(r.next_frame().unwrap().is_some());
        assert!(r.next_frame().unwrap().is_none());
    }

    #[test]
    fn a_cut_frame_is_an_error() {
        let mut data = stream(1);
        data.truncate(data.len() - 1);
        let mut r = Reader::new(data.as_slice()).unwrap();
        assert!(r.next_frame().is_err());
    }

    #[test]
    fn other_streams_are_refused() {
        assert!(Reader::new(&b"RIFF...."[..]).is_err());
        assert!(Reader::new(&b"YUV4MPEG2 W4 H2 C444\n"[..]).is_err());
        assert!(Reader::new(&b""[..]).is_err());
    }
}
