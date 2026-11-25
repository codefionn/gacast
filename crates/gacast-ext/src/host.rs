//! The host: starts, feeds and stops the extension threads and checks what they ask for.

use {
    crate::{
        manifest::Manifest,
        storage::ExtensionStorage,
        vm::{
            self, Done, Grants, IncomingCall, IncomingMessage, Params, Raw, Reporter, Tagged, ToVm,
        },
    },
    gacast_core::{CapabilityGrant, ExtStatus, Message, Panel, RoomId},
    std::{
        collections::HashMap,
        path::PathBuf,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc::{
                Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError, channel, sync_channel,
            },
        },
        thread::JoinHandle,
        time::Duration,
    },
};

/// Opens the extension's storage on the extension's own thread.
pub type StorageFactory = Box<dyn FnOnce() -> Result<Box<dyn ExtensionStorage>, String> + Send>;

/// The time an extension gets per load or event, and how long the watchdog waits for the VM to
/// react to the interrupt before it gives the thread up.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub slice: Duration,
    pub grace: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            slice: Duration::from_millis(100),
            grace: Duration::from_millis(250),
        }
    }
}

/// Events waiting for a running extension.
const INBOX: usize = 64;

/// Everything needed to start one extension.
pub struct StartSpec {
    pub manifest: Manifest,
    /// The installed directory, `<data dir>/extensions/<id>`.
    pub dir: PathBuf,
    /// What the user granted. Capabilities the manifest did not ask for are ignored.
    pub grants: Vec<CapabilityGrant>,
    /// Display names of granted rooms, for `messages.rooms()`.
    pub room_names: Vec<(RoomId, String)>,
    /// The calls running now, for `calls.active` at load time. Rooms without a `calls.read`
    /// grant are dropped on start.
    pub calls: Vec<IncomingCall>,
    /// Opens the database for the `storage` capability. Only called when it is granted.
    pub storage: Option<StorageFactory>,
    pub limits: Limits,
}

impl StartSpec {
    #[must_use]
    pub fn new(manifest: Manifest, dir: PathBuf, grants: Vec<CapabilityGrant>) -> Self {
        Self {
            manifest,
            dir,
            grants,
            room_names: Vec::new(),
            calls: Vec::new(),
            storage: None,
            limits: Limits::default(),
        }
    }
}

/// What the host reports to the app. Every request has passed the grant check again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostEvent {
    Status {
        id: String,
        status: ExtStatus,
    },
    /// The last error of the extension, or `None` when it started afresh.
    Error {
        id: String,
        error: Option<String>,
    },
    Panel {
        id: String,
        panel: Option<Panel>,
    },
    /// Send `body` as plain text to `room` through the normal send path.
    Send {
        id: String,
        room: RoomId,
        body: String,
    },
}

struct Instance {
    generation: u64,
    inbox: Option<SyncSender<ToVm>>,
    thread: Option<JoinHandle<()>>,
    shutdown: Arc<AtomicBool>,
    interrupt: Arc<AtomicBool>,
    abandoned: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    grants: Grants,
    done: Done,
    limits: Limits,
    /// Call state that did not fit into a full inbox, waiting for room.
    owed: Owed,
}

/// Call updates a full inbox refused. Calls are state, not a stream, so only the latest state
/// per room is kept, and it is sent as soon as the inbox has room: before the next delivery and
/// from [`ExtensionHost::flush_calls`].
#[derive(Default)]
struct Owed {
    /// Refused per-room updates, the latest per room.
    calls: HashMap<RoomId, IncomingCall>,
}

impl Owed {
    fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }

    /// Records a refused call update. It replaces an older one for the same room.
    fn call(&mut self, call: IncomingCall) {
        self.calls.insert(call.room.clone(), call);
    }

    /// An update for `room` that was just sent makes anything owed for it obsolete.
    fn superseded(&mut self, room: &RoomId) {
        self.calls.remove(room);
    }
}

impl Instance {
    /// Sends what is owed, room by room. Stops at the first refusal and keeps the rest.
    fn flush_owed(&mut self, id: &str) {
        if self.owed.is_empty() {
            return;
        }
        let rooms: Vec<RoomId> = self.owed.calls.keys().cloned().collect();
        for room in rooms {
            let Some(call) = self.owed.calls.remove(&room) else {
                continue;
            };
            if let Sent::Full(ToVm::Call(call)) = try_send(id, self, ToVm::Call(call)) {
                self.owed.calls.insert(room, call);
                return;
            }
        }
    }

    /// Ends the thread. A VM that ignored its interrupt is left behind, since a thread cannot
    /// be killed. It holds nothing the host needs.
    fn shut_down(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.interrupt.store(true, Ordering::SeqCst);
        self.inbox = None;
        if let Some(thread) = self.thread.take() {
            let wait = self.limits.slice + self.limits.grace;
            if !self.abandoned.load(Ordering::SeqCst) && self.done.wait(wait) {
                let _ = thread.join();
            } else {
                // A VM that keeps catching the interrupt is left running. Dropping the handle
                // detaches the thread.
                self.abandoned.store(true, Ordering::SeqCst);
            }
        }
    }

    fn running(&self) -> bool {
        !self.stopped.load(Ordering::SeqCst) && !self.shutdown.load(Ordering::SeqCst)
    }
}

/// Runs extensions, one VM thread each. All methods block briefly at most; start and stop wait
/// for a thread, so call them off the UI thread (SOUL rule 1).
pub struct ExtensionHost {
    tx: Sender<Tagged>,
    rx: Receiver<Tagged>,
    instances: HashMap<String, Instance>,
    /// Abandoned VM threads that have not exited yet; prevents spawning duplicate threads for
    /// the same extension while a stuck VM is still running.
    abandoned: HashMap<String, Done>,
    generation: u64,
}

impl Default for ExtensionHost {
    fn default() -> Self {
        Self::new()
    }
}

impl ExtensionHost {
    #[must_use]
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            instances: HashMap::new(),
            abandoned: HashMap::new(),
            generation: 0,
        }
    }

    /// Starts the extension, replacing a running instance of the same id (which is stopped and
    /// joined first, so its storage file is free again). Status arrives as [`HostEvent`]s.
    pub fn start(&mut self, spec: StartSpec) -> Result<(), Message> {
        let id = spec.manifest.id.clone();
        self.stop(&id);
        if let Some(done) = self.abandoned.get(&id) {
            if !done.wait(Duration::ZERO) {
                return Err(Message::with_error(
                    "ext.stop.thread",
                    "previous extension instance is still stuck",
                ));
            }
            self.abandoned.remove(&id);
        }
        self.generation += 1;
        let generation = self.generation;
        let grants = Grants::new(&spec.manifest.capabilities, &spec.grants);
        let (inbox_tx, inbox_rx) = sync_channel(INBOX);
        let shutdown = Arc::new(AtomicBool::new(false));
        let interrupt = Arc::new(AtomicBool::new(false));
        let abandoned = Arc::new(AtomicBool::new(false));
        let stopped = Arc::new(AtomicBool::new(false));
        let done = Done::default();
        let reporter = Reporter {
            ext: id.clone(),
            generation,
            out: self.tx.clone(),
            stopped: Arc::clone(&stopped),
            shutdown: Arc::clone(&shutdown),
        };
        let params = Params {
            manifest: spec.manifest,
            dir: spec.dir,
            grants: grants.clone(),
            room_names: spec.room_names,
            calls: spec
                .calls
                .into_iter()
                .filter(|c| grants.call_rooms.contains(&c.room))
                .collect(),
            storage: spec.storage,
            limits: spec.limits,
            reporter,
            inbox: inbox_rx,
            interrupt: Arc::clone(&interrupt),
            abandoned: Arc::clone(&abandoned),
            done: done.clone(),
        };
        let thread = std::thread::Builder::new()
            .name(format!("gacast-ext-{id}"))
            .spawn(move || vm::run(params))
            .map_err(|e| Message::with_error("ext.stop.thread", e))?;
        self.instances.insert(
            id,
            Instance {
                generation,
                inbox: Some(inbox_tx),
                thread: Some(thread),
                shutdown,
                interrupt,
                abandoned,
                stopped,
                grants,
                done,
                limits: spec.limits,
                owed: Owed::default(),
            },
        );
        Ok(())
    }

    /// Stops the extension and waits for its thread. Nothing it still had queued is reported.
    pub fn stop(&mut self, id: &str) {
        if let Some(mut inst) = self.instances.remove(id) {
            inst.shut_down();
            if inst.abandoned.load(Ordering::SeqCst) {
                self.abandoned.insert(id.to_owned(), inst.done);
            }
        }
    }

    pub fn stop_all(&mut self) {
        for (id, mut inst) in self.instances.drain() {
            inst.shut_down();
            if inst.abandoned.load(Ordering::SeqCst) {
                self.abandoned.insert(id, inst.done);
            }
        }
    }

    /// Whether the extension has a thread that has not stopped.
    #[must_use]
    pub fn is_running(&self, id: &str) -> bool {
        self.instances.get(id).is_some_and(Instance::running)
    }

    /// Hands a message to every running extension that may read its room. Returns how many got
    /// it. A full inbox drops the message for that extension.
    pub fn deliver_message(&mut self, msg: &IncomingMessage) -> usize {
        let mut delivered = 0;
        for (id, inst) in &self.instances {
            if !inst.running() || !inst.grants.read_rooms.contains(&msg.room) {
                continue;
            }
            if try_deliver(id, inst, ToVm::Message(msg.clone())) {
                delivered += 1;
            }
        }
        delivered
    }

    /// Hands the members of a room's call to every running extension that may read the calls
    /// of that room. Returns how many got it now. An extension whose inbox is full gets the
    /// latest state of the room later, see [`ExtensionHost::flush_calls`]; it is never lost.
    pub fn deliver_call(&mut self, call: &IncomingCall) -> usize {
        let mut delivered = 0;
        for (id, inst) in &mut self.instances {
            if !inst.running() || !inst.grants.call_rooms.contains(&call.room) {
                continue;
            }
            inst.owed.superseded(&call.room);
            inst.flush_owed(id);
            if !inst.owed.is_empty() {
                // The flush stopped at a refusal. Sending this update now would send a newer
                // room ahead of older ones that are still owed, so it waits in line.
                inst.owed.call(call.clone());
                continue;
            }
            match try_send(id, inst, ToVm::Call(call.clone())) {
                Sent::Yes => delivered += 1,
                Sent::Full(ToVm::Call(call)) => inst.owed.call(call),
                _ => {}
            }
        }
        delivered
    }

    /// Sends the call updates that a full inbox refused earlier. Cheap when nothing is owed, so
    /// the app calls it on every tick.
    pub fn flush_calls(&mut self) {
        for (id, inst) in &mut self.instances {
            if inst.running() {
                inst.flush_owed(id);
            }
        }
    }

    /// Tells every running extension the current display names of rooms, for
    /// `messages.rooms()`. Each one keeps only the rooms it may read. A full
    /// inbox drops the update: the next change sends the names again.
    pub fn set_room_names(&mut self, names: &[(RoomId, String)]) {
        for (id, inst) in &self.instances {
            if !inst.running() {
                continue;
            }
            let mine: Vec<(RoomId, String)> = names
                .iter()
                .filter(|(room, _)| inst.grants.read_rooms.contains(room))
                .cloned()
                .collect();
            try_deliver(id, inst, ToVm::RoomNames(mine));
        }
    }

    /// Delivers a panel button click to the extension. Returns whether it was queued.
    pub fn panel_button(&mut self, id: &str, button: &str) -> bool {
        match self.instances.get(id) {
            Some(inst) if inst.running() && inst.grants.panel => {
                try_deliver(id, inst, ToVm::PanelButton(button.to_owned()))
            }
            _ => false,
        }
    }

    /// Everything the extensions reported since the last call.
    pub fn drain(&mut self) -> Vec<HostEvent> {
        let mut out = Vec::new();
        while let Ok(tagged) = self.rx.try_recv() {
            out.extend(self.check(tagged));
        }
        out
    }

    /// Waits up to `timeout` for the next event.
    pub fn wait(&mut self, timeout: Duration) -> Option<HostEvent> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(tagged) => {
                    if let Some(event) = self.check(tagged) {
                        return Some(event);
                    }
                }
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    /// Drops reports of an instance that was replaced, and requests the grants do not allow.
    fn check(&mut self, t: Tagged) -> Option<HostEvent> {
        let inst = self.instances.get(&t.ext)?;
        if inst.generation != t.generation {
            return None;
        }
        let id = t.ext;
        match t.msg {
            Raw::Status(status) => Some(HostEvent::Status { id, status }),
            Raw::Error(error) => Some(HostEvent::Error { id, error }),
            Raw::Panel(Some(_)) if !inst.grants.panel => {
                tracing::warn!(extension = %id, "dropped a panel: not granted");
                None
            }
            Raw::Panel(panel) => Some(HostEvent::Panel { id, panel }),
            Raw::Send { room, body } => {
                if inst.grants.send_rooms.contains(&room) {
                    Some(HostEvent::Send { id, room, body })
                } else {
                    tracing::warn!(extension = %id, %room, "dropped a message: room not granted");
                    None
                }
            }
        }
    }
}

/// What happened to a message sent to an extension.
enum Sent {
    Yes,
    /// The inbox is full. The message comes back.
    Full(ToVm),
    /// The extension is gone.
    Gone,
}

fn try_send(id: &str, inst: &Instance, msg: ToVm) -> Sent {
    let Some(inbox) = &inst.inbox else {
        return Sent::Gone;
    };
    match inbox.try_send(msg) {
        Ok(()) => Sent::Yes,
        Err(TrySendError::Full(msg)) => {
            tracing::warn!(extension = %id, "inbox is full, held back an event");
            Sent::Full(msg)
        }
        Err(TrySendError::Disconnected(_)) => Sent::Gone,
    }
}

fn try_deliver(id: &str, inst: &Instance, msg: ToVm) -> bool {
    matches!(try_send(id, inst, msg), Sent::Yes)
}

impl Drop for ExtensionHost {
    fn drop(&mut self) {
        self.stop_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(id: &str) -> RoomId {
        RoomId::new(id).unwrap()
    }

    /// A host with one instance that holds `grants`. Nothing runs: only `check` is tried.
    fn host_with(grants: Grants) -> ExtensionHost {
        let mut host = ExtensionHost::new();
        host.instances.insert(
            "org.test.x".to_owned(),
            Instance {
                generation: 1,
                inbox: None,
                thread: None,
                shutdown: Arc::new(AtomicBool::new(false)),
                interrupt: Arc::new(AtomicBool::new(false)),
                abandoned: Arc::new(AtomicBool::new(false)),
                stopped: Arc::new(AtomicBool::new(false)),
                grants,
                done: Done::default(),
                owed: Owed::default(),
                limits: Limits::default(),
            },
        );
        host
    }

    fn report(generation: u64, msg: Raw) -> Tagged {
        Tagged {
            ext: "org.test.x".to_owned(),
            generation,
            msg,
        }
    }

    fn some_panel() -> Panel {
        Panel {
            extension: "org.test.x".to_owned(),
            title: "T".to_owned(),
            items: Vec::new(),
        }
    }

    #[test]
    fn a_panel_without_the_grant_and_a_send_to_an_ungranted_room_are_dropped() {
        let granted = room("!yes:x");
        let mut host = host_with(Grants {
            send_rooms: vec![granted.clone()],
            ..Grants::default()
        });

        assert_eq!(
            host.check(report(1, Raw::Panel(Some(some_panel())))),
            None,
            "a panel needs the panel grant"
        );
        assert_eq!(
            host.check(report(
                1,
                Raw::Send {
                    room: room("!no:x"),
                    body: "hi".to_owned()
                }
            )),
            None,
            "a send needs the room's grant"
        );

        // What the grants allow still passes, so the two drops are not a blanket refusal.
        assert_eq!(
            host.check(report(
                1,
                Raw::Send {
                    room: granted.clone(),
                    body: "hi".to_owned()
                }
            )),
            Some(HostEvent::Send {
                id: "org.test.x".to_owned(),
                room: granted,
                body: "hi".to_owned()
            })
        );
        // Clearing a panel is not an ask for anything.
        assert_eq!(
            host.check(report(1, Raw::Panel(None))),
            Some(HostEvent::Panel {
                id: "org.test.x".to_owned(),
                panel: None
            })
        );
    }

    #[test]
    fn a_panel_with_the_grant_passes_and_a_replaced_instance_is_ignored() {
        let mut host = host_with(Grants {
            panel: true,
            ..Grants::default()
        });
        assert!(matches!(
            host.check(report(1, Raw::Panel(Some(some_panel())))),
            Some(HostEvent::Panel { panel: Some(_), .. })
        ));
        // A report of an older generation belongs to an instance that was replaced.
        assert_eq!(host.check(report(0, Raw::Panel(Some(some_panel())))), None);
    }
}
