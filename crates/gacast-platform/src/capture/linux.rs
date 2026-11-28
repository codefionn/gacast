//! Linux capture: the Camera and ScreenCast portals hand out a PipeWire connection, and a
//! PipeWire stream delivers the frames.
//!
//! The portals draw the consent dialog and the screen picker, so the app shows none. Each
//! capture runs a PipeWire main loop on a thread of its own. Frames land in a
//! [`FrameSlot`], and the returned source reads that slot. Dropping the source stops the
//! thread, which disconnects the stream and closes the portal session.
//!
//! [`open_pipewire_fd`] is the part that does not need a portal. The tests call it with a
//! socket to a private PipeWire daemon.

use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use ashpd::desktop::PersistMode;
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use futures_lite::StreamExt;
use gacast_media::{FrameSlot, SlotSource, VideoFrame, VideoSource};
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use spa::param::format::{FormatProperties, MediaSubtype, MediaType};
use spa::param::video::{VideoFormat, VideoInfoRaw};
use spa::pod::{ChoiceValue, Object, Pod, Property, Value};
use spa::utils::{Choice, ChoiceEnum, ChoiceFlags, Fraction, Id, Rectangle};

use super::convert::{Pixels, Plane, to_rgba, to_rgba_planes};
use super::{
    CameraBackend, CameraInfo, CaptureError, CaptureErrorKind, Result, ScreenBackend,
    ScreenSourceInfo,
};

fn err(kind: CaptureErrorKind, msg: impl Into<String>) -> CaptureError {
    CaptureError::new(kind, msg)
}

/// What a PipeWire capture is for. It sets the stream's media role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipeWireTarget {
    Camera,
    Screen,
}

/// Starts capturing video from the PipeWire remote behind `fd`. With `node`, the stream
/// connects to that node (the portal tells the node of a screen cast). Without it, any
/// video source on the remote will do, which is right for the camera portal's remote.
///
/// The returned source yields RGBA frames. Dropping it stops the capture and closes `fd`.
pub fn open_pipewire_fd(
    fd: OwnedFd,
    node: Option<u32>,
    target: PipeWireTarget,
) -> Result<Box<dyn VideoSource>> {
    open_with_slot(Remote::Fd(fd), node, None, target, FrameSlot::new())
}

/// Starts capturing from the PipeWire daemon itself, with no portal in between: the one at
/// `socket`, or the session's own (`PIPEWIRE_REMOTE`, else `pipewire-0`) with `None`. With
/// `node_name` the stream asks for that node (`target.object`); without it the session
/// manager links the default source for `target`'s role.
pub fn open_pipewire_socket(
    socket: Option<&Path>,
    node_name: Option<&str>,
    target: PipeWireTarget,
) -> Result<Box<dyn VideoSource>> {
    open_with_slot(
        Remote::Socket(socket.map(Path::to_path_buf)),
        None,
        node_name.map(str::to_owned),
        target,
        FrameSlot::new(),
    )
}

/// Where a capture stream connects: a remote the portal handed over, or a daemon socket.
enum Remote {
    Fd(OwnedFd),
    Socket(Option<PathBuf>),
}

impl Remote {
    fn connect(self, context: &pw::context::ContextRc) -> Result<pw::core::CoreRc> {
        match self {
            Remote::Fd(fd) => context.connect_fd_rc(fd, None),
            Remote::Socket(path) => context.connect_rc(path.map(|p| {
                properties! { *pw::keys::REMOTE_NAME => p.to_string_lossy().into_owned() }
            })),
        }
        .map_err(|e| pw_err("connect", e))
    }
}

/// Like [`open_pipewire_fd`], with a slot the caller also holds, so it can close the slot
/// when something other than PipeWire (the portal session) ends the capture.
fn open_with_slot(
    remote: Remote,
    node: Option<u32>,
    node_name: Option<String>,
    target: PipeWireTarget,
    slot: FrameSlot,
) -> Result<Box<dyn VideoSource>> {
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = mpsc::channel();
    let thread = {
        let (slot, stop) = (slot.clone(), stop.clone());
        std::thread::Builder::new()
            .name("gacast-pipewire".into())
            .spawn(move || {
                let stream = StreamTarget {
                    node,
                    node_name,
                    target,
                };
                if let Err(e) = run_loop(remote, stream, &slot, &stop, &ready_tx) {
                    slot.close(e.to_string());
                    // If setup had not reported yet this is the setup error.
                    let _ = ready_tx.send(Err(e));
                } else if !stop.load(Ordering::Acquire) {
                    slot.close("the PipeWire capture ended");
                }
            })
            .map_err(|e| {
                err(
                    CaptureErrorKind::Other,
                    format!("cannot start capture: {e}"),
                )
            })?
    };
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(Box::new(SlotSource::new(
            slot,
            StopOnDrop {
                stop,
                thread: Some(thread),
            },
        ))),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            let _ = thread.join();
            Err(err(
                CaptureErrorKind::Other,
                "the capture thread ended early",
            ))
        }
    }
}

/// Stops a capture thread when the source goes away.
struct StopOnDrop {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct StreamData {
    info: VideoInfoRaw,
    slot: FrameSlot,
    warned_unmapped: bool,
    warned_format: bool,
}

fn pixels_of(f: VideoFormat) -> Option<Pixels> {
    [
        (VideoFormat::RGBx, Pixels::Rgbx),
        (VideoFormat::BGRx, Pixels::Bgrx),
        (VideoFormat::RGBA, Pixels::Rgba),
        (VideoFormat::BGRA, Pixels::Bgra),
        (VideoFormat::RGB, Pixels::Rgb),
        (VideoFormat::BGR, Pixels::Bgr),
        (VideoFormat::YUY2, Pixels::Yuy2),
        (VideoFormat::I420, Pixels::I420),
        (VideoFormat::NV12, Pixels::Nv12),
    ]
    .into_iter()
    .find_map(|(spa, px)| (spa == f).then_some(px))
}

/// The formats this module can convert, in the order we prefer them.
const FORMATS: [VideoFormat; 9] = [
    VideoFormat::BGRx,
    VideoFormat::BGRA,
    VideoFormat::RGBx,
    VideoFormat::RGBA,
    VideoFormat::RGB,
    VideoFormat::BGR,
    VideoFormat::YUY2,
    VideoFormat::I420,
    VideoFormat::NV12,
];

fn enum_format_pod() -> Vec<u8> {
    let formats = Choice(
        ChoiceFlags::empty(),
        ChoiceEnum::Enum {
            default: Id(FORMATS[0].as_raw()),
            alternatives: FORMATS.iter().map(|f| Id(f.as_raw())).collect(),
        },
    );
    let size = Choice(
        ChoiceFlags::empty(),
        ChoiceEnum::Range {
            default: Rectangle {
                width: 1280,
                height: 720,
            },
            min: Rectangle {
                width: 1,
                height: 1,
            },
            max: Rectangle {
                width: 8192,
                height: 8192,
            },
        },
    );
    let rate = Choice(
        ChoiceFlags::empty(),
        ChoiceEnum::Range {
            default: Fraction { num: 30, denom: 1 },
            min: Fraction { num: 0, denom: 1 },
            max: Fraction {
                num: 1000,
                denom: 1,
            },
        },
    );
    let obj = Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: vec![
            Property::new(
                FormatProperties::MediaType.as_raw(),
                Value::Id(Id(MediaType::Video.as_raw())),
            ),
            Property::new(
                FormatProperties::MediaSubtype.as_raw(),
                Value::Id(Id(MediaSubtype::Raw.as_raw())),
            ),
            Property::new(
                FormatProperties::VideoFormat.as_raw(),
                Value::Choice(ChoiceValue::Id(formats)),
            ),
            Property::new(
                FormatProperties::VideoSize.as_raw(),
                Value::Choice(ChoiceValue::Rectangle(size)),
            ),
            Property::new(
                FormatProperties::VideoFramerate.as_raw(),
                Value::Choice(ChoiceValue::Fraction(rate)),
            ),
        ],
    };
    spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &Value::Object(obj),
    )
    .map(|(cursor, _)| cursor.into_inner())
    .unwrap_or_default()
}

/// Buffer kinds for camera capture. Without this param PipeWire leaves the kind open, and a
/// V4L2 camera then hands out pointers into its own mapping that cannot cross into our process,
/// failing with "error use input buffers: -22". Asking for DMA or memfd buffers makes V4L2 export
/// CPU-mappable buffers that `MAP_BUFFERS` maps for us.
const CAMERA_BUFFER_TYPES: i32 = (1 << spa::sys::SPA_DATA_DmaBuf)
    | (1 << spa::sys::SPA_DATA_MemFd)
    | (1 << spa::sys::SPA_DATA_MemPtr);

/// Buffer kinds for screen capture. Wayland compositors export GPU DMA-BUFs that `MAP_BUFFERS`
/// cannot map (`d.data()` is `None`) or that use GPU tiling we cannot read on the CPU, so screen
/// capture asks only for shared-memory buffers.
const SCREEN_BUFFER_TYPES: i32 = (1 << spa::sys::SPA_DATA_MemFd) | (1 << spa::sys::SPA_DATA_MemPtr);

fn buffers_pod(target: PipeWireTarget) -> Vec<u8> {
    let types = match target {
        PipeWireTarget::Camera => CAMERA_BUFFER_TYPES,
        PipeWireTarget::Screen => SCREEN_BUFFER_TYPES,
    };
    let obj = Object {
        type_: spa::utils::SpaTypes::ObjectParamBuffers.as_raw(),
        id: spa::param::ParamType::Buffers.as_raw(),
        properties: vec![Property::new(
            spa::sys::SPA_PARAM_BUFFERS_dataType,
            Value::Choice(ChoiceValue::Int(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Flags {
                    default: types,
                    flags: Vec::new(),
                },
            ))),
        )],
    };
    spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &Value::Object(obj),
    )
    .map(|(cursor, _)| cursor.into_inner())
    .unwrap_or_default()
}

fn pw_err(what: &str, e: impl std::fmt::Display) -> CaptureError {
    err(CaptureErrorKind::Other, format!("PipeWire {what}: {e}"))
}

/// Runs before the first PipeWire call; see [`super::set_pipewire_preinit`].
static PIPEWIRE_PREINIT: OnceLock<fn() -> bool> = OnceLock::new();
/// What the preinit said, once.
static PIPEWIRE_READY: OnceLock<bool> = OnceLock::new();

pub(super) fn set_pipewire_preinit(f: fn() -> bool) {
    let _ = PIPEWIRE_PREINIT.set(f);
}

/// `pw::init` after the preinit, once per process.
pub(super) fn pipewire_init() -> Result<()> {
    let ready = *PIPEWIRE_READY.get_or_init(|| PIPEWIRE_PREINIT.get().is_none_or(|f| f()));
    if !ready {
        return Err(pw_err("init", "the PipeWire library could not be loaded"));
    }
    pw::init();
    Ok(())
}

/// Builds a main loop and a context without connecting anywhere: the PipeWire calls the
/// capture path makes first. For tests of a binary that links other PipeWire users.
#[cfg(feature = "testing")]
pub(super) fn pipewire_context_check() -> Result<()> {
    pipewire_init()?;
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|e| pw_err("loop", e))?;
    let _context =
        pw::context::ContextRc::new(&mainloop, None).map_err(|e| pw_err("context", e))?;
    Ok(())
}

/// Which node a capture stream reads: a node id (the screen cast portal names one), a node
/// name, or whatever the session manager links for the role.
struct StreamTarget {
    node: Option<u32>,
    node_name: Option<String>,
    target: PipeWireTarget,
}

fn run_loop(
    remote: Remote,
    stream_target: StreamTarget,
    slot: &FrameSlot,
    stop: &Arc<AtomicBool>,
    ready: &mpsc::Sender<Result<()>>,
) -> Result<()> {
    let StreamTarget {
        node,
        node_name,
        target,
    } = stream_target;
    pipewire_init()?;
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|e| pw_err("loop", e))?;
    let context = pw::context::ContextRc::new(&mainloop, None).map_err(|e| pw_err("context", e))?;
    let core = remote.connect(&context)?;

    // The daemon going away shows up as an error on object 0. Stop then.
    let _core_listener = {
        let mainloop = mainloop.clone();
        let slot = slot.clone();
        core.add_listener_local()
            .error(move |id, _seq, res, msg| {
                log::warn!("PipeWire error on {id}: {res} {msg}");
                if id == 0 {
                    slot.close(format!("the PipeWire connection failed: {msg}"));
                    mainloop.quit();
                }
            })
            .register()
    };

    let role = match target {
        PipeWireTarget::Camera => "Camera",
        PipeWireTarget::Screen => "Screen",
    };
    let mut props = properties! {
        *pw::keys::MEDIA_TYPE => "Video",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => role,
        *pw::keys::NODE_NAME => "gacast-capture",
    };
    if let Some(name) = node_name {
        // `PW_KEY_TARGET_OBJECT`; the crate gates its constant behind a version feature.
        props.insert("target.object", name);
    }
    let stream = pw::stream::StreamBox::new(&core, "gacast-capture", props)
        .map_err(|e| pw_err("stream", e))?;
    let data = StreamData {
        info: VideoInfoRaw::new(),
        slot: slot.clone(),
        warned_unmapped: false,
        warned_format: false,
    };
    let state_loop = mainloop.clone();
    let _listener = stream
        .add_local_listener_with_user_data(data)
        .state_changed(move |_, data, old, new| {
            log::debug!("PipeWire stream {old:?} -> {new:?}");
            // Unconnected after a connect means the node or the remote went away.
            match new {
                pw::stream::StreamState::Error(msg) => {
                    data.slot.close(format!("the stream failed: {msg}"));
                    state_loop.quit();
                }
                pw::stream::StreamState::Unconnected
                    if old != pw::stream::StreamState::Unconnected =>
                {
                    data.slot.close("the stream was disconnected");
                    state_loop.quit();
                }
                _ => {}
            }
        })
        .param_changed(move |stream, data, id, param| {
            let Some(param) = param else { return };
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            if let Ok((MediaType::Video, MediaSubtype::Raw)) =
                spa::param::format_utils::parse_format(param)
                && let Err(e) = data.info.parse(param)
            {
                log::warn!("unreadable video format: {e}");
            }
            let bytes = buffers_pod(target);
            if let Some(pod) = Pod::from_bytes(&bytes)
                && let Err(e) = stream.update_params(&mut [pod])
            {
                log::warn!("PipeWire buffer params: {e}");
            }
        })
        .process(|stream, data| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let size = data.info.size();
            let Some(px) = pixels_of(data.info.format()) else {
                if !data.warned_format {
                    data.warned_format = true;
                    log::warn!(
                        "unsupported PipeWire video format: {:?}",
                        data.info.format()
                    );
                }
                return;
            };
            let (w, h) = (size.width as usize, size.height as usize);
            let mut planes: Vec<Plane> = Vec::new();
            for d in buffer.datas_mut().iter_mut() {
                let (chunk_size, chunk_off, chunk_stride) = {
                    let c = d.chunk();
                    (c.size() as usize, c.offset() as usize, c.stride())
                };
                let Some(bytes) = d.data() else {
                    if !data.warned_unmapped {
                        data.warned_unmapped = true;
                        log::warn!(
                            "PipeWire delivered an unmapped video buffer (type {:?})",
                            d.type_()
                        );
                    }
                    return;
                };
                let end = if chunk_size > 0 {
                    (chunk_off + chunk_size).min(bytes.len())
                } else {
                    bytes.len()
                };
                let Some(bytes) = bytes.get(chunk_off.min(end)..end) else {
                    return;
                };
                planes.push(Plane {
                    data: bytes,
                    stride: usize::try_from(chunk_stride).ok().filter(|s| *s > 0),
                });
            }
            let rgba = match planes.as_slice() {
                [] => return,
                [one] => {
                    let stride = one.stride.unwrap_or_else(|| px.default_stride(w));
                    to_rgba(px, w, h, stride, one.data)
                }
                several => to_rgba_planes(px, w, h, several),
            };
            if let Some(rgba) = rgba
                && let Some(frame) = VideoFrame::new(size.width, size.height, rgba)
            {
                data.slot.push(frame);
            }
        })
        .register()
        .map_err(|e| pw_err("listener", e))?;

    let pod_bytes = enum_format_pod();
    let pod = Pod::from_bytes(&pod_bytes).ok_or_else(|| pw_err("format", "bad pod"))?;
    stream
        .connect(
            spa::utils::Direction::Input,
            node,
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut [pod],
        )
        .map_err(|e| pw_err("connect", e))?;

    // Poll the stop flag. A timer is the one thing that is safe to arm from this thread
    // and cheap enough at 20 ticks a second.
    let quit_loop = mainloop.clone();
    let stop = stop.clone();
    let timer = mainloop.loop_().add_timer(move |_| {
        if stop.load(Ordering::Acquire) {
            quit_loop.quit();
        }
    });
    let tick = Duration::from_millis(50);
    let _ = timer.update_timer(Some(tick), Some(tick));

    let _ = ready.send(Ok(()));
    mainloop.run();
    let _ = stream.disconnect();
    Ok(())
}

/// Runs `fut` to completion on a fresh thread, so it works whether or not the caller is
/// inside an async runtime. zbus drives its connection on a thread of its own.
fn block_on_thread<T: Send + 'static>(
    fut: impl std::future::Future<Output = T> + Send + 'static,
) -> Option<T> {
    std::thread::Builder::new()
        .name("gacast-portal".into())
        .spawn(move || futures_lite::future::block_on(fut))
        .ok()?
        .join()
        .ok()
}

/// The id the portal keeps this process's permissions under, once the app set one.
static PORTAL_APP_ID: OnceLock<String> = OnceLock::new();

pub(super) fn set_portal_app_id(id: &str) {
    let _ = PORTAL_APP_ID.set(id.to_owned());
}

/// Ours once set, else the empty id every unsandboxed app shares.
fn permission_app_id() -> &'static str {
    PORTAL_APP_ID.get().map_or("", String::as_str)
}

/// A refused camera request. xdg-desktop-portal answers "cancelled" both when the user
/// says no in its dialog and when its permission store already holds a "no", in which
/// case it shows no dialog. A "no" from the dialog is stored too, so `stored` means the
/// refusal will repeat until someone changes it, and the message says how.
fn camera_refused(stored: bool, app_id: &str) -> CaptureError {
    if stored {
        err(
            CaptureErrorKind::NoPermission,
            format!(
                "the desktop keeps a \"no\" for camera access. \
                 Allow it with: flatpak permission-set devices camera \"{app_id}\" yes"
            ),
        )
    } else {
        err(
            CaptureErrorKind::NoPermission,
            "camera access was declined in the system dialog",
        )
    }
}

/// Whether the portal's permission store holds a "no" for `app_id`'s camera. Reads the
/// store only; it never asks the user. Any failure reads as "no entry".
fn camera_stored_no(app_id: &str) -> bool {
    use ashpd::zbus::zvariant::OwnedValue;
    use std::collections::HashMap;
    let app_id = app_id.to_owned();
    block_on_thread(async move {
        let conn = ashpd::zbus::Connection::session().await.ok()?;
        let store = "org.freedesktop.impl.portal.PermissionStore";
        let reply = conn
            .call_method(
                Some(store),
                "/org/freedesktop/impl/portal/PermissionStore",
                Some(store),
                "Lookup",
                &("devices", "camera"),
            )
            .await
            .ok()?;
        let (apps, _): (HashMap<String, Vec<String>>, OwnedValue) =
            reply.body().deserialize().ok()?;
        Some(
            apps.get(&app_id)
                .and_then(|v| v.first())
                .is_some_and(|p| p == "no"),
        )
    })
    .flatten()
    .unwrap_or(false)
}

fn portal_error(e: &ashpd::Error, camera: bool) -> CaptureError {
    use ashpd::desktop::ResponseError;
    match e {
        ashpd::Error::Response(ResponseError::Cancelled) if camera => camera_refused(false, ""),
        ashpd::Error::Response(ResponseError::Cancelled) => {
            err(CaptureErrorKind::Cancelled, "the user cancelled the portal")
        }
        // A camera only gets here inside a sandbox; elsewhere it falls back to PipeWire.
        // The screen has no fallback: only the compositor hands it out, through the portal.
        e if portal_missing(e) && camera => err(
            CaptureErrorKind::Unavailable,
            "this desktop has no camera portal",
        ),
        e if portal_missing(e) => err(
            CaptureErrorKind::Unavailable,
            "screen sharing needs xdg-desktop-portal with a screen cast backend for this desktop",
        ),
        other => err(CaptureErrorKind::Other, format!("portal: {other}")),
    }
}

/// Whether `e` means there is no desktop portal to ask: no session bus, no
/// xdg-desktop-portal on it, or a portal without the interface. A refusal, a portal that
/// fails, or anything else is not that.
fn portal_missing(e: &ashpd::Error) -> bool {
    fn bus_missing(e: &ashpd::zbus::Error) -> bool {
        use ashpd::zbus::Error as Z;
        const MISSING: [&str; 6] = [
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "org.freedesktop.DBus.Error.NameHasNoOwner",
            "org.freedesktop.DBus.Error.Spawn.ServiceNotFound",
            "org.freedesktop.DBus.Error.UnknownInterface",
            "org.freedesktop.DBus.Error.UnknownObject",
            "org.freedesktop.DBus.Error.UnknownMethod",
        ];
        match e {
            // No session bus to talk to at all.
            Z::Address(_) | Z::InputOutput(_) => true,
            Z::MethodError(name, _, _) => MISSING.contains(&name.as_str()),
            Z::FDO(fdo) => {
                use ashpd::zbus::fdo::Error as F;
                matches!(
                    **fdo,
                    F::ServiceUnknown(_)
                        | F::NameHasNoOwner(_)
                        | F::SpawnServiceNotFound(_)
                        | F::UnknownInterface(_)
                        | F::UnknownObject(_)
                        | F::UnknownMethod(_)
                )
            }
            _ => false,
        }
    }
    match e {
        ashpd::Error::PortalNotFound(_) => true,
        ashpd::Error::Zbus(z) | ashpd::Error::Portal(ashpd::PortalError::ZBus(z)) => bus_missing(z),
        _ => false,
    }
}

/// Inside a sandbox the portal is the only way to a camera, so there is no fallback.
fn may_skip_portal() -> bool {
    !ashpd::is_sandboxed()
}

/// The id prefix of a camera found on the PipeWire daemon directly. The rest is the node's
/// `node.name`, which the stream asks for as `target.object`.
const PIPEWIRE_ID: &str = "pipewire:";

/// A camera entry for a PipeWire node, from its properties, or `None` when the node is no
/// camera. A camera is a video source that the session manager marked with the camera role
/// or that comes from a camera API; a screen cast or another app's video output is neither.
fn camera_node<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Option<CameraInfo> {
    if get("media.class")? != "Video/Source" {
        return None;
    }
    let camera = get("media.role") == Some("Camera")
        || matches!(get("device.api"), Some("v4l2" | "libcamera"));
    if !camera {
        return None;
    }
    let node_name = get("node.name")?;
    let name = get("node.description")
        .or_else(|| get("node.nick"))
        .unwrap_or(node_name);
    Some(CameraInfo {
        id: format!("{PIPEWIRE_ID}{node_name}"),
        name: name.to_owned(),
    })
}

/// The cameras the PipeWire daemon at `socket` (the session's own with `None`) shows,
/// in the order it lists them. Gives up after two seconds.
pub fn pipewire_cameras(socket: Option<&Path>) -> Result<Vec<CameraInfo>> {
    use std::cell::RefCell;
    use std::rc::Rc;

    pipewire_init()?;
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|e| pw_err("loop", e))?;
    let context = pw::context::ContextRc::new(&mainloop, None).map_err(|e| pw_err("context", e))?;
    let core = Remote::Socket(socket.map(Path::to_path_buf)).connect(&context)?;
    let registry = core.get_registry_rc().map_err(|e| pw_err("registry", e))?;

    let found = Rc::new(RefCell::new(Vec::new()));
    let _registry_listener = {
        let found = found.clone();
        registry
            .add_listener_local()
            .global(move |global| {
                if global.type_ != pw::types::ObjectType::Node {
                    return;
                }
                let Some(props) = global.props else { return };
                if let Some(camera) = camera_node(|k| props.get(k)) {
                    found.borrow_mut().push(camera);
                }
            })
            .register()
    };
    // Every global is announced before the reply to this sync.
    let pending = core.sync(0).map_err(|e| pw_err("sync", e))?;
    let done = Rc::new(std::cell::Cell::new(false));
    let _core_listener = {
        let (mainloop, done) = (mainloop.clone(), done.clone());
        let failed = mainloop.clone();
        core.add_listener_local()
            .done(move |id, seq| {
                if id == pw::core::PW_ID_CORE && seq == pending {
                    done.set(true);
                    mainloop.quit();
                }
            })
            .error(move |id, _seq, _res, msg| {
                if id == pw::core::PW_ID_CORE {
                    log::warn!("PipeWire: {msg}");
                    failed.quit();
                }
            })
            .register()
    };
    let quit = mainloop.clone();
    let timer = mainloop.loop_().add_timer(move |_| quit.quit());
    let _ = timer.update_timer(Some(Duration::from_secs(2)), None);
    mainloop.run();
    if !done.get() {
        return Err(err(
            CaptureErrorKind::Unavailable,
            "PipeWire did not answer",
        ));
    }
    Ok(found.take())
}

/// The camera through the Camera portal, or through PipeWire itself where the desktop has
/// no portal.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCamera;

impl CameraBackend for SystemCamera {
    /// The portal hides which cameras exist, so with a portal there is one entry,
    /// "Camera", when the portal says a camera is present, and PipeWire picks the device.
    /// Without a portal the PipeWire daemon lists its cameras, one entry each.
    fn list(&self) -> Vec<CameraInfo> {
        let present = block_on_thread(async {
            let camera = ashpd::desktop::camera::Camera::new().await?;
            camera.is_present().await
        });
        match present {
            Some(Ok(true)) => vec![CameraInfo {
                id: "camera".into(),
                name: "Camera".into(),
            }],
            Some(Err(e)) if portal_missing(&e) && may_skip_portal() => {
                log::info!("no camera portal ({e}); asking PipeWire for cameras");
                pipewire_cameras(None).unwrap_or_else(|e| {
                    log::warn!("PipeWire cameras: {e}");
                    Vec::new()
                })
            }
            Some(Err(e)) => {
                log::warn!("camera portal: {e}");
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn open(&self, id: &str) -> Result<Box<dyn VideoSource>> {
        let node_name = id.strip_prefix(PIPEWIRE_ID);
        let fd = block_on_thread(async {
            let camera = ashpd::desktop::camera::Camera::new().await?;
            camera
                .request_access(Default::default())
                .await?
                .response()?;
            if !camera.is_present().await? {
                return Ok(None);
            }
            camera
                .open_pipe_wire_remote(Default::default())
                .await
                .map(Some)
        })
        .ok_or_else(|| err(CaptureErrorKind::Other, "the portal thread failed"))?;
        let fd = match fd {
            Ok(fd) => fd,
            Err(e) if portal_missing(&e) && may_skip_portal() => {
                log::info!("no camera portal ({e}); opening the camera through PipeWire");
                return open_pipewire_socket(None, node_name, PipeWireTarget::Camera);
            }
            Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => {
                let id = permission_app_id();
                return Err(camera_refused(camera_stored_no(id), id));
            }
            Err(other) => return Err(portal_error(&other, true)),
        }
        .ok_or_else(|| err(CaptureErrorKind::Unavailable, "no camera is present"))?;
        // The portal's remote shows only cameras; a camera chosen by name is still one of
        // them.
        open_with_slot(
            Remote::Fd(fd),
            None,
            node_name.map(str::to_owned),
            PipeWireTarget::Camera,
            FrameSlot::new(),
        )
    }
}

/// Screen sharing through the ScreenCast portal.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemScreen;

impl ScreenBackend for SystemScreen {
    /// `None`: the portal shows its own picker.
    fn sources(&self) -> Option<Vec<ScreenSourceInfo>> {
        None
    }

    fn open(&self, _choice: Option<&str>) -> Result<Box<dyn VideoSource>> {
        let (tx, rx) = mpsc::channel::<std::result::Result<(OwnedFd, u32), ashpd::Error>>();
        let (end_tx, end_rx) = mpsc::channel::<()>();
        let slot = FrameSlot::new();
        let portal_slot = slot.clone();
        // The portal session ends when its connection goes away, so this thread keeps it
        // open until the source is dropped.
        let session_thread = std::thread::Builder::new()
            .name("gacast-portal".into())
            .spawn(move || {
                futures_lite::future::block_on(async move {
                    let proxy = match Screencast::new().await {
                        Ok(p) => p,
                        Err(e) => return drop(tx.send(Err(e))),
                    };
                    let started = async {
                        let session = proxy.create_session(Default::default()).await?;
                        // A failure after the session exists must close it, or the portal
                        // keeps a share that nobody holds.
                        let rest = async {
                            let mut options = SelectSourcesOptions::default()
                                .set_sources(SourceType::Monitor | SourceType::Window)
                                .set_multiple(false)
                                .set_persist_mode(PersistMode::DoNot);
                            if proxy
                                .available_cursor_modes()
                                .await
                                .is_ok_and(|m| m.contains(CursorMode::Embedded))
                            {
                                options = options.set_cursor_mode(CursorMode::Embedded);
                            }
                            proxy.select_sources(&session, options).await?.response()?;
                            let streams = proxy
                                .start(&session, None, Default::default())
                                .await?
                                .response()?;
                            let node = streams
                                .streams()
                                .first()
                                .map(|s| s.pipe_wire_node_id())
                                .ok_or(ashpd::Error::NoResponse)?;
                            let fd = proxy
                                .open_pipe_wire_remote(&session, Default::default())
                                .await?;
                            Ok::<_, ashpd::Error>((fd, node))
                        }
                        .await;
                        match rest {
                            Ok((fd, node)) => Ok((session, fd, node)),
                            Err(e) => {
                                let _ = session.close().await;
                                Err(e)
                            }
                        }
                    }
                    .await;
                    match started {
                        Ok((session, fd, node)) => {
                            let _ = tx.send(Ok((fd, node)));
                            // Blocks until the source is dropped. zbus keeps the
                            // connection alive from its own thread meanwhile.
                            // Also watch for the compositor ending the share (the user
                            // pressed Stop sharing). Polling both keeps one thread enough.
                            let mut closed = match session.receive_closed().await {
                                Ok(s) => Some(Box::pin(s)),
                                Err(_) => None,
                            };
                            loop {
                                if let Some(stream) = closed.as_mut()
                                    && futures_lite::future::poll_once(stream.next())
                                        .await
                                        .flatten()
                                        .is_some()
                                {
                                    portal_slot.close("screen sharing was stopped");
                                    closed = None;
                                }
                                match end_rx.recv_timeout(Duration::from_millis(50)) {
                                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                                    _ => break,
                                }
                            }
                            let _ = session.close().await;
                        }
                        Err(e) => {
                            let _ = tx.send(Err(e));
                        }
                    }
                });
            })
            .map_err(|e| err(CaptureErrorKind::Other, format!("cannot start portal: {e}")))?;
        let end_session = move || {
            let _ = end_tx.send(());
            let _ = session_thread.join();
        };
        match rx.recv() {
            Ok(Ok((fd, node))) => {
                match open_with_slot(
                    Remote::Fd(fd),
                    Some(node),
                    None,
                    PipeWireTarget::Screen,
                    slot,
                ) {
                    Ok(source) => Ok(Box::new(WithCleanup {
                        source,
                        cleanup: Some(Box::new(end_session)),
                    })),
                    Err(e) => {
                        end_session();
                        Err(e)
                    }
                }
            }
            Ok(Err(e)) => {
                end_session();
                Err(portal_error(&e, false))
            }
            Err(_) => {
                end_session();
                Err(err(
                    CaptureErrorKind::Other,
                    "the portal thread ended early",
                ))
            }
        }
    }
}

/// A source that runs `cleanup` after the inner source is dropped.
struct WithCleanup {
    source: Box<dyn VideoSource>,
    cleanup: Option<Box<dyn FnOnce() + Send>>,
}

impl VideoSource for WithCleanup {
    fn poll(&mut self) -> Option<VideoFrame> {
        self.source.poll()
    }

    fn ended(&self) -> Option<String> {
        self.source.ended()
    }
}

impl Drop for WithCleanup {
    fn drop(&mut self) {
        // Fields drop after this body, so stop the PipeWire side first by swapping it out.
        self.source = Box::new(Empty);
        if let Some(f) = self.cleanup.take() {
            f();
        }
    }
}

struct Empty;

impl VideoSource for Empty {
    fn poll(&mut self) -> Option<VideoFrame> {
        None
    }
}

#[cfg(test)]
mod tests {
    use ashpd::desktop::ResponseError;
    use spa::pod::deserialize::PodDeserializer;

    use super::*;

    fn portal_missing_err() -> ashpd::Error {
        let name =
            ashpd::zbus::names::OwnedInterfaceName::try_from("org.freedesktop.portal.Camera")
                .unwrap();
        ashpd::Error::PortalNotFound(name)
    }

    #[test]
    fn a_missing_portal_or_bus_is_told_apart_from_a_refusal_or_a_failure() {
        use ashpd::zbus::fdo;
        let fdo = |e: fdo::Error| ashpd::Error::Zbus(ashpd::zbus::Error::FDO(Box::new(e)));
        assert!(portal_missing(&portal_missing_err()));
        assert!(portal_missing(&fdo(fdo::Error::ServiceUnknown("x".into()))));
        assert!(portal_missing(&fdo(fdo::Error::NameHasNoOwner("x".into()))));
        assert!(portal_missing(&fdo(fdo::Error::UnknownInterface(
            "x".into()
        ))));
        assert!(portal_missing(&ashpd::Error::Zbus(
            ashpd::zbus::Error::Address("no bus".into())
        )));
        assert!(!portal_missing(&fdo(fdo::Error::AccessDenied("x".into()))));
        assert!(!portal_missing(&ashpd::Error::Response(
            ResponseError::Cancelled
        )));
        assert!(!portal_missing(&ashpd::Error::Response(
            ResponseError::Other
        )));
        assert_eq!(
            portal_error(&fdo(fdo::Error::ServiceUnknown("x".into())), false).kind(),
            CaptureErrorKind::Unavailable
        );
    }

    fn props<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<&'a str> {
        |k| pairs.iter().find(|(key, _)| *key == k).map(|(_, v)| *v)
    }

    #[test]
    fn a_pipewire_camera_is_a_video_source_with_the_camera_role_or_a_camera_api() {
        let v4l2 = [
            ("media.class", "Video/Source"),
            ("device.api", "v4l2"),
            ("node.name", "v4l2_input.usb-1"),
            ("node.description", "HD Webcam"),
        ];
        assert_eq!(
            camera_node(props(&v4l2)),
            Some(CameraInfo {
                id: "pipewire:v4l2_input.usb-1".into(),
                name: "HD Webcam".into(),
            })
        );
        let role = [
            ("media.class", "Video/Source"),
            ("media.role", "Camera"),
            ("node.name", "virtual-cam"),
        ];
        assert_eq!(
            camera_node(props(&role)).map(|c| (c.id, c.name)),
            Some(("pipewire:virtual-cam".into(), "virtual-cam".into()))
        );
        // A screen cast and a video player are video sources too, and no cameras.
        let cast = [
            ("media.class", "Video/Source"),
            ("media.role", "Screen"),
            ("node.name", "xdph-streaming-1"),
        ];
        assert_eq!(camera_node(props(&cast)), None);
        let sink = [
            ("media.class", "Video/Sink"),
            ("device.api", "v4l2"),
            ("node.name", "out"),
        ];
        assert_eq!(camera_node(props(&sink)), None);
        let nameless = [("media.class", "Video/Source"), ("device.api", "v4l2")];
        assert_eq!(camera_node(props(&nameless)), None);
    }

    // A V4L2 camera exports DMA buffers only when the reader names a buffer kind; with
    // the kind left open it shares pointers our process cannot read, and the link fails.
    // Screen capture asks only for shared-memory buffers so Wayland compositors do not hand out
    // unmappable GPU DMA-BUFs.
    #[test]
    fn the_buffers_param_asks_for_dma_for_camera_and_shm_for_screen() {
        let flags_of = |target| {
            let bytes = buffers_pod(target);
            let (_, value) = PodDeserializer::deserialize_any_from(&bytes).expect("a pod");
            let Value::Object(obj) = value else {
                panic!("not an object: {value:?}")
            };
            assert_eq!(obj.type_, spa::sys::SPA_TYPE_OBJECT_ParamBuffers);
            assert_eq!(obj.id, spa::sys::SPA_PARAM_Buffers);
            let [prop] = obj.properties.as_slice() else {
                panic!("one property expected: {:?}", obj.properties)
            };
            assert_eq!(prop.key, spa::sys::SPA_PARAM_BUFFERS_dataType);
            let Value::Choice(ChoiceValue::Int(Choice(_, ChoiceEnum::Flags { default, .. }))) =
                &prop.value
            else {
                panic!("not a flags choice: {:?}", prop.value)
            };
            *default
        };
        let cam = flags_of(PipeWireTarget::Camera);
        for kind in [
            spa::sys::SPA_DATA_DmaBuf,
            spa::sys::SPA_DATA_MemFd,
            spa::sys::SPA_DATA_MemPtr,
        ] {
            assert_ne!(cam & (1 << kind), 0, "camera kind {kind} missing");
        }
        let screen = flags_of(PipeWireTarget::Screen);
        assert_eq!(
            screen & (1 << spa::sys::SPA_DATA_DmaBuf),
            0,
            "screen capture must not advertise unmappable DMA-BUFs"
        );
        for kind in [spa::sys::SPA_DATA_MemFd, spa::sys::SPA_DATA_MemPtr] {
            assert_ne!(screen & (1 << kind), 0, "screen kind {kind} missing");
        }
    }

    // The camera portal answers any refusal with "cancelled", from its dialog or from a
    // stored "no"; "other" is a portal failure. For the screen, "cancelled" is the user's.
    #[test]
    fn a_refused_camera_portal_is_no_permission_and_a_cancelled_share_is_cancelled() {
        let declined = portal_error(&ashpd::Error::Response(ResponseError::Cancelled), true);
        assert_eq!(declined.kind(), CaptureErrorKind::NoPermission);
        assert_eq!(
            declined.to_string(),
            "camera access was declined in the system dialog"
        );
        let failed = portal_error(&ashpd::Error::Response(ResponseError::Other), true);
        assert_eq!(failed.kind(), CaptureErrorKind::Other);
        for id in ["", "org.example.App"] {
            let stored = camera_refused(true, id);
            assert_eq!(stored.kind(), CaptureErrorKind::NoPermission);
            assert!(
                stored.to_string().starts_with("the desktop keeps a \"no\"")
                    && stored
                        .to_string()
                        .ends_with(&format!("permission-set devices camera \"{id}\" yes")),
                "{stored}"
            );
        }
        assert_eq!(
            camera_refused(false, "x.y").to_string(),
            declined.to_string()
        );
        let cancelled = portal_error(&ashpd::Error::Response(ResponseError::Cancelled), false);
        assert_eq!(cancelled.kind(), CaptureErrorKind::Cancelled);
        assert_eq!(cancelled.to_string(), "the user cancelled the portal");
        let other = portal_error(&ashpd::Error::Response(ResponseError::Other), false);
        assert_eq!(other.kind(), CaptureErrorKind::Other);
    }

    #[test]
    fn a_desktop_without_the_portal_is_unavailable_and_anything_else_says_what_failed() {
        for (camera, text) in [
            (true, "this desktop has no camera portal"),
            (
                false,
                "screen sharing needs xdg-desktop-portal with a screen cast backend for this \
                 desktop",
            ),
        ] {
            let e = portal_error(&portal_missing_err(), camera);
            assert_eq!(e.kind(), CaptureErrorKind::Unavailable);
            assert_eq!(e.to_string(), text);
        }
        let e = portal_error(&ashpd::Error::NoResponse, false);
        assert_eq!(e.kind(), CaptureErrorKind::Other);
        assert!(e.to_string().starts_with("portal: "), "{e}");
    }
}
