//! Camera, screen sharing and the QR scanner: what the app asks of the platform, and where the
//! pictures go.
//!
//! [`VideoBackend`] is to video what [`crate::AudioBackend`] is to audio. The default asks the
//! OS through gacast-platform, and tests plug in synthetic pictures. Opening a camera or a
//! screen can block while the OS asks the user, so the app only calls it off the UI thread.
//!
//! Pictures reach the UI through [`VideoFrames`], a registry of [`FrameSlot`]s. A slot only
//! keeps the newest frame, so a UI that draws slower than the camera drops frames and never
//! queues them, and nothing copies a frame on the UI thread: the slot hands out the same
//! `Arc<[u8]>` the capture thread made.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use gacast_core::{Command, Event, Message, PendingOp, QrPurpose};
use gacast_media::{FrameSlot, VideoFrame, VideoSource, qr};
use gacast_platform::{
    CameraBackend, CameraInfo, CaptureError, CaptureErrorKind, ScreenBackend, ScreenSourceInfo,
    SystemCamera, SystemScreen,
};
pub use gacast_rtc::VideoKind;
use tokio::{sync::mpsc::UnboundedSender, task::JoinHandle};

use crate::bridge::Item;

/// Where the camera and the screen come from.
pub trait VideoBackend: Send + Sync + 'static {
    /// The cameras that exist. May block.
    fn cameras(&self) -> Vec<CameraInfo>;

    /// What gacast's own picker should offer for a screen share. `None` means the OS asks the
    /// user itself when [`VideoBackend::open_screen`] runs. May block.
    fn screen_sources(&self) -> Option<Vec<ScreenSourceInfo>>;

    /// Starts the camera `id`, an entry of [`VideoBackend::cameras`]. Dropping the source
    /// stops it.
    ///
    /// # Errors
    ///
    /// If the camera is missing, busy, or the user or the OS refused access.
    fn open_camera(&self, id: &str) -> Result<Box<dyn VideoSource>, CaptureError>;

    /// Starts sharing `choice` (an entry of [`VideoBackend::screen_sources`]), or whatever the OS
    /// lets the user pick for `None`. Dropping the source stops it.
    ///
    /// # Errors
    ///
    /// If access was refused, the user cancelled, or the source is gone.
    fn open_screen(&self, choice: Option<&str>) -> Result<Box<dyn VideoSource>, CaptureError>;
}

/// A [`VideoBackend`] made of a camera backend and a screen backend from gacast-platform.
pub struct PlatformVideo {
    camera: Box<dyn CameraBackend>,
    screen: Box<dyn ScreenBackend>,
}

impl PlatformVideo {
    pub fn new(camera: impl CameraBackend + 'static, screen: impl ScreenBackend + 'static) -> Self {
        Self {
            camera: Box::new(camera),
            screen: Box::new(screen),
        }
    }

    /// The cameras and screens of this machine.
    pub fn system() -> Self {
        // libwebrtc's PipeWire stubs take over the pipewire crate's calls; let it load
        // the library before the first capture.
        gacast_platform::set_pipewire_preinit(gacast_rtc::load_pipewire);
        Self::new(SystemCamera, SystemScreen)
    }
}

impl VideoBackend for PlatformVideo {
    fn cameras(&self) -> Vec<CameraInfo> {
        self.camera.list()
    }

    fn screen_sources(&self) -> Option<Vec<ScreenSourceInfo>> {
        self.screen.sources()
    }

    fn open_camera(&self, id: &str) -> Result<Box<dyn VideoSource>, CaptureError> {
        self.camera.open(id)
    }

    fn open_screen(&self, choice: Option<&str>) -> Result<Box<dyn VideoSource>, CaptureError> {
        self.screen.open(choice)
    }
}

/// The message for a camera that would not open. The capture backend's own text rides along as
/// the `error` argument.
pub(crate) fn camera_error(e: &CaptureError) -> Message {
    tracing::warn!("camera did not open ({:?}): {e}", e.kind());
    match e.kind() {
        CaptureErrorKind::NoPermission => Message::with_error("video.camera_refused", e),
        CaptureErrorKind::Cancelled => Message::new("video.camera_cancelled"),
        CaptureErrorKind::Unavailable => Message::new("video.camera_none"),
        CaptureErrorKind::Other => Message::with_error("video.camera_failed", e),
    }
}

/// The message for a screen share that would not start.
pub(crate) fn screen_error(e: &CaptureError) -> Message {
    tracing::warn!("screen capture did not start ({:?}): {e}", e.kind());
    match e.kind() {
        CaptureErrorKind::NoPermission => Message::new("video.screen_refused"),
        CaptureErrorKind::Cancelled => Message::new("video.screen_cancelled"),
        CaptureErrorKind::Unavailable => Message::new("video.screen_unavailable"),
        CaptureErrorKind::Other => Message::with_error("video.screen_failed", e),
    }
}

#[derive(Default)]
struct Registry {
    /// Remote video by user id, device id and kind.
    remote: HashMap<(String, String, VideoKind), FrameSlot>,
    own: HashMap<VideoKind, FrameSlot>,
    scanner: Option<FrameSlot>,
    preview: Option<FrameSlot>,
    /// The pictures of videos in the timeline that the player has ready, by media id.
    clips: HashMap<gacast_core::MediaId, FrameSlot>,
}

/// The pictures of the running app, for the UI to draw. Clones share one registry.
#[derive(Clone, Default)]
pub struct VideoFrames {
    inner: Arc<Mutex<Registry>>,
}

impl VideoFrames {
    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The picture of `user`'s `device` in the active call. `None` until it arrives and after
    /// it ends. Look again when `ParticipantVideo` says the track came or went, since a new
    /// track has a new slot.
    pub fn participant(&self, user: &str, device: &str, kind: VideoKind) -> Option<FrameSlot> {
        self.lock()
            .remote
            .get(&(user.to_owned(), device.to_owned(), kind))
            .cloned()
    }

    /// What we send of our own camera or screen, for a preview. Not mirrored.
    pub fn own(&self, kind: VideoKind) -> Option<FrameSlot> {
        self.lock().own.get(&kind).cloned()
    }

    /// What the QR scanner's camera sees, while it runs.
    pub fn scanner(&self) -> Option<FrameSlot> {
        self.lock().scanner.clone()
    }

    /// What the camera preview of Profile sees, while it runs.
    pub fn preview(&self) -> Option<FrameSlot> {
        self.lock().preview.clone()
    }

    pub(crate) fn set_remote(&self, user: &str, device: &str, kind: VideoKind, slot: FrameSlot) {
        self.lock()
            .remote
            .insert((user.to_owned(), device.to_owned(), kind), slot);
    }

    pub(crate) fn remove_remote(&self, user: &str, device: &str, kind: VideoKind) {
        self.lock()
            .remote
            .remove(&(user.to_owned(), device.to_owned(), kind));
    }

    pub(crate) fn clear_remote(&self) {
        self.lock().remote.clear();
    }

    pub(crate) fn set_own(&self, kind: VideoKind, slot: Option<FrameSlot>) {
        let mut g = self.lock();
        match slot {
            Some(slot) => g.own.insert(kind, slot),
            None => g.own.remove(&kind),
        };
    }

    pub(crate) fn set_scanner(&self, slot: Option<FrameSlot>) {
        self.lock().scanner = slot;
    }

    pub(crate) fn set_preview(&self, slot: Option<FrameSlot>) {
        self.lock().preview = slot;
    }

    /// The picture of the timeline video `media`: its first frame until it plays, then the
    /// frame that is due. `None` until the player has the film ready.
    pub fn clip(&self, media: &gacast_core::MediaId) -> Option<FrameSlot> {
        self.lock().clips.get(media).cloned()
    }

    pub(crate) fn set_clip(&self, media: &gacast_core::MediaId, slot: FrameSlot) {
        self.lock().clips.insert(media.clone(), slot);
    }

    pub(crate) fn remove_clip(&self, media: &gacast_core::MediaId) {
        self.lock().clips.remove(media);
    }
}

impl VideoFrames {
    fn slot_of(&self, spot: &gacast_ui::PictureSpot) -> Option<FrameSlot> {
        use gacast_ui::{PictureKind, PictureSpot};
        let kind = |k: &PictureKind| match k {
            PictureKind::Camera => VideoKind::Camera,
            PictureKind::Screen => VideoKind::Screen,
        };
        match spot {
            PictureSpot::Participant {
                user,
                device,
                kind: k,
            } => self.participant(user, device, kind(k)),
            PictureSpot::Own(k) => self.own(kind(k)),
            PictureSpot::Scanner => self.scanner(),
            PictureSpot::Preview => self.preview(),
            PictureSpot::Clip(media) => self.clip(media),
        }
    }
}

/// The UI draws straight from the slots. A picture it reads is the `Arc<[u8]>` the capture
/// thread made, and it reads one only when the slot's revision moved.
impl gacast_ui::Pictures for VideoFrames {
    fn revision(&self, spot: &gacast_ui::PictureSpot) -> u64 {
        self.slot_of(spot).map_or(0, |slot| slot.revision())
    }

    fn picture(&self, spot: &gacast_ui::PictureSpot) -> Option<gacast_ui::Picture> {
        self.slot_of(spot)?
            .latest()
            .map(|frame| gacast_ui::Picture {
                width: frame.width,
                height: frame.height,
                pixels: frame.data,
            })
    }
}

/// One open camera that the preview, the call and the scanner all read. The device is opened
/// once. A pump task polls it and hands every frame to each [`CameraFeed`]; the camera is
/// released when the last feed is dropped.
pub(crate) struct SharedCamera {
    /// The backend's id of the device this opened, so two choices that name the same device
    /// (no choice and the first camera's name) share it.
    id: String,
    hub: Arc<Hub>,
    task: JoinHandle<()>,
}

#[derive(Default)]
struct Hub {
    feeds: Mutex<Vec<(u64, FrameSlot)>>,
    last: Mutex<Option<VideoFrame>>,
    next: AtomicU64,
    ended: Mutex<Option<String>>,
}

impl Hub {
    fn feeds(&self) -> MutexGuard<'_, Vec<(u64, FrameSlot)>> {
        self.feeds.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for SharedCamera {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl SharedCamera {
    fn start(id: String, source: Box<dyn VideoSource>) -> Arc<Self> {
        let hub = Arc::new(Hub::default());
        let pump = hub.clone();
        let task = tokio::spawn(async move {
            let mut source = source;
            let mut tick = tokio::time::interval(Duration::from_millis(10));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                match source.poll() {
                    Some(frame) => {
                        *pump.last.lock().unwrap_or_else(|e| e.into_inner()) = Some(frame.clone());
                        for (_, slot) in pump.feeds().iter() {
                            slot.push(frame.clone());
                        }
                    }
                    None => {
                        if let Some(reason) = source.ended() {
                            tracing::warn!("camera capture ended: {reason}");
                            *pump.ended.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some(reason.clone());
                            for (_, slot) in pump.feeds().iter() {
                                slot.close(reason.clone());
                            }
                            return;
                        }
                    }
                }
            }
        });
        Arc::new(Self { id, hub, task })
    }

    /// Whether the camera ended on its own, so a new open is needed.
    fn is_over(&self) -> bool {
        self.hub
            .ended
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    /// A new reader of this camera. It starts with the newest frame, if there is one.
    fn feed(self: &Arc<Self>) -> CameraFeed {
        let slot = FrameSlot::new();
        if let Some(frame) = self
            .hub
            .last
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            slot.push(frame);
        }
        if let Some(reason) = self
            .hub
            .ended
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            slot.close(reason);
        }
        let id = self.hub.next.fetch_add(1, Ordering::SeqCst);
        self.hub.feeds().push((id, slot.clone()));
        CameraFeed {
            slot,
            id,
            camera: self.clone(),
        }
    }
}

/// One reader of a [`SharedCamera`]. Dropping it leaves the others running. The camera closes
/// with the last one.
pub(crate) struct CameraFeed {
    slot: FrameSlot,
    id: u64,
    camera: Arc<SharedCamera>,
}

impl VideoSource for CameraFeed {
    fn poll(&mut self) -> Option<VideoFrame> {
        self.slot.take()
    }

    fn ended(&self) -> Option<String> {
        self.slot.closed()
    }
}

impl Drop for CameraFeed {
    fn drop(&mut self) {
        let id = self.id;
        self.camera.hub.feeds().retain(|(i, _)| *i != id);
    }
}

/// A running camera preview. Dropping it stops the task and releases the camera.
pub(crate) struct Preview {
    task: JoinHandle<()>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Preview {
    /// Reads `source` on a task of its own and keeps the newest frame in `slot`.
    pub(crate) fn start(source: Box<dyn VideoSource>, slot: FrameSlot) -> Self {
        let task = tokio::spawn(async move {
            let mut source = source;
            let mut tick = tokio::time::interval(Duration::from_millis(30));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                match source.poll() {
                    Some(frame) => slot.push(frame),
                    None => {
                        if let Some(reason) = source.ended() {
                            slot.close(reason);
                            return;
                        }
                    }
                }
            }
        });
        Self { task }
    }
}

/// A source that also keeps the newest frame in a slot, so a preview can show what is sent.
pub(crate) struct Tee {
    inner: Box<dyn VideoSource>,
    slot: FrameSlot,
}

impl Tee {
    pub(crate) fn new(inner: Box<dyn VideoSource>, slot: FrameSlot) -> Self {
        Self { inner, slot }
    }
}

impl VideoSource for Tee {
    fn poll(&mut self) -> Option<VideoFrame> {
        let frame = self.inner.poll()?;
        self.slot.push(frame.clone());
        Some(frame)
    }

    fn ended(&self) -> Option<String> {
        self.inner.ended()
    }
}

impl Drop for Tee {
    fn drop(&mut self) {
        self.slot.close("capture stopped");
    }
}

/// How often the scanner looks at the camera. QR decoding is the costly part, so it runs less
/// often than the camera makes frames.
const SCAN_EVERY: Duration = Duration::from_millis(150);

/// A code that was just handed over is not handed over again for this long, so a wrong code
/// held in front of the camera does not repeat its error.
const SAME_CODE_PAUSE: Duration = Duration::from_secs(3);

/// A running scanner. Dropping it stops the task and releases the camera.
pub(crate) struct Scanner {
    task: JoinHandle<()>,
}

impl Drop for Scanner {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Scanner {
    /// Reads `source` on a task of its own: every frame goes to `slot` for the view, and every
    /// `SCAN_EVERY` one is searched for a QR code, on a blocking thread. A code found goes to
    /// `found`.
    pub(crate) fn start(
        source: Box<dyn VideoSource>,
        slot: FrameSlot,
        found: impl Fn(Vec<u8>) + Send + Sync + 'static,
    ) -> Self {
        let found = Arc::new(found);
        let task = tokio::spawn(async move {
            let mut source = source;
            let mut tick = tokio::time::interval(Duration::from_millis(30));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut last_scan = Instant::now()
                .checked_sub(SCAN_EVERY)
                .unwrap_or_else(Instant::now);
            let mut last_code: Option<(Vec<u8>, Instant)> = None;
            let mut scanning: Option<JoinHandle<Option<Vec<u8>>>> = None;
            loop {
                tick.tick().await;
                if let Some(job) = scanning.as_mut()
                    && job.is_finished()
                {
                    let code = scanning.take();
                    if let Some(Ok(Some(code))) = match code {
                        Some(job) => Some(job.await),
                        None => None,
                    } {
                        let repeat = last_code
                            .as_ref()
                            .is_some_and(|(c, at)| *c == code && at.elapsed() < SAME_CODE_PAUSE);
                        if !repeat {
                            last_code = Some((code.clone(), Instant::now()));
                            found(code);
                        }
                    }
                }
                let Some(frame) = source.poll() else {
                    if let Some(reason) = source.ended() {
                        slot.close(reason);
                        return;
                    }
                    continue;
                };
                slot.push(frame.clone());
                if scanning.is_none() && last_scan.elapsed() >= SCAN_EVERY {
                    last_scan = Instant::now();
                    scanning = Some(tokio::task::spawn_blocking(move || qr::scan(&frame)));
                }
            }
        });
        Self { task }
    }
}

/// The app's video state: the backend, the pictures, the camera choice and the scanner.
pub(crate) struct Video {
    backend: Arc<dyn VideoBackend>,
    frames: VideoFrames,
    queue: UnboundedSender<Item>,
    /// The camera's name, as chosen in the settings. `None` is the first camera.
    camera: Mutex<Option<String>>,
    scanner: Mutex<Option<Scanner>>,
    /// Bumped by every stop and start of the scanner, so a camera that finishes opening after
    /// a stop knows it is no longer wanted.
    scan_generation: AtomicU64,
    /// What the running (or opening) scan is for, so a camera switch can restart it.
    scan_purpose: Mutex<Option<QrPurpose>>,
    preview: Mutex<Option<Preview>>,
    /// Like `scan_generation`, for the preview.
    preview_generation: AtomicU64,
    /// Whether the preview is wanted, so a camera switch can restart it.
    preview_wanted: Mutex<bool>,
    /// The camera that is open, if any. Weak: the readers keep it alive.
    shared: Mutex<std::sync::Weak<SharedCamera>>,
    /// Serializes opens, so two askers at once share one open.
    opening: tokio::sync::Mutex<()>,
    /// Whether the cameras were listed already, so a changed choice can be sent again.
    listed: AtomicBool,
}

impl Video {
    pub(crate) fn new(backend: Arc<dyn VideoBackend>, queue: UnboundedSender<Item>) -> Arc<Self> {
        Arc::new(Self {
            backend,
            frames: VideoFrames::default(),
            queue,
            camera: Mutex::new(None),
            scanner: Mutex::new(None),
            scan_generation: AtomicU64::new(0),
            scan_purpose: Mutex::new(None),
            preview: Mutex::new(None),
            preview_generation: AtomicU64::new(0),
            preview_wanted: Mutex::new(false),
            shared: Mutex::new(std::sync::Weak::new()),
            opening: tokio::sync::Mutex::new(()),
            listed: AtomicBool::new(false),
        })
    }

    pub(crate) fn frames(&self) -> &VideoFrames {
        &self.frames
    }

    pub(crate) fn set_camera_choice(&self, name: Option<String>) {
        *self.camera.lock().unwrap_or_else(|e| e.into_inner()) = name;
    }

    fn camera_choice(&self) -> Option<String> {
        self.camera
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The names of the cameras. Off the caller's thread. Listing never asks for permission,
    /// but it still waits until it is needed: see [`Video::publish_cameras`].
    pub(crate) async fn camera_names(&self) -> Vec<String> {
        let backend = self.backend.clone();
        tokio::task::spawn_blocking(move || backend.cameras())
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|c| c.name)
            .collect()
    }

    /// Lists the cameras and tells core, with the choice if that camera still exists. Called
    /// when Profile opens, when the camera is turned on and when a scan starts, never at
    /// sign-in.
    pub(crate) async fn publish_cameras(&self) {
        let cameras = self.camera_names().await;
        self.listed.store(true, Ordering::SeqCst);
        let camera = self.camera_choice().filter(|n| cameras.contains(n));
        let _ = self.queue.send(Item::Event(Event::VideoDevices(
            gacast_core::VideoSettings { cameras, camera },
        )));
    }

    /// Like [`Video::publish_cameras`], on a task of its own.
    pub(crate) fn refresh(self: &Arc<Self>) {
        let video = self.clone();
        tokio::spawn(async move { video.publish_cameras().await });
    }

    /// Lists again only if the cameras were listed before, for a new account's choice.
    pub(crate) fn refresh_if_listed(self: &Arc<Self>) {
        if self.listed.load(Ordering::SeqCst) {
            self.refresh();
        }
    }

    /// A reader of the chosen camera, or of the first one. The device opens once: while it is
    /// open for the same device, the preview, the call and the scanner all read that one. A
    /// choice that no longer exists falls back to the first camera. Off the caller's thread.
    pub(crate) async fn open_camera(&self) -> Result<Box<dyn VideoSource>, Message> {
        let _opening = self.opening.lock().await;
        let choice = self.camera_choice();
        // Listing never prompts. The choice resolves to a device id first, because "no choice"
        // and the first camera's name are the same device.
        let backend = self.backend.clone();
        let id = tokio::task::spawn_blocking(move || {
            let cameras = backend.cameras();
            choice
                .and_then(|name| cameras.iter().find(|c| c.name == name))
                .or_else(|| cameras.first())
                .map(|c| c.id.clone())
        })
        .await
        .map_err(|e| {
            tracing::warn!("camera: listing the cameras failed: {e}");
            Message::with_error("video.camera_failed", e)
        })?;
        let id = id.ok_or_else(|| {
            tracing::warn!("camera did not open (Unavailable): no camera was listed");
            Message::new("video.camera_none")
        })?;
        let open = self
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .upgrade()
            .filter(|c| c.id == id && !c.is_over());
        if let Some(camera) = open {
            return Ok(Box::new(camera.feed()));
        }
        let backend = self.backend.clone();
        let device = id.clone();
        let source = tokio::task::spawn_blocking(move || {
            backend.open_camera(&device).map_err(|e| camera_error(&e))
        })
        .await
        .map_err(|e| {
            tracing::warn!("camera: the open task failed: {e}");
            Message::with_error("video.camera_failed", e)
        })??;
        let camera = SharedCamera::start(id, source);
        *self.shared.lock().unwrap_or_else(|e| e.into_inner()) = Arc::downgrade(&camera);
        Ok(Box::new(camera.feed()))
    }

    pub(crate) async fn screen_sources(&self) -> Option<Vec<ScreenSourceInfo>> {
        let backend = self.backend.clone();
        tokio::task::spawn_blocking(move || backend.screen_sources())
            .await
            .ok()
            .flatten()
    }

    pub(crate) async fn open_screen(
        &self,
        choice: Option<String>,
    ) -> Result<Box<dyn VideoSource>, CaptureError> {
        let backend = self.backend.clone();
        tokio::task::spawn_blocking(move || backend.open_screen(choice.as_deref()))
            .await
            .map_err(|e| {
                tracing::warn!("screen capture: the open task failed: {e}");
                CaptureError::new(CaptureErrorKind::Other, e.to_string())
            })?
    }

    /// Opens the camera behind the QR scanner. What it sees is in [`VideoFrames::scanner`], and
    /// every code it reads goes to the UI thread as [`crate::bridge::UiMsg::Scanned`]. A
    /// camera that will not open stops the scan and tells core why.
    ///
    /// `generation` comes from [`Video::begin_scan`], which the command loop calls before it
    /// spawns this, so a stop that follows at once is always the newer one.
    pub(crate) async fn start_scan(self: &Arc<Self>, generation: u64) {
        let source = match self.open_camera().await {
            Ok(source) => source,
            Err(text) => {
                tracing::warn!(
                    "qr scan: the camera did not open, stopping the scan: {}",
                    text.describe()
                );
                if self.scan_generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                let _ = self.queue.send(Item::Event(Event::OpFinished {
                    op: PendingOp::QrScan,
                    error: Some(text),
                }));
                let _ = self.queue.send(Item::Command(Command::StopQrScan));
                return;
            }
        };
        let mut guard = self.scanner.lock().unwrap_or_else(|e| e.into_inner());
        if self.scan_generation.load(Ordering::SeqCst) != generation {
            // Stopped or restarted while the camera opened: nobody wants this one.
            drop(guard);
            drop(source);
            return;
        }
        let slot = FrameSlot::new();
        let queue = self.queue.clone();
        let scanner = Scanner::start(source, slot.clone(), move |code| {
            let _ = queue.send(Item::Scanned(code));
        });
        self.frames.set_scanner(Some(slot));
        *guard = Some(scanner);
    }

    /// Opens the chosen camera for the preview in Profile. What it sees is in
    /// [`VideoFrames::preview`]. A camera that will not open ends the preview and tells core why.
    /// `generation` comes from [`Video::begin_preview`].
    pub(crate) async fn start_preview(self: &Arc<Self>, generation: u64) {
        let source = match self.open_camera().await {
            Ok(source) => source,
            Err(text) => {
                if self.preview_generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                let _ = self.queue.send(Item::Event(Event::OpFinished {
                    op: PendingOp::CameraPreview,
                    error: Some(text),
                }));
                let _ = self
                    .queue
                    .send(Item::Command(Command::PreviewCamera(false)));
                return;
            }
        };
        let mut guard = self.preview.lock().unwrap_or_else(|e| e.into_inner());
        if self.preview_generation.load(Ordering::SeqCst) != generation {
            drop(guard);
            drop(source);
            return;
        }
        let slot = FrameSlot::new();
        self.frames.set_preview(Some(slot.clone()));
        *guard = Some(Preview::start(source, slot));
    }

    /// Stops the old preview and claims a new generation for one that is wanted.
    pub(crate) fn begin_preview(&self) -> u64 {
        self.stop_preview();
        *self
            .preview_wanted
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = true;
        self.preview_generation.load(Ordering::SeqCst)
    }

    /// Whether a preview is wanted right now.
    pub(crate) fn preview_wanted(&self) -> bool {
        *self
            .preview_wanted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn stop_preview(&self) {
        *self
            .preview_wanted
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = false;
        let old = {
            let mut guard = self.preview.lock().unwrap_or_else(|e| e.into_inner());
            self.preview_generation.fetch_add(1, Ordering::SeqCst);
            guard.take()
        };
        drop(old);
        if let Some(slot) = self.frames.preview() {
            slot.close("preview stopped");
        }
        self.frames.set_preview(None);
    }

    /// Stops the old scanner and claims a new generation for a scan for `purpose`. Runs in the
    /// command loop, in order with `stop_scan`.
    pub(crate) fn begin_scan(&self, purpose: QrPurpose) -> u64 {
        self.stop_scan();
        *self.scan_purpose.lock().unwrap_or_else(|e| e.into_inner()) = Some(purpose);
        self.scan_generation.load(Ordering::SeqCst)
    }

    /// What the current scan is for, if one runs.
    pub(crate) fn scan_purpose(&self) -> Option<QrPurpose> {
        *self.scan_purpose.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn stop_scan(&self) {
        *self.scan_purpose.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let old = {
            let mut guard = self.scanner.lock().unwrap_or_else(|e| e.into_inner());
            self.scan_generation.fetch_add(1, Ordering::SeqCst);
            guard.take()
        };
        drop(old);
        if let Some(slot) = self.frames.scanner() {
            slot.close("scanner stopped");
        }
        self.frames.set_scanner(None);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use gacast_platform::SyntheticCamera;

    use super::*;

    /// What `f` logs, as text.
    fn logs(f: impl FnOnce()) -> String {
        use std::sync::{Arc, Mutex};
        struct Out(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Out {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let buf = Arc::new(Mutex::new(Vec::new()));
        let b = buf.clone();
        let sub = tracing_subscriber::fmt()
            .with_writer(move || Out(b.clone()))
            .with_ansi(false)
            .finish();
        tracing::subscriber::with_default(sub, f);
        let out = buf.lock().unwrap().clone();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn a_camera_that_does_not_open_is_logged_with_its_kind_and_message() {
        let e = CaptureError::new(CaptureErrorKind::NoPermission, "portal said no");
        let out = logs(|| {
            assert_eq!(
                camera_error(&e),
                Message::with_error("video.camera_refused", "portal said no")
            );
        });
        assert!(out.contains("WARN"), "{out}");
        assert!(
            out.contains("NoPermission") && out.contains("portal said no"),
            "{out}"
        );
    }

    #[test]
    fn a_screen_capture_that_does_not_start_is_logged_with_its_kind_and_message() {
        let e = CaptureError::new(CaptureErrorKind::Other, "no pipewire");
        let out = logs(|| {
            assert!(
                screen_error(&e)
                    .text_arg("error")
                    .is_some_and(|t| t.contains("no pipewire"))
            );
        });
        assert!(out.contains("WARN"), "{out}");
        assert!(
            out.contains("Other") && out.contains("no pipewire"),
            "{out}"
        );
    }

    /// A camera that shows the same picture for ever.
    struct Still(VideoFrame);

    impl VideoSource for Still {
        fn poll(&mut self) -> Option<VideoFrame> {
            std::thread::sleep(Duration::from_millis(5));
            Some(self.0.clone())
        }
    }

    /// Shows `frames` once each, then ends.
    struct Reel(Vec<VideoFrame>);

    impl VideoSource for Reel {
        fn poll(&mut self) -> Option<VideoFrame> {
            (!self.0.is_empty()).then(|| self.0.remove(0))
        }

        fn ended(&self) -> Option<String> {
            self.0.is_empty().then(|| "the reel is over".to_owned())
        }
    }

    /// One camera that counts its opens.
    struct OneCamera(Arc<std::sync::atomic::AtomicUsize>);

    impl VideoBackend for OneCamera {
        fn cameras(&self) -> Vec<CameraInfo> {
            vec![CameraInfo {
                id: "front-id".into(),
                name: "Front".into(),
            }]
        }

        fn screen_sources(&self) -> Option<Vec<ScreenSourceInfo>> {
            None
        }

        fn open_camera(&self, _id: &str) -> Result<Box<dyn VideoSource>, CaptureError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(Still(VideoFrame::solid(8, 8, [1, 2, 3, 255]))))
        }

        fn open_screen(&self, _: Option<&str>) -> Result<Box<dyn VideoSource>, CaptureError> {
            Err(CaptureError::new(CaptureErrorKind::Other, "no screen"))
        }
    }

    // No choice means the first camera. Picking that camera by name later is the same device,
    // and the call still holds it, so it must not be opened a second time.
    #[tokio::test(flavor = "multi_thread")]
    async fn no_choice_and_the_first_cameras_name_share_one_open() {
        let opens = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (queue, _rx) = tokio::sync::mpsc::unbounded_channel();
        let video = Video::new(Arc::new(OneCamera(opens.clone())), queue);
        let first = video.open_camera().await.unwrap();
        video.set_camera_choice(Some("Front".into()));
        let second = video.open_camera().await.unwrap();
        // A stored choice that no longer exists falls back to the same first camera.
        video.set_camera_choice(Some("Gone".into()));
        let third = video.open_camera().await.unwrap();
        assert_eq!(opens.load(Ordering::SeqCst), 1);
        drop((first, second, third));
    }

    /// A machine without a camera.
    struct NoCamera;

    impl VideoBackend for NoCamera {
        fn cameras(&self) -> Vec<CameraInfo> {
            Vec::new()
        }

        fn screen_sources(&self) -> Option<Vec<ScreenSourceInfo>> {
            None
        }

        fn open_camera(&self, _id: &str) -> Result<Box<dyn VideoSource>, CaptureError> {
            Err(CaptureError::new(CaptureErrorKind::Unavailable, "none"))
        }

        fn open_screen(&self, _: Option<&str>) -> Result<Box<dyn VideoSource>, CaptureError> {
            Err(CaptureError::new(CaptureErrorKind::Other, "no screen"))
        }
    }

    // The runtime of a plain `tokio::test` has one thread, so the subscriber set here sees
    // everything the scan logs.
    #[tokio::test]
    async fn a_qr_scan_whose_camera_does_not_open_is_logged() {
        use std::sync::{Arc, Mutex};
        struct Out(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Out {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let buf = Arc::new(Mutex::new(Vec::new()));
        let b = buf.clone();
        let _guard = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_writer(move || Out(b.clone()))
                .with_ansi(false)
                .finish(),
        );
        let (queue, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let video = Video::new(Arc::new(NoCamera), queue);
        let generation = video.begin_scan(gacast_core::QrPurpose::Login);
        video.start_scan(generation).await;
        let out = String::from_utf8(buf.lock().unwrap().clone()).unwrap();
        assert!(out.contains("WARN") && out.contains("qr scan"), "{out}");
        assert!(out.contains("video.camera_none"), "{out}");
        // The UI is told too.
        assert!(matches!(
            rx.try_recv(),
            Ok(Item::Event(Event::OpFinished { error: Some(_), .. }))
        ));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_scanner_hands_over_binary_codes_once_and_shows_the_picture() {
        let payload: Vec<u8> = b"MATRIX\x02\x00\xff\xfe\x80 abc".to_vec();
        let frame = qr::render(&payload, 5).unwrap();
        let slot = FrameSlot::new();
        let (tx, rx) = mpsc::channel();
        let scanner = Scanner::start(Box::new(Still(frame)), slot.clone(), move |code| {
            let _ = tx.send(code);
        });
        let code = tokio::task::spawn_blocking(move || {
            let first = rx.recv_timeout(Duration::from_secs(10));
            // The same code in front of the camera is not handed over again at once.
            let again = rx.recv_timeout(Duration::from_millis(1500));
            (first, again)
        })
        .await
        .unwrap();
        assert_eq!(code.0.unwrap(), payload);
        assert!(code.1.is_err(), "the same code came twice");
        assert!(slot.revision() > 0, "the view got no picture");
        drop(scanner);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_picture_without_a_code_hands_nothing_over_and_the_end_closes_the_slot() {
        let blank = VideoFrame::solid(200, 200, [255, 255, 255, 255]);
        let slot = FrameSlot::new();
        let (tx, rx) = mpsc::channel();
        let _scanner = Scanner::start(
            Box::new(Reel(vec![blank.clone(), blank])),
            slot.clone(),
            move |code| {
                let _ = tx.send(code);
            },
        );
        for _ in 0..200 {
            if slot.closed().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(slot.closed().as_deref(), Some("the reel is over"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn the_tee_keeps_what_it_passes_and_closes_its_slot_when_dropped() {
        let slot = FrameSlot::new();
        let mut tee = Tee::new(
            Box::new(gacast_media::PatternSource::new(
                [255, 0, 0, 255],
                (32, 32),
                30,
            )),
            slot.clone(),
        );
        assert!(slot.latest().is_none());
        let frame = tee.poll().expect("a frame");
        assert_eq!(slot.latest().unwrap().width, frame.width);
        drop(tee);
        assert!(slot.closed().is_some());
    }

    #[test]
    fn capture_errors_read_in_words() {
        let e = |kind| CaptureError::new(kind, "boom");
        assert_eq!(
            camera_error(&e(CaptureErrorKind::NoPermission)),
            Message::with_error("video.camera_refused", "boom")
        );
        assert_eq!(
            screen_error(&e(CaptureErrorKind::Cancelled)),
            Message::new("video.screen_cancelled")
        );
        assert_eq!(
            camera_error(&e(CaptureErrorKind::Unavailable)),
            Message::new("video.camera_none")
        );
        assert!(
            camera_error(&e(CaptureErrorKind::Other))
                .text_arg("error")
                .is_some_and(|t| t.contains("boom"))
        );
        // The synthetic camera that is denied reports the same.
        let denied = SyntheticCamera::denied();
        let err = denied.open("synthetic").err().unwrap();
        assert_eq!(
            camera_error(&err),
            Message::with_error("video.camera_refused", "camera access was denied")
        );
    }
}
