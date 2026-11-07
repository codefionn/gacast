//! Speech noise suppression for gacast.
//!
//! One model interface, [`Denoiser`], and a [`Suppressor`] that wraps any model for the
//! 48 kHz, 10 ms frames the rest of gacast uses. The pure Rust [`Gtcrn`] is the reference
//! model: it runs the streaming GTCRN network (ICASSP 2024, MIT) on the CPU and defines
//! what any faster path has to match. [`GtcrnGpu`] runs the same step as wgpu compute
//! kernels, and [`Backend::auto`] picks it only when a timed warm-up stays under half a hop.

mod backend;
mod fft;
mod fir;
mod gtcrn;
pub mod signal;
mod suppressor;

use std::time::Duration;

pub use backend::{
    Backend, BuildModel, Device, DeviceChoice, DeviceKind, Fallback, GpuCandidate, GpuLookup,
    NoGpu, Probe, WgpuLookup, measure_hop, model_from,
};
pub use gtcrn::Gtcrn;
pub use gtcrn::gpu::GtcrnGpu;
pub use suppressor::Suppressor;

/// A streaming speech enhancement model.
///
/// The model works on mono `f32` audio at [`Denoiser::sample_rate`], one hop at a time.
/// It keeps its own state between calls.
pub trait Denoiser: Send {
    /// Sample rate the model expects, in Hz.
    fn sample_rate(&self) -> u32;
    /// Samples per call to [`Denoiser::process`]: the model's hop.
    fn frame_len(&self) -> usize;
    /// Delay between a sample going in and its enhanced version coming out.
    fn latency(&self) -> Duration;
    /// Enhances one hop. `input` and `output` are both exactly `frame_len()` long.
    fn process(&mut self, input: &[f32], output: &mut [f32]);
    /// Forgets all streaming state, as if the model was just built.
    fn reset(&mut self);
    /// The error that stopped the model, if it stopped: a GPU that was lost, for example.
    /// A stopped model passes its input through. Taking the error clears it.
    fn failure(&mut self) -> Option<String> {
        None
    }
}

/// Errors from loading a model.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("weights file is not valid safetensors: {0}")]
    Weights(String),
    #[error("weights file has no tensor named {0}")]
    MissingTensor(String),
    #[error("tensor {name} has {found} values, expected {expected}")]
    BadTensor {
        name: String,
        found: usize,
        expected: usize,
    },
    #[error("no GPU adapter is available")]
    NoAdapter,
    #[error("GPU setup failed: {0}")]
    Gpu(String),
    /// The GPU stopped working while the model ran.
    #[error("{0}")]
    GpuRun(String),
    #[error("not a 16-bit mono PCM wav file: {0}")]
    Wav(&'static str),
}
