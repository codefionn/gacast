//! The noise suppression model for the microphone chain.
//!
//! [`DenoiseHost`] knows where the user wants the network to run ([`DeviceChoice`]) and
//! probes that choice once: it looks at the adapters, times the model, and caches how to
//! build it again. A call, or a change of the choice in a running call, takes a fresh model
//! from the cache without a second warm-up. Probes run one at a time and off every async and
//! UI thread. The host tells the UI what runs, which GPUs it can offer, and why a chosen GPU
//! is not the one running.
//!
//! [`DenoiseHost::stage`] hands out the model as the [`Denoise`] stage the chain in
//! gacast-media runs on its capture thread. A GPU that stops working mid-call is swapped for
//! the CPU model by the stage itself, and the host reports why.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

use gacast_core::{DenoiseDevice, Event, GpuDevice, GpuKind, Message};
use gacast_denoise::{
    Backend, BuildModel, Device, DeviceChoice, DeviceKind, Fallback, GpuCandidate, GpuLookup,
    Gtcrn, Suppressor, WgpuLookup,
};
use gacast_media::{Denoise, FRAME_SAMPLES, Retire};
use tokio::sync::mpsc::UnboundedSender;

use crate::bridge::Item;

/// What the stage tells its host when the GPU stops: the reason as the model gave it.
type Report = Box<dyn Fn(String) + Send>;

/// A [`Suppressor`] as a chain stage. The buffers are made once.
struct SuppressorStage {
    suppressor: Suppressor,
    input: [f32; FRAME_SAMPLES],
    output: [f32; FRAME_SAMPLES],
    report: Report,
    /// Where a failed model goes to be dropped, once the chain has taken the stage.
    retire: Option<Retire>,
}

impl SuppressorStage {
    fn new(model: Box<dyn gacast_denoise::Denoiser>, report: Report) -> Self {
        Self {
            suppressor: Suppressor::new(model),
            input: [0.0; FRAME_SAMPLES],
            output: [0.0; FRAME_SAMPLES],
            report,
            retire: None,
        }
    }
}

impl Denoise for SuppressorStage {
    fn process(&mut self, frame: &mut [i16]) {
        if frame.len() != FRAME_SAMPLES {
            return;
        }
        for (d, &s) in self.input.iter_mut().zip(frame.iter()) {
            *d = f32::from(s) / 32768.0;
        }
        self.suppressor.process(&self.input, &mut self.output);
        if let Some(why) = self.suppressor.failure() {
            // The rest of the call runs on the CPU. This allocates once, on the capture
            // thread, which the chain tolerates for a frame. The failed model owns the GPU
            // device, so it drops on the retire thread.
            let failed = std::mem::replace(
                &mut self.suppressor,
                Suppressor::new(Box::new(Gtcrn::new())),
            );
            match &self.retire {
                Some(r) => r.give(failed),
                None => drop(failed),
            }
            (self.report)(why);
        }
        for (d, &s) in frame.iter_mut().zip(self.output.iter()) {
            *d = (s * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
        }
    }

    fn reset(&mut self) {
        self.suppressor.reset();
    }

    fn attach(&mut self, retire: Retire) {
        self.retire = Some(retire);
    }
}

/// The outcome of one probe: how to build the model again, and what to tell the UI.
struct Cached {
    choice: DeviceChoice,
    device: Option<Device>,
    build: Option<Arc<BuildModel>>,
    fallback: Option<Fallback>,
    devices: Vec<Device>,
}

impl Cached {
    /// A model like the probed one, or the CPU one and the reason if the build fails now.
    fn model(&self) -> (Box<dyn gacast_denoise::Denoiser>, Option<Fallback>) {
        gacast_denoise::model_from(self.build.as_deref(), self.device.as_ref())
    }
}

/// A lookup that answers from one adapter listing, so a probe lists the adapters once.
struct Listed(Vec<GpuCandidate>);

impl GpuLookup for Listed {
    fn candidates(&self) -> Vec<GpuCandidate> {
        self.0.clone()
    }
}

pub(crate) struct DenoiseHost {
    queue: UnboundedSender<Item>,
    lookup: Arc<dyn GpuLookup + Send + Sync>,
    /// What the user wants.
    choice: Mutex<DeviceChoice>,
    /// The probe of one choice, until something invalidates it.
    cache: Mutex<Option<Arc<Cached>>>,
    /// Held for the length of a probe: never two at once.
    probing: tokio::sync::Mutex<()>,
    /// Counts the changes of `choice`, so a call that connected under an older one notices.
    generation: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The reason a chosen GPU is not running, as a message. The raw error text stays an argument.
fn fallback_message(why: &Fallback) -> Message {
    match why {
        Fallback::NotFound { name } => {
            Message::new("denoise.not_found").with("name", name.as_str())
        }
        Fallback::Unusable { name, error } => Message::new("denoise.unusable")
            .with("name", name.as_str())
            .with("error", error.as_str()),
        Fallback::TooSlow {
            name,
            per_hop_ms,
            limit_ms,
        } => Message::new("denoise.too_slow")
            .with("name", name.as_str())
            .with("per_hop", format!("{per_hop_ms:.1} ms"))
            .with("limit", format!("{limit_ms:.1} ms")),
    }
}

/// The end of "Noise suppression runs on ...": the CPU, or a GPU with its name and kind.
pub(crate) fn runs_on(device: Option<&Device>) -> Message {
    match device {
        None => Message::new("denoise.backend.cpu"),
        Some(d) => {
            let kind = match d.kind {
                DeviceKind::Integrated => "denoise.kind.integrated",
                DeviceKind::Discrete => "denoise.kind.dedicated",
                DeviceKind::Virtual => "denoise.kind.virtual",
                DeviceKind::Other | DeviceKind::Software => "denoise.kind.unknown",
            };
            Message::new("denoise.backend.gpu")
                .with("name", d.name.as_str())
                .with("kind", Message::new(kind))
        }
    }
}

pub(crate) fn to_choice(d: &DenoiseDevice) -> DeviceChoice {
    match d {
        DenoiseDevice::Automatic => DeviceChoice::Automatic,
        DenoiseDevice::Cpu => DeviceChoice::Cpu,
        DenoiseDevice::Gpu(g) => DeviceChoice::Gpu {
            name: g.name.clone(),
            kind: match g.kind {
                GpuKind::Integrated => DeviceKind::Integrated,
                GpuKind::Dedicated => DeviceKind::Discrete,
                GpuKind::Virtual => DeviceKind::Virtual,
                GpuKind::Other => DeviceKind::Other,
            },
        },
    }
}

fn to_gpu(d: &Device) -> GpuDevice {
    GpuDevice {
        name: d.name.clone(),
        kind: match d.kind {
            DeviceKind::Integrated => GpuKind::Integrated,
            DeviceKind::Discrete => GpuKind::Dedicated,
            DeviceKind::Virtual => GpuKind::Virtual,
            DeviceKind::Other | DeviceKind::Software => GpuKind::Other,
        },
    }
}

/// The choice as it is stored: `automatic`, `cpu` or `gpu:<kind>:<name>`.
pub(crate) fn encode(d: &DenoiseDevice) -> String {
    match d {
        DenoiseDevice::Automatic => "automatic".into(),
        DenoiseDevice::Cpu => "cpu".into(),
        DenoiseDevice::Gpu(g) => format!("gpu:{}:{}", g.kind.label(), g.name),
    }
}

/// The stored choice. Anything unreadable is Automatic.
pub(crate) fn decode(s: Option<&str>) -> DenoiseDevice {
    let Some(s) = s else {
        return DenoiseDevice::Automatic;
    };
    match s {
        "cpu" => DenoiseDevice::Cpu,
        _ => {
            let mut parts = s.splitn(3, ':');
            let (Some("gpu"), Some(kind), Some(name)) = (parts.next(), parts.next(), parts.next())
            else {
                return DenoiseDevice::Automatic;
            };
            let kind = match kind {
                "integrated" => GpuKind::Integrated,
                "dedicated" => GpuKind::Dedicated,
                "virtual" => GpuKind::Virtual,
                "other" => GpuKind::Other,
                _ => return DenoiseDevice::Automatic,
            };
            DenoiseDevice::Gpu(GpuDevice {
                name: name.to_string(),
                kind,
            })
        }
    }
}

impl DenoiseHost {
    pub(crate) fn new(queue: UnboundedSender<Item>) -> Arc<Self> {
        Self::with_lookup(queue, Arc::new(WgpuLookup))
    }

    /// A host that asks `lookup` which GPUs exist. Tests tell it what the machine has.
    pub(crate) fn with_lookup(
        queue: UnboundedSender<Item>,
        lookup: Arc<dyn GpuLookup + Send + Sync>,
    ) -> Arc<Self> {
        Arc::new(Self {
            queue,
            lookup,
            choice: Mutex::new(DeviceChoice::Automatic),
            cache: Mutex::new(None),
            probing: tokio::sync::Mutex::new(()),
            generation: AtomicU64::new(0),
        })
    }

    /// Sets where the user wants the model to run. Nothing is probed yet.
    pub(crate) fn set_choice(&self, choice: DeviceChoice) {
        *lock(&self.choice) = choice;
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    /// [`set_choice`](Self::set_choice), and `then` runs before any report of a probe can be
    /// sent. Reports are sent under the same lock only while their choice is the current one,
    /// so a report for the old choice never follows what `then` sends.
    pub(crate) fn set_choice_then(&self, choice: DeviceChoice, then: impl FnOnce()) {
        let mut current = lock(&self.choice);
        *current = choice;
        self.generation.fetch_add(1, Ordering::SeqCst);
        then();
    }

    /// Runs `send` if `choice` is still the current one, with the choice locked, so a change
    /// cannot slip in between the check and the send. A report for a choice that was replaced
    /// would overwrite what core knows about the new one.
    fn send_if_current(&self, choice: &DeviceChoice, send: impl FnOnce()) {
        let current = lock(&self.choice);
        if &*current == choice {
            send();
        }
    }

    /// How often the choice was set. A call that read it before a change must settle again.
    pub(crate) fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn current(&self) -> DeviceChoice {
        lock(&self.choice).clone()
    }

    fn cached_for(&self, choice: &DeviceChoice) -> Option<Arc<Cached>> {
        lock(&self.cache)
            .as_ref()
            .filter(|c| &c.choice == choice)
            .cloned()
    }

    /// Whether the current choice is probed, so a model can be built without a warm-up.
    pub(crate) fn is_ready(&self) -> bool {
        self.cached_for(&self.current()).is_some()
    }

    /// Probes the current choice in the background, unless it was probed. Reports the
    /// result to core, also when it was probed before: core may have missed that report,
    /// because a probe that ended after the choice moved away sends none.
    pub(crate) fn probe_in_background(self: &Arc<Self>) {
        let host = self.clone();
        tokio::spawn(async move {
            let _ = host.ready(true).await;
        });
    }

    /// The probe of the current choice, made now if there is none. Waits for a probe that
    /// is already running instead of starting a second one.
    ///
    /// With `report`, the result is sent to core even when it comes from the cache.
    async fn ready(self: &Arc<Self>, report: bool) -> Option<Arc<Cached>> {
        if let Some(c) = self.cached_for(&self.current()) {
            if report {
                self.send_if_current(&c.choice, || self.announce(&c));
            }
            return Some(c);
        }
        let _turn = self.probing.lock().await;
        // The probe we waited for may have been this very one, or the choice moved on.
        let want = self.current();
        if let Some(c) = self.cached_for(&want) {
            if report {
                self.send_if_current(&c.choice, || self.announce(&c));
            }
            return Some(c);
        }
        let host = self.clone();
        let choice = want.clone();
        let cached = tokio::task::spawn_blocking(move || {
            let listed = Listed(host.lookup.candidates());
            let devices = Backend::devices(&listed);
            let backend = Backend::choose(&listed, &choice);
            Arc::new(Cached {
                choice,
                device: backend.device().cloned(),
                build: backend.builder(),
                fallback: backend.fallback_reason().cloned(),
                devices,
            })
        })
        .await
        .ok()?;
        *lock(&self.cache) = Some(cached.clone());
        self.send_if_current(&want, || self.announce(&cached));
        Some(cached)
    }

    /// Tells core what runs, which GPUs exist and why the choice is not running.
    fn announce(&self, c: &Cached) {
        let name = runs_on(c.device.as_ref());
        tracing::info!("noise suppression runs on {}", name.describe());
        if let Some(why) = &c.fallback {
            tracing::warn!("noise suppression: {why}, using the CPU");
        }
        let send = |e| {
            let _ = self.queue.send(Item::Event(e));
        };
        send(Event::DenoiseDevices(
            c.devices.iter().map(to_gpu).collect(),
        ));
        send(Event::DenoiseFallback(
            c.fallback.as_ref().map(fallback_message),
        ));
        send(Event::DenoiseBackend(name));
    }

    /// A GPU stopped while a call ran. The call went on on the CPU: say so, and probe again
    /// the next time a model is needed, since the device may come back.
    fn gpu_stopped(&self, name: &str, why: &str) {
        tracing::warn!("noise suppression: {name} stopped working: {why}, using the CPU");
        *lock(&self.cache) = None;
        let _ = self
            .queue
            .send(Item::Event(Event::DenoiseBackend(runs_on(None))));
        let _ = self.queue.send(Item::Event(Event::DenoiseFallback(Some(
            Message::new("denoise.gpu_stopped")
                .with("name", name)
                .with("error", why),
        ))));
    }

    /// A model on the CPU, at once. For a call to start with while a probe runs.
    pub(crate) fn cpu_stage(&self) -> Box<dyn Denoise> {
        Box::new(SuppressorStage::new(
            Box::new(Gtcrn::new()),
            Box::new(|_| {}),
        ))
    }

    /// A noise suppression stage for the current choice. Probes first if the choice was not
    /// probed. `None` if the choice changed meanwhile: the change makes its own stage.
    pub(crate) async fn stage(self: &Arc<Self>) -> Option<Box<dyn Denoise>> {
        let cached = self.ready(false).await?;
        if self.current() != cached.choice {
            return None;
        }
        let c = cached.clone();
        let (model, failed) = tokio::task::spawn_blocking(move || c.model()).await.ok()?;
        // A slow GPU build can outlast a newer pick, whose own stage may be installed already.
        if self.current() != cached.choice {
            return None;
        }
        if let Some(why) = &failed {
            *lock(&self.cache) = None;
            tracing::warn!("noise suppression: {why}, using the CPU");
            self.send_if_current(&cached.choice, || {
                let _ = self
                    .queue
                    .send(Item::Event(Event::DenoiseBackend(runs_on(None))));
                let _ =
                    self.queue
                        .send(Item::Event(Event::DenoiseFallback(Some(fallback_message(
                            why,
                        )))));
            });
        }
        // A build that fell back to the CPU was reported above and has nothing to report
        // later.
        let report: Report = match cached.device.clone() {
            Some(d) if failed.is_none() => {
                let host = self.clone();
                Box::new(move |why| host.gpu_stopped(&d.name, &why))
            }
            _ => Box::new(|_| {}),
        };
        Some(Box::new(SuppressorStage::new(model, report)))
    }
}

/// Fake GPUs for tests: nothing here opens a real adapter.
#[cfg(test)]
pub(crate) mod testing {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use gacast_denoise::{Denoiser, Error};

    use super::*;

    /// Passes audio through, and says "device lost" once `die_after` hops are done.
    pub(crate) struct Fake {
        pub hops: usize,
        pub die_after: Option<usize>,
        failure: Option<String>,
        /// Told the name of the thread this model drops on.
        pub dropped_on: Option<std::sync::mpsc::Sender<Option<String>>>,
    }

    impl Fake {
        pub(crate) fn new(die_after: Option<usize>) -> Self {
            Self {
                hops: 0,
                die_after,
                failure: None,
                dropped_on: None,
            }
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            if let Some(tx) = &self.dropped_on {
                let _ = tx.send(std::thread::current().name().map(str::to_owned));
            }
        }
    }

    impl Denoiser for Fake {
        fn sample_rate(&self) -> u32 {
            16_000
        }
        fn frame_len(&self) -> usize {
            256
        }
        fn latency(&self) -> Duration {
            Duration::ZERO
        }
        fn process(&mut self, input: &[f32], output: &mut [f32]) {
            output.copy_from_slice(input);
            self.hops += 1;
            if self.die_after.is_some_and(|n| self.hops > n) && self.failure.is_none() {
                self.failure = Some("device lost".into());
            }
        }
        fn reset(&mut self) {
            // The probe times the model and resets it; the count of hops it
            // may live starts again after that.
            self.hops = 0;
            self.failure = None;
        }
        fn failure(&mut self) -> Option<String> {
            self.failure.take()
        }
    }

    /// The adapters a machine "has". Counts how often it was asked, and takes its time.
    pub(crate) struct FakeGpus {
        pub gpus: Vec<(&'static str, DeviceKind, Option<usize>)>,
        pub asked: Arc<AtomicUsize>,
        pub delay: Duration,
    }

    impl FakeGpus {
        pub(crate) fn new(gpus: Vec<(&'static str, DeviceKind, Option<usize>)>) -> Self {
            Self {
                gpus,
                asked: Arc::new(AtomicUsize::new(0)),
                delay: Duration::ZERO,
            }
        }
    }

    impl GpuLookup for FakeGpus {
        fn candidates(&self) -> Vec<GpuCandidate> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(self.delay);
            self.gpus
                .iter()
                .map(|&(name, kind, die_after)| GpuCandidate {
                    name: name.to_string(),
                    kind,
                    build: Arc::new(
                        move || Ok(Box::new(Fake::new(die_after)) as Box<dyn Denoiser>),
                    ),
                })
                .collect()
        }
    }

    /// A lookup whose adapters cannot be built any more.
    pub(crate) struct Broken;

    impl GpuLookup for Broken {
        fn candidates(&self) -> Vec<GpuCandidate> {
            vec![GpuCandidate {
                name: "Gone Card".into(),
                kind: DeviceKind::Discrete,
                build: Arc::new(|| Err(Error::Gpu("device lost".into()))),
            }]
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use tokio::sync::mpsc::UnboundedReceiver;

    use super::testing::*;
    use super::*;

    fn host(
        lookup: impl GpuLookup + Send + Sync + 'static,
    ) -> (Arc<DenoiseHost>, UnboundedReceiver<Item>) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        (DenoiseHost::with_lookup(tx, Arc::new(lookup)), rx)
    }

    fn events(rx: &mut UnboundedReceiver<Item>) -> Vec<Event> {
        let mut out = Vec::new();
        while let Ok(Item::Event(e)) = rx.try_recv() {
            out.push(e);
        }
        out
    }

    fn pick(name: &str, kind: GpuKind) -> DenoiseDevice {
        DenoiseDevice::Gpu(GpuDevice {
            name: name.into(),
            kind,
        })
    }

    fn two_gpus() -> FakeGpus {
        FakeGpus::new(vec![
            ("Big Radeon", DeviceKind::Discrete, None),
            ("Intel Arc", DeviceKind::Integrated, None),
        ])
    }

    #[test]
    fn the_stored_choice_survives_a_round_trip() {
        for d in [
            DenoiseDevice::Automatic,
            DenoiseDevice::Cpu,
            pick("Intel(R) Arc(tm) B580: rev 2", GpuKind::Integrated),
            pick("AMD Radeon 780M", GpuKind::Dedicated),
        ] {
            assert_eq!(decode(Some(&encode(&d))), d);
        }
        assert_eq!(decode(None), DenoiseDevice::Automatic);
        assert_eq!(decode(Some("nonsense")), DenoiseDevice::Automatic);
        assert_eq!(decode(Some("gpu:cube:X")), DenoiseDevice::Automatic);
    }

    fn cpu() -> Message {
        Message::new("denoise.backend.cpu")
    }

    fn gpu(name: &str, kind: &str) -> Message {
        let kind = match kind {
            "integrated" => "denoise.kind.integrated",
            _ => "denoise.kind.dedicated",
        };
        Message::new("denoise.backend.gpu")
            .with("name", name)
            .with("kind", Message::new(kind))
    }

    #[test]
    fn the_words_for_what_runs() {
        assert_eq!(runs_on(None), Message::new("denoise.backend.cpu"));
        let d = Device {
            name: "Intel Arc B580".into(),
            kind: DeviceKind::Integrated,
        };
        assert_eq!(runs_on(Some(&d)), gpu("Intel Arc B580", "integrated"));
        let d = Device {
            kind: DeviceKind::Discrete,
            ..d
        };
        assert_eq!(runs_on(Some(&d)), gpu("Intel Arc B580", "dedicated"));
    }

    #[tokio::test]
    async fn automatic_runs_on_the_integrated_gpu_and_the_ui_hears_about_it() {
        let (host, mut rx) = host(two_gpus());
        assert!(host.stage().await.is_some());
        let ev = events(&mut rx);
        assert!(ev.contains(&Event::DenoiseBackend(gpu("Intel Arc", "integrated"))));
        assert!(ev.contains(&Event::DenoiseFallback(None)));
        let listed = ev
            .iter()
            .find_map(|e| match e {
                Event::DenoiseDevices(d) => Some(d.clone()),
                _ => None,
            })
            .unwrap();
        let names: Vec<_> = listed.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["Intel Arc", "Big Radeon"]);
    }

    #[tokio::test]
    async fn a_choice_is_probed_once_even_when_calls_ask_at_the_same_time() {
        let mut gpus = two_gpus();
        gpus.delay = Duration::from_millis(150);
        let asked = gpus.asked.clone();
        let (host, _rx) = host(gpus);
        let mut all = Vec::new();
        for _ in 0..6 {
            let h = host.clone();
            all.push(tokio::spawn(async move { h.stage().await.is_some() }));
        }
        for t in all {
            assert!(t.await.unwrap());
        }
        assert_eq!(asked.load(Ordering::SeqCst), 1, "two probes ran");
        // Another call takes a fresh model from the cache without probing again.
        assert!(host.is_ready());
        assert!(host.stage().await.is_some());
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        // A new choice is a new probe.
        host.set_choice(DeviceChoice::Cpu);
        assert!(!host.is_ready());
        assert!(host.stage().await.is_some());
        assert_eq!(asked.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_missing_gpu_runs_on_the_cpu_and_the_reason_is_sent() {
        let (host, mut rx) = host(two_gpus());
        host.set_choice(to_choice(&pick("Gone Card", GpuKind::Dedicated)));
        assert!(host.stage().await.is_some());
        let ev = events(&mut rx);
        assert!(ev.contains(&Event::DenoiseBackend(cpu())));
        assert!(ev.contains(&Event::DenoiseFallback(Some(
            Message::new("denoise.not_found").with("name", "Gone Card")
        ))));
    }

    fn marker() -> Event {
        Event::DenoiseFallback(Some(Message::new("marker")))
    }

    /// A probe that ends after the choice moved away reports nothing, but it replaces the
    /// cached probe of the choice the user moved back to. The load of that account then
    /// finds its probe cached: it must still report it, or core never learns why the choice
    /// does not run.
    #[tokio::test]
    async fn a_cached_probe_is_reported_when_the_choice_comes_back_to_it() {
        let mut gpus = two_gpus();
        gpus.delay = Duration::from_millis(150);
        let (host, mut rx) = host(gpus);
        let gone = to_choice(&pick("Gone Card", GpuKind::Dedicated));
        // The probe of the missing card is cached and reported.
        host.set_choice(gone.clone());
        host.probe_in_background();
        tokio::time::sleep(Duration::from_millis(600)).await;
        events(&mut rx);
        // A probe of the CPU is under way when the choice goes back to the card.
        host.set_choice(DeviceChoice::Cpu);
        host.probe_in_background();
        tokio::time::sleep(Duration::from_millis(50)).await;
        host.set_choice_then(gone, || {
            let _ = host.queue.send(Item::Event(marker()));
        });
        host.probe_in_background();
        tokio::time::sleep(Duration::from_millis(600)).await;
        let ev = events(&mut rx);
        assert!(
            ev.contains(&Event::DenoiseFallback(Some(
                Message::new("denoise.not_found").with("name", "Gone Card")
            ))),
            "{ev:?}"
        );
    }

    #[tokio::test]
    async fn a_probe_that_ends_after_the_choice_moved_reports_nothing() {
        let mut gpus = two_gpus();
        gpus.delay = Duration::from_millis(150);
        let (host, mut rx) = host(gpus);
        let probing = {
            let host = host.clone();
            tokio::spawn(async move { host.stage().await })
        };
        // The probe of Automatic is under way. The account switch moves the choice.
        tokio::time::sleep(Duration::from_millis(50)).await;
        host.set_choice_then(DeviceChoice::Cpu, || {
            let _ = host.queue.send(Item::Event(marker()));
        });
        assert!(probing.await.unwrap().is_none());
        assert_eq!(
            events(&mut rx),
            [marker()],
            "a stale report followed the reset"
        );
    }

    #[tokio::test]
    async fn a_gpu_that_fails_to_build_runs_on_the_cpu_with_the_error() {
        let (host, mut rx) = host(Broken);
        host.set_choice(to_choice(&pick("Gone Card", GpuKind::Dedicated)));
        assert!(host.stage().await.is_some());
        let ev = events(&mut rx);
        assert!(
            ev.contains(&Event::DenoiseFallback(Some(
                Message::new("denoise.unusable")
                    .with("name", "Gone Card")
                    .with("error", "GPU setup failed: device lost")
            )))
        );
        assert!(ev.contains(&Event::DenoiseBackend(cpu())));
    }

    #[tokio::test]
    async fn a_gpu_that_stops_mid_call_hands_over_to_the_cpu_and_says_why() {
        let gpus = FakeGpus::new(vec![("Flaky Card", DeviceKind::Integrated, Some(5))]);
        let (host, mut rx) = host(gpus);
        let mut stage = host.stage().await.unwrap();
        let backend = gpu("Flaky Card", "integrated");
        assert!(events(&mut rx).contains(&Event::DenoiseBackend(backend)));
        // 10 ms frames: the model's 16 ms hops fail around frame 10. Nothing panics, and
        // the audio keeps coming.
        let mut frame = [1000i16; FRAME_SAMPLES];
        for _ in 0..60 {
            stage.process(&mut frame);
        }
        let ev = events(&mut rx);
        assert!(ev.contains(&Event::DenoiseBackend(cpu())), "{ev:?}");
        assert!(
            ev.contains(&Event::DenoiseFallback(Some(
                Message::new("denoise.gpu_stopped")
                    .with("name", "Flaky Card")
                    .with("error", "device lost")
            )))
        );
        // It tells once, and the next model is probed again.
        for _ in 0..60 {
            stage.process(&mut frame);
        }
        assert!(events(&mut rx).is_empty());
        assert!(!host.is_ready());
    }

    #[test]
    fn a_failed_gpu_model_is_dropped_off_the_capture_thread() {
        use gacast_media::{AudioSource, FarEnd, MicChain, MicControls, SilenceSource};

        let (tx, rx) = std::sync::mpsc::channel();
        let mut fake = Fake::new(Some(5));
        fake.dropped_on = Some(tx);
        let stage = SuppressorStage::new(Box::new(fake), Box::new(|_| {}));
        let controls = MicControls::new(true, false, false);
        let mut chain = MicChain::new(Box::new(SilenceSource), FarEnd::new(), controls.clone());
        controls.install_denoiser(Box::new(stage));
        let mut frame = [1000i16; FRAME_SAMPLES];
        for _ in 0..60 {
            chain.read(&mut frame);
        }
        let dropped = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("the failed model is dropped");
        assert_eq!(dropped.as_deref(), Some("gacast-mic-retire"));
    }
}
