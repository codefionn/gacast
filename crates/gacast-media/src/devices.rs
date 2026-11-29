//! Real audio devices through cpal.
//!
//! cpal streams are not `Send`, so [`CpalSource`] and [`CpalSink`] start a thread that
//! builds the stream, keeps it alive and drops it when the handle drops. The handle owns
//! only a ring buffer shared with the stream callback.
//!
//! Listing never fails: a host without devices, or one that errors, gives an empty list.

use std::collections::VecDeque;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, FromSample, Sample, SampleFormat, SizedSample, StreamConfig};

use crate::echo::{FarEnd, PlayedTap};
use crate::{AudioSink, AudioSource, Error, FRAME_SAMPLES, Result, SAMPLE_RATE, Side};

/// One second at 48 kHz. Older samples are dropped so latency stays bounded.
const RING_CAP: usize = SAMPLE_RATE as usize;

type Ring = Arc<Mutex<VecDeque<i16>>>;

/// The audio host. On Windows cpal keeps one COM device enumerator for the process, made on
/// the thread that first asks for a device, and every thread that used cpal uninitializes COM
/// when it ends. Once all of them have ended, COM unloads under that enumerator and the next
/// device call crashes (STATUS_ACCESS_VIOLATION on the CI runner). A thread that makes the
/// enumerator and never ends keeps COM loaded.
fn host() -> cpal::Host {
    #[cfg(windows)]
    {
        static KEEPER: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        KEEPER.get_or_init(|| {
            let (tx, rx) = mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("gacast-audio-com".into())
                .spawn(move || {
                    let _ = cpal::default_host().output_devices().map(Iterator::count);
                    let _ = tx.send(());
                    loop {
                        std::thread::park();
                    }
                });
            if spawned.is_ok() {
                let _ = rx.recv();
            }
        });
    }
    cpal::default_host()
}

/// The name a device is listed, picked and saved under.
fn device_name(device: &Device) -> Option<String> {
    Some(device.description().ok()?.name().to_owned())
}

fn lock(ring: &Ring) -> std::sync::MutexGuard<'_, VecDeque<i16>> {
    ring.lock().unwrap_or_else(|e| e.into_inner())
}

/// Names of the input devices, empty when there are none.
pub fn input_device_names() -> Vec<String> {
    host()
        .input_devices()
        .map(|it| it.filter_map(|d| device_name(&d)).collect())
        .unwrap_or_default()
}

/// Names of the output devices, empty when there are none.
pub fn output_device_names() -> Vec<String> {
    host()
        .output_devices()
        .map(|it| it.filter_map(|d| device_name(&d)).collect())
        .unwrap_or_default()
}

/// Name of the default input device, if there is one.
pub fn default_input_name() -> Option<String> {
    device_name(&host().default_input_device()?)
}

/// Name of the default output device, if there is one.
pub fn default_output_name() -> Option<String> {
    device_name(&host().default_output_device()?)
}

fn find(name: Option<&str>, input: bool) -> Result<Device> {
    let host = host();
    match name {
        None => if input {
            host.default_input_device()
        } else {
            host.default_output_device()
        }
        .ok_or(Error::NoDefaultDevice),
        Some(name) => {
            let mut devices = if input {
                host.input_devices()
            } else {
                host.output_devices()
            }
            .map_err(|e| Error::Device(e.to_string()))?;
            devices
                .find(|d| device_name(d).is_some_and(|n| n == name))
                .ok_or_else(|| Error::NoSuchDevice(name.to_owned()))
        }
    }
}

/// Linear resampler that pulls from an iterator. State survives between calls, so it
/// works on the chunks a stream callback delivers.
#[derive(Debug)]
struct Resampler {
    /// Input samples per output sample.
    step: f64,
    frac: f64,
    prev: f32,
    cur: f32,
}

impl Resampler {
    fn new(from_rate: u32, to_rate: u32) -> Self {
        Self {
            step: f64::from(from_rate) / f64::from(to_rate),
            frac: 1.0,
            prev: 0.0,
            cur: 0.0,
        }
    }

    /// The next output sample, or `None` when `src` runs dry (nothing is lost then).
    fn next(&mut self, src: &mut impl Iterator<Item = f32>) -> Option<f32> {
        while self.frac >= 1.0 {
            let s = src.next()?;
            self.prev = self.cur;
            self.cur = s;
            self.frac -= 1.0;
        }
        let out = self.prev + (self.cur - self.prev) * self.frac as f32;
        self.frac += self.step;
        Some(out)
    }
}

fn to_i16(x: f32) -> i16 {
    (x.clamp(-1.0, 1.0) * 32767.0) as i16
}

/// Runs `build` on a new thread, waits for its verdict, and keeps the thread (and with it
/// the stream) alive until the returned guard drops.
struct StreamThread {
    stop: Option<mpsc::Sender<()>>,
    join: Option<JoinHandle<()>>,
}

impl StreamThread {
    fn start<F>(build: F) -> Result<Self>
    where
        F: FnOnce() -> Result<cpal::Stream> + Send + 'static,
    {
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let join = std::thread::Builder::new()
            .name("gacast-audio-stream".into())
            .spawn(move || {
                let stream = match build().and_then(|s| {
                    s.play().map_err(|e| Error::Device(e.to_string()))?;
                    Ok(s)
                }) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(()));
                // Blocks until the handle drops its sender.
                let _ = stop_rx.recv();
                drop(stream);
            })
            .map_err(|e| Error::Device(e.to_string()))?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                stop: Some(stop_tx),
                join: Some(join),
            }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => Err(Error::Device("the audio thread died while starting".into())),
        }
    }
}

impl Drop for StreamThread {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// A microphone.
pub struct CpalSource {
    ring: Ring,
    _stream: StreamThread,
}

impl CpalSource {
    /// Opens the input device called `name`, or the default one for `None`.
    pub fn open(name: Option<&str>) -> Result<Self> {
        let name = name.map(str::to_owned);
        let ring: Ring = Ring::default();
        let cb_ring = ring.clone();
        let stream = StreamThread::start(move || {
            let device = find(name.as_deref(), true)?;
            let supported = device
                .default_input_config()
                .map_err(|e| Error::Device(e.to_string()))?;
            let config: StreamConfig = supported.config();
            match supported.sample_format() {
                SampleFormat::F32 => input_stream::<f32>(&device, &config, cb_ring),
                SampleFormat::I16 => input_stream::<i16>(&device, &config, cb_ring),
                SampleFormat::U16 => input_stream::<u16>(&device, &config, cb_ring),
                other => Err(Error::Device(format!(
                    "unsupported sample format {other:?}"
                ))),
            }
        })
        .inspect_err(|e| tracing::warn!("microphone could not be opened: {e}"))?;
        Ok(Self {
            ring,
            _stream: stream,
        })
    }
}

fn input_stream<T>(device: &Device, config: &StreamConfig, ring: Ring) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels).max(1);
    let mut resampler = Resampler::new(config.sample_rate, SAMPLE_RATE);
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                let mut mono = data
                    .chunks(channels)
                    .map(|c| c.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / c.len() as f32);
                let mut ring = lock(&ring);
                while let Some(x) = resampler.next(&mut mono) {
                    ring.push_back(to_i16(x));
                }
                let over = ring.len().saturating_sub(RING_CAP);
                ring.drain(..over);
            },
            |e| log_stream_error("input", &e),
            None,
        )
        .map_err(|e| Error::Device(e.to_string()))
}

fn log_stream_error(kind: &str, e: &cpal::StreamError) {
    tracing::warn!("{kind} audio stream error: {e}");
}

impl AudioSource for CpalSource {
    fn read(&mut self, frame: &mut [i16]) {
        let mut ring = lock(&self.ring);
        // Keep latency low: if the device ran ahead, skip to the newest few frames.
        let excess = ring.len().saturating_sub(FRAME_SAMPLES * 6);
        ring.drain(..excess);
        for s in frame.iter_mut() {
            *s = ring.pop_front().unwrap_or(0);
        }
    }

    /// Everything the microphone delivered since the last call. The ring keeps up to a
    /// second, so a reader that drains every few milliseconds loses nothing to bursts.
    fn drain(&mut self, out: &mut Vec<i16>) -> bool {
        out.extend(lock(&self.ring).drain(..));
        true
    }
}

/// What a [`CpalSink`] shares with its stream callback.
#[derive(Default)]
struct Playing {
    queue: VecDeque<i16>,
    /// Records what the callback plays, for echo cancellation.
    tap: Option<PlayedTap>,
    /// Which speakers play. Only a device with two channels or more plays one side.
    side: Side,
    /// Channels of the stream, once it is built.
    channels: usize,
}

type PlayingRef = Arc<Mutex<Playing>>;

fn lock_playing(p: &PlayingRef) -> std::sync::MutexGuard<'_, Playing> {
    p.lock().unwrap_or_else(|e| e.into_inner())
}

/// Speakers.
///
/// The far end tap ([`AudioSink::tap`]) records in the stream callback, at 48 kHz before
/// the resampler: each sample as the device takes it, and silence where the queue ran dry.
pub struct CpalSink {
    playing: PlayingRef,
    _stream: StreamThread,
}

impl CpalSink {
    /// Opens the output device called `name`, or the default one for `None`.
    pub fn open(name: Option<&str>) -> Result<Self> {
        let name = name.map(str::to_owned);
        let playing = PlayingRef::default();
        let cb_playing = playing.clone();
        let stream = StreamThread::start(move || {
            let device = find(name.as_deref(), false)?;
            let supported = device
                .default_output_config()
                .map_err(|e| Error::Device(e.to_string()))?;
            let config: StreamConfig = supported.config();
            match supported.sample_format() {
                SampleFormat::F32 => output_stream::<f32>(&device, &config, cb_playing),
                SampleFormat::I16 => output_stream::<i16>(&device, &config, cb_playing),
                SampleFormat::U16 => output_stream::<u16>(&device, &config, cb_playing),
                other => Err(Error::Device(format!(
                    "unsupported sample format {other:?}"
                ))),
            }
        })
        .inspect_err(|e| tracing::warn!("speakers could not be opened: {e}"))?;
        Ok(Self {
            playing,
            _stream: stream,
        })
    }
}

fn output_stream<T>(
    device: &Device,
    config: &StreamConfig,
    playing: PlayingRef,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels).max(1);
    lock_playing(&playing).channels = channels;
    let mut resampler = Resampler::new(SAMPLE_RATE, config.sample_rate);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                let mut p = lock_playing(&playing);
                let Playing {
                    queue, tap, side, ..
                } = &mut *p;
                let only = match side {
                    Side::Both => None,
                    Side::Left => Some(0),
                    Side::Right => Some(1),
                };
                let mut src = std::iter::from_fn(|| {
                    let s = queue.pop_front().unwrap_or(0);
                    if let Some(tap) = tap.as_mut() {
                        tap.record(s);
                    }
                    Some(f32::from(s) / 32768.0)
                });
                for out in data.chunks_mut(channels) {
                    let x = resampler.next(&mut src).unwrap_or(0.0);
                    match only {
                        None => out.fill(T::from_sample(x)),
                        Some(at) => {
                            for (i, o) in out.iter_mut().enumerate() {
                                *o = T::from_sample(if i == at { x } else { 0.0 });
                            }
                        }
                    }
                }
            },
            |e| log_stream_error("output", &e),
            None,
        )
        .map_err(|e| Error::Device(e.to_string()))
}

impl AudioSink for CpalSink {
    fn write(&mut self, frame: &[i16]) {
        let mut p = lock_playing(&self.playing);
        p.queue.extend(frame.iter().copied());
        let over = p.queue.len().saturating_sub(RING_CAP / 4);
        p.queue.drain(..over);
    }

    fn tap(&mut self, far: &FarEnd) -> bool {
        lock_playing(&self.playing).tap = Some(PlayedTap::new(far.clone()));
        true
    }

    fn route(&mut self, side: Side) -> bool {
        let mut p = lock_playing(&self.playing);
        if side != Side::Both && p.channels < 2 {
            p.side = Side::Both;
            return false;
        }
        p.side = side;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_keeps_a_ramp_when_rates_match() {
        let mut r = Resampler::new(48_000, 48_000);
        let mut src = (0..10).map(|i| i as f32);
        let out: Vec<f32> = std::iter::from_fn(|| r.next(&mut src)).collect();
        // One sample of delay, no change in value.
        assert_eq!(&out[..4], &[0.0, 0.0, 1.0, 2.0]);
    }

    #[test]
    fn resampler_changes_the_sample_count_by_the_rate_ratio() {
        let mut r = Resampler::new(44_100, 48_000);
        let mut src = (0..4410).map(|i| (i as f32 * 0.01).sin());
        let n = std::iter::from_fn(|| r.next(&mut src)).count();
        assert!((4790..=4810).contains(&n), "{n}");
    }

    #[test]
    fn resampler_resumes_across_chunks() {
        let mut r = Resampler::new(24_000, 48_000);
        let a: Vec<f32> = {
            let mut src = [0.0f32, 1.0].into_iter();
            std::iter::from_fn(|| r.next(&mut src)).collect()
        };
        let b: Vec<f32> = {
            let mut src = [2.0f32, 3.0].into_iter();
            std::iter::from_fn(|| r.next(&mut src)).collect()
        };
        let all: Vec<f32> = a.into_iter().chain(b).collect();
        assert!(all.windows(2).all(|w| w[1] >= w[0]), "{all:?}");
    }
}
