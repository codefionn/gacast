//! GTCRN on the GPU through wgpu, one compute submit and one readback per hop.
//!
//! The STFT and its inverse stay on the CPU ([`Stft`], the same code the CPU model uses).
//! The network step, 514 floats in and 514 out, runs as WGSL compute kernels
//! (`gtcrn.wgsl`): about 45 dispatches in one compute pass. The weights are read from the
//! CPU model after it loaded the embedded safetensors file, so there is one copy of the
//! loading code and the batch norm folding. The recurrent state (depthwise histories, GRU
//! hidden states) lives in a device buffer between hops and never comes back.
//!
//! The CPU model is the oracle: tests hold this path to within 1e-3 of it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use wgpu::util::DeviceExt;

use super::{
    Affine, BINS, DpGrnn, ERB_BINS, F1, F2, FreqConv, Gru, GtBlock, Gtcrn, HALF, HOP, Linear, RATE,
    Stft, WEIGHTS,
};
use crate::{Denoiser, DeviceKind, Error};

const SHADER: &str = include_str!("gtcrn.wgsl");
const PARAMS: usize = 64;
const GROUP: u32 = 64;
/// The largest workgroup a kernel uses: `dpgrnn` runs 256 invocations (`red[256]` in the shader).
const MAX_GROUP: u32 = 256;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kernel {
    Features,
    Unfold3,
    FreqConv,
    Pointwise,
    GtDepthwise,
    Tra,
    DpGrnn,
    Add,
    Mask,
}

impl Kernel {
    const ALL: [Kernel; 9] = [
        Kernel::Features,
        Kernel::Unfold3,
        Kernel::FreqConv,
        Kernel::Pointwise,
        Kernel::GtDepthwise,
        Kernel::Tra,
        Kernel::DpGrnn,
        Kernel::Add,
        Kernel::Mask,
    ];

    fn entry(self) -> &'static str {
        match self {
            Kernel::Features => "features",
            Kernel::Unfold3 => "unfold3",
            Kernel::FreqConv => "freqconv",
            Kernel::Pointwise => "pointwise",
            Kernel::GtDepthwise => "gt_depthwise",
            Kernel::Tra => "tra",
            Kernel::DpGrnn => "dpgrnn",
            Kernel::Add => "add",
            Kernel::Mask => "mask",
        }
    }
}

fn u(x: usize) -> u32 {
    x as u32
}

struct PlannedOp {
    kernel: Kernel,
    params: [u32; PARAMS],
    groups: u32,
}

/// The weights buffer, the activation and state layouts, and the dispatch list.
#[derive(Default)]
struct Plan {
    w: Vec<f32>,
    a_len: u32,
    s_len: u32,
    ops: Vec<PlannedOp>,
}

impl Plan {
    fn weights(&mut self, v: &[f32]) -> u32 {
        let off = u(self.w.len());
        self.w.extend_from_slice(v);
        off
    }

    fn affine(&mut self, a: &Affine) -> (u32, u32) {
        (self.weights(&a.scale), self.weights(&a.shift))
    }

    /// wih, whh, bih, bhh back to back.
    fn gru(&mut self, g: &Gru) -> u32 {
        let off = self.weights(&g.wih);
        self.weights(&g.whh);
        self.weights(&g.bih);
        self.weights(&g.bhh);
        off
    }

    /// Weights, then bias.
    fn linear(&mut self, l: &Linear) -> u32 {
        let off = self.weights(&l.w);
        self.weights(&l.b);
        off
    }

    fn norm(&mut self, (w, b): &(Vec<f32>, Vec<f32>)) -> u32 {
        let off = self.weights(w);
        self.weights(b);
        off
    }

    fn act(&mut self, n: usize) -> u32 {
        let off = self.a_len;
        self.a_len += u(n);
        off
    }

    fn state(&mut self, n: usize) -> u32 {
        let off = self.s_len;
        self.s_len += u(n);
        off
    }

    fn op(&mut self, kernel: Kernel, params: &[u32], groups: u32) {
        let mut p = [0; PARAMS];
        p[..params.len()].copy_from_slice(params);
        self.ops.push(PlannedOp {
            kernel,
            params: p,
            groups,
        });
    }

    /// Returns the output offset and its frequency size.
    fn freq_conv(&mut self, c: &FreqConv, src: u32, fin: usize) -> (u32, usize) {
        let fout = if c.transposed {
            2 * fin - 1
        } else {
            (fin - 1) / 2 + 1
        };
        let dst = self.act(c.cout * fout);
        let w = self.weights(&c.w);
        let (scale, shift) = self.affine(&c.bn);
        let slopes = self.weights(&c.slopes);
        self.op(
            Kernel::FreqConv,
            &[
                src,
                dst,
                u(c.cin),
                u(c.cout),
                u(c.groups),
                u(fin),
                u(fout),
                u(c.transposed as usize),
                w,
                scale,
                shift,
                (c.act == super::Act::Tanh) as u32,
                slopes,
                u(c.slopes.len()),
            ],
            (u(c.cout * fout)).div_ceil(GROUP),
        );
        (dst, fout)
    }

    /// 1x1 convolution, batch norm and an optional PReLU.
    #[allow(clippy::too_many_arguments)]
    fn pointwise(
        &mut self,
        src: u32,
        w: &[f32],
        bn: &Affine,
        slopes: &[f32],
        n_in: usize,
        n_out: usize,
        f: usize,
    ) -> u32 {
        let dst = self.act(n_out * f);
        let wo = self.weights(w);
        let (scale, shift) = self.affine(bn);
        let so = self.weights(slopes);
        self.op(
            Kernel::Pointwise,
            &[
                src,
                dst,
                u(n_in),
                u(n_out),
                u(f),
                wo,
                scale,
                shift,
                so,
                u(slopes.len()),
            ],
            u(n_out * f).div_ceil(GROUP),
        );
        dst
    }

    fn gt_block(&mut self, b: &GtBlock, x: u32) -> u32 {
        let sfe = self.act(HALF * 3 * F2);
        self.op(
            Kernel::Unfold3,
            &[x, sfe, u(HALF), u(F2)],
            u(HALF * 3 * F2).div_ceil(GROUP),
        );
        let h1 = self.pointwise(sfe, &b.pc1, &b.bn1, &b.act1, HALF * 3, super::CH, F2);
        let hist = self.state(b.hist.len());
        let frame = super::CH * F2;
        let d = self.act(frame);
        let dw = self.weights(&b.dw);
        let (scale, shift) = self.affine(&b.bn_dw);
        let slopes = self.weights(&b.act_dw);
        self.op(
            Kernel::GtDepthwise,
            &[
                h1,
                d,
                hist,
                u(b.dil),
                dw,
                scale,
                shift,
                slopes,
                u(b.act_dw.len()),
            ],
            u(super::CH),
        );
        let h2 = self.pointwise(d, &b.pc2, &b.bn2, &[], super::CH, HALF, F2);
        let tra_h = self.state(b.tra_h.len());
        let gru = self.gru(&b.tra_gru);
        let fc = self.linear(&b.tra_fc);
        let out = self.act(frame);
        self.op(Kernel::Tra, &[h2, x + u(HALF * F2), out, tra_h, gru, fc], 1);
        out
    }

    fn dp(&mut self, d: &DpGrnn, src: u32) -> u32 {
        let dst = self.act(super::CH * F2);
        let state = self.state(d.h.len());
        let mut p = vec![src, dst, state];
        for g in &d.intra {
            p.push(self.gru(g));
        }
        p.push(self.linear(&d.intra_fc));
        p.push(self.norm(&d.intra_ln));
        for g in &d.inter {
            p.push(self.gru(g));
        }
        p.push(self.linear(&d.inter_fc));
        p.push(self.norm(&d.inter_ln));
        self.op(Kernel::DpGrnn, &p, 1);
        dst
    }

    fn add(&mut self, x: u32, y: u32, n: usize) -> u32 {
        let dst = self.act(n);
        self.op(Kernel::Add, &[x, y, dst, u(n)], u(n).div_ceil(GROUP));
        dst
    }

    /// The whole streaming step of `m`. The spectrum goes in at 0 and comes out at `BINS * 2`.
    fn network(m: &Gtcrn) -> Self {
        let mut p = Plan::default();
        let spec = p.act(BINS * 2);
        let out = p.act(BINS * 2);
        let feat = p.act(3 * ERB_BINS);
        let erb = p.weights(&m.erb_fc);
        p.op(
            Kernel::Features,
            &[spec, feat, erb],
            u(3 * ERB_BINS).div_ceil(GROUP),
        );
        let x = p.act(9 * ERB_BINS);
        p.op(
            Kernel::Unfold3,
            &[feat, x, 3, u(ERB_BINS)],
            u(9 * ERB_BINS).div_ceil(GROUP),
        );
        let (e0, f0) = p.freq_conv(&m.enc01[0], x, ERB_BINS);
        assert_eq!(f0, F1);
        let (e1, f1) = p.freq_conv(&m.enc01[1], e0, F1);
        assert_eq!(f1, F2);
        let e2 = p.gt_block(&m.enc_gt[0], e1);
        let e3 = p.gt_block(&m.enc_gt[1], e2);
        let e4 = p.gt_block(&m.enc_gt[2], e3);
        let d = p.dp(&m.dp[0], e4);
        let d = p.dp(&m.dp[1], d);
        let n = super::CH * F2;
        let t = p.add(d, e4, n);
        let d = p.gt_block(&m.dec_gt[0], t);
        let t = p.add(d, e3, n);
        let d = p.gt_block(&m.dec_gt[1], t);
        let t = p.add(d, e2, n);
        let d = p.gt_block(&m.dec_gt[2], t);
        let t = p.add(d, e1, n);
        let (d, f3) = p.freq_conv(&m.dec34[0], t, F2);
        assert_eq!(f3, F1);
        let t = p.add(d, e0, super::CH * F1);
        let (mask, f4) = p.freq_conv(&m.dec34[1], t, F1);
        assert_eq!(f4, ERB_BINS);
        let ierb = p.weights(&m.ierb_fc);
        p.op(
            Kernel::Mask,
            &[spec, mask, ierb, out],
            u(BINS).div_ceil(GROUP),
        );
        p
    }
}

/// A device and queue on one adapter.
struct Context {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// The native graphics APIs, the ones [`keep_native`] prefers over OpenGL.
const NATIVE: wgpu::Backends = wgpu::Backends::VULKAN
    .union(wgpu::Backends::METAL)
    .union(wgpu::Backends::DX12);

/// An instance for `backends`, narrowed further by `WGPU_BACKEND` when it is set.
fn new_instance(backends: wgpu::Backends) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle().with_env();
    desc.backends &= backends;
    wgpu::Instance::new(desc)
}

/// The process's one instance for Vulkan, Metal and DX12, made on first use and never
/// dropped.
///
/// A fresh instance per lookup let one thread destroy its Vulkan instance while another
/// created one. The Vulkan loader does not survive that: the process died with SIGSEGV
/// inside libvulkan (Mesa 26 lavapipe on the CI runner, with the GPU tests running in
/// parallel). With one instance the loader sets up its drivers once.
///
/// OpenGL stays on a fresh instance per lookup. All adapters of one instance share its EGL
/// context, and two models on two threads then fail to make it current (`BadAccess`).
fn native_instance() -> wgpu::Instance {
    static INSTANCE: std::sync::OnceLock<wgpu::Instance> = std::sync::OnceLock::new();
    INSTANCE.get_or_init(|| new_instance(NATIVE)).clone()
}

/// Every adapter wgpu sees that can run the kernels, in the order wgpu lists them. The
/// backend sorts them: integrated, discrete, virtual, other. Software adapters such as
/// Mesa's lavapipe are included here and flagged by [`adapter_kind`], so tests can use them;
/// [`crate::Backend`] never picks or lists them on its own.
///
/// The same GPU shows up once per graphics API, so OpenGL adapters are kept only when no
/// Vulkan, Metal or DX12 adapter can run the kernels. Through OpenGL wgpu guesses the
/// device kind from the vendor string, and the name carries the kernel version, so a
/// saved choice of a GL entry would break on every kernel update. Where two native APIs
/// see the same GPU (Vulkan and DX12 on Windows), only the first one listed keeps it: the
/// list names GPUs, and a name stands for one choice.
pub(crate) fn adapters() -> Vec<wgpu::Adapter> {
    let mut all = pollster::block_on(native_instance().enumerate_adapters(NATIVE));
    all.extend(pollster::block_on(
        new_instance(!NATIVE).enumerate_adapters(!NATIVE),
    ));
    all.retain(|a| check_adapter(&a.limits(), a.get_downlevel_capabilities().flags).is_ok());
    let backends: Vec<wgpu::Backend> = all.iter().map(|a| a.get_info().backend).collect();
    let keep = keep_native(&backends);
    let all: Vec<wgpu::Adapter> = all
        .into_iter()
        .zip(keep)
        .filter_map(|(a, k)| k.then_some(a))
        .collect();
    let seen: Vec<AdapterSeen> = all
        .iter()
        .map(|a| {
            let info = a.get_info();
            AdapterSeen {
                backend: info.backend,
                vendor: info.vendor,
                device: info.device,
                name: info.name,
            }
        })
        .collect();
    let keep = keep_first_api(&seen);
    all.into_iter()
        .zip(keep)
        .filter_map(|(a, k)| k.then_some(a))
        .collect()
}

/// One adapter as [`keep_first_api`] compares them.
struct AdapterSeen {
    backend: wgpu::Backend,
    vendor: u32,
    device: u32,
    name: String,
}

/// Which adapters to keep: an adapter goes when one listed before it, through another API,
/// is the same GPU (same vendor, device and name). Two equal cards through one API both stay.
fn keep_first_api(seen: &[AdapterSeen]) -> Vec<bool> {
    seen.iter()
        .enumerate()
        .map(|(i, a)| {
            !seen[..i].iter().any(|b| {
                b.backend != a.backend
                    && b.vendor == a.vendor
                    && b.device == a.device
                    && b.name == a.name
            })
        })
        .collect()
}

/// Which adapters to keep, given their graphics APIs: all of them when none is native,
/// otherwise only the native ones (everything but OpenGL and WebGPU).
fn keep_native(backends: &[wgpu::Backend]) -> Vec<bool> {
    let native = |b: &wgpu::Backend| {
        matches!(
            b,
            wgpu::Backend::Vulkan | wgpu::Backend::Metal | wgpu::Backend::Dx12
        )
    };
    let any_native = backends.iter().any(native);
    backends.iter().map(|b| !any_native || native(b)).collect()
}

/// Which kind of device an adapter is.
pub(crate) fn adapter_kind(a: &wgpu::Adapter) -> DeviceKind {
    device_kind(a.get_info().device_type)
}

fn device_kind(t: wgpu::DeviceType) -> DeviceKind {
    match t {
        wgpu::DeviceType::IntegratedGpu => DeviceKind::Integrated,
        wgpu::DeviceType::DiscreteGpu => DeviceKind::Discrete,
        wgpu::DeviceType::VirtualGpu => DeviceKind::Virtual,
        wgpu::DeviceType::Other => DeviceKind::Other,
        wgpu::DeviceType::Cpu => DeviceKind::Software,
    }
}

/// Whether a device with these limits and downlevel flags can run the kernels: compute
/// shaders, three storage buffers and one uniform buffer per stage, 256 invocations in a
/// workgroup (the `dpgrnn` kernel, the largest one) and 9472 bytes of workgroup memory.
pub(crate) fn check_adapter(
    limits: &wgpu::Limits,
    flags: wgpu::DownlevelFlags,
) -> Result<(), Error> {
    let bad = |what: &str| Err(Error::Gpu(format!("adapter lacks {what}")));
    if !flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS) {
        return bad("compute shaders");
    }
    if limits.max_storage_buffers_per_shader_stage < 3 {
        return bad("three storage buffers per stage");
    }
    if limits.max_uniform_buffers_per_shader_stage < 1 {
        return bad("a uniform buffer per stage");
    }
    if limits.max_compute_invocations_per_workgroup < MAX_GROUP
        || limits.max_compute_workgroup_size_x < MAX_GROUP
    {
        return bad("256 invocations per workgroup");
    }
    if limits.max_compute_workgroup_storage_size < 9472 {
        return bad("9472 bytes of workgroup memory");
    }
    Ok(())
}

/// The adapter's name as the driver reports it.
pub(crate) fn adapter_name(a: &wgpu::Adapter) -> String {
    a.get_info().name
}

/// GTCRN with the network step on the GPU.
pub struct GtcrnGpu {
    ctx: Context,
    pipelines: Vec<wgpu::ComputePipeline>,
    ops: Vec<(usize, wgpu::BindGroup, u32)>,
    a: wgpu::Buffer,
    s: wgpu::Buffer,
    staging: wgpu::Buffer,
    stft: Stft,
    spec: Vec<f32>,
    enh: Vec<f32>,
    scratch: Vec<u8>,
    /// Set by the map callback: `MAP_PENDING`, `MAP_OK` or `MAP_FAILED`.
    mapped: Arc<AtomicU8>,
    /// The error that stopped the model. Once set, `process` passes its input through.
    failed: Option<String>,
    /// The model stopped. It stays stopped; the owner is expected to swap it out.
    stopped: bool,
}

const MAP_PENDING: u8 = 0;
const MAP_OK: u8 = 1;
const MAP_FAILED: u8 = 2;

impl GtcrnGpu {
    /// The model with the embedded weights on `adapter`.
    pub(crate) fn on_adapter(adapter: &wgpu::Adapter) -> Result<Self, Error> {
        check_adapter(
            &adapter.limits(),
            adapter.get_downlevel_capabilities().flags,
        )?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("gacast-denoise"),
            required_features: wgpu::Features::empty(),
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .map_err(|e| Error::Gpu(e.to_string()))?;
        device.on_uncaptured_error(Arc::new(|e| {
            tracing::warn!("noise suppression: gpu error: {e}");
        }));
        let cpu = Gtcrn::from_safetensors(WEIGHTS)?;
        Self::build(Context { device, queue }, &Plan::network(&cpu))
    }

    /// Setup under validation and out-of-memory scopes, so a device that rejects anything
    /// reports an error and the caller falls back instead of hitting the panicking default.
    fn build(ctx: Context, plan: &Plan) -> Result<Self, Error> {
        let oom = ctx.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let val = ctx.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let built = Self::build_inner(ctx, plan);
        let val = pollster::block_on(val.pop());
        let oom = pollster::block_on(oom.pop());
        if let Some(e) = val {
            return Err(Error::Gpu(format!("gpu setup failed: {e}")));
        }
        if let Some(e) = oom {
            return Err(Error::Gpu(format!("gpu out of memory: {e}")));
        }
        built
    }

    fn build_inner(ctx: Context, plan: &Plan) -> Result<Self, Error> {
        let d = &ctx.device;
        let storage = |ro| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: ro },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let bgl = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gtcrn.bgl"),
            entries: &[
                entry(0, storage(true)),
                entry(1, storage(false)),
                entry(2, storage(false)),
                entry(
                    3,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
            ],
        });
        let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gtcrn.layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let scope = d.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gtcrn.wgsl"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipelines: Vec<_> = Kernel::ALL
            .iter()
            .map(|k| {
                d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(k.entry()),
                    layout: Some(&layout),
                    module: &module,
                    entry_point: Some(k.entry()),
                    compilation_options: Default::default(),
                    cache: None,
                })
            })
            .collect();
        if let Some(e) = pollster::block_on(scope.pop()) {
            return Err(Error::Gpu(format!("shader does not compile: {e}")));
        }

        let f32_bytes = |v: &[f32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
        let w = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("gtcrn.weights"),
            contents: &f32_bytes(&plan.w),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let buf = |label, len: u32, usage| {
            d.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: (len.max(1) as u64) * 4,
                usage,
                mapped_at_creation: false,
            })
        };
        let a = buf(
            "gtcrn.activations",
            plan.a_len,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
        );
        let s = buf(
            "gtcrn.state",
            plan.s_len,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        let staging = buf(
            "gtcrn.readback",
            u(BINS * 2),
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        let ops = plan
            .ops
            .iter()
            .map(|op| {
                let uni = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("gtcrn.params"),
                    contents: &op
                        .params
                        .iter()
                        .flat_map(|x| x.to_le_bytes())
                        .collect::<Vec<u8>>(),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                let bg = d.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(op.kernel.entry()),
                    layout: &bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: w.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: a.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: s.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: uni.as_entire_binding(),
                        },
                    ],
                });
                let k = Kernel::ALL.iter().position(|k| *k == op.kernel).unwrap();
                (k, bg, op.groups)
            })
            .collect();
        Ok(Self {
            ctx,
            pipelines,
            ops,
            a,
            s,
            staging,
            stft: Stft::new(),
            spec: vec![0.0; BINS * 2],
            enh: vec![0.0; BINS * 2],
            scratch: Vec::with_capacity(BINS * 2 * 4),
            mapped: Arc::new(AtomicU8::new(MAP_PENDING)),
            failed: None,
            stopped: false,
        })
    }

    /// One spectrum frame through the network: 257 interleaved (re, im) pairs in and out.
    /// One queue submit, one readback. A lost device or a failed map is an error, not a
    /// panic.
    pub fn step_spectrum(&mut self, spec: &[f32], out: &mut [f32]) -> Result<(), Error> {
        assert_eq!(spec.len(), BINS * 2);
        assert_eq!(out.len(), BINS * 2);
        self.scratch.clear();
        for x in spec {
            self.scratch.extend_from_slice(&x.to_le_bytes());
        }
        self.ctx.queue.write_buffer(&self.a, 0, &self.scratch);
        let mut enc = self
            .ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("gtcrn.hop"),
            });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("gtcrn.step"),
                timestamp_writes: None,
            });
            for (k, bg, groups) in &self.ops {
                pass.set_pipeline(&self.pipelines[*k]);
                pass.set_bind_group(0, bg, &[]);
                pass.dispatch_workgroups(*groups, 1, 1);
            }
        }
        let bytes = (BINS * 2 * 4) as u64;
        enc.copy_buffer_to_buffer(&self.a, bytes, &self.staging, 0, bytes);
        self.ctx.queue.submit(Some(enc.finish()));

        self.mapped.store(MAP_PENDING, Ordering::Release);
        let flag = self.mapped.clone();
        self.staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |r| {
                flag.store(
                    if r.is_ok() { MAP_OK } else { MAP_FAILED },
                    Ordering::Release,
                );
            });
        self.ctx
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| Error::GpuRun(format!("the GPU did not finish the hop: {e}")))?;
        match self.mapped.load(Ordering::Acquire) {
            MAP_OK => {}
            MAP_FAILED => return Err(Error::GpuRun("reading the result back failed".into())),
            _ => return Err(Error::GpuRun("the result was never delivered".into())),
        }
        {
            let data = self
                .staging
                .slice(..)
                .get_mapped_range()
                .map_err(|e| Error::GpuRun(format!("the result could not be read: {e}")))?;
            for (o, b) in out.iter_mut().zip(data.chunks_exact(4)) {
                *o = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            }
        }
        self.staging.unmap();
        Ok(())
    }

    /// The model on the first adapter wgpu lists. For tests of the failure path.
    #[doc(hidden)]
    pub fn on_first_adapter() -> Result<Self, Error> {
        let a = adapters().into_iter().next().ok_or(Error::NoAdapter)?;
        Self::on_adapter(&a)
    }

    /// Destroys the device, as if the driver had lost it. For tests of the failure path.
    #[doc(hidden)]
    pub fn lose_device(&self) {
        self.ctx.device.destroy();
    }
}

impl Denoiser for GtcrnGpu {
    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn frame_len(&self) -> usize {
        HOP
    }

    fn latency(&self) -> Duration {
        Duration::from_nanos(HOP as u64 * 1_000_000_000 / RATE as u64)
    }

    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        // What we own allocates nothing per hop. wgpu itself does (command encoder, the
        // boxed map callback), which is outside our code.
        let mut spec = std::mem::take(&mut self.spec);
        let mut enh = std::mem::take(&mut self.enh);
        if self.stopped {
            output.copy_from_slice(input);
        } else {
            self.stft.analyse(input, &mut spec);
            match self.step_spectrum(&spec, &mut enh) {
                Ok(()) => self.stft.synthesize(&enh, output),
                Err(e) => {
                    tracing::warn!("noise suppression: the GPU stopped: {e}");
                    self.failed = Some(e.to_string());
                    self.stopped = true;
                    output.copy_from_slice(input);
                }
            }
        }
        self.spec = spec;
        self.enh = enh;
    }

    fn failure(&mut self) -> Option<String> {
        self.failed.take()
    }

    fn reset(&mut self) {
        let mut enc = self
            .ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("gtcrn.reset"),
            });
        enc.clear_buffer(&self.s, 0, None);
        self.ctx.queue.submit(Some(enc.finish()));
        self.stft.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_adapter_without_compute_is_rejected() {
        let small = wgpu::Limits::downlevel_webgl2_defaults();
        assert!(check_adapter(&small, wgpu::DownlevelFlags::empty()).is_err());
        assert!(check_adapter(&small, wgpu::DownlevelFlags::COMPUTE_SHADERS).is_err());
    }

    #[test]
    fn a_workgroup_limit_of_64_is_not_enough_for_the_largest_kernel() {
        let limits = wgpu::Limits {
            max_compute_invocations_per_workgroup: 64,
            max_compute_workgroup_size_x: 64,
            ..wgpu::Limits::default()
        };
        let e = check_adapter(&limits, wgpu::DownlevelFlags::COMPUTE_SHADERS).unwrap_err();
        assert!(e.to_string().contains("256"), "{e}");
    }

    #[test]
    fn software_renderers_are_told_apart() {
        assert_eq!(device_kind(wgpu::DeviceType::Cpu), DeviceKind::Software);
        assert_eq!(
            device_kind(wgpu::DeviceType::IntegratedGpu),
            DeviceKind::Integrated
        );
        assert_eq!(
            device_kind(wgpu::DeviceType::DiscreteGpu),
            DeviceKind::Discrete
        );
    }

    #[test]
    fn opengl_twins_are_dropped_when_a_native_api_sees_the_gpu() {
        use wgpu::Backend::{Dx12, Gl, Metal, Vulkan};
        // This machine: the B580 and the 780M through Vulkan, the 780M again through GL.
        assert_eq!(keep_native(&[Vulkan, Vulkan, Gl]), [true, true, false]);
        assert_eq!(keep_native(&[Gl, Dx12]), [false, true]);
        assert_eq!(keep_native(&[Metal]), [true]);
        // Only GL: it is all there is, so it stays.
        assert_eq!(keep_native(&[Gl, Gl]), [true, true]);
        assert!(keep_native(&[]).is_empty());
    }

    #[test]
    fn a_gpu_seen_through_vulkan_and_dx12_is_listed_once() {
        use wgpu::Backend::{Dx12, Vulkan};
        let seen = |backend, device, name: &str| AdapterSeen {
            backend,
            vendor: 0x1002,
            device,
            name: name.to_owned(),
        };
        // This machine on Windows: the 780M through Vulkan and again through DX12.
        let list = [
            seen(Vulkan, 0x15bf, "AMD Radeon 780M Graphics"),
            seen(Dx12, 0x15bf, "AMD Radeon 780M Graphics"),
        ];
        assert_eq!(keep_first_api(&list), [true, false]);
        // Two equal cards through one API are two GPUs.
        let twins = [
            seen(Vulkan, 0x744c, "Radeon RX 7900 XTX"),
            seen(Vulkan, 0x744c, "Radeon RX 7900 XTX"),
            seen(Dx12, 0x744c, "Radeon RX 7900 XTX"),
        ];
        assert_eq!(keep_first_api(&twins), [true, true, false]);
        // Another GPU through another API stays.
        let two = [seen(Vulkan, 1, "a"), seen(Dx12, 2, "b")];
        assert_eq!(keep_first_api(&two), [true, true]);
    }

    #[test]
    fn default_limits_with_compute_pass() {
        let ok = check_adapter(
            &wgpu::Limits::default(),
            wgpu::DownlevelFlags::COMPUTE_SHADERS,
        );
        assert!(ok.is_ok());
    }
}
