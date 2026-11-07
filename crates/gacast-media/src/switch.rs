//! Devices that change while audio runs.
//!
//! A [`SwitchedSource`] or [`SwitchedSink`] wraps the device in use and holds the receiving
//! end of a [`DeviceSwitch`]. Whoever picks a new device opens it (which can take a second,
//! so off the audio path) and hands it to the switch. The audio thread takes it at its next
//! frame, without ever waiting on a lock, and the old device closes on a thread of its own,
//! so closing it never holds up a frame either.

use std::sync::{Arc, Mutex, TryLockError};

use crate::{AudioSink, AudioSource, FarEnd, Side};

/// Hands a newly opened device to a running [`SwitchedSource`] or [`SwitchedSink`]. Clones
/// share one slot.
pub struct DeviceSwitch<T: ?Sized> {
    next: Arc<Mutex<Option<Box<T>>>>,
}

impl<T: ?Sized> Clone for DeviceSwitch<T> {
    fn clone(&self) -> Self {
        Self {
            next: self.next.clone(),
        }
    }
}

impl<T: ?Sized> Default for DeviceSwitch<T> {
    fn default() -> Self {
        Self {
            next: Arc::new(Mutex::new(None)),
        }
    }
}

impl<T: ?Sized> DeviceSwitch<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// The device to use from the next frame on. Returns one handed over earlier and not
    /// taken yet, for the caller to close where closing may take a moment.
    #[must_use = "dropping the returned device closes it"]
    pub fn set(&self, device: Box<T>) -> Option<Box<T>> {
        self.next
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(device)
    }

    /// Whether a device waits to be taken.
    pub fn is_pending(&self) -> bool {
        self.next
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    /// The device handed over, if any. Never waits: a `set` that holds the lock right now is
    /// picked up at the next frame.
    fn take(&self) -> Option<Box<T>> {
        match self.next.try_lock() {
            Ok(mut next) => next.take(),
            Err(TryLockError::Poisoned(e)) => e.into_inner().take(),
            Err(TryLockError::WouldBlock) => None,
        }
    }
}

/// Closes `device` on a thread of its own. A real device joins its stream thread when it
/// drops, which the audio path must not wait for.
fn retire<T: ?Sized + Send + 'static>(device: Box<T>) {
    // A thread that will not start hands the device back in the error: it closes here then.
    let _ = std::thread::Builder::new()
        .name("gacast-audio-close".into())
        .spawn(move || drop(device));
}

/// A microphone that a [`DeviceSwitch`] can replace while it is read.
pub struct SwitchedSource {
    current: Box<dyn AudioSource>,
    switch: DeviceSwitch<dyn AudioSource>,
}

impl SwitchedSource {
    pub fn new(current: Box<dyn AudioSource>, switch: DeviceSwitch<dyn AudioSource>) -> Self {
        Self { current, switch }
    }

    fn poll(&mut self) {
        if let Some(next) = self.switch.take() {
            retire(std::mem::replace(&mut self.current, next));
        }
    }
}

impl AudioSource for SwitchedSource {
    fn read(&mut self, frame: &mut [i16]) {
        self.poll();
        self.current.read(frame);
    }

    fn drain(&mut self, out: &mut Vec<i16>) -> bool {
        self.poll();
        self.current.drain(out)
    }
}

/// Speakers that a [`DeviceSwitch`] can replace while they play.
///
/// A far end tap ([`AudioSink::tap`]) carries over to every new device. A device that
/// cannot record the far end itself gets its frames recorded here, as they are written, so
/// the switch always takes the tap.
pub struct SwitchedSink {
    current: Box<dyn AudioSink>,
    switch: DeviceSwitch<dyn AudioSink>,
    far: Option<FarEnd>,
    /// Whether `current` records the far end itself.
    tapped: bool,
    /// The side asked for last, which a new device plays too.
    side: Side,
}

impl SwitchedSink {
    pub fn new(current: Box<dyn AudioSink>, switch: DeviceSwitch<dyn AudioSink>) -> Self {
        Self {
            current,
            switch,
            far: None,
            tapped: false,
            side: Side::Both,
        }
    }
}

impl AudioSink for SwitchedSink {
    fn write(&mut self, frame: &[i16]) {
        if let Some(mut next) = self.switch.take() {
            if let Some(far) = &self.far {
                self.tapped = next.tap(far);
            }
            if self.side != Side::Both {
                next.route(self.side);
            }
            retire(std::mem::replace(&mut self.current, next));
        }
        if let Some(far) = &self.far
            && !self.tapped
        {
            far.push(frame);
        }
        self.current.write(frame);
    }

    fn tap(&mut self, far: &FarEnd) -> bool {
        self.tapped = self.current.tap(far);
        self.far = Some(far.clone());
        true
    }

    fn route(&mut self, side: Side) -> bool {
        self.side = side;
        self.current.route(side)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FRAME_SAMPLES, RecordingSink};

    struct Constant(i16);

    impl AudioSource for Constant {
        fn read(&mut self, frame: &mut [i16]) {
            frame.fill(self.0);
        }
    }

    #[test]
    fn a_source_reads_the_new_device_from_the_next_frame() {
        let switch = DeviceSwitch::new();
        let mut source = SwitchedSource::new(Box::new(Constant(1)), switch.clone());
        let mut frame = [0i16; FRAME_SAMPLES];
        source.read(&mut frame);
        assert_eq!(frame[0], 1);
        assert!(switch.set(Box::new(Constant(2))).is_none());
        // A second device handed over before the frame replaces the first.
        assert!(switch.set(Box::new(Constant(3))).is_some());
        assert!(switch.is_pending());
        source.read(&mut frame);
        assert_eq!(frame[0], 3);
        assert!(!switch.is_pending());
    }

    #[test]
    fn a_sink_writes_to_the_new_device_from_the_next_frame() {
        let (old, new) = (RecordingSink::default(), RecordingSink::default());
        let switch = DeviceSwitch::new();
        let mut sink = SwitchedSink::new(Box::new(old.clone()), switch.clone());
        let frame = [7i16; FRAME_SAMPLES];
        sink.write(&frame);
        assert!(switch.set(Box::new(new.clone())).is_none());
        sink.write(&frame);
        sink.write(&frame);
        assert_eq!(old.total_samples(), FRAME_SAMPLES as u64);
        assert_eq!(new.total_samples(), 2 * FRAME_SAMPLES as u64);
    }

    /// A sink that records the far end itself, as a device does.
    struct Tapping(Option<FarEnd>);

    impl AudioSink for Tapping {
        fn write(&mut self, frame: &[i16]) {
            if let Some(far) = &self.0 {
                far.push(frame);
            }
        }

        fn tap(&mut self, far: &FarEnd) -> bool {
            self.0 = Some(far.clone());
            true
        }
    }

    fn far_frames(far: &FarEnd) -> usize {
        let mut n = 0;
        while far.pop_with(|_| {}) {
            n += 1;
        }
        n
    }

    #[test]
    fn the_far_end_tap_carries_over_to_the_next_device() {
        let far = FarEnd::new();
        let switch = DeviceSwitch::new();
        let mut sink = SwitchedSink::new(Box::new(RecordingSink::default()), switch.clone());
        assert!(sink.tap(&far), "the switch always takes the tap");
        let frame = [7i16; FRAME_SAMPLES];
        // A sink without a tap of its own: the switch records what it writes.
        sink.write(&frame);
        assert_eq!(far_frames(&far), 1);
        // A device with one records it itself, once.
        assert!(switch.set(Box::new(Tapping(None))).is_none());
        sink.write(&frame);
        assert_eq!(far_frames(&far), 1);
        // And back.
        assert!(switch.set(Box::new(RecordingSink::default())).is_none());
        sink.write(&frame);
        assert_eq!(far_frames(&far), 1);
    }
}
