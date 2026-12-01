//! Runs the extensions of the active account.
//!
//! One std thread owns the [`ExtensionHost`]. Starting and stopping a VM waits for its thread,
//! and the account database is blocking GlueSQL, so none of this runs on the UI thread or on a
//! runtime worker (SOUL rule 1). The runtime talks to it through a channel and gets
//! `Event`s back through the same queue as the Matrix adapter.
//!
//! Extensions are installed once per data dir (`<data dir>/extensions/<id>/`). Whether one is
//! enabled, and what it may do, is per account and lives in the account's sealed database. The
//! database is opened for each change and closed again: redb allows one open handle per file, and
//! the engine also writes the refreshed session there.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

use gacast_core::{
    AccountId, Capability, CapabilityGrant, Command, Event, ExtStatus, ExtensionInfo, ListDiff,
    Membership, Message, PendingOp, RoomId, RoomSummary,
};
use gacast_ext::{
    ExtensionHost, ExtensionStorage, HostEvent, INSTALL_ID, IncomingCall, IncomingMessage,
    InstallError, Installed, Manifest, StartSpec, StorageFactory,
};
use gacast_matrix::MatrixHandle;
use gacast_platform::SealedBox;
use gacast_store::{AccountDb, ExtensionDb, ExtensionGrant, Key, remove_extension_db};
use tokio::sync::{mpsc::UnboundedSender, oneshot};

use crate::{bridge::Item, engine::AccountFiles, guard::assert_off_ui_thread};

type KeyBytes = SealedBox<[u8; 32]>;

enum Msg {
    Activate {
        account: AccountId,
        dir: PathBuf,
        key: KeyBytes,
    },
    Deactivate {
        account: AccountId,
        done: oneshot::Sender<()>,
    },
    Command(Command),
    Message(IncomingMessage),
    /// The members of a room's call changed.
    Call(IncomingCall),
    /// The display names of the account's joined rooms, for `messages.rooms()`.
    Rooms(Vec<(RoomId, String)>),
    Shutdown,
}

/// The runtime's handle on the extension thread.
pub(crate) struct Extensions {
    tx: mpsc::Sender<Msg>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Extensions {
    pub(crate) fn start(
        data_dir: &Path,
        queue: UnboundedSender<Item>,
        matrix: MatrixHandle,
        files: AccountFiles,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let worker = Worker {
            root: data_dir.join("extensions"),
            queue,
            matrix,
            files,
            host: ExtensionHost::new(),
            account: None,
            status: HashMap::new(),
            errors: HashMap::new(),
            room_names: Vec::new(),
            calls: Vec::new(),
        };
        let spawned = std::thread::Builder::new()
            .name("gacast-extensions".to_owned())
            .spawn(move || worker.run(&rx));
        let thread = match spawned {
            Ok(handle) => Some(handle),
            Err(e) => {
                tracing::warn!("could not start the extension thread: {e}");
                None
            }
        };
        Self { tx, thread }
    }

    /// Makes `account` the one whose extensions run. A no-op if it already is.
    pub(crate) fn activate(&self, account: AccountId, dir: PathBuf, key: KeyBytes) {
        let _ = self.tx.send(Msg::Activate { account, dir, key });
    }

    /// Stops the extensions of `account` if they run, and returns once they have stopped.
    pub(crate) async fn deactivate(&self, account: AccountId) {
        let (done, wait) = oneshot::channel();
        if self.tx.send(Msg::Deactivate { account, done }).is_ok() {
            let _ = wait.await;
        }
    }

    pub(crate) fn command(&self, cmd: Command) {
        let _ = self.tx.send(Msg::Command(cmd));
    }

    pub(crate) fn message(&self, msg: IncomingMessage) {
        let _ = self.tx.send(Msg::Message(msg));
    }

    /// Hands over the members of a room's call. Extensions with `calls.read` for the room see
    /// the change.
    pub(crate) fn call(&self, call: IncomingCall) {
        let _ = self.tx.send(Msg::Call(call));
    }

    /// Hands over the names of the joined rooms. Running extensions that may read a room see
    /// its new name at their next `messages.rooms()` call.
    pub(crate) fn rooms(&self, names: Vec<(RoomId, String)>) {
        let _ = self.tx.send(Msg::Rooms(names));
    }
}

impl Drop for Extensions {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Shutdown);
        // No database handle may outlive the app: the next one opens the same files.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct ActiveAccount {
    id: AccountId,
    dir: PathBuf,
    key: KeyBytes,
}

struct Worker {
    root: PathBuf,
    queue: UnboundedSender<Item>,
    matrix: MatrixHandle,
    files: AccountFiles,
    host: ExtensionHost,
    account: Option<ActiveAccount>,
    /// The last status each extension reported.
    status: HashMap<String, ExtStatus>,
    errors: HashMap<String, Message>,
    /// The display names of the joined rooms, as the engine last sent them.
    room_names: Vec<(RoomId, String)>,
    /// Who is in each room's call, as the engine last sent it. Rooms without a call are absent.
    calls: Vec<IncomingCall>,
}

/// How often the thread looks for reports from the VMs while no message arrives.
const POLL: Duration = Duration::from_millis(20);

impl Worker {
    fn run(mut self, rx: &mpsc::Receiver<Msg>) {
        loop {
            match rx.recv_timeout(POLL) {
                Ok(Msg::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Ok(msg) => self.handle(msg),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            // Call updates a full inbox refused go out as soon as there is room.
            self.host.flush_calls();
            self.forward_reports();
        }
        self.host.stop_all();
    }

    fn emit(&self, event: Event) {
        let _ = self.queue.send(Item::Event(event));
    }

    fn handle(&mut self, msg: Msg) {
        assert_off_ui_thread("extensions");
        match msg {
            Msg::Activate { account, dir, key } => {
                if self
                    .account
                    .as_ref()
                    .is_some_and(|a| a.id == account && a.dir == dir && *a.key == *key)
                {
                    return;
                }
                self.deactivate();
                self.account = Some(ActiveAccount {
                    id: account,
                    dir,
                    key,
                });
                self.reload(true);
            }
            Msg::Deactivate { account, done } => {
                if self.account.as_ref().is_some_and(|a| a.id == account) {
                    self.deactivate();
                }
                let _ = done.send(());
            }
            Msg::Message(msg) => {
                let got = self.host.deliver_message(&msg);
                tracing::debug!(
                    "message {} in {} went to {got} extension(s)",
                    msg.event_id.as_str(),
                    msg.room.as_str()
                );
            }
            Msg::Call(call) => {
                let known = self.calls.iter().any(|c| c.room == call.room);
                self.calls.retain(|c| c.room != call.room);
                if !call.members.is_empty() {
                    self.calls.push(call.clone());
                }
                // A room that never had a call and still has none is no change.
                if known || !call.members.is_empty() {
                    self.host.deliver_call(&call);
                }
            }
            Msg::Rooms(names) => {
                self.host.set_room_names(&names);
                self.room_names = names;
            }
            Msg::Command(cmd) => self.command(cmd),
            Msg::Shutdown => {}
        }
    }

    fn deactivate(&mut self) {
        self.host.stop_all();
        self.account = None;
        self.status.clear();
        self.errors.clear();
        self.calls.clear();
        self.room_names.clear();
    }

    fn forward_reports(&mut self) {
        for report in self.host.drain() {
            match report {
                HostEvent::Status { id, status } => {
                    self.status.insert(id.clone(), status.clone());
                    self.emit(Event::ExtensionStatus { id, status });
                }
                HostEvent::Error { id, error } => {
                    // The extension's own error text is raw: it is shown, not translated.
                    let error = error.map(|e| Message::with_error("err.external", e));
                    match &error {
                        Some(e) => self.errors.insert(id.clone(), e.clone()),
                        None => self.errors.remove(&id),
                    };
                    self.emit(Event::ExtensionError { id, error });
                }
                HostEvent::Panel { id, panel } => self.emit(Event::PanelChanged { id, panel }),
                // The normal send path (send queue, trust handling, local echo), as plain text.
                HostEvent::Send { room, body, .. } => {
                    self.matrix.send(Command::SendPlainText { room, body });
                }
            }
        }
    }

    /// Reads installed extensions and this account's grants, tells core, and with `start` runs
    /// the enabled ones.
    fn reload(&mut self, start: bool) {
        let infos = match self.snapshot() {
            Ok(infos) => infos,
            Err(e) => {
                tracing::warn!("could not read the extensions: {}", e.describe());
                return;
            }
        };
        let to_start: Vec<String> = infos
            .iter()
            .filter(|i| i.enabled && !matches!(i.status, ExtStatus::Invalid(_)))
            .map(|i| i.id.clone())
            .collect();
        self.emit(Event::ExtensionsChanged(infos));
        if start {
            for id in to_start {
                self.start(&id);
            }
        }
    }

    fn with_db<R>(
        &self,
        f: impl FnOnce(&mut AccountDb) -> gacast_store::Result<R>,
    ) -> Result<R, Message> {
        let account = self
            .account
            .as_ref()
            .ok_or_else(|| Message::new("err.not_signed_in"))?;
        let _held = self.files.lock().unwrap_or_else(|p| p.into_inner());
        let mut db = AccountDb::open(&account.dir, &Key::from_bytes(*account.key))
            .map_err(|e| Message::with_error("app.open_account_db", e))?;
        f(&mut db).map_err(|e| Message::with_error("err.external", e))
    }

    fn installed(&self) -> Result<Vec<Installed>, Message> {
        gacast_ext::scan(&self.root).map_err(|e| Message::with_error("ext.read_failed", e))
    }

    /// Drops the stored state of any extension whose install is not the one the state was
    /// recorded for, together with its storage database. This keeps what a removed extension
    /// left on this account from applying to a later install of the same id.
    fn sync_installs(&self, installed: &[Installed]) -> Result<(), Message> {
        let mut tokens = Vec::with_capacity(installed.len());
        for i in installed {
            // Fail closed if `.install-id` cannot be read or written: never silently inherit
            // stale grants or storage for an extension whose install identity is unknown.
            let token =
                install_token(&i.dir).map_err(|e| Message::with_error("ext.read_failed", e))?;
            tokens.push((i.id.clone(), token));
        }
        let stale = self.with_db(|db| {
            let mut stale = Vec::new();
            for (id, token) in &tokens {
                if db.sync_extension_install(id, token)? {
                    stale.push(id.clone());
                }
            }
            Ok(stale)
        })?;
        if let Some(account) = &self.account {
            for id in stale {
                remove_extension_db(&account.dir, &id)
                    .map_err(|e| Message::with_error("err.external", e))?;
            }
        }
        Ok(())
    }

    fn snapshot(&self) -> Result<Vec<ExtensionInfo>, Message> {
        let installed = self.installed()?;
        self.sync_installs(&installed)?;
        let (grants, enabled) = self.with_db(|db| {
            let grants = db.extension_grants()?;
            let mut enabled = Vec::new();
            for i in &installed {
                if db.extension_enabled(&i.id)? {
                    enabled.push(i.id.clone());
                }
            }
            Ok((grants, enabled))
        })?;
        Ok(installed
            .into_iter()
            .map(|i| {
                let on = enabled.contains(&i.id);
                match i.manifest {
                    Ok(m) => ExtensionInfo {
                        status: if on {
                            self.status
                                .get(&i.id)
                                .cloned()
                                .unwrap_or(ExtStatus::Running)
                        } else {
                            ExtStatus::Disabled
                        },
                        capabilities: core_grants(&m, &i.id, &grants),
                        last_error: self.errors.get(&i.id).cloned(),
                        id: m.id,
                        name: m.name,
                        version: m.version,
                        description: m.description,
                        enabled: on,
                    },
                    Err(why) => ExtensionInfo {
                        id: i.id.clone(),
                        name: i.id,
                        version: String::new(),
                        description: String::new(),
                        enabled: false,
                        status: ExtStatus::Invalid(why),
                        capabilities: Vec::new(),
                        last_error: None,
                    },
                }
            })
            .collect())
    }

    /// (Re)starts one extension with the grants stored now.
    fn start(&mut self, id: &str) {
        let spec = self.installed().and_then(|installed| {
            let found = installed
                .into_iter()
                .find(|i| i.id == id)
                .ok_or_else(|| Message::new("ext.not_installed").with("id", id))?;
            let manifest = found.manifest.map_err(|why| {
                Message::new("ext.is_invalid")
                    .with("id", id)
                    .with("why", why)
            })?;
            self.sync_installs(std::slice::from_ref(&Installed {
                id: found.id.clone(),
                dir: found.dir.clone(),
                manifest: Ok(manifest.clone()),
            }))?;
            let grants = self.with_db(|db| db.extension_grants())?;
            let account = self
                .account
                .as_ref()
                .ok_or_else(|| Message::new("err.not_signed_in"))?;
            let granted = core_grants(&manifest, id, &grants);
            // Only rooms the extension may read are named, so a room it cannot see leaks nothing.
            let room_names = self
                .room_names
                .iter()
                .filter(|(room, _)| {
                    granted
                        .iter()
                        .any(|g| g.capability == Capability::MessagesRead && g.rooms.contains(room))
                })
                .cloned()
                .collect();
            let mut spec = StartSpec::new(manifest.clone(), found.dir, granted);
            spec.room_names = room_names;
            spec.calls = self.calls.clone();
            if manifest.capabilities.contains(&Capability::Storage) {
                spec.storage = Some(storage_factory(
                    account.dir.clone(),
                    manifest.id.clone(),
                    account.key.clone(),
                ));
            }
            Ok(spec)
        });
        self.errors.remove(id);
        self.status.insert(id.to_owned(), ExtStatus::Running);
        // A new instance has drawn nothing yet. Without this, a restart after a grant change
        // (Running to Running) would keep the old panel, whose buttons the new VM never drew.
        self.emit(Event::PanelChanged {
            id: id.to_owned(),
            panel: None,
        });
        let started = spec.and_then(|spec| self.host.start(spec));
        if let Err(e) = started {
            tracing::warn!("could not start {id}: {}", e.describe());
            let status = ExtStatus::Stopped(e.clone());
            self.status.insert(id.to_owned(), status.clone());
            self.errors.insert(id.to_owned(), e.clone());
            self.emit(Event::ExtensionStatus {
                id: id.to_owned(),
                status,
            });
            self.emit(Event::ExtensionError {
                id: id.to_owned(),
                error: Some(e),
            });
        }
    }

    /// The directory of every account the data dir holds.
    fn account_dirs(&self) -> Vec<PathBuf> {
        let Some(data) = self.root.parent() else {
            return Vec::new();
        };
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(data.join("accounts"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .collect();
        if let Some(a) = &self.account
            && !dirs.contains(&a.dir)
        {
            dirs.push(a.dir.clone());
        }
        dirs
    }

    fn command(&mut self, cmd: Command) {
        match cmd {
            Command::AddExtension { path } => {
                let result = if self.account.is_none() {
                    Err(Message::new("ext.sign_in_first"))
                } else {
                    gacast_ext::install(Path::new(&path), &self.root).map_err(|e| match e {
                        InstallError::Manifest(why) => why,
                        e => Message::with_error("err.external", e),
                    })
                };
                let error = result.err();
                if error.is_none() {
                    self.reload(false);
                }
                self.emit(Event::OpFinished {
                    op: PendingOp::AddExtension,
                    error,
                });
            }
            Command::RemoveExtension { id } => {
                self.host.stop(&id);
                self.status.remove(&id);
                self.errors.remove(&id);
                let removed = gacast_ext::remove(&self.root, &id)
                    .map_err(|e| Message::with_error("err.external", e))
                    .and_then(|()| {
                        // The install is per data dir, so the storage of every account goes.
                        // Continue cleaning up remaining accounts and grants even if one fails.
                        let mut first_err: Option<Message> = None;
                        for dir in self.account_dirs() {
                            if let Err(e) = remove_extension_db(&dir, &id) {
                                tracing::warn!("removing extension db for {id} failed: {e}");
                                if first_err.is_none() {
                                    first_err = Some(Message::with_error("err.external", e));
                                }
                            }
                        }
                        if let Err(e) = self.with_db(|db| db.forget_extension(&id))
                            && first_err.is_none()
                        {
                            first_err = Some(e);
                        }
                        match first_err {
                            Some(e) => Err(e),
                            None => Ok(()),
                        }
                    });
                if let Err(e) = removed {
                    tracing::warn!("removing {id} failed: {}", e.describe());
                }
                self.reload(false);
            }
            Command::EnableExtension { id } => {
                match self.with_db(|db| db.set_extension_enabled(&id, true)) {
                    Ok(()) => self.start(&id),
                    Err(e) => self.fail(&id, e),
                }
            }
            Command::DisableExtension { id } => {
                match self.with_db(|db| db.set_extension_enabled(&id, false)) {
                    Ok(()) => {
                        self.host.stop(&id);
                        self.status.remove(&id);
                        self.emit(Event::ExtensionStatus {
                            id,
                            status: ExtStatus::Disabled,
                        });
                    }
                    Err(e) => self.fail(&id, e),
                }
            }
            Command::GrantCapability {
                id,
                capability,
                room,
            } => {
                let grant = ExtensionGrant {
                    extension: id.clone(),
                    capability: capability.as_str().to_owned(),
                    room: room.map(|r| r.to_string()),
                };
                self.changed_grants(&id, |db| db.add_extension_grant(&grant));
            }
            Command::RevokeCapability {
                id,
                capability,
                room,
            } => {
                let room = room.map(|r| r.to_string());
                self.changed_grants(&id, |db| {
                    db.remove_extension_grant(&id, capability.as_str(), room.as_deref())
                });
            }
            Command::RestartExtension { id } => self.start(&id),
            Command::PanelButton { id, button } => {
                self.host.panel_button(&id, &button);
            }
            _ => {}
        }
    }

    /// Stores a grant change, then restarts the extension if it runs: nothing is removed from a
    /// live VM. A failure puts core back in line with what is stored.
    fn changed_grants(
        &mut self,
        id: &str,
        change: impl FnOnce(&mut AccountDb) -> gacast_store::Result<()>,
    ) {
        match self.with_db(change) {
            Ok(()) => {
                let enabled = self.with_db(|db| db.extension_enabled(id)).unwrap_or(false);
                if enabled {
                    self.start(id);
                }
            }
            Err(e) => self.fail(id, e),
        }
    }

    fn fail(&mut self, id: &str, error: Message) {
        tracing::warn!("extension {id}: {}", error.describe());
        self.errors.insert(id.to_owned(), error);
        self.reload(false);
    }
}

/// Follows the room list the adapter reports and says when the names of the joined rooms
/// change. Extensions read these names through `messages.rooms()`.
#[derive(Default)]
pub(crate) struct RoomNames {
    /// The account the rooms came from. The adapter's room list carries no account, so the
    /// caller says which one is active.
    owner: Option<AccountId>,
    rooms: Vec<RoomSummary>,
    sent: Vec<(RoomId, String)>,
}

impl RoomNames {
    /// Applies a list diff. Returns the joined rooms' names when they differ from the last ones
    /// returned. An unread count or a new invite changes nothing here.
    pub(crate) fn apply(
        &mut self,
        account: Option<&AccountId>,
        diff: &ListDiff<RoomSummary>,
    ) -> Option<Vec<(RoomId, String)>> {
        self.owner = account.cloned();
        diff.apply(&mut self.rooms);
        self.changed()
    }

    /// Forgets every room when `account` is the one they came from. A sign-out of another
    /// account leaves the names alone.
    pub(crate) fn clear(&mut self, account: &AccountId) -> Option<Vec<(RoomId, String)>> {
        if self.owner.as_ref().is_some_and(|o| o != account) {
            return None;
        }
        self.owner = None;
        self.rooms.clear();
        self.changed()
    }

    fn changed(&mut self) -> Option<Vec<(RoomId, String)>> {
        let names: Vec<(RoomId, String)> = self
            .rooms
            .iter()
            .filter(|r| r.membership == Membership::Joined)
            .map(|r| (r.id.clone(), r.name.clone()))
            .collect();
        (names != self.sent).then(|| {
            self.sent.clone_from(&names);
            names
        })
    }
}

/// The random token of the install in `dir`, created if the install has none yet.
fn install_token(dir: &Path) -> std::io::Result<String> {
    let path = dir.join(INSTALL_ID);
    if let Ok(t) = std::fs::read_to_string(&path)
        && t.len() == 64
    {
        return Ok(t);
    }
    let key = Key::random();
    let token: String = key.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
    std::fs::write(&path, &token)?;
    Ok(token)
}

/// The grants of `manifest`'s capabilities, from the rows of the account database.
fn core_grants(manifest: &Manifest, id: &str, rows: &[ExtensionGrant]) -> Vec<CapabilityGrant> {
    manifest
        .capabilities
        .iter()
        .map(|&capability| {
            let mine = rows
                .iter()
                .filter(|r| r.extension == id && r.capability == capability.as_str());
            let rooms: Vec<RoomId> = mine
                .clone()
                .filter_map(|r| r.room.as_deref().and_then(|r| RoomId::new(r).ok()))
                .collect();
            let granted = if capability.room_scoped() {
                !rooms.is_empty()
            } else {
                mine.count() > 0
            };
            CapabilityGrant {
                capability,
                granted,
                rooms,
            }
        })
        .collect()
}

/// Opens the extension's database on the extension's own thread using a domain-separated
/// per-extension subkey derived on the host thread, so the VM thread never receives the account
/// master key.
fn storage_factory(dir: PathBuf, id: String, key: KeyBytes) -> StorageFactory {
    let ext_key = gacast_platform::SealedBox::new(*Key::from_bytes(*key).extension(&id).as_bytes());
    Box::new(move || {
        let db = ExtensionDb::open_with_derived_key(&dir, &id, &Key::from_bytes(*ext_key))
            .map_err(|e| e.to_string())?;
        Ok(Box::new(db) as Box<dyn ExtensionStorage>)
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gacast_core::PanelItem;
    use gacast_matrix::MatrixService;
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::*;
    use crate::bridge::Sink;

    struct Rig {
        ext: Extensions,
        rx: UnboundedReceiver<Item>,
        data: tempfile::TempDir,
        account: AccountId,
    }

    const MANIFEST: &str = "id = \"org.test.counter\"\nname = \"Counter\"\nversion = \"1.0.0\"\napi = 1\ncapabilities = [\"panel\"]\n";
    const MAIN: &str = "panel.set { title = 'Counter', items = { { kind = 'text', text = '0' } } }";

    impl Rig {
        fn start() -> Self {
            let data = tempfile::tempdir().unwrap();
            let (queue, rx) = tokio::sync::mpsc::unbounded_channel();
            let matrix = MatrixService::spawn(
                tokio::runtime::Handle::current(),
                data.path(),
                Arc::new(Sink(queue.clone(), Default::default())),
            );
            let files = AccountFiles::default();
            let ext = Extensions::start(data.path(), queue, matrix, files);
            let account = AccountId::new("@a:x").unwrap();
            ext.activate(
                account.clone(),
                data.path().join("accounts/a"),
                SealedBox::new([9; 32]),
            );
            Self {
                ext,
                rx,
                data,
                account,
            }
        }

        fn source(&self) -> PathBuf {
            self.source_with(MANIFEST, MAIN)
        }

        fn source_with(&self, manifest: &str, main: &str) -> PathBuf {
            let src = self.data.path().join("src");
            std::fs::create_dir_all(&src).unwrap();
            std::fs::write(src.join("extension.toml"), manifest).unwrap();
            std::fs::write(src.join("main.lua"), main).unwrap();
            src
        }

        /// The next event for which `pick` returns something.
        async fn next<T>(&mut self, pick: impl Fn(&Event) -> Option<T>) -> T {
            let wait = async {
                loop {
                    let Some(Item::Event(e)) = self.rx.recv().await else {
                        continue;
                    };
                    if let Some(found) = pick(&e) {
                        return found;
                    }
                }
            };
            tokio::time::timeout(Duration::from_secs(20), wait)
                .await
                .expect("no matching event")
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn add_grant_enable_run_remove() {
        let mut rig = Rig::start();
        let src = rig.source();
        rig.ext.command(Command::AddExtension {
            path: src.to_string_lossy().into_owned(),
        });
        let list = rig
            .next(|e| match e {
                // Activating the account sent an empty list first.
                Event::ExtensionsChanged(l) if !l.is_empty() => Some(l.clone()),
                _ => None,
            })
            .await;
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "org.test.counter");
        assert!(!list[0].enabled && list[0].status == ExtStatus::Disabled);
        assert_eq!(
            list[0].capabilities,
            vec![CapabilityGrant::requested(Capability::Panel)]
        );
        rig.next(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::AddExtension,
                    error: None
                }
            )
            .then_some(())
        })
        .await;
        // The same folder again is refused with a reason.
        rig.ext.command(Command::AddExtension {
            path: src.to_string_lossy().into_owned(),
        });
        let err = rig
            .next(|e| match e {
                Event::OpFinished {
                    op: PendingOp::AddExtension,
                    error: Some(m),
                } => Some(m.clone()),
                _ => None,
            })
            .await;
        assert!(
            err.text_arg("error")
                .is_some_and(|e| e.contains("already installed")),
            "{}",
            err.describe()
        );

        let id = "org.test.counter".to_owned();
        rig.ext.command(Command::GrantCapability {
            id: id.clone(),
            capability: Capability::Panel,
            room: None,
        });
        rig.ext.command(Command::EnableExtension { id: id.clone() });
        let panel = rig
            .next(|e| match e {
                Event::PanelChanged { panel: Some(p), .. } => Some(p.clone()),
                _ => None,
            })
            .await;
        assert_eq!(panel.items, vec![PanelItem::Text("0".into())]);

        // The flag and the grant are in the account's sealed database.
        rig.ext.deactivate(rig.account.clone()).await;
        {
            let mut db = AccountDb::open(
                &rig.data.path().join("accounts/a"),
                &Key::from_bytes([9; 32]),
            )
            .unwrap();
            assert!(db.extension_enabled(&id).unwrap());
            let grants = db.extension_grants().unwrap();
            assert_eq!(grants.len(), 1);
            assert_eq!(grants[0].capability, "panel");
        }

        // Back on the account the extension starts by itself, with its grant.
        rig.ext.activate(
            rig.account.clone(),
            rig.data.path().join("accounts/a"),
            SealedBox::new([9; 32]),
        );
        rig.next(|e| match e {
            Event::PanelChanged { panel: Some(_), .. } => Some(()),
            _ => None,
        })
        .await;

        rig.ext.command(Command::RemoveExtension { id: id.clone() });
        let list = rig
            .next(|e| match e {
                Event::ExtensionsChanged(l) if l.is_empty() => Some(l.clone()),
                _ => None,
            })
            .await;
        assert!(list.is_empty());
        assert!(!rig.data.path().join("extensions/org.test.counter").exists());
        let mut db = AccountDb::open(
            &rig.data.path().join("accounts/a"),
            &Key::from_bytes([9; 32]),
        )
        .unwrap();
        assert!(db.extension_grants().unwrap().is_empty());
        assert!(!db.extension_enabled(&id).unwrap());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_reinstall_does_not_inherit_another_accounts_state() {
        let mut rig = Rig::start();
        let src = rig.source();
        let id = "org.test.counter".to_owned();
        let b = AccountId::new("@b:x").unwrap();
        let (dir_a, dir_b) = (
            rig.data.path().join("accounts/a"),
            rig.data.path().join("accounts/b"),
        );
        rig.ext.command(Command::AddExtension {
            path: src.to_string_lossy().into_owned(),
        });
        rig.next(|e| matches!(e, Event::ExtensionsChanged(l) if !l.is_empty()).then_some(()))
            .await;
        // Account b grants and enables it.
        rig.ext.deactivate(rig.account.clone()).await;
        rig.ext
            .activate(b.clone(), dir_b.clone(), SealedBox::new([8; 32]));
        rig.next(|e| matches!(e, Event::ExtensionsChanged(l) if !l.is_empty()).then_some(()))
            .await;
        rig.ext.command(Command::GrantCapability {
            id: id.clone(),
            capability: Capability::Panel,
            room: None,
        });
        rig.ext.command(Command::EnableExtension { id: id.clone() });
        rig.next(|e| matches!(e, Event::PanelChanged { panel: Some(_), .. }).then_some(()))
            .await;
        rig.ext.deactivate(b.clone()).await;
        // Account a removes it and installs the same id again.
        rig.ext
            .activate(rig.account.clone(), dir_a, SealedBox::new([9; 32]));
        rig.next(|e| matches!(e, Event::ExtensionsChanged(l) if !l.is_empty()).then_some(()))
            .await;
        rig.ext.command(Command::RemoveExtension { id: id.clone() });
        rig.next(|e| matches!(e, Event::ExtensionsChanged(l) if l.is_empty()).then_some(()))
            .await;
        assert!(!dir_b.join("ext").join(format!("{id}.db")).exists());
        rig.ext.command(Command::AddExtension {
            path: src.to_string_lossy().into_owned(),
        });
        rig.next(|e| matches!(e, Event::ExtensionsChanged(l) if !l.is_empty()).then_some(()))
            .await;
        // Back on b: disabled, no grants, nothing started.
        rig.ext.deactivate(rig.account.clone()).await;
        rig.ext.activate(b, dir_b, SealedBox::new([8; 32]));
        let list = rig
            .next(|e| match e {
                Event::ExtensionsChanged(l) if !l.is_empty() => Some(l.clone()),
                _ => None,
            })
            .await;
        assert!(!list[0].enabled && list[0].status == ExtStatus::Disabled);
        assert_eq!(
            list[0].capabilities,
            vec![CapabilityGrant::requested(Capability::Panel)]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn activating_the_same_account_again_follows_the_new_key() {
        let mut rig = Rig::start();
        let src = rig.source();
        let id = "org.test.counter".to_owned();
        rig.ext.command(Command::AddExtension {
            path: src.to_string_lossy().into_owned(),
        });
        rig.next(|e| matches!(e, Event::ExtensionsChanged(l) if !l.is_empty()).then_some(()))
            .await;
        // A re-login: same account, new directory and key.
        rig.ext.activate(
            rig.account.clone(),
            rig.data.path().join("accounts/a2"),
            SealedBox::new([7; 32]),
        );
        rig.next(|e| matches!(e, Event::ExtensionsChanged(l) if !l.is_empty()).then_some(()))
            .await;
        rig.ext.command(Command::GrantCapability {
            id: id.clone(),
            capability: Capability::Panel,
            room: None,
        });
        rig.ext.command(Command::EnableExtension { id });
        rig.next(|e| matches!(e, Event::PanelChanged { panel: Some(_), .. }).then_some(()))
            .await;
        assert!(rig.data.path().join("accounts/a2/account.redb").exists());
    }

    /// The text of the first item of the next panel.
    fn first_text(panel: &gacast_core::Panel) -> String {
        match &panel.items[0] {
            PanelItem::Text(t) => t.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn messages_rooms_names_follow_the_room_list_and_the_grants() {
        let mut rig = Rig::start();
        let manifest = "id = \"org.test.names\"\nname = \"Names\"\nversion = \"1.0.0\"\napi = 1\ncapabilities = [\"messages.read\", \"panel\"]\n";
        let main = "gacast.on('panel_button', function() \
            local out = {} \
            for _, r in ipairs(messages.rooms()) do out[#out + 1] = r.name end \
            panel.set { title = 'Rooms', items = { { kind = 'text', text = table.concat(out, ',') } } } \
            end)";
        let src = rig.source_with(manifest, main);
        let id = "org.test.names".to_owned();
        let (a, b) = (RoomId::new("!a:x").unwrap(), RoomId::new("!b:x").unwrap());
        // The names are known before the extension starts.
        rig.ext.rooms(vec![
            (a.clone(), "Alpha".into()),
            (b.clone(), "Beta".into()),
        ]);
        rig.ext.command(Command::AddExtension {
            path: src.to_string_lossy().into_owned(),
        });
        rig.next(|e| matches!(e, Event::ExtensionsChanged(l) if !l.is_empty()).then_some(()))
            .await;
        for (capability, room) in [
            (Capability::Panel, None),
            (Capability::MessagesRead, Some(a.clone())),
        ] {
            rig.ext.command(Command::GrantCapability {
                id: id.clone(),
                capability,
                room,
            });
        }
        rig.ext.command(Command::EnableExtension { id: id.clone() });
        rig.next(|e| {
            matches!(
                e,
                Event::ExtensionStatus {
                    status: ExtStatus::Running,
                    ..
                }
            )
            .then_some(())
        })
        .await;
        let press = |rig: &Rig| {
            rig.ext.command(Command::PanelButton {
                id: "org.test.names".to_owned(),
                button: "go".to_owned(),
            });
        };
        press(&rig);
        let panel = rig
            .next(|e| match e {
                Event::PanelChanged { panel: Some(p), .. } if p.title == "Rooms" => Some(p.clone()),
                _ => None,
            })
            .await;
        // The name, not the id, and only the granted room.
        assert_eq!(first_text(&panel), "Alpha");

        // A rename reaches the running VM.
        rig.ext.rooms(vec![(a.clone(), "Alpha 2".into())]);
        press(&rig);
        let panel = rig
            .next(|e| match e {
                Event::PanelChanged { panel: Some(p), .. }
                    if p.title == "Rooms" && first_text(p) != "Alpha" =>
                {
                    Some(p.clone())
                }
                _ => None,
            })
            .await;
        assert_eq!(first_text(&panel), "Alpha 2");

        // A grant restarts it, and the new room comes with its name.
        rig.ext.rooms(vec![
            (a.clone(), "Alpha 2".into()),
            (b.clone(), "Beta".into()),
        ]);
        rig.ext.command(Command::GrantCapability {
            id,
            capability: Capability::MessagesRead,
            room: Some(b),
        });
        rig.next(|e| {
            matches!(
                e,
                Event::ExtensionStatus {
                    status: ExtStatus::Running,
                    ..
                }
            )
            .then_some(())
        })
        .await;
        press(&rig);
        let panel = rig
            .next(|e| match e {
                Event::PanelChanged { panel: Some(p), .. } if p.title == "Rooms" => Some(p.clone()),
                _ => None,
            })
            .await;
        assert_eq!(first_text(&panel), "Alpha 2,Beta");
    }

    fn room_summary(id: &str, name: &str, membership: Membership, unread: u32) -> RoomSummary {
        RoomSummary {
            id: RoomId::new(id).unwrap(),
            name: name.to_owned(),
            is_dm: false,
            unread,
            highlight: 0,
            parent_spaces: Vec::new(),
            encrypted: true,
            membership,
            dm_peer: None,
            can_join_call: true,
            marked_unread: false,
            alias: None,
            can_notify_room: false,
            can_pin: false,
            can_redact: false,
            is_call: false,
            preview: None,
            avatar: None,
        }
    }

    #[test]
    fn room_names_report_only_changes_of_joined_rooms() {
        let mut names = RoomNames::default();
        let acct = AccountId::new("@a:x").unwrap();
        let other = AccountId::new("@b:x").unwrap();
        let invited = Membership::Invited {
            inviter: "@c:x".to_owned(),
        };
        let first = names
            .apply(
                Some(&acct),
                &ListDiff::Reset(vec![
                    room_summary("!a:x", "Alpha", Membership::Joined, 0),
                    room_summary("!i:x", "Invite", invited.clone(), 0),
                ]),
            )
            .expect("the first list is news");
        assert_eq!(
            first,
            vec![(RoomId::new("!a:x").unwrap(), "Alpha".to_owned())]
        );
        // An unread count or an invite changes no name.
        let unread = ListDiff::Set {
            index: 0,
            value: room_summary("!a:x", "Alpha", Membership::Joined, 5),
        };
        assert_eq!(names.apply(Some(&acct), &unread), None);
        assert_eq!(
            names.apply(
                Some(&acct),
                &ListDiff::PushBack(room_summary("!j:x", "Another", invited, 0))
            ),
            None
        );
        // A rename is news.
        let renamed = ListDiff::Set {
            index: 0,
            value: room_summary("!a:x", "Alpha 2", Membership::Joined, 5),
        };
        assert_eq!(
            names.apply(Some(&acct), &renamed),
            Some(vec![(RoomId::new("!a:x").unwrap(), "Alpha 2".to_owned())])
        );
        // Another account signing out leaves the names alone.
        assert_eq!(names.clear(&other), None);
        assert_eq!(names.apply(Some(&acct), &renamed), None, "names are kept");
        // Signing out the owner empties the list once.
        assert_eq!(names.clear(&acct), Some(Vec::new()));
        assert_eq!(names.clear(&acct), None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn adding_needs_a_signed_in_account() {
        let (queue, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let data = tempfile::tempdir().unwrap();
        let matrix = MatrixService::spawn(
            tokio::runtime::Handle::current(),
            data.path(),
            Arc::new(Sink(queue.clone(), Default::default())),
        );
        let ext = Extensions::start(data.path(), queue, matrix, AccountFiles::default());
        ext.command(Command::AddExtension {
            path: "/nowhere".into(),
        });
        let Some(Item::Event(Event::OpFinished { op, error })) = rx.recv().await else {
            panic!("expected OpFinished");
        };
        assert_eq!(op, PendingOp::AddExtension);
        assert!(error.unwrap().is("ext.sign_in_first"));
    }
}
