//! Allocation counts per hop after warm-up, with a counting global allocator.
//!
//! The CPU model and the 48 kHz wrapper allocate nothing. The GPU path allocates nothing
//! of its own (the STFT, the spectrum buffers and the readback flag are fields); wgpu
//! allocates inside its command encoder and boxes the map callback, so the test holds that
//! count to a constant that does not grow with the hops. How large that constant is depends
//! on the backend: Metal allocates about three times what Vulkan does.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use gacast_denoise::{Denoiser, Gtcrn, Suppressor};
use gacast_media::FRAME_SAMPLES;

struct Counting;

// Per thread, so a thread libtest runs beside the test cannot add to the count. The
// initializers are const and need no drop, so the allocator can touch them at any time.
thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static COUNT: Cell<usize> = const { Cell::new(0) };
}

fn tick() {
    if ARMED.with(Cell::get) {
        COUNT.with(|c| c.set(c.get() + 1));
    }
}

// SAFETY: forwards to the system allocator unchanged and only counts.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        tick();
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        tick();
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static A: Counting = Counting;

/// One measurement at a time, so wgpu's own threads settle between tests.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Held for a whole test, so no other test allocates while one is counting.
fn serial() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

/// Allocations made by `f` on the calling thread.
fn count(f: impl FnOnce()) -> usize {
    COUNT.with(|c| c.set(0));
    ARMED.with(|a| a.set(true));
    f();
    ARMED.with(|a| a.set(false));
    COUNT.with(Cell::get)
}

fn noise(n: usize) -> Vec<f32> {
    let mut seed = 7u32;
    (0..n)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.2
        })
        .collect()
}

/// `n` hops through `m`. The buffers come from the caller so the count is the model's.
fn hops(m: &mut dyn Denoiser, io: &mut (Vec<f32>, Vec<f32>), n: usize) {
    for _ in 0..n {
        m.process(&io.0, &mut io.1);
    }
}

fn io_for(m: &dyn Denoiser) -> (Vec<f32>, Vec<f32>) {
    (noise(m.frame_len()), vec![0.0; m.frame_len()])
}

#[test]
fn the_cpu_model_allocates_nothing_per_hop() {
    let _turn = serial();
    let mut m = Gtcrn::new();
    let mut io = io_for(&m);
    hops(&mut m, &mut io, 20);
    let n = count(|| hops(&mut m, &mut io, 100));
    assert_eq!(n, 0, "{n} allocations in 100 hops");
}

#[test]
fn the_suppressor_allocates_nothing_per_frame() {
    let _turn = serial();
    let mut s = Suppressor::new(Box::new(Gtcrn::new()));
    let x = noise(FRAME_SAMPLES);
    let mut y = vec![0.0; FRAME_SAMPLES];
    for _ in 0..50 {
        s.process(&x, &mut y);
    }
    let n = count(|| {
        for _ in 0..300 {
            s.process(&x, &mut y);
        }
    });
    assert_eq!(n, 0, "{n} allocations in 300 frames");
}

#[test]
fn the_gpu_path_allocates_a_constant_few_per_hop_and_nothing_grows() {
    let _turn = serial();
    let Some(c) = gacast_denoise::GpuLookup::candidates(&gacast_denoise::WgpuLookup)
        .into_iter()
        .next()
    else {
        panic!("wgpu sees no adapter on this machine");
    };
    let mut m = (c.build)().expect("the GPU model builds");
    let mut io = io_for(m.as_ref());
    hops(m.as_mut(), &mut io, 20);
    let first = count(|| hops(m.as_mut(), &mut io, 50));
    let second = count(|| hops(m.as_mut(), &mut io, 50));
    println!("{}: {first} and {second} allocations in 50 hops", c.name);
    assert!(second <= first + 50, "grows: {first} then {second}");
    // Measured per hop: 120 on Vulkan (lavapipe), 380 on Metal (the macOS runner's
    // paravirtual GPU). The ceiling catches a new per-hop allocation in our own code
    // without tripping on how much a backend allocates per submit.
    assert!(second / 50 <= 500, "{} allocations per hop", second / 50);
}
