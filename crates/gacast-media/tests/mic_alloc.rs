//! Allocations of the microphone chain per frame, on the caller and on its capture thread.
//!
//! The chain a call builds has to allocate nothing per 10 ms frame: the hand-off to the
//! capture thread, the far end ring, the echo canceller (patched aec3, see
//! patches/aec3-0.4.0.patch), the real GTCRN noise stage and the gain control. The test runs
//! that chain, with the noise stage on the CPU. (On the GPU, wgpu's own encoder and readback
//! callback allocate; that is outside our code.)

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use gacast_denoise::{Gtcrn, Suppressor};
use gacast_media::{
    AudioSource, Denoise, FRAME_SAMPLES, FarEnd, MicChain, MicControls, ToneSource,
};

/// The adapter gacast-app installs: the Suppressor on i16 frames, through buffers made once.
struct Stage(Suppressor);

impl Denoise for Stage {
    fn process(&mut self, frame: &mut [i16]) {
        let mut x = [0.0f32; FRAME_SAMPLES];
        let mut y = [0.0f32; FRAME_SAMPLES];
        for (d, s) in x.iter_mut().zip(frame.iter()) {
            *d = f32::from(*s) / 32768.0;
        }
        self.0.process(&x, &mut y);
        for (d, s) in frame.iter_mut().zip(&y) {
            *d = (s * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
        }
    }

    fn reset(&mut self) {
        self.0.reset();
    }
}

struct Counting;

static ARMED: AtomicBool = AtomicBool::new(false);
static COUNT: AtomicUsize = AtomicUsize::new(0);

// SAFETY: forwards to the system allocator unchanged and only counts.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if ARMED.load(Ordering::Relaxed) {
            COUNT.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if ARMED.load(Ordering::Relaxed) {
            COUNT.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static A: Counting = Counting;

/// Allocations per frame over 500 frames, after 300 frames of warm-up, with the real
/// noise stage (GTCRN on the CPU, wrapped in the 48 kHz Suppressor).
fn per_frame(aec: bool) -> usize {
    let far = FarEnd::new();
    let controls = MicControls::new(true, aec, true);
    controls.install_denoiser(Box::new(Stage(Suppressor::new(Box::new(Gtcrn::new())))));
    let mut chain = MicChain::new(Box::new(ToneSource::new(300.0)), far.clone(), controls);
    let mut frame = [0i16; FRAME_SAMPLES];
    let playing = [1000i16; FRAME_SAMPLES];
    for _ in 0..300 {
        far.push(&playing);
        chain.read(&mut frame);
    }
    COUNT.store(0, Ordering::Relaxed);
    ARMED.store(true, Ordering::Relaxed);
    for _ in 0..500 {
        far.push(&playing);
        chain.read(&mut frame);
    }
    ARMED.store(false, Ordering::Relaxed);
    COUNT.load(Ordering::Relaxed)
}

#[test]
fn the_default_chain_allocates_nothing_per_frame() {
    assert_eq!(per_frame(false), 0, "without echo cancellation");
    assert_eq!(per_frame(true), 0, "with echo cancellation");
}
