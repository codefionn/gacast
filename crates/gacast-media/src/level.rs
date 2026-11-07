//! The user's own microphone and speaker level, on top of what the system sets.
//!
//! A level is a percentage of the signal: 100 leaves it as it is, 50 halves it, 150 makes it
//! half as loud again. Loud samples clip at full scale rather than wrap around. A [`Level`] is
//! shared: every clone sees a change at the next frame, so one handle can turn down every
//! sink that plays through it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};

use crate::{AudioSink, AudioSource, FarEnd, Side};

/// Multiplies `samples` by `percent` / 100, clipping at full scale.
pub fn scale(samples: &mut [i16], percent: u16) {
    if percent == 100 {
        return;
    }
    let p = i32::from(percent);
    for s in samples {
        *s = (i32::from(*s) * p / 100).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
    }
}

/// A level in percent that can change while audio runs. Clones share it.
#[derive(Debug, Clone)]
pub struct Level(Arc<AtomicU16>);

impl Default for Level {
    fn default() -> Self {
        Self::new(100)
    }
}

impl Level {
    pub fn new(percent: u16) -> Self {
        Self(Arc::new(AtomicU16::new(percent)))
    }

    pub fn set(&self, percent: u16) {
        self.0.store(percent, Ordering::Relaxed);
    }

    pub fn get(&self) -> u16 {
        self.0.load(Ordering::Relaxed)
    }
}

/// A source at a [`Level`].
pub struct LeveledSource {
    inner: Box<dyn AudioSource>,
    level: Level,
}

impl LeveledSource {
    pub fn new(inner: Box<dyn AudioSource>, level: Level) -> Self {
        Self { inner, level }
    }
}

impl AudioSource for LeveledSource {
    fn read(&mut self, frame: &mut [i16]) {
        self.inner.read(frame);
        scale(frame, self.level.get());
    }

    fn drain(&mut self, out: &mut Vec<i16>) -> bool {
        let start = out.len();
        let drained = self.inner.drain(out);
        scale(&mut out[start..], self.level.get());
        drained
    }
}

/// A sink at a [`Level`].
pub struct LeveledSink {
    inner: Box<dyn AudioSink>,
    level: Level,
    buf: Vec<i16>,
}

impl LeveledSink {
    pub fn new(inner: Box<dyn AudioSink>, level: Level) -> Self {
        Self {
            inner,
            level,
            buf: Vec::new(),
        }
    }
}

impl AudioSink for LeveledSink {
    fn write(&mut self, frame: &[i16]) {
        let percent = self.level.get();
        if percent == 100 {
            return self.inner.write(frame);
        }
        self.buf.clear();
        self.buf.extend_from_slice(frame);
        scale(&mut self.buf, percent);
        self.inner.write(&self.buf);
    }

    fn tap(&mut self, far: &FarEnd) -> bool {
        self.inner.tap(far)
    }

    fn route(&mut self, side: Side) -> bool {
        self.inner.route(side)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FRAME_SAMPLES, RecordingSink, ToneSource};

    #[test]
    fn scaling_halves_raises_and_clips() {
        let mut s = [1000, -1000, 30_000, -30_000];
        scale(&mut s, 50);
        assert_eq!(s, [500, -500, 15_000, -15_000]);
        let mut s = [1000, -1000, 30_000, -30_000];
        scale(&mut s, 150);
        assert_eq!(s, [1500, -1500, i16::MAX, i16::MIN]);
    }

    #[test]
    fn a_sink_follows_its_level_while_it_plays() {
        let out = RecordingSink::new();
        let level = Level::default();
        let mut sink = LeveledSink::new(Box::new(out.clone()), level.clone());
        let mut tone = ToneSource::with_amplitude(440.0, 0.2);
        let mut frame = [0i16; FRAME_SAMPLES];
        let mut rms_at = |percent| {
            level.set(percent);
            out.clear();
            for _ in 0..20 {
                tone.read(&mut frame);
                sink.write(&frame);
            }
            out.rms_last(200)
        };
        let (full, half, more) = (rms_at(100), rms_at(50), rms_at(150));
        assert!((half / full - 0.5).abs() < 0.02, "{half} vs {full}");
        assert!((more / full - 1.5).abs() < 0.02, "{more} vs {full}");
    }

    #[test]
    fn a_source_scales_what_it_reads() {
        let level = Level::new(50);
        let mut source = LeveledSource::new(
            Box::new(ToneSource::with_amplitude(440.0, 0.2)),
            level.clone(),
        );
        let mut half = [0i16; FRAME_SAMPLES];
        source.read(&mut half);
        level.set(100);
        let mut full = [0i16; FRAME_SAMPLES];
        source.read(&mut full);
        let ratio = crate::rms(&half) / crate::rms(&full);
        assert!((ratio - 0.5).abs() < 0.02, "{ratio}");
    }
}
