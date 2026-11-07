//! Choosing between the GPU and the CPU for the network.
//!
//! [`Backend::auto`] looks for GPU adapters, builds the model on each in turn, and times a
//! few hops. The first adapter whose per-hop time is under half a hop wins. With no
//! adapter, a failing adapter, or only slow ones, the CPU model runs. The lookup is a
//! trait so tests can say what the machine has.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::gtcrn::gpu::{GtcrnGpu, adapter_kind, adapter_name, adapters};
use crate::{Denoiser, Error, Gtcrn};

/// What sort of GPU an adapter is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    Integrated,
    Discrete,
    Virtual,
    Other,
    /// A CPU renderer such as llvmpipe, lavapipe or WARP. Never picked by
    /// [`DeviceChoice::Automatic`] and not listed by [`Backend::devices`].
    Software,
}

impl DeviceKind {
    /// Order of preference in Automatic: integrated first, because the model is small and an
    /// integrated GPU draws less power and leaves a discrete one asleep.
    fn rank(self) -> u8 {
        match self {
            DeviceKind::Integrated => 0,
            DeviceKind::Discrete => 1,
            DeviceKind::Virtual => 2,
            DeviceKind::Other => 3,
            DeviceKind::Software => 4,
        }
    }

    /// The kind in words, as the picker shows it.
    pub fn label(self) -> &'static str {
        match self {
            DeviceKind::Integrated => "integrated",
            DeviceKind::Discrete => "dedicated",
            DeviceKind::Virtual => "virtual",
            DeviceKind::Other => "other",
            DeviceKind::Software => "software",
        }
    }
}

/// A GPU adapter the model can run on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub kind: DeviceKind,
}

/// Where the user wants the network to run.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DeviceChoice {
    /// Integrated GPU, then dedicated, then the CPU, each with the speed check.
    #[default]
    Automatic,
    Cpu,
    /// One adapter, found by name and kind. A renamed or removed adapter counts as missing.
    Gpu {
        name: String,
        kind: DeviceKind,
    },
}

/// Builds a fresh model on one adapter.
pub type BuildModel = dyn Fn() -> Result<Box<dyn Denoiser>, Error> + Send + Sync;

/// A GPU model that could be built, not built yet.
#[derive(Clone)]
pub struct GpuCandidate {
    /// The adapter name as the driver reports it.
    pub name: String,
    pub kind: DeviceKind,
    /// Builds the model on that adapter. It can be called again for another call.
    pub build: Arc<BuildModel>,
}

/// What [`Backend::choose`] asks the machine: the GPU models it could run, in any order.
/// The backend sorts them and drops the software ones.
pub trait GpuLookup {
    fn candidates(&self) -> Vec<GpuCandidate>;
}

/// The real lookup: every adapter wgpu sees that can run the kernels, software ones too.
pub struct WgpuLookup;

impl GpuLookup for WgpuLookup {
    fn candidates(&self) -> Vec<GpuCandidate> {
        adapters()
            .into_iter()
            .map(|a| {
                let kind = adapter_kind(&a);
                let name = adapter_name(&a);
                GpuCandidate {
                    name,
                    kind,
                    build: Arc::new(move || {
                        GtcrnGpu::on_adapter(&a).map(|m| Box::new(m) as Box<dyn Denoiser>)
                    }),
                }
            })
            .collect()
    }
}

/// A machine without any adapter.
pub struct NoGpu;

impl GpuLookup for NoGpu {
    fn candidates(&self) -> Vec<GpuCandidate> {
        Vec::new()
    }
}

/// What the warm-up found out about one adapter.
#[derive(Debug, Clone)]
pub struct Probe {
    pub adapter: String,
    /// Median time of one hop, if the model could be built.
    pub per_hop: Option<Duration>,
    /// Why the model could not be built.
    pub error: Option<String>,
    /// Whether this adapter was chosen.
    pub accepted: bool,
}

/// Why an explicitly chosen GPU is not running. The text for a user is the caller's to write:
/// `Display` is the English line for logs and tests.
#[derive(Debug, Clone, PartialEq)]
pub enum Fallback {
    /// No adapter of that name and kind is there.
    NotFound { name: String },
    /// The adapter failed to build the model or stopped during the warm-up. `error` is the raw
    /// text of the failure.
    Unusable { name: String, error: String },
    /// The adapter works but needs more than the budget for a hop, both in milliseconds.
    TooSlow {
        name: String,
        per_hop_ms: f64,
        limit_ms: f64,
    },
}

impl std::fmt::Display for Fallback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound { name } => write!(f, "{name} was not found"),
            Self::Unusable { name, error } => write!(f, "{name} could not be used: {error}"),
            Self::TooSlow {
                name,
                per_hop_ms,
                limit_ms,
            } => write!(
                f,
                "{name} is too slow: {per_hop_ms:.1} ms per hop, needs under {limit_ms:.1} ms"
            ),
        }
    }
}

fn millis(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// The model that runs, and what was tried to get it.
pub struct Backend {
    model: Box<dyn Denoiser>,
    name: String,
    device: Option<Device>,
    probes: Vec<Probe>,
    fallback: Option<Fallback>,
    /// Builds another model like `model`, without a warm-up.
    rebuild: Option<Arc<BuildModel>>,
}

/// Hops thrown away before timing, so pipeline and memory setup does not count.
const WARM_HOPS: usize = 3;
const TIMED_HOPS: usize = 9;

/// Median time of one `process` call on pseudo random input, then a reset.
pub fn measure_hop(model: &mut dyn Denoiser) -> Duration {
    let n = model.frame_len();
    let mut seed = 0x2545_f491u32;
    let mut input = vec![0.0f32; n];
    let mut output = vec![0.0f32; n];
    let mut times = Vec::with_capacity(TIMED_HOPS);
    for hop in 0..WARM_HOPS + TIMED_HOPS {
        for v in &mut input {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *v = ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.2;
        }
        let t = Instant::now();
        model.process(&input, &mut output);
        if hop >= WARM_HOPS {
            times.push(t.elapsed());
        }
    }
    model.reset();
    times.sort();
    times[times.len() / 2]
}

/// Half a hop: the most one hop may take on a GPU.
fn budget(model: &dyn Denoiser) -> Duration {
    Duration::from_secs_f64(model.frame_len() as f64 / model.sample_rate() as f64) / 2
}

impl Backend {
    /// The GPU if one is fast enough, otherwise the CPU.
    pub fn auto() -> Self {
        Self::choose(&WgpuLookup, &DeviceChoice::Automatic)
    }

    /// Like [`Backend::auto`] with the adapters supplied by `lookup`.
    pub fn auto_with(lookup: &dyn GpuLookup) -> Self {
        Self::choose(lookup, &DeviceChoice::Automatic)
    }

    /// The model the user's choice asks for, on the machine `lookup` describes.
    ///
    /// Automatic tries integrated, dedicated, virtual and other adapters in that order and
    /// takes the first whose per-hop time is under half a hop. Software adapters are never
    /// tried. An explicit GPU that is missing, fails to build or is too slow gives the CPU,
    /// with the reason in [`Backend::fallback_reason`]. The choice itself is the caller's to
    /// keep, so it is tried again next time.
    pub fn choose(lookup: &dyn GpuLookup, choice: &DeviceChoice) -> Self {
        let mut candidates = lookup.candidates();
        let wanted = match choice {
            DeviceChoice::Cpu => return Self::cpu(),
            DeviceChoice::Automatic => {
                candidates.retain(|c| c.kind != DeviceKind::Software);
                candidates.sort_by_key(|c| c.kind.rank());
                None
            }
            DeviceChoice::Gpu { name, kind } => {
                candidates.retain(|c| &c.name == name && c.kind == *kind);
                Some(name.as_str())
            }
        };
        if let Some(name) = wanted
            && candidates.is_empty()
        {
            let mut b = Self::cpu();
            b.fallback = Some(Fallback::NotFound {
                name: name.to_owned(),
            });
            return b;
        }
        let mut probes = Vec::new();
        let mut fallback = None;
        for c in candidates {
            let mut probe = Probe {
                adapter: c.name.clone(),
                per_hop: None,
                error: None,
                accepted: false,
            };
            match (c.build)() {
                Err(e) => {
                    probe.error = Some(e.to_string());
                    fallback = Some(Fallback::Unusable {
                        name: c.name.clone(),
                        error: e.to_string(),
                    });
                }
                Ok(mut model) => {
                    let took = measure_hop(model.as_mut());
                    probe.per_hop = Some(took);
                    // A GPU that stops during the warm-up passes its input through, which is
                    // fast. It must not count as a working adapter.
                    if let Some(why) = model.failure() {
                        probe.error = Some(why.clone());
                        fallback = Some(Fallback::Unusable {
                            name: c.name.clone(),
                            error: why,
                        });
                        probes.push(probe);
                        continue;
                    }
                    let limit = budget(model.as_ref());
                    if took < limit {
                        probe.accepted = true;
                        let name = format!("GPU: {}", c.name);
                        probes.push(probe);
                        return Self {
                            model,
                            name,
                            device: Some(Device {
                                name: c.name,
                                kind: c.kind,
                            }),
                            probes,
                            fallback: None,
                            rebuild: Some(c.build),
                        };
                    }
                    fallback = Some(Fallback::TooSlow {
                        name: c.name.clone(),
                        per_hop_ms: millis(took),
                        limit_ms: millis(limit),
                    });
                }
            }
            probes.push(probe);
        }
        let mut b = Self::cpu();
        b.probes = probes;
        // Automatic falling through to the CPU is not a failure the user needs told about.
        b.fallback = if wanted.is_some() { fallback } else { None };
        b
    }

    /// The adapters the picker offers: the ones that can run the kernels, integrated first,
    /// without software renderers.
    pub fn devices(lookup: &dyn GpuLookup) -> Vec<Device> {
        let mut all: Vec<Device> = lookup
            .candidates()
            .into_iter()
            .filter(|c| c.kind != DeviceKind::Software)
            .map(|c| Device {
                name: c.name,
                kind: c.kind,
            })
            .collect();
        all.sort_by_key(|d| d.kind.rank());
        all
    }

    /// The CPU model, whatever the machine has.
    pub fn cpu() -> Self {
        Self {
            model: Box::new(Gtcrn::new()),
            name: "CPU".to_string(),
            device: None,
            probes: Vec::new(),
            fallback: None,
            rebuild: None,
        }
    }

    /// What runs, in words: "GPU: <adapter>" or "CPU".
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The adapter that runs the model, or `None` on the CPU.
    pub fn device(&self) -> Option<&Device> {
        self.device.as_ref()
    }

    /// Why an explicitly chosen GPU is not running, in words. `None` when the choice works.
    pub fn fallback_reason(&self) -> Option<&Fallback> {
        self.fallback.as_ref()
    }

    /// Every adapter that was tried, in order.
    pub fn probes(&self) -> &[Probe] {
        &self.probes
    }

    /// Builds another model like this one, without a warm-up measurement, for the next call.
    /// `None` on the CPU. Needs no reference to the backend, so a call can build its model
    /// on another thread while the backend sits in a cache.
    pub fn builder(&self) -> Option<Arc<BuildModel>> {
        self.rebuild.clone()
    }

    /// Another model on the same device, built without a warm-up. If the adapter cannot
    /// build it any more, the CPU model and the reason.
    pub fn fresh_model(&self) -> (Box<dyn Denoiser>, Option<Fallback>) {
        model_from(self.rebuild.as_deref(), self.device.as_ref())
    }

    /// The model, to hand to a [`crate::Suppressor`].
    pub fn into_model(self) -> Box<dyn Denoiser> {
        self.model
    }
}

/// A model from `build` on `device`, or the CPU model and the reason if the build fails now.
/// With no builder or no device it is the CPU model and no reason. The backend and a call's
/// cached probe both build their next model through this.
pub fn model_from(
    build: Option<&BuildModel>,
    device: Option<&Device>,
) -> (Box<dyn Denoiser>, Option<Fallback>) {
    match (build, device) {
        (Some(build), Some(d)) => match build() {
            Ok(m) => (m, None),
            Err(e) => (
                Box::new(Gtcrn::new()),
                Some(Fallback::Unusable {
                    name: d.name.clone(),
                    error: e.to_string(),
                }),
            ),
        },
        _ => (Box::new(Gtcrn::new()), None),
    }
}
