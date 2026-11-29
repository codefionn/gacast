//! Backend::auto with a told-what-the-machine-has adapter lookup.

use std::time::Duration;

use std::sync::Arc;

use gacast_denoise::{
    Backend, Denoiser, DeviceChoice, DeviceKind, Error, Fallback, GpuCandidate, GpuLookup, Gtcrn,
    NoGpu, Suppressor,
};

/// A model that takes `delay` per hop, so the warm-up sees what it would see on a slow GPU.
struct Timed {
    inner: Gtcrn,
    delay: Duration,
}

impl Denoiser for Timed {
    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }
    fn frame_len(&self) -> usize {
        self.inner.frame_len()
    }
    fn latency(&self) -> Duration {
        self.inner.latency()
    }
    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        std::thread::sleep(self.delay);
        self.inner.process(input, output);
    }
    fn reset(&mut self) {
        self.inner.reset();
    }
}

/// Adapters as told: name, kind and the delay per hop (`None` = the build fails).
struct Told(Vec<(&'static str, DeviceKind, Option<Duration>)>);

impl Told {
    fn plain(list: Vec<(&'static str, Option<Duration>)>) -> Self {
        Self(
            list.into_iter()
                .map(|(n, d)| (n, DeviceKind::Discrete, d))
                .collect(),
        )
    }
}

impl GpuLookup for Told {
    fn candidates(&self) -> Vec<GpuCandidate> {
        self.0
            .iter()
            .map(|&(name, kind, delay)| GpuCandidate {
                name: name.to_string(),
                kind,
                build: Arc::new(move || match delay {
                    Some(delay) => Ok(Box::new(Timed {
                        inner: Gtcrn::new(),
                        delay,
                    }) as Box<dyn Denoiser>),
                    None => Err(Error::Gpu("device lost".into())),
                }),
            })
            .collect()
    }
}

const FAST: Option<Duration> = Some(Duration::ZERO);
const SLOW: Option<Duration> = Some(Duration::from_millis(12));

#[test]
fn no_adapter_means_the_cpu() {
    let b = Backend::auto_with(&NoGpu);
    assert_eq!(b.name(), "CPU");
    assert!(b.probes().is_empty());
}

#[test]
fn a_fast_adapter_is_used_and_named() {
    let b = Backend::auto_with(&Told::plain(vec![("Fast Card", FAST)]));
    assert_eq!(b.name(), "GPU: Fast Card");
    assert!(b.probes()[0].accepted);
}

#[test]
fn a_gpu_slower_than_half_a_hop_falls_back_to_the_cpu() {
    // The hop is 16 ms, so the budget is 8 ms.
    let b = Backend::auto_with(&Told::plain(vec![("Slow Card", SLOW)]));
    assert_eq!(b.name(), "CPU");
    let p = &b.probes()[0];
    assert!(!p.accepted);
    assert!(p.per_hop.unwrap() >= Duration::from_millis(12));
}

#[test]
fn the_next_adapter_is_tried_when_the_first_is_slow_or_broken() {
    let b = Backend::auto_with(&Told::plain(vec![
        ("Broken", None),
        ("Slow", SLOW),
        ("Good", FAST),
    ]));
    assert_eq!(b.name(), "GPU: Good");
    let probes = b.probes();
    assert_eq!(probes.len(), 3);
    assert_eq!(
        probes[0].error.as_deref(),
        Some("GPU setup failed: device lost")
    );
    assert!(!probes[1].accepted && probes[2].accepted);
}

fn mixed() -> Told {
    Told(vec![
        ("Big Radeon", DeviceKind::Discrete, FAST),
        ("Llvmpipe", DeviceKind::Software, FAST),
        ("Intel Arc", DeviceKind::Integrated, FAST),
    ])
}

#[test]
fn automatic_prefers_the_integrated_gpu_over_the_discrete_one() {
    let b = Backend::auto_with(&mixed());
    assert_eq!(b.name(), "GPU: Intel Arc");
    assert_eq!(b.device().unwrap().kind, DeviceKind::Integrated);
    assert_eq!(b.fallback_reason(), None);
}

#[test]
fn automatic_goes_on_to_the_discrete_gpu_when_the_integrated_one_is_slow() {
    let b = Backend::auto_with(&Told(vec![
        ("Big Radeon", DeviceKind::Discrete, FAST),
        ("Intel Arc", DeviceKind::Integrated, SLOW),
    ]));
    assert_eq!(b.name(), "GPU: Big Radeon");
    let order: Vec<_> = b.probes().iter().map(|p| p.adapter.as_str()).collect();
    assert_eq!(order, ["Intel Arc", "Big Radeon"]);
}

#[test]
fn the_order_is_integrated_discrete_virtual_other() {
    let told = Told(vec![
        ("o", DeviceKind::Other, SLOW),
        ("v", DeviceKind::Virtual, SLOW),
        ("d", DeviceKind::Discrete, SLOW),
        ("i", DeviceKind::Integrated, SLOW),
    ]);
    let b = Backend::auto_with(&told);
    let order: Vec<_> = b.probes().iter().map(|p| p.adapter.as_str()).collect();
    assert_eq!(order, ["i", "d", "v", "o"]);
    let listed: Vec<_> = Backend::devices(&told)
        .into_iter()
        .map(|d| d.name)
        .collect();
    assert_eq!(listed, ["i", "d", "v", "o"]);
}

#[test]
fn software_adapters_are_neither_picked_nor_listed() {
    let only_soft = Told(vec![("Llvmpipe", DeviceKind::Software, FAST)]);
    let b = Backend::auto_with(&only_soft);
    assert_eq!(b.name(), "CPU");
    assert!(b.probes().is_empty(), "a software adapter was even tried");
    assert!(Backend::devices(&only_soft).is_empty());
    let names: Vec<_> = Backend::devices(&mixed())
        .into_iter()
        .map(|d| d.name)
        .collect();
    assert_eq!(names, ["Intel Arc", "Big Radeon"]);
}

#[test]
fn an_explicit_software_pick_still_works_for_tests() {
    let choice = DeviceChoice::Gpu {
        name: "Llvmpipe".into(),
        kind: DeviceKind::Software,
    };
    assert_eq!(Backend::choose(&mixed(), &choice).name(), "GPU: Llvmpipe");
}

#[test]
fn an_explicit_pick_of_the_discrete_adapter_beats_the_integrated_one() {
    let choice = DeviceChoice::Gpu {
        name: "Big Radeon".into(),
        kind: DeviceKind::Discrete,
    };
    let b = Backend::choose(&mixed(), &choice);
    assert_eq!(b.name(), "GPU: Big Radeon");
    assert_eq!(b.probes().len(), 1, "only the chosen adapter is tried");
}

#[test]
fn the_cpu_choice_never_looks_at_a_gpu() {
    let b = Backend::choose(&mixed(), &DeviceChoice::Cpu);
    assert_eq!(b.name(), "CPU");
    assert!(b.probes().is_empty());
    assert_eq!(b.fallback_reason(), None);
}

#[test]
fn a_missing_or_renamed_pick_falls_back_and_says_so() {
    for (name, kind) in [
        ("Gone Card", DeviceKind::Discrete),
        // Same name, other kind: a different device.
        ("Big Radeon", DeviceKind::Integrated),
    ] {
        let choice = DeviceChoice::Gpu {
            name: name.into(),
            kind,
        };
        let b = Backend::choose(&mixed(), &choice);
        assert_eq!(b.name(), "CPU");
        assert_eq!(
            b.fallback_reason(),
            Some(&Fallback::NotFound { name: name.into() })
        );
    }
}

#[test]
fn a_slow_pick_falls_back_with_its_time_in_the_reason() {
    let told = Told(vec![("Intel UHD 770", DeviceKind::Integrated, SLOW)]);
    let choice = DeviceChoice::Gpu {
        name: "Intel UHD 770".into(),
        kind: DeviceKind::Integrated,
    };
    let b = Backend::choose(&told, &choice);
    assert_eq!(b.name(), "CPU");
    // The fake sleeps 12 ms, but a loaded runner wakes it later (20.1 ms on macOS CI), so
    // the number is only checked to be at least the sleep.
    let why = b.fallback_reason().unwrap().to_string();
    let ms = why
        .strip_prefix("Intel UHD 770 is too slow: ")
        .and_then(|rest| rest.strip_suffix(" ms per hop, needs under 8.0 ms"))
        .and_then(|ms| ms.parse::<f64>().ok());
    assert!(ms.is_some_and(|ms| ms >= 12.0), "{why}");
    let Some(Fallback::TooSlow { per_hop_ms, .. }) = b.fallback_reason() else {
        panic!("{:?}", b.fallback_reason());
    };
    assert!(*per_hop_ms >= 12.0);
    assert!(b.probes()[0].per_hop.unwrap() >= Duration::from_millis(12));
}

#[test]
fn a_pick_that_fails_to_build_falls_back_with_the_error() {
    let told = Told(vec![("Flaky", DeviceKind::Discrete, None)]);
    let choice = DeviceChoice::Gpu {
        name: "Flaky".into(),
        kind: DeviceKind::Discrete,
    };
    let b = Backend::choose(&told, &choice);
    assert_eq!(b.name(), "CPU");
    assert_eq!(
        b.fallback_reason(),
        Some(&Fallback::Unusable {
            name: "Flaky".into(),
            error: "GPU setup failed: device lost".into()
        })
    );
}

#[test]
fn a_fresh_model_comes_without_a_second_warm_up() {
    let b = Backend::auto_with(&Told::plain(vec![("Fast Card", FAST)]));
    let t = std::time::Instant::now();
    let (m, why) = b.fresh_model();
    assert!(t.elapsed() < Duration::from_millis(200));
    assert_eq!((m.frame_len(), why), (256, None));
    assert_eq!(Backend::cpu().fresh_model().0.frame_len(), 256);
}

#[test]
fn the_chosen_model_drops_into_a_suppressor() {
    let model = Backend::auto_with(&NoGpu).into_model();
    let mut s = Suppressor::new(model);
    let x = vec![0.0f32; 480];
    let mut y = vec![0.0f32; 480];
    s.process(&x, &mut y);
}

#[test]
fn auto_on_this_machine_names_what_runs() {
    let b = Backend::auto();
    for p in b.probes() {
        println!(
            "{}: {:?} per hop, accepted {}, error {:?}",
            p.adapter, p.per_hop, p.accepted, p.error
        );
    }
    println!("Backend::auto chose: {}", b.name());
    assert!(b.name() == "CPU" || b.name().starts_with("GPU: "));
    assert_eq!(
        b.name().strip_prefix("GPU: "),
        b.probes()
            .iter()
            .find(|p| p.accepted)
            .map(|p| p.adapter.as_str())
    );
}

/// A model that stops after its first hop and passes the input through from then on.
struct Dies {
    inner: Gtcrn,
    hops: usize,
}

impl Denoiser for Dies {
    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }
    fn frame_len(&self) -> usize {
        self.inner.frame_len()
    }
    fn latency(&self) -> Duration {
        self.inner.latency()
    }
    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        self.hops += 1;
        output.copy_from_slice(input);
    }
    fn reset(&mut self) {}
    fn failure(&mut self) -> Option<String> {
        (self.hops > 0).then(|| "device lost".to_string())
    }
}

struct DyingLookup;

impl GpuLookup for DyingLookup {
    fn candidates(&self) -> Vec<GpuCandidate> {
        vec![GpuCandidate {
            name: "Flaky Card".to_string(),
            kind: DeviceKind::Integrated,
            build: Arc::new(|| {
                Ok(Box::new(Dies {
                    inner: Gtcrn::new(),
                    hops: 0,
                }) as Box<dyn Denoiser>)
            }),
        }]
    }
}

#[test]
fn a_gpu_that_stops_during_the_warm_up_is_not_accepted() {
    let pick = DeviceChoice::Gpu {
        name: "Flaky Card".to_string(),
        kind: DeviceKind::Integrated,
    };
    let b = Backend::choose(&DyingLookup, &pick);
    assert_eq!(b.name(), "CPU");
    let why = b.fallback_reason().expect("a reason").to_string();
    assert!(
        why.contains("Flaky Card") && why.contains("device lost"),
        "{why}"
    );
    assert!(!b.probes()[0].accepted);
    let auto = Backend::auto_with(&DyingLookup);
    assert_eq!(auto.name(), "CPU");
}
