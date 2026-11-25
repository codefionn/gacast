//! Video frames and the sources that make them.
//!
//! A [`VideoFrame`] is one picture in RGBA. Everything that moves video (the camera,
//! a screen share, the QR scanner, the call tiles) passes these around. [`VideoSource`]
//! is the pull side: whoever owns the source asks for the next frame. [`FrameSlot`] is
//! the hand-over point between a capture thread and a consumer, and only ever keeps the
//! newest frame, so a slow consumer drops frames and never falls behind.
//!
//! LiveKit wants I420. [`VideoFrame::to_i420`] and [`VideoFrame::from_i420`] convert with
//! BT.601 limited range, which is what libwebrtc expects.
//!
//! [`PatternSource`] and [`FrameProbe`] are the synthetic backends for tests: a coloured
//! picture with a moving marker, and a sink that remembers what it saw.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// One picture, 4 bytes per pixel in R, G, B, A order, rows top to bottom with no padding.
#[derive(Clone, Debug)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub data: Arc<[u8]>,
    /// When the frame was captured. Receivers set it to the arrival time.
    pub captured_at: Instant,
}

impl VideoFrame {
    /// Wraps RGBA bytes. Returns `None` when `data` is not `width * height * 4` long.
    pub fn new(width: u32, height: u32, data: impl Into<Arc<[u8]>>) -> Option<Self> {
        let data = data.into();
        let expected = usize::try_from(width)
            .ok()?
            .checked_mul(usize::try_from(height).ok()?)?
            .checked_mul(4)?;
        (data.len() == expected).then(|| Self {
            width,
            height,
            data,
            captured_at: Instant::now(),
        })
    }

    /// A frame of one colour.
    pub fn solid(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        let data: Vec<u8> = rgba.repeat(width as usize * height as usize);
        Self {
            width,
            height,
            data: data.into(),
            captured_at: Instant::now(),
        }
    }

    /// The RGBA pixel at `x`, `y`. Panics outside the frame.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        assert!(x < self.width && y < self.height, "pixel outside the frame");
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.data[i],
            self.data[i + 1],
            self.data[i + 2],
            self.data[i + 3],
        ]
    }

    /// Converts to I420 (BT.601, limited range). Chroma is averaged over each 2x2 block.
    pub fn to_i420(&self) -> I420Frame {
        let (w, h) = (self.width as usize, self.height as usize);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let mut y = vec![0u8; w * h];
        let mut u = vec![0u8; cw * ch];
        let mut v = vec![0u8; cw * ch];
        for row in 0..h {
            for col in 0..w {
                let i = (row * w + col) * 4;
                let (r, g, b) = (
                    i32::from(self.data[i]),
                    i32::from(self.data[i + 1]),
                    i32::from(self.data[i + 2]),
                );
                y[row * w + col] = clamp8(((66 * r + 129 * g + 25 * b + 128) >> 8) + 16);
            }
        }
        for cy in 0..ch {
            for cx in 0..cw {
                let (mut r, mut g, mut b, mut n) = (0, 0, 0, 0);
                for dy in 0..2 {
                    for dx in 0..2 {
                        let (px, py) = (cx * 2 + dx, cy * 2 + dy);
                        if px < w && py < h {
                            let i = (py * w + px) * 4;
                            r += i32::from(self.data[i]);
                            g += i32::from(self.data[i + 1]);
                            b += i32::from(self.data[i + 2]);
                            n += 1;
                        }
                    }
                }
                let (r, g, b) = (r / n, g / n, b / n);
                u[cy * cw + cx] = clamp8(((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128);
                v[cy * cw + cx] = clamp8(((112 * r - 94 * g - 18 * b + 128) >> 8) + 128);
            }
        }
        I420Frame {
            width: self.width,
            height: self.height,
            y,
            u,
            v,
        }
    }

    /// Converts I420 back to RGBA with full alpha.
    pub fn from_i420(i420: &I420Frame) -> Self {
        let (w, h) = (i420.width as usize, i420.height as usize);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let luma_len = w.checked_mul(h).expect("frame dimensions overflow");
        let chroma_len = cw.checked_mul(ch).expect("chroma dimensions overflow");
        assert!(
            i420.y.len() >= luma_len && i420.u.len() >= chroma_len && i420.v.len() >= chroma_len,
            "I420 plane shorter than frame dimensions"
        );
        let mut data = Vec::with_capacity(luma_len.checked_mul(4).expect("RGBA size overflow"));
        for row in 0..h {
            for col in 0..w {
                let yy = i420.y[row * w + col];
                let ci = (row / 2) * cw + col / 2;
                data.extend_from_slice(&yuv_to_rgba(yy, i420.u[ci], i420.v[ci]));
            }
        }
        Self {
            width: i420.width,
            height: i420.height,
            data: data.into(),
            captured_at: Instant::now(),
        }
    }
}

fn clamp8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// One BT.601 limited range pixel to RGBA. Shared by the capture backends.
pub fn yuv_to_rgba(y: u8, u: u8, v: u8) -> [u8; 4] {
    let c = i32::from(y) - 16;
    let d = i32::from(u) - 128;
    let e = i32::from(v) - 128;
    [
        clamp8((298 * c + 409 * e + 128) >> 8),
        clamp8((298 * c - 100 * d - 208 * e + 128) >> 8),
        clamp8((298 * c + 516 * d + 128) >> 8),
        255,
    ]
}

/// A picture as three planes. `u` and `v` are half size in both directions, rounded up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct I420Frame {
    pub width: u32,
    pub height: u32,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

/// Where outgoing video comes from: a camera, a screen or a synthetic pattern.
///
/// The contract is pull and non-blocking. [`poll`](VideoSource::poll) returns the newest
/// frame the source has made since the last call, or `None` when there is no new one. It
/// never waits and it never returns the same frame twice. The owner calls it on a timer
/// (about every 16 ms), so a source that is faster than its owner loses the extra frames.
/// Dropping the source stops the capture and releases the device.
///
/// A capture can also end on its own: the user presses Stop sharing, a window closes, a
/// camera is unplugged. [`ended`](VideoSource::ended) then returns the reason, for good.
/// `poll` may still hand out a last frame before that.
pub trait VideoSource: Send {
    fn poll(&mut self) -> Option<VideoFrame>;

    /// `Some(reason)` once the capture has ended and will make no more frames. Sources
    /// that never end on their own keep the default.
    fn ended(&self) -> Option<String> {
        None
    }
}

/// A frame hand-over that keeps only the newest frame.
///
/// A capture thread calls [`push`](FrameSlot::push). The consumer calls
/// [`take`](FrameSlot::take) or reads [`latest`](FrameSlot::latest). `revision` counts
/// pushes, so a UI can tell whether it needs to redraw.
#[derive(Clone, Default)]
pub struct FrameSlot {
    inner: Arc<Mutex<SlotInner>>,
}

#[derive(Default)]
struct SlotInner {
    frame: Option<VideoFrame>,
    revision: u64,
    taken: u64,
    closed: Option<String>,
}

impl FrameSlot {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, SlotInner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn push(&self, frame: VideoFrame) {
        let mut g = self.lock();
        g.frame = Some(frame);
        g.revision += 1;
    }

    /// The newest frame if it was pushed since the last `take`.
    pub fn take(&self) -> Option<VideoFrame> {
        let mut g = self.lock();
        if g.revision == g.taken {
            return None;
        }
        g.taken = g.revision;
        g.frame.clone()
    }

    /// The newest frame, whether or not it was seen before.
    pub fn latest(&self) -> Option<VideoFrame> {
        self.lock().frame.clone()
    }

    /// Marks the capture as over. The first reason wins. Frames pushed earlier can still be
    /// taken.
    pub fn close(&self, reason: impl Into<String>) {
        let mut g = self.lock();
        if g.closed.is_none() {
            g.closed = Some(reason.into());
        }
    }

    /// The reason given to [`close`](FrameSlot::close), if it was called.
    pub fn closed(&self) -> Option<String> {
        self.lock().closed.clone()
    }

    /// How many frames were pushed so far.
    pub fn revision(&self) -> u64 {
        self.lock().revision
    }
}

/// A [`VideoSource`] that reads a [`FrameSlot`] filled by a capture thread. `guard` is
/// dropped with the source, and stops that thread.
pub struct SlotSource {
    slot: FrameSlot,
    _guard: Box<dyn Send>,
}

impl SlotSource {
    pub fn new(slot: FrameSlot, guard: impl Send + 'static) -> Self {
        Self {
            slot,
            _guard: Box::new(guard),
        }
    }
}

impl VideoSource for SlotSource {
    fn poll(&mut self) -> Option<VideoFrame> {
        self.slot.take()
    }

    fn ended(&self) -> Option<String> {
        self.slot.closed()
    }
}

/// A solid colour with a small white block that moves across it, so no two frames match.
/// The block covers about 1.5 percent of the picture, so the colour stays dominant.
pub struct PatternSource {
    colour: [u8; 4],
    size: (u32, u32),
    interval: Duration,
    next_at: Option<Instant>,
    count: u32,
}

impl PatternSource {
    /// `colour` is RGBA, `size` is width and height in pixels, `fps` is frames per second.
    pub fn new(colour: [u8; 4], size: (u32, u32), fps: u32) -> Self {
        Self {
            colour,
            size: (size.0.max(8), size.1.max(8)),
            interval: Duration::from_secs_f64(1.0 / f64::from(fps.max(1))),
            next_at: None,
            count: 0,
        }
    }
}

impl VideoSource for PatternSource {
    fn poll(&mut self) -> Option<VideoFrame> {
        let now = Instant::now();
        if self.next_at.is_some_and(|at| now < at) {
            return None;
        }
        self.next_at = Some(now + self.interval);
        let (w, h) = self.size;
        let block = (w.min(h) / 8).max(1);
        let travel = w - block;
        // Back and forth along the top rows.
        let step = self.count % (travel * 2).max(1);
        let x0 = if step <= travel {
            step
        } else {
            travel * 2 - step
        };
        self.count = self.count.wrapping_add(1);
        let mut data = self.colour.repeat(w as usize * h as usize);
        for y in 0..block {
            for x in x0..x0 + block {
                let i = (y as usize * w as usize + x as usize) * 4;
                data[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        Some(VideoFrame {
            width: w,
            height: h,
            data: data.into(),
            captured_at: now,
        })
    }
}

/// A test sink for video. It keeps the last frame, how many frames came and when.
#[derive(Clone, Default)]
pub struct FrameProbe {
    inner: Arc<Mutex<ProbeInner>>,
}

#[derive(Default)]
struct ProbeInner {
    last: Option<VideoFrame>,
    count: usize,
    last_at: Option<Instant>,
}

impl FrameProbe {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, ProbeInner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn push(&self, frame: VideoFrame) {
        let mut g = self.lock();
        g.last_at = Some(Instant::now());
        g.last = Some(frame);
        g.count += 1;
    }

    /// Polls `source` once and records the frame if there is one.
    pub fn pump(&self, source: &mut dyn VideoSource) -> bool {
        match source.poll() {
            Some(f) => {
                self.push(f);
                true
            }
            None => false,
        }
    }

    pub fn count(&self) -> usize {
        self.lock().count
    }

    pub fn last(&self) -> Option<VideoFrame> {
        self.lock().last.clone()
    }

    /// When the last frame arrived.
    pub fn last_at(&self) -> Option<Instant> {
        self.lock().last_at
    }

    /// The most common colour of the last frame, as RGBA. Looks at up to about 4000 pixels
    /// spread over the picture. A marker block does not change the answer.
    pub fn dominant_colour(&self) -> Option<[u8; 4]> {
        let frame = self.last()?;
        let pixels = frame.width as usize * frame.height as usize;
        let step = (pixels / 4000).max(1);
        let mut counts: HashMap<[u8; 4], usize> = HashMap::new();
        for p in (0..pixels).step_by(step) {
            let i = p * 4;
            let px = [
                frame.data[i],
                frame.data[i + 1],
                frame.data[i + 2],
                frame.data[i + 3],
            ];
            *counts.entry(px).or_default() += 1;
        }
        counts.into_iter().max_by_key(|(_, n)| *n).map(|(c, _)| c)
    }
}
