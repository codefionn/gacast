//! One extension's VM thread.
//!
//! The VM is built on this thread and never leaves it (oximond's `Vm` is not `Send`). The
//! thread gets events over a bounded channel and reports back over a channel the host owns.
//! Host functions are plain `fn` pointers in oximond, so the state they need lives in a
//! thread-local that only this thread can reach.

use {
    crate::{
        Limits, StorageFactory, manifest::Manifest, sandbox::Sources, storage::Limited,
        watchdog::Watchdog,
    },
    gacast_core::{
        CallMember, Capability, CapabilityGrant, EventId, ExtStatus, Message, Panel, PanelItem,
        RoomId, UserId,
    },
    oximond::{
        CompatibilityProfile, ExecutionMode, Lua, Runtime, RuntimeError, StandardLibrary, Value,
        Vm, VmError,
        runtime::TableHandle,
        vm::{HostCallback, VmResult},
    },
    std::{
        cell::RefCell,
        collections::VecDeque,
        path::PathBuf,
        sync::{
            Arc, Condvar, Mutex, PoisonError,
            atomic::{AtomicBool, Ordering},
            mpsc::{Receiver, Sender},
        },
        time::{Duration, Instant},
    },
};

/// A new decrypted text message the host hands to extensions that may read its room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingMessage {
    pub room: RoomId,
    pub sender: UserId,
    pub sender_name: Option<String>,
    pub body: String,
    pub event_id: EventId,
    pub ts: u64,
}

/// The members of the call of a room, as `calls.read` hands them to an extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingCall {
    pub room: RoomId,
    pub members: Vec<CallMember>,
}

/// Host to VM thread.
pub(crate) enum ToVm {
    Message(IncomingMessage),
    /// The members of a granted room's call changed: updates `calls.active` and fires `call`.
    Call(IncomingCall),
    PanelButton(String),
    /// The display names of rooms changed. Only `messages.rooms()` reads them.
    RoomNames(Vec<(RoomId, String)>),
}

/// VM thread to host.
pub(crate) enum Raw {
    Send { room: RoomId, body: String },
    Panel(Option<Panel>),
    Status(ExtStatus),
    Error(Option<String>),
}

pub(crate) struct Tagged {
    pub(crate) ext: String,
    pub(crate) generation: u64,
    pub(crate) msg: Raw,
}

/// What the user granted, as the VM thread and the host both check it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grants {
    pub read_rooms: Vec<RoomId>,
    pub send_rooms: Vec<RoomId>,
    pub call_rooms: Vec<RoomId>,
    pub panel: bool,
    pub storage: bool,
}

impl Grants {
    /// Keeps only what the manifest asked for and the user granted.
    #[must_use]
    pub fn new(requested: &[Capability], grants: &[CapabilityGrant]) -> Self {
        let mut out = Self::default();
        for g in grants
            .iter()
            .filter(|g| g.granted && requested.contains(&g.capability))
        {
            match g.capability {
                Capability::MessagesRead => out.read_rooms.clone_from(&g.rooms),
                Capability::MessagesSend => out.send_rooms.clone_from(&g.rooms),
                Capability::CallsRead => out.call_rooms.clone_from(&g.rooms),
                Capability::Panel => out.panel = true,
                Capability::Storage => out.storage = true,
            }
        }
        out
    }
}

/// Reports from the VM thread. After `stop` or a shutdown nothing more goes out.
#[derive(Clone)]
pub(crate) struct Reporter {
    pub(crate) ext: String,
    pub(crate) generation: u64,
    pub(crate) out: Sender<Tagged>,
    pub(crate) stopped: Arc<AtomicBool>,
    pub(crate) shutdown: Arc<AtomicBool>,
}

impl Reporter {
    fn send(&self, msg: Raw) {
        if self.stopped.load(Ordering::SeqCst) || self.shutdown.load(Ordering::SeqCst) {
            return;
        }
        let _ = self.out.send(Tagged {
            ext: self.ext.clone(),
            generation: self.generation,
            msg,
        });
    }

    /// Reports the extension as stopped, once.
    pub(crate) fn stop(&self, reason: Message) {
        if self.shutdown.load(Ordering::SeqCst) || self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.out.send(Tagged {
            ext: self.ext.clone(),
            generation: self.generation,
            msg: Raw::Status(ExtStatus::Stopped(reason)),
        });
    }
}

/// Everything the thread needs.
pub(crate) struct Params {
    pub(crate) manifest: Manifest,
    pub(crate) dir: PathBuf,
    pub(crate) grants: Grants,
    pub(crate) room_names: Vec<(RoomId, String)>,
    pub(crate) calls: Vec<IncomingCall>,
    pub(crate) storage: Option<StorageFactory>,
    pub(crate) limits: Limits,
    pub(crate) reporter: Reporter,
    pub(crate) inbox: Receiver<ToVm>,
    pub(crate) interrupt: Arc<AtomicBool>,
    /// Set by the watchdog when the VM ignored the interrupt, so the host does not join it.
    pub(crate) abandoned: Arc<AtomicBool>,
    /// Set when the thread has left `run`.
    pub(crate) done: Done,
}

/// A flag the host can wait on with a timeout.
#[derive(Clone, Default)]
pub(crate) struct Done(Arc<(Mutex<bool>, Condvar)>);

impl Done {
    fn set(&self) {
        *self.0.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.0.1.notify_all();
    }

    /// Waits until the thread is done or `timeout` passes. True if it is done.
    pub(crate) fn wait(&self, timeout: Duration) -> bool {
        let guard = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (guard, _) = self
            .0
            .1
            .wait_timeout_while(guard, timeout, |done| !*done)
            .unwrap_or_else(PoisonError::into_inner);
        *guard
    }
}

const ERRORS_BEFORE_STOP: usize = 3;
const ERROR_WINDOW: Duration = Duration::from_secs(60);
const LOG_PER_MINUTE: usize = 100;
const LOG_MAX_BYTES: usize = 1024;
const SENDS_PER_MINUTE: usize = 10;
pub(crate) const SEND_MAX_BYTES: usize = 4 * 1024;
const PANEL_MAX_ITEMS: usize = 50;
const PANEL_TEXT_MAX_BYTES: usize = 2 * 1024;
const PANEL_SHORT_MAX_BYTES: usize = 256;
const PANEL_UPDATES_PER_CALL: usize = 100;
/// Maximum number of event handlers an extension may register via `gacast.on`.
const MAX_HANDLERS: usize = 32;
/// The reason when an extension used up its time slice.
fn slice_message() -> Message {
    Message::new("ext.reason.slice")
}

/// A sliding window of event times, for "at most n per minute".
#[derive(Default)]
pub(crate) struct Window(VecDeque<Instant>);

impl Window {
    /// Records an event now unless `max` already happened in the last minute.
    pub(crate) fn allow(&mut self, now: Instant, max: usize) -> bool {
        while self
            .0
            .front()
            .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60))
        {
            self.0.pop_front();
        }
        if self.0.len() >= max {
            return false;
        }
        self.0.push_back(now);
        true
    }
}

/// Cuts `text` to at most `max` bytes at a character boundary.
pub(crate) fn truncate(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

struct State {
    id: String,
    grants: Grants,
    room_names: Vec<(RoomId, String)>,
    /// The members of the calls of granted rooms, for `calls.active`.
    calls: Vec<IncomingCall>,
    handlers: Vec<(String, Value)>,
    /// Holds every handler, so the collector sees them (Rust-side values are no roots).
    registry: Option<TableHandle>,
    logs: Window,
    sends: Window,
    storage: Option<Limited>,
    out: Reporter,
    /// Panel updates in the call that runs now.
    panel_updates: usize,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with_state<T>(f: impl FnOnce(&mut State) -> VmResult<T>) -> VmResult<T> {
    STATE.with(|cell| match cell.borrow_mut().as_mut() {
        Some(state) => {
            if state.out.stopped.load(Ordering::SeqCst) || state.out.shutdown.load(Ordering::SeqCst)
            {
                // Release the storage database lock immediately if the VM was stopped/abandoned.
                state.storage = None;
                return Err(fail("extension is stopped"));
            }
            f(state)
        }
        None => Err(fail("extension state is gone")),
    })
}

fn fail(msg: impl Into<String>) -> VmError {
    RuntimeError::message(msg).into()
}

fn string_arg(args: &[Value], i: usize, what: &str) -> VmResult<String> {
    match args.get(i) {
        Some(Value::String(s)) => String::from_utf8(s.as_bytes().to_vec())
            .map_err(|_| fail(format!("{what} must be valid UTF-8"))),
        Some(other) => Err(fail(format!(
            "{what} must be a string, got {}",
            other.type_name()
        ))),
        None => Err(fail(format!("{what} must be a string, got nil"))),
    }
}

fn is_callable(v: &Value) -> bool {
    matches!(
        v,
        Value::Closure(_) | Value::NativeFunction(_) | Value::BuiltinFunction(_)
    )
}

// Host callback tokens.
const LOG: u64 = 1;
const ON: u64 = 2;
const ROOMS: u64 = 3;
const SEND: u64 = 4;
const PANEL_SET: u64 = 5;
const PANEL_CLEAR: u64 = 6;
const STORAGE_GET: u64 = 7;
const STORAGE_SET: u64 = 8;
const STORAGE_REMOVE: u64 = 9;
const STORAGE_KEYS: u64 = 10;
const CALLS_ACTIVE: u64 = 11;

fn sanitize_log(text: &str) -> String {
    text.chars()
        .map(|c| {
            if crate::manifest::is_unsafe_display_char(c) {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn cb_log(_: &mut Vm, _: u64, args: &[Value]) -> VmResult<Vec<Value>> {
    with_state(|st| {
        if !st.logs.allow(Instant::now(), LOG_PER_MINUTE) {
            return Ok(Vec::new());
        }
        let line = match args.first() {
            Some(Value::String(s)) => {
                let raw = s.as_bytes();
                let slice = &raw[..raw.len().min(LOG_MAX_BYTES + 4)];
                String::from_utf8_lossy(slice).into_owned()
            }
            Some(Value::Integer(n)) => n.to_string(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Boolean(b)) => b.to_string(),
            Some(other) => format!("<{}>", other.type_name()),
            None => String::new(),
        };
        let clean = sanitize_log(truncate(&line, LOG_MAX_BYTES));
        tracing::info!(extension = %st.id, "{clean}");
        Ok(Vec::new())
    })
}

fn cb_on(vm: &mut Vm, _: u64, args: &[Value]) -> VmResult<Vec<Value>> {
    let event = string_arg(args, 0, "event name")?;
    let handler = args.get(1).cloned().unwrap_or(Value::Nil);
    if !is_callable(&handler) {
        return Err(fail("gacast.on needs a function as the second argument"));
    }
    let (registry, n) = with_state(|st| {
        if st.handlers.len() >= MAX_HANDLERS {
            return Err(fail(format!(
                "gacast.on: at most {MAX_HANDLERS} handlers may be registered"
            )));
        }
        Ok((st.registry, st.handlers.len() as i64 + 1))
    })?;
    with_state(|st| {
        let missing = match event.as_str() {
            "message" => (st.grants.read_rooms.is_empty()).then_some("messages.read"),
            "call" => (st.grants.call_rooms.is_empty()).then_some("calls.read"),
            "panel_button" => (!st.grants.panel).then_some("panel"),
            other => return Err(fail(format!("unknown event {other:?}"))),
        };
        if let Some(cap) = missing {
            return Err(fail(format!(
                "cannot handle event {event:?}: capability {cap:?} is not granted"
            )));
        }
        if let Some(registry) = registry {
            vm.runtime_mut()
                .table_set(registry, &Value::Integer(n), handler.clone())?;
        }
        st.handlers.push((event, handler));
        Ok(Vec::new())
    })
}

fn cb_rooms(vm: &mut Vm, _: u64, _: &[Value]) -> VmResult<Vec<Value>> {
    let rooms: Vec<(String, String)> = with_state(|st| {
        Ok(st
            .grants
            .read_rooms
            .iter()
            .map(|id| {
                let name = st
                    .room_names
                    .iter()
                    .find(|(r, _)| r == id)
                    .map_or_else(|| id.to_string(), |(_, n)| n.clone());
                (id.to_string(), name)
            })
            .collect())
    })?;
    let rt = vm.runtime_mut();
    let list = rt.create_table()?;
    for (i, (id, name)) in rooms.into_iter().enumerate() {
        let entry = rt.create_table()?;
        rt.table_set(entry, &Value::from("id"), Value::from(id))?;
        rt.table_set(entry, &Value::from("name"), Value::from(name))?;
        rt.table_set(list, &Value::Integer(i as i64 + 1), Value::Table(entry))?;
    }
    Ok(vec![Value::Table(list)])
}

fn members_table(vm: &mut Vm, members: &[CallMember]) -> VmResult<Value> {
    let rt = vm.runtime_mut();
    let list = rt.create_table()?;
    for (i, m) in members.iter().enumerate() {
        let entry = rt.create_table()?;
        rt.table_set(entry, &Value::from("user"), Value::from(m.user.as_str()))?;
        if let Some(name) = &m.display_name {
            rt.table_set(entry, &Value::from("name"), Value::from(name.as_str()))?;
        }
        rt.table_set(list, &Value::Integer(i as i64 + 1), Value::Table(entry))?;
    }
    Ok(Value::Table(list))
}

/// `calls.active(room)`: who is in the call of a granted room. An empty list when there is no
/// call. A room that is not granted is an error, like `messages.send`.
fn cb_calls_active(vm: &mut Vm, _: u64, args: &[Value]) -> VmResult<Vec<Value>> {
    let room = string_arg(args, 0, "room")?;
    let members = with_state(|st| {
        let room = RoomId::new(room.clone())
            .ok()
            .filter(|r| st.grants.call_rooms.contains(r))
            .ok_or_else(|| fail(format!("calls.active: room {room:?} is not granted")))?;
        Ok(st
            .calls
            .iter()
            .find(|c| c.room == room)
            .map(|c| c.members.clone())
            .unwrap_or_default())
    })?;
    Ok(vec![members_table(vm, &members)?])
}

fn call_table(vm: &mut Vm, c: &IncomingCall) -> VmResult<Value> {
    let members = members_table(vm, &c.members)?;
    let rt = vm.runtime_mut();
    let t = rt.create_table()?;
    rt.table_set(t, &Value::from("room"), Value::from(c.room.as_str()))?;
    rt.table_set(t, &Value::from("members"), members)?;
    Ok(Value::Table(t))
}

fn cb_send(_: &mut Vm, _: u64, args: &[Value]) -> VmResult<Vec<Value>> {
    let room = string_arg(args, 0, "room")?;
    let body = string_arg(args, 1, "body")?;
    with_state(|st| {
        let room = RoomId::new(room.clone())
            .ok()
            .filter(|r| st.grants.send_rooms.contains(r))
            .ok_or_else(|| fail(format!("messages.send: room {room:?} is not granted")))?;
        if body.is_empty() {
            return Err(fail("messages.send: the message is empty"));
        }
        if body.len() > SEND_MAX_BYTES {
            return Err(fail(format!(
                "messages.send: the message is longer than {} KiB",
                SEND_MAX_BYTES / 1024
            )));
        }
        if !st.sends.allow(Instant::now(), SENDS_PER_MINUTE) {
            return Err(fail(format!(
                "messages.send: rate limit, at most {SENDS_PER_MINUTE} messages per minute"
            )));
        }
        st.out.send(Raw::Send { room, body });
        Ok(Vec::new())
    })
}

fn field(rt: &Runtime, table: TableHandle, name: &str) -> VmResult<Value> {
    Ok(rt.table_get(table, &Value::from(name))?)
}

fn text_field(
    rt: &Runtime,
    table: TableHandle,
    name: &str,
    max: usize,
    what: &str,
) -> VmResult<String> {
    match field(rt, table, name)? {
        Value::String(s) => {
            let text = String::from_utf8(s.as_bytes().to_vec())
                .map_err(|_| fail(format!("{what} must be valid UTF-8")))?;
            if text.len() > max {
                return Err(fail(format!("{what} is longer than {max} bytes")));
            }
            Ok(text)
        }
        other => Err(fail(format!(
            "{what} must be a string, got {}",
            other.type_name()
        ))),
    }
}

fn cb_panel_set(vm: &mut Vm, _: u64, args: &[Value]) -> VmResult<Vec<Value>> {
    let Some(Value::Table(spec)) = args.first() else {
        return Err(fail("panel.set needs a table"));
    };
    let rt = vm.runtime();
    let title = text_field(rt, *spec, "title", PANEL_SHORT_MAX_BYTES, "panel title")?;
    let Value::Table(list) = field(rt, *spec, "items")? else {
        return Err(fail("panel.set needs an items table"));
    };
    if !matches!(
        rt.table_get_integer(list, PANEL_MAX_ITEMS as i64 + 1)?,
        Value::Nil
    ) {
        return Err(fail(format!("a panel has at most {PANEL_MAX_ITEMS} items")));
    }
    let mut items = Vec::new();
    for i in 1..=PANEL_MAX_ITEMS as i64 {
        let item = match rt.table_get_integer(list, i)? {
            Value::Nil => break,
            Value::Table(t) => t,
            other => {
                return Err(fail(format!(
                    "panel item {i} must be a table, got {}",
                    other.type_name()
                )));
            }
        };
        let kind = text_field(rt, item, "kind", 16, "item kind")?;
        items.push(match kind.as_str() {
            "text" => PanelItem::Text(text_field(
                rt,
                item,
                "text",
                PANEL_TEXT_MAX_BYTES,
                "item text",
            )?),
            "button" => {
                let id = text_field(rt, item, "id", PANEL_SHORT_MAX_BYTES, "button id")?;
                if id.is_empty() {
                    return Err(fail("button id is empty"));
                }
                PanelItem::Button {
                    id,
                    label: text_field(rt, item, "label", PANEL_SHORT_MAX_BYTES, "button label")?,
                }
            }
            other => return Err(fail(format!("unknown panel item kind {other:?}"))),
        });
    }
    with_state(|st| {
        count_panel_update(st)?;
        let extension = st.id.clone();
        st.out.send(Raw::Panel(Some(Panel {
            extension,
            title,
            items,
        })));
        Ok(Vec::new())
    })
}

fn cb_panel_clear(_: &mut Vm, _: u64, _: &[Value]) -> VmResult<Vec<Value>> {
    with_state(|st| {
        count_panel_update(st)?;
        st.out.send(Raw::Panel(None));
        Ok(Vec::new())
    })
}

/// One call may not flood the host with panel updates.
fn count_panel_update(st: &mut State) -> VmResult<()> {
    st.panel_updates += 1;
    if st.panel_updates > PANEL_UPDATES_PER_CALL {
        return Err(fail(format!(
            "at most {PANEL_UPDATES_PER_CALL} panel updates per call"
        )));
    }
    Ok(())
}

fn storage<T>(f: impl FnOnce(&mut Limited) -> Result<T, String>) -> VmResult<T> {
    with_state(|st| {
        let store = st
            .storage
            .as_mut()
            .ok_or_else(|| fail("storage is not available"))?;
        f(store).map_err(|e| fail(format!("storage: {e}")))
    })
}

fn cb_storage_get(_: &mut Vm, _: u64, args: &[Value]) -> VmResult<Vec<Value>> {
    let key = string_arg(args, 0, "key")?;
    Ok(vec![
        storage(|s| s.get(&key))?.map_or(Value::Nil, Value::from),
    ])
}

fn cb_storage_set(_: &mut Vm, _: u64, args: &[Value]) -> VmResult<Vec<Value>> {
    let key = string_arg(args, 0, "key")?;
    let value = string_arg(args, 1, "value")?;
    storage(|s| s.set(&key, &value))?;
    Ok(Vec::new())
}

fn cb_storage_remove(_: &mut Vm, _: u64, args: &[Value]) -> VmResult<Vec<Value>> {
    let key = string_arg(args, 0, "key")?;
    storage(|s| s.remove(&key))?;
    Ok(Vec::new())
}

fn cb_storage_keys(vm: &mut Vm, _: u64, _: &[Value]) -> VmResult<Vec<Value>> {
    let keys = storage(|s| Ok(s.keys().map(str::to_owned).collect::<Vec<_>>()))?;
    let rt = vm.runtime_mut();
    let list = rt.create_table()?;
    for (i, key) in keys.into_iter().enumerate() {
        rt.table_set(list, &Value::Integer(i as i64 + 1), Value::from(key))?;
    }
    Ok(vec![Value::Table(list)])
}

fn host_fn(
    vm: &mut Vm,
    table: TableHandle,
    name: &str,
    cb: HostCallback,
    token: u64,
    captures: Vec<Value>,
) -> VmResult<()> {
    let f = vm.register_host_function(cb, token, captures)?;
    vm.runtime_mut().table_set(table, &Value::from(name), f)?;
    Ok(())
}

/// Builds the globals: `gacast` always, each capability table only when granted.
fn install(vm: &mut Vm, id: &str, grants: &Grants, storage_on: bool) -> VmResult<TableHandle> {
    let gacast = vm.runtime_mut().create_table()?;
    // Keeps every registered handler reachable for the collector.
    let registry = vm.runtime_mut().create_table()?;
    {
        let rt = vm.runtime_mut();
        rt.table_set(gacast, &Value::from("api"), Value::Integer(1))?;
        rt.table_set(gacast, &Value::from("extension_id"), Value::from(id))?;
    }
    host_fn(vm, gacast, "log", cb_log, LOG, vec![])?;
    host_fn(vm, gacast, "on", cb_on, ON, vec![Value::Table(registry)])?;
    vm.runtime_mut().table_set_readonly(gacast, true)?;
    vm.runtime_mut().set_global("gacast", Value::Table(gacast));

    if !grants.read_rooms.is_empty() || !grants.send_rooms.is_empty() {
        let messages = vm.runtime_mut().create_table()?;
        if !grants.read_rooms.is_empty() {
            host_fn(vm, messages, "rooms", cb_rooms, ROOMS, vec![])?;
        }
        if !grants.send_rooms.is_empty() {
            host_fn(vm, messages, "send", cb_send, SEND, vec![])?;
        }
        vm.runtime_mut().table_set_readonly(messages, true)?;
        vm.runtime_mut()
            .set_global("messages", Value::Table(messages));
    }
    if !grants.call_rooms.is_empty() {
        let calls = vm.runtime_mut().create_table()?;
        host_fn(vm, calls, "active", cb_calls_active, CALLS_ACTIVE, vec![])?;
        vm.runtime_mut().table_set_readonly(calls, true)?;
        vm.runtime_mut().set_global("calls", Value::Table(calls));
    }
    if grants.panel {
        let panel = vm.runtime_mut().create_table()?;
        host_fn(vm, panel, "set", cb_panel_set, PANEL_SET, vec![])?;
        host_fn(vm, panel, "clear", cb_panel_clear, PANEL_CLEAR, vec![])?;
        vm.runtime_mut().table_set_readonly(panel, true)?;
        vm.runtime_mut().set_global("panel", Value::Table(panel));
    }
    if storage_on {
        let storage = vm.runtime_mut().create_table()?;
        host_fn(vm, storage, "get", cb_storage_get, STORAGE_GET, vec![])?;
        host_fn(vm, storage, "set", cb_storage_set, STORAGE_SET, vec![])?;
        host_fn(
            vm,
            storage,
            "remove",
            cb_storage_remove,
            STORAGE_REMOVE,
            vec![],
        )?;
        host_fn(vm, storage, "keys", cb_storage_keys, STORAGE_KEYS, vec![])?;
        vm.runtime_mut().table_set_readonly(storage, true)?;
        vm.runtime_mut()
            .set_global("storage", Value::Table(storage));
    }
    Ok(registry)
}

/// Removes what `package` offers beyond reading Lua sources from the extension directory.
/// Hand-made bytecode is the usual way out of a Lua sandbox, so extensions only get text
/// chunks: `load` buffers reader functions up to `MAX_SOURCE` and always runs in mode "t",
/// `loadfile` always runs in mode "t", and `string.dump` is gone. Files are covered by
/// [`Sources::read`], which refuses binary chunks. `...` forwards `env` only when the caller
/// passed one, because an explicit nil env would replace `_ENV`.
const TEXT_ONLY: &str = r#"
local raw_load = load
local raw_loadfile = loadfile
local raw_type = type
local raw_concat = table.concat
load = function(chunk, name, _, ...)
  if raw_type(chunk) == "function" then
    local parts, total = {}, 0
    while true do
      local piece = chunk()
      if piece == nil or piece == "" then break end
      if raw_type(piece) ~= "string" then
        return nil, "reader function must return a string"
      end
      total = total + #piece
      if total > 1048576 then
        return nil, "chunk is too large"
      end
      parts[#parts + 1] = piece
    end
    chunk = raw_concat(parts)
  end
  return raw_load(chunk, name, "t", ...)
end
loadfile = function(filename, _, ...)
  return raw_loadfile(filename, "t", ...)
end
string.dump = nil
"#;

fn trim_package(rt: &mut Runtime) -> oximond::RuntimeResult<()> {
    if let Value::Table(package) = rt.get_global("package") {
        for name in ["loadlib", "seeall"] {
            rt.table_set(package, &Value::from(name), Value::Nil)?;
        }
        // `require` reads this and fails on nil. Empty: no native module path.
        rt.table_set(package, &Value::from("cpath"), Value::from(""))?;
    }
    Ok(())
}

fn message_table(vm: &mut Vm, m: &IncomingMessage) -> VmResult<Value> {
    let rt = vm.runtime_mut();
    let t = rt.create_table()?;
    let set = |rt: &mut Runtime, k: &str, v: Value| rt.table_set(t, &Value::from(k), v);
    set(rt, "room", Value::from(m.room.as_str()))?;
    set(rt, "sender", Value::from(m.sender.as_str()))?;
    if let Some(name) = &m.sender_name {
        set(rt, "sender_name", Value::from(name.as_str()))?;
    }
    set(rt, "body", Value::from(m.body.as_str()))?;
    set(rt, "event_id", Value::from(m.event_id.as_str()))?;
    // Milliseconds since the epoch fit a double exactly for many millennia.
    set(
        rt,
        "ts",
        Value::Integer(i64::try_from(m.ts).unwrap_or(i64::MAX)),
    )?;
    Ok(Value::Table(t))
}

/// Records the members of one room's call. No members removes the room.
fn set_call(calls: &mut Vec<IncomingCall>, call: IncomingCall) {
    calls.retain(|c| c.room != call.room);
    if !call.members.is_empty() {
        calls.push(call);
    }
}

fn is_interrupt(e: &VmError) -> bool {
    e.to_string().contains("interrupted!")
}

/// Stops the thread when it ends without having reported why.
struct ExitGuard(Reporter, Done);

impl Drop for ExitGuard {
    fn drop(&mut self) {
        self.0.stop(Message::new("ext.stop.ended"));
        STATE.with(|s| s.borrow_mut().take());
        self.1.set();
    }
}

pub(crate) fn run(p: Params) {
    let _guard = ExitGuard(p.reporter.clone(), p.done.clone());
    let Params {
        manifest,
        dir,
        grants,
        room_names,
        calls,
        storage,
        limits,
        reporter,
        inbox,
        interrupt,
        abandoned,
        done: _,
    } = p;
    let id = manifest.id.clone();

    let sources = match Sources::new(&dir) {
        Ok(s) => s,
        Err(e) => return reporter.stop(Message::with_error("ext.stop.folder", e)),
    };
    let (reader, resolver) = (sources.clone(), sources.clone());
    let built = Lua::builder()
        .profile(CompatibilityProfile::Lua54)
        .execution_mode(ExecutionMode::Interpreter)
        .standard_library(StandardLibrary::Pure)
        .luajit_default_extensions(false)
        .source_reader(move |path| reader.read(path))
        .module_resolver(move |name| resolver.module(name))
        .package_path("?.lua;?/init.lua")
        .host_installer(trim_package)
        .build();
    let mut lua = match built {
        Ok(lua) => lua,
        Err(e) => return reporter.stop(Message::with_error("ext.stop.vm", e)),
    };
    lua.vm_mut().set_interrupt_flag(Arc::clone(&interrupt));
    if let Err(e) = lua.exec(TEXT_ONLY) {
        return reporter.stop(Message::with_error("ext.stop.vm", e));
    }

    let wants_storage = grants.storage;
    let store = match (wants_storage, storage) {
        (true, Some(factory)) => match factory().and_then(Limited::open) {
            Ok(s) => Some(s),
            Err(e) => return reporter.stop(Message::with_error("ext.stop.storage", e)),
        },
        (true, None) => return reporter.stop(Message::new("ext.stop.no_storage")),
        (false, _) => None,
    };

    let registry = match install(lua.vm_mut(), &id, &grants, store.is_some()) {
        Ok(r) => r,
        Err(e) => return reporter.stop(Message::with_error("ext.stop.api", e)),
    };
    STATE.with(|cell| {
        *cell.borrow_mut() = Some(State {
            id: id.clone(),
            grants,
            room_names,
            calls,
            handlers: Vec::new(),
            registry: Some(registry),
            logs: Window::default(),
            sends: Window::default(),
            storage: store,
            out: reporter.clone(),
            panel_updates: 0,
        });
    });

    let watchdog = {
        let stuck = reporter.clone();
        let abandoned = Arc::clone(&abandoned);
        match Watchdog::spawn(
            limits.slice,
            limits.grace,
            Arc::clone(&interrupt),
            move || {
                abandoned.store(true, Ordering::SeqCst);
                stuck.stop(slice_message());
            },
        ) {
            Ok(w) => w,
            Err(e) => return reporter.stop(Message::with_error("ext.stop.thread", e)),
        }
    };

    reporter.send(Raw::Error(None));

    // Load: read, compile and run the entry file within one slice.
    let source = match sources.read(Some(manifest.entry.as_bytes())) {
        Ok(s) => s,
        Err(e) => {
            return reporter.stop(
                Message::with_error("ext.stop.read", e).with("file", manifest.entry.as_str()),
            );
        }
    };
    let chunk = match lua.compile(format!("@{}", manifest.entry), source) {
        Ok(c) => c,
        Err(e) => return fail_load(&reporter, &id, &e.to_string()),
    };
    reset_slice();
    watchdog.arm();
    let ran = lua.execute(&chunk);
    let fired = watchdog.disarm();
    if reporter.shutdown.load(Ordering::SeqCst) {
        return;
    }
    if fired {
        return reporter.stop(slice_message());
    }
    if let Err(e) = ran {
        return fail_load(&reporter, &id, &e.to_string());
    }
    reporter.send(Raw::Status(ExtStatus::Running));

    let mut errors: VecDeque<Instant> = VecDeque::new();
    while let Ok(msg) = inbox.recv() {
        if reporter.shutdown.load(Ordering::SeqCst) || reporter.stopped.load(Ordering::SeqCst) {
            return;
        }
        let (event, arg) = match msg {
            ToVm::Message(m) => ("message", message_table(lua.vm_mut(), &m)),
            ToVm::Call(c) => {
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        set_call(&mut st.calls, c.clone());
                    }
                });
                ("call", call_table(lua.vm_mut(), &c))
            }
            ToVm::PanelButton(b) => ("panel_button", Ok(Value::from(b))),
            ToVm::RoomNames(names) => {
                // Not an event for Lua: the next `messages.rooms()` call reads them.
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.room_names = names;
                    }
                });
                continue;
            }
        };
        let arg = match arg {
            Ok(a) => a,
            Err(e) => {
                reporter.send(Raw::Error(Some(e.to_string())));
                continue;
            }
        };
        let handlers: Vec<Value> = STATE.with(|cell| {
            cell.borrow().as_ref().map_or_else(Vec::new, |st| {
                st.handlers
                    .iter()
                    .filter(|(name, _)| name == event)
                    .map(|(_, f)| f.clone())
                    .collect()
            })
        });
        if handlers.is_empty() {
            continue;
        }
        // All handlers for one event share a single time slice and panel-update budget.
        reset_slice();
        watchdog.arm();
        for handler in handlers {
            let result = lua.vm_mut().call_value(handler, vec![arg.clone()]);
            if reporter.shutdown.load(Ordering::SeqCst) {
                watchdog.disarm();
                return;
            }
            let Err(e) = result else { continue };
            if is_interrupt(&e) {
                watchdog.disarm();
                return reporter.stop(slice_message());
            }
            let raw_text = e.to_string();
            let text = truncate(&raw_text, LOG_MAX_BYTES).to_owned();
            tracing::warn!(extension = %id, "handler for {event} failed: {text}");
            let now = Instant::now();
            errors.push_back(now);
            while errors
                .front()
                .is_some_and(|t| now.duration_since(*t) > ERROR_WINDOW)
            {
                errors.pop_front();
            }
            reporter.send(Raw::Error(Some(text.clone())));
            if errors.len() >= ERRORS_BEFORE_STOP {
                watchdog.disarm();
                return reporter.stop(Message::with_error("ext.stop.errors", &text));
            }
        }
        let fired = watchdog.disarm();
        if reporter.shutdown.load(Ordering::SeqCst) {
            return;
        }
        if fired {
            return reporter.stop(slice_message());
        }
    }
}

fn fail_load(reporter: &Reporter, id: &str, text: &str) {
    let text = truncate(text, LOG_MAX_BYTES);
    tracing::warn!(extension = %id, "load failed: {text}");
    reporter.send(Raw::Error(Some(text.to_owned())));
    reporter.stop(Message::with_error("ext.stop.load", text));
}

fn reset_slice() {
    STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            st.panel_updates = 0;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_allows_n_per_minute() {
        let start = Instant::now();
        let mut w = Window::default();
        for _ in 0..10 {
            assert!(w.allow(start, 10));
        }
        assert!(!w.allow(start, 10));
        assert!(!w.allow(start + Duration::from_secs(59), 10));
        assert!(w.allow(start + Duration::from_secs(60), 10));
    }

    #[test]
    fn truncate_cuts_at_a_character_boundary() {
        assert_eq!(truncate("hello", 10), "hello");
        assert_eq!(truncate("hello", 3), "hel");
        // 'é' is two bytes: a cut in the middle backs up.
        assert_eq!(truncate("aé", 2), "a");
        assert_eq!(truncate("aé", 3), "aé");
        assert_eq!(truncate(&"x".repeat(2000), 1024).len(), 1024);
    }

    #[test]
    fn grants_keep_only_what_the_manifest_asked_for() {
        let g = |capability, rooms: &[&str]| CapabilityGrant {
            capability,
            granted: true,
            rooms: rooms.iter().map(|r| RoomId::new(*r).unwrap()).collect(),
        };
        let all = [
            g(Capability::MessagesRead, &["!a:x"]),
            g(Capability::MessagesSend, &["!a:x"]),
            g(Capability::Panel, &[]),
            g(Capability::Storage, &[]),
        ];
        let some = Grants::new(&[Capability::MessagesRead, Capability::Panel], &all);
        assert_eq!(some.read_rooms.len(), 1);
        assert!(some.send_rooms.is_empty());
        assert!(some.panel && !some.storage);
        assert_eq!(Grants::new(&[], &all), Grants::default());
    }
}
