use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use futures_util::future::BoxFuture;
use gacast_core::EventId;
use gacast_core::Message;
use gacast_core::RoomKind;
use gacast_core::{
    Account, AccountId, Command, Event, PendingOp, Protection, RoomId, SignIn, SyncMode, SyncState,
    TimelineId, UserId,
};
use matrix_sdk::{
    Client,
    encryption::{BackupDownloadStrategy, EncryptionSettings},
    ruma::events::room::message::RoomMessageEventContent,
    store::RoomLoadSettings,
};
use matrix_sdk_ui::{
    Timeline,
    spaces::SpaceService,
    sync_service::{State as SyncSvcState, SyncService},
    timeline::{EventSendState, RoomExt, TimelineFocus, TimelineItemKind},
};
use tokio::{
    runtime::Handle,
    sync::{Mutex, mpsc},
    task::JoinHandle,
};
use zeroize::Zeroizing;

use crate::{
    account, create, deactivate, dehydration,
    error::{Error, Result},
    explore, identities, join, login, messages, qr, rooms,
    session::{SessionBlob, StoredAuth, StoredOAuth, StoredSession},
    spaces, sync_v2, threepid, timeline, trust,
    verification::{self, Flows},
};

/// Where the adapter pushes its events. The app decides the channel.
pub trait EventSink: Send + Sync + 'static {
    fn send(&self, event: Event);

    /// A new session was created by a login or registration. The app stores it
    /// somewhere protected and may hand it to [`MatrixHandle::restore`] on the
    /// next start. The default drops it.
    fn session(&self, _account: &AccountId, _blob: SessionBlob) {}

    /// Restoring a stored session failed. This is not the answer to a sign-in,
    /// so the app can tell it apart. The default reports `AuthFailed`.
    fn restore_failed(&self, message: Message) {
        self.send(Event::AuthFailed(message));
    }

    /// The client id gacast registered earlier with the authorization server
    /// `issuer`, if the app kept one. The default keeps none, so every OAuth
    /// sign-in registers again. Async because the app reads its database.
    fn oauth_client_id<'a>(&'a self, _issuer: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { None })
    }

    /// gacast registered `client_id` with `issuer`. The app may keep it for
    /// [`EventSink::oauth_client_id`]. It is not a secret.
    fn oauth_client_registered<'a>(
        &'a self,
        _issuer: &'a str,
        _client_id: &'a str,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }

    /// The server did not accept the kept client id, so the app should drop it.
    fn oauth_client_forgotten<'a>(&'a self, _issuer: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

/// What the SDK stores of a new account are opened with.
#[derive(Clone)]
pub struct SdkSecrets {
    /// Passphrase for the SDK sqlite stores (from `gacast_store::sdk_store_passphrase`).
    pub passphrase: Zeroizing<String>,
    /// How the app protects the account key. Reported in `Account::protection`.
    pub protection: Protection,
    /// What the browser tab says after a sign-in that came back through the loopback redirect.
    /// The app says it in the language of the window. The page escapes it.
    pub browser_done: String,
}

impl std::fmt::Debug for SdkSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SdkSecrets")
            .field("passphrase", &"..")
            .field("protection", &self.protection)
            .finish()
    }
}

enum Msg {
    Command(Command),
    Export(PathBuf),
    SignIn(Command, SdkSecrets),
    Restore(SessionBlob, SdkSecrets),
    Rtc(tokio::sync::oneshot::Sender<Result<crate::rtc::Rtc>>),
    Shutdown(std::sync::mpsc::Sender<()>),
}

/// Cheap to clone. All methods return at once.
#[derive(Clone)]
pub struct MatrixHandle {
    tx: mpsc::UnboundedSender<Msg>,
}

impl MatrixHandle {
    /// Queues a command for the adapter. Never blocks.
    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(Msg::Command(cmd));
    }

    /// Stops syncing and every task of the active account, then returns. The caller drops its
    /// runtime after this: a service that only learns of the end from its last handle going
    /// would stop its sync while the runtime shuts down, and the SDK's state store writes
    /// panic when the runtime no longer takes blocking work. Blocks the calling thread for at
    /// most `wait`; `false` if the adapter did not answer in time.
    pub fn shutdown(&self, wait: std::time::Duration) -> bool {
        let (done, answered) = std::sync::mpsc::channel();
        if self.tx.send(Msg::Shutdown(done)).is_err() {
            return true;
        }
        answered.recv_timeout(wait).is_ok()
    }

    /// Runs a `Login` or `Register` command. The secrets are for this account
    /// only: its SDK store is opened with the passphrase and its `Account`
    /// reports the protection. Other commands are forwarded like
    /// [`MatrixHandle::send`].
    pub fn sign_in(&self, cmd: Command, secrets: SdkSecrets) {
        let _ = self.tx.send(Msg::SignIn(cmd, secrets));
    }

    /// Signs in again from a stored session. Answers with `SignedIn` or
    /// `AuthFailed`. `secrets` must open the SDK store the session was
    /// created with.
    pub fn restore(&self, blob: SessionBlob, secrets: SdkSecrets) {
        let _ = self.tx.send(Msg::Restore(blob, secrets));
    }

    /// Writes the active account's data to `path`: the profile, the sessions, the account data
    /// and the events the user sent, decrypted where this session has the keys. The file must
    /// exist: the app makes it first, so it decides who may read it. Answers with
    /// `ExportProgress`, then
    /// `DataExported` and `OpFinished(ExportData)`. A failed or cancelled download removes
    /// the file.
    pub fn export_data(&self, path: impl Into<PathBuf>) {
        let _ = self.tx.send(Msg::Export(path.into()));
    }

    /// The call side of the active account: call server discovery, OpenID, joining a call
    /// and its media keys. Errors when no account is active.
    ///
    /// # Errors
    ///
    /// If no account is signed in or the service has stopped.
    pub async fn rtc(&self) -> Result<crate::rtc::Rtc> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.tx
            .send(Msg::Rtc(tx))
            .map_err(|_| Error::other("err.service_stopped"))?;
        rx.await.map_err(|_| Error::other("err.service_stopped"))?
    }
}

/// Settings of one [`MatrixService`]. The default is what the app runs with.
#[derive(Debug, Clone, Default)]
pub struct MatrixConfig {
    pub(crate) force_v2: bool,
    /// Where `SaveAttachment` writes: the user's Downloads folder. Without one, saving fails
    /// with a message.
    pub(crate) download_dir: Option<PathBuf>,
    /// Holds a verification request open while it makes the DM, see [`crate::DmHold`].
    #[cfg(feature = "testing")]
    pub(crate) dm_hold: Option<Arc<crate::trust::DmHold>>,
    /// Edits asked for per `/relations` page; `None` means the default.
    pub(crate) edit_page_size: Option<u32>,
    /// Hits asked for per `/search` page; `None` means the default.
    pub(crate) search_page_size: Option<u32>,
    /// Children asked for per `/hierarchy` page; `None` means the default.
    pub(crate) hierarchy_page_size: Option<u32>,
    /// Registration stages run on the server's fallback page even where gacast has a form
    /// for them, see [`MatrixConfig::signup_in_browser`].
    #[cfg(feature = "testing")]
    pub(crate) browser_stages: Vec<String>,
}

impl MatrixConfig {
    /// Sets the folder attachments are saved to.
    #[must_use]
    pub fn downloads(mut self, dir: impl Into<PathBuf>) -> Self {
        self.download_dir = Some(dir.into());
        self
    }

    /// Runs classic `/sync` v2 even when the server has sliding sync, so v2
    /// is tested against servers that would otherwise never use it.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn force_sync_v2(mut self) -> Self {
        self.force_v2 = true;
        self
    }

    /// Runs the registration stages named in `stages` on the server's fallback page in the
    /// browser, as gacast does with stages it has no form for. Lets a test drive the
    /// fallback against a server whose only fallback stages gacast also handles itself.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn signup_in_browser(mut self, stages: &[&str]) -> Self {
        self.browser_stages = stages.iter().map(|s| (*s).to_owned()).collect();
        self
    }

    /// Makes a verification request of a user wait in `hold` right before it creates the DM
    /// the request goes into. The test cancels the request while it waits and then releases
    /// it, to check that the DM is still made once and no flow is left.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn hold_dm_creation(mut self, hold: Arc<crate::trust::DmHold>) -> Self {
        self.dm_hold = Some(hold);
        self
    }

    /// Asks for `n` edits per `/relations` page, so a test can walk several pages.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn edit_page_size(mut self, n: u32) -> Self {
        self.edit_page_size = Some(n.max(1));
        self
    }

    /// Asks for `n` hits per `/search` page, so a test can walk several pages.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn search_page_size(mut self, n: u32) -> Self {
        self.search_page_size = Some(n.max(1));
        self
    }

    /// Asks for `n` children per `/hierarchy` page, so a test can walk several pages.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn hierarchy_page_size(mut self, n: u32) -> Self {
        self.hierarchy_page_size = Some(n.max(1));
        self
    }
}

pub struct MatrixService;

impl MatrixService {
    /// Starts the adapter on `runtime`. SDK stores live below `data_dir`.
    /// Secrets come per account, through [`MatrixHandle::sign_in`] and
    /// [`MatrixHandle::restore`].
    pub fn spawn(
        runtime: Handle,
        data_dir: impl Into<PathBuf>,
        events: Arc<dyn EventSink>,
    ) -> MatrixHandle {
        Self::spawn_with(runtime, data_dir, events, MatrixConfig::default())
    }

    /// Like [`MatrixService::spawn`] with explicit settings.
    pub fn spawn_with(
        runtime: Handle,
        data_dir: impl Into<PathBuf>,
        events: Arc<dyn EventSink>,
        config: MatrixConfig,
    ) -> MatrixHandle {
        // Not generic past this point, so callers do not instantiate the
        // actor's deeply nested futures in their own crates.
        start(runtime, data_dir.into(), events, config)
    }
}

fn start(
    runtime: Handle,
    data_dir: PathBuf,
    events: Arc<dyn EventSink>,
    config: MatrixConfig,
) -> MatrixHandle {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let inner = Arc::new(Inner {
        data_dir,
        sink: events,
        config,
        accounts: Mutex::new(HashMap::new()),
        active: Mutex::new(None),
        select_gen: std::sync::atomic::AtomicU64::new(0),
        refused: std::sync::Mutex::new(HashMap::new()),
        login_cancel: std::sync::Mutex::new(None),
        link_cancel: std::sync::Mutex::new(None),
        check_code: std::sync::Mutex::new(HashMap::new()),
        request_task: std::sync::Mutex::new(None),
        rooms_changed: Arc::new(tokio::sync::Notify::new()),
        account_jobs: account::Jobs::default(),
        pending_email: threepid::PendingEmail::default(),
        push_settings: crate::push_rules::Writer::default(),
        deactivating: std::sync::Mutex::new(std::collections::HashSet::new()),
        lifecycle: Mutex::new(()),
        typist: crate::typing::Typist::default(),
        settings_dialog: std::sync::Mutex::new(None),
        user_search: std::sync::Mutex::new(gacast_core::SearchDebounce::default()),
        presence: crate::presence::Own::default(),
    });
    runtime.spawn(async move {
        remove_listed_stores(&inner.data_dir).await;
        while let Some(msg) = rx.recv().await {
            let inner = inner.clone();
            match msg {
                Msg::Command(cmd) => Box::pin(handle_command(inner, cmd)).await,
                Msg::SignIn(cmd, secrets) => handle_sign_in(inner, cmd, secrets),
                Msg::Export(path) => start_export(inner, path),
                Msg::Rtc(reply) => {
                    let rtc = inner.active.lock().await.as_ref().map(|a| a.rtc.clone());
                    let _ = reply.send(rtc.ok_or_else(|| Error::other("err.not_signed_in")));
                }
                Msg::Shutdown(done) => {
                    shutdown(&inner).await;
                    let _ = done.send(());
                }
                Msg::Restore(blob, secrets) => {
                    if let Err(e) = Box::pin(restore(&inner, &blob, secrets)).await {
                        tracing::warn!("restore failed: {e}");
                        inner.sink.restore_failed(e.user_message());
                    }
                }
            }
        }
        // Every handle is gone: stop syncing, so a new service on the same
        // stores does not fight this one over the sliding sync position.
        deactivate(&inner).await;
    });
    MatrixHandle { tx }
}

pub(crate) struct Inner {
    pub(crate) data_dir: PathBuf,
    pub(crate) sink: Arc<dyn EventSink>,
    pub(crate) config: MatrixConfig,
    accounts: Mutex<HashMap<AccountId, Arc<AccountSession>>>,
    active: Mutex<Option<Active>>,
    /// Bumped by every select; only the newest select installs its timeline.
    select_gen: std::sync::atomic::AtomicU64,
    /// Sends the send queue refused, per account and room. They outlive the
    /// timeline task, so they are still there when the room is opened again.
    refused: std::sync::Mutex<HashMap<(AccountId, RoomId), timeline::Refused>>,
    /// Stops the browser or device flow that is waiting, if any.
    pub(crate) login_cancel: std::sync::Mutex<Option<(u64, tokio::sync::oneshot::Sender<()>)>>,
    /// Stops the device link that is running, if any.
    pub(crate) link_cancel: std::sync::Mutex<Option<(u64, tokio::sync::oneshot::Sender<()>)>>,
    /// Wakes the classic sync room list after a change the adapter made
    /// itself, which no sync response announces.
    pub(crate) rooms_changed: Arc<tokio::sync::Notify>,
    /// The verification request that is still being made (it can wait for the other user to
    /// join a chat). Cancelling ends the wait but never the send. Switching account aborts it.
    request_task: std::sync::Mutex<Option<(tokio::task::AbortHandle, Arc<trust::RequestCancel>)>>,
    /// Takes the check code the user types, per flow id, so a QR sign-in and
    /// a device link cannot swap codes.
    pub(crate) check_code:
        std::sync::Mutex<HashMap<u64, matrix_sdk::authentication::oauth::qrcode::CheckCodeSender>>,
    /// The password change and the data download that are running.
    account_jobs: account::Jobs,
    /// The email being added to the active account.
    pending_email: threepid::PendingEmail,
    /// The push rule writer, so back-to-back changes build on each other.
    pub(crate) push_settings: crate::push_rules::Writer,
    /// Accounts whose deactivation is on its way. The server refusing their token then is the
    /// deactivation itself, which signs the account out completely, store included.
    deactivating: std::sync::Mutex<std::collections::HashSet<AccountId>>,
    /// Held while an account is being activated and while one signs out, so a sign-out that
    /// follows a sign-in at once cannot stop a sync that the sign-in has yet to start.
    lifecycle: Mutex<()>,
    /// The typing throttle of the composer.
    pub(crate) typist: crate::typing::Typist,
    /// Reports the settings of the room whose settings dialog was opened from outside the
    /// room: a space's. Ends when the dialog closes or another one opens.
    pub(crate) settings_dialog: std::sync::Mutex<Option<tokio::task::AbortHandle>>,
    /// The debounce of the Invite dialog's user directory search.
    pub(crate) user_search: std::sync::Mutex<gacast_core::SearchDebounce>,
    /// The user's presence choice and auto-away.
    pub(crate) presence: crate::presence::Own,
}

pub(crate) struct AccountSession {
    pub(crate) id: AccountId,
    pub(crate) client: Client,
    protection: Protection,
    /// SDK store directory name below the data dir.
    pub(crate) store: String,
    /// The authorization server, for an OAuth session.
    pub(crate) issuer: Option<String>,
    /// Signed in through an identity provider behind `m.login.sso`.
    sso: bool,
    /// Numbers the blobs of this session, shared with the token watcher.
    generation: Arc<std::sync::atomic::AtomicU64>,
    /// Hands rotated tokens to the sink. Stops with the session.
    tokens: std::sync::Mutex<Option<AbortOnDrop>>,
    /// The cross-signing setup that runs after a password login. It holds
    /// the password, so it ends with the session: on sign-out, when the
    /// session ends, and when the session is dropped.
    bootstrap: std::sync::Mutex<Option<AbortOnDrop>>,
    /// Resolves once every handle on the client is gone and its stores are closed.
    gone: std::sync::Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
}

/// Lives in the client's own context, so it drops with the last handle on the client. Anyone
/// holding the client (a task, a request, a stream) keeps it, which is what sign-out waits for
/// before it removes the store.
#[derive(Clone)]
struct ClientGone(#[allow(dead_code)] Arc<tokio::sync::oneshot::Sender<()>>);

struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl AccountSession {
    /// Wraps a signed-in `client` and starts handing its rotated tokens to
    /// the sink, so a refresh never leaves the stored session stale.
    /// `initial_generation` is the number of the last blob stored for this
    /// session (0 for a new one), so the numbers keep growing across restarts
    /// and the token watcher never starts below a stored blob.
    pub(crate) fn new(
        inner: &Arc<Inner>,
        client: Client,
        protection: Protection,
        store: String,
        issuer: Option<String>,
        sso: bool,
        initial_generation: u64,
    ) -> Result<Arc<Self>> {
        let id = AccountId::new(
            client
                .user_id()
                .map(ToString::to_string)
                .unwrap_or_default(),
        )?;
        let native = sync_mode_of(&client) == SyncMode::Sliding;
        let generation = Arc::new(std::sync::atomic::AtomicU64::new(initial_generation));
        let (gone_tx, gone_rx) = tokio::sync::oneshot::channel();
        client.add_event_handler_context(ClientGone(Arc::new(gone_tx)));
        let watch = spawn_boxed(watch_tokens(
            client.clone(),
            inner.sink.clone(),
            id.clone(),
            store.clone(),
            issuer.clone(),
            sso,
            native,
            generation.clone(),
            Arc::downgrade(inner),
        ));
        Ok(Arc::new(Self {
            id,
            client,
            protection,
            store,
            issuer,
            sso,
            generation,
            tokens: std::sync::Mutex::new(Some(AbortOnDrop(watch))),
            bootstrap: std::sync::Mutex::new(None),
            gone: std::sync::Mutex::new(Some(gone_rx)),
        }))
    }

    /// How the account signed in.
    fn sign_in(&self) -> SignIn {
        match (&self.issuer, self.sso) {
            (Some(_), _) => SignIn::OAuth,
            (None, true) => SignIn::Sso,
            (None, false) => SignIn::Password,
        }
    }

    /// Sets up cross-signing with the login password when the server asks for
    /// one (UIA), off the sign-in path. The session owns the task, so it ends
    /// with the session and the password does not outlive it.
    fn start_bootstrap(&self, password: Zeroizing<String>) {
        let client = self.client.clone();
        let task = spawn_boxed(async move {
            if let Err(e) = trust::bootstrap_cross_signing(&client, &password).await {
                tracing::warn!("cross-signing setup failed: {e}");
            }
        });
        *self.bootstrap.lock().unwrap_or_else(|p| p.into_inner()) = Some(AbortOnDrop(task));
    }

    /// Ends the work that belongs to this session alone.
    fn stop_background(&self) {
        self.bootstrap
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
    }

    /// Stops the token watcher. Sign-out does this before it logs out: once the session is
    /// ended on purpose, the server answering "unknown token" is not news. Left running, the
    /// watcher reports the logout as a session the server ended, and that path keeps the SDK
    /// store. Not for the watcher's own `end_session`, which would abort itself.
    fn stop_tokens(&self) {
        self.tokens.lock().unwrap_or_else(|p| p.into_inner()).take();
    }

    /// The signal that the client is dropped, once. `None` the second time.
    fn take_gone(&self) -> Option<tokio::sync::oneshot::Receiver<()>> {
        self.gone.lock().unwrap_or_else(|p| p.into_inner()).take()
    }

    /// The blob for the client's current tokens.
    pub(crate) fn blob(&self) -> Result<SessionBlob> {
        let native = sync_mode_of(&self.client) == SyncMode::Sliding;
        let generation = next_generation(&self.generation);
        stored_session(
            &self.client,
            &self.store,
            self.issuer.as_deref(),
            self.sso,
            native,
            generation,
        )?
        .to_blob()
    }
}

/// The sync protocol a client runs: sliding sync when its server has it.
fn sync_mode_of(client: &Client) -> SyncMode {
    if matches!(
        client.sliding_sync_version(),
        matrix_sdk::sliding_sync::Version::Native
    ) {
        SyncMode::Sliding
    } else {
        SyncMode::V2
    }
}

fn next_generation(counter: &std::sync::atomic::AtomicU64) -> u64 {
    counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
}

/// What a session blob holds for `client` right now.
fn stored_session(
    client: &Client,
    store: &str,
    issuer: Option<&str>,
    sso: bool,
    native: bool,
    generation: u64,
) -> Result<StoredSession> {
    let auth = match (client.oauth().full_session(), issuer) {
        (Some(full), Some(issuer)) => StoredAuth::OAuth {
            oauth: StoredOAuth {
                client_id: full.client_id.as_str().to_owned(),
                issuer: issuer.to_owned(),
                user: full.user,
            },
        },
        _ => StoredAuth::Matrix {
            session: client
                .matrix_auth()
                .session()
                .ok_or_else(|| Error::other("err.no_session_returned"))?,
        },
    };
    Ok(StoredSession {
        homeserver: client.homeserver().to_string(),
        store: store.to_owned(),
        auth,
        native_sliding_sync: native,
        generation,
        sso,
    })
}

/// Shown on the sign-in screen after the server dropped the session.
const SESSION_ENDED: &str = "err.session_ended";

#[allow(clippy::too_many_arguments)]
async fn watch_tokens(
    client: Client,
    sink: Arc<dyn EventSink>,
    id: AccountId,
    store: String,
    issuer: Option<String>,
    sso: bool,
    native: bool,
    generation: Arc<std::sync::atomic::AtomicU64>,
    inner: std::sync::Weak<Inner>,
) {
    use matrix_sdk::SessionChange;
    use tokio::sync::broadcast::error::RecvError;
    let mut changes = client.subscribe_to_session_changes();
    loop {
        match changes.recv().await {
            Ok(SessionChange::TokensRefreshed) => {
                let n = next_generation(&generation);
                match stored_session(&client, &store, issuer.as_deref(), sso, native, n)
                    .and_then(|s| s.to_blob())
                {
                    Ok(blob) => sink.session(&id, blob),
                    Err(e) => tracing::warn!("could not keep the refreshed tokens: {e}"),
                }
            }
            Ok(SessionChange::UnknownToken(_)) => {
                tracing::info!("the server no longer knows this session's token");
                // Signed out on the server side. Only the app's own records
                // go; the SDK store stays for the next sign-in.
                if let Some(inner) = inner.upgrade() {
                    let deactivating = inner.deactivating.lock().is_ok_and(|d| d.contains(&id));
                    if !deactivating {
                        end_session(&inner, &id).await;
                    }
                }
                break;
            }
            // A missed notification is fine: the next one carries current tokens.
            Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => break,
        }
    }
}

struct Active {
    session: Arc<AccountSession>,
    sync: Arc<Syncer>,
    tasks: Vec<JoinHandle<()>>,
    timeline: Option<OpenTimeline>,
    /// The open verification flow of this account.
    flows: Arc<Flows>,
    /// Call members and media keys of the account.
    rtc: crate::rtc::Rtc,
    /// The users whose identity core wants loaded.
    identities: Arc<identities::Tracker>,
    /// Unregister the verification request handlers when dropped.
    _guards: Vec<matrix_sdk::event_handler::EventHandlerDropGuard>,
}

/// What keeps the active account in sync with the server.
enum Syncer {
    /// Simplified sliding sync through the SDK's `SyncService`.
    Sliding(crate::sliding::Sliding),
    /// Classic `/sync` v2.
    V2(sync_v2::V2Sync),
}

impl Syncer {
    fn mode(&self) -> SyncMode {
        match self {
            Syncer::Sliding(_) => SyncMode::Sliding,
            Syncer::V2(_) => SyncMode::V2,
        }
    }

    async fn stop(&self) {
        match self {
            Syncer::Sliding(s) => s.stop().await,
            Syncer::V2(v) => v.stop(),
        }
    }
}

/// The timeline of the open room: the handle sends go through, and the tasks
/// that feed core.
struct OpenTimeline {
    room: RoomId,
    timeline: Arc<Timeline>,
    local: mpsc::UnboundedSender<timeline::Local>,
    tasks: [JoinHandle<()>; 7],
    /// The thread open in the side panel. Dropping it aborts its task.
    thread: Option<crate::threads::ThreadTimeline>,
    /// The root of the thread core asked for last. A thread timeline that finishes building
    /// after another thread was asked for is stale and is dropped, not installed.
    wanted_thread: Option<EventId>,
    /// The roots whose thread timelines are being built. A reopen of one waits for its build.
    /// [`install_thread`] and [`build_failed`] take a root out again.
    building_threads: std::collections::HashSet<EventId>,
    /// The task that feeds the room's thread list to core.
    threads: Option<JoinHandle<()>>,
    /// Asks the thread list task for its next page.
    threads_more: Option<mpsc::UnboundedSender<()>>,
}

impl Drop for OpenTimeline {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
        if let Some(t) = &self.threads {
            t.abort();
        }
    }
}

impl Active {
    /// Stops every task of the account and waits until each one has ended, so none still holds
    /// the client or the store afterwards. Dropping `Active` only aborts them.
    async fn stop_tasks(&mut self) {
        self.flows.shutdown();
        if let Some(open) = self.timeline.as_mut() {
            for t in &mut open.tasks {
                t.abort();
            }
        }
        for t in &mut self.tasks {
            t.abort();
        }
        if let Some(open) = self.timeline.as_mut() {
            for t in &mut open.tasks {
                let _ = t.await;
            }
        }
        for t in &mut self.tasks {
            let _ = t.await;
        }
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        // The flow task holds its own handle on the flows, so stop it here.
        self.flows.shutdown();
        for t in &self.tasks {
            t.abort();
        }
    }
}

/// Commands run in the actor loop only when they are quick. Network heavy ones
/// run on their own task so the loop keeps taking commands.
async fn handle_command(inner: Arc<Inner>, cmd: Command) {
    match cmd {
        Command::Login { .. }
        | Command::Register { .. }
        | Command::LoginOAuth { .. }
        | Command::LoginSso { .. }
        | Command::LoginDeviceGrant { .. }
        | Command::LoginQr { .. }
        | Command::LoginQrScanned { .. } => {
            inner.sink.send(Event::AuthFailed(Message::new("err.needs_secrets")));
        }
        Command::DiscoverServer { server } => {
            // Core ended any pending flow when it started this discovery.
            login::cancel(&inner);
            spawn_boxed(async move {
                match login::discover(&server).await {
                    Ok(methods) => inner.sink.send(Event::ServerDiscovered { server, methods }),
                    Err(e) => {
                        tracing::info!("discovery failed: {e}");
                        inner.sink.send(Event::DiscoveryFailed {
                            server,
                            error: e.user_message(),
                        });
                    }
                }
            });
        }
        Command::CancelLogin => login::cancel(&inner),
        Command::AskRoomOffers => {
            spawn_boxed(async move {
                if let Ok(client) = active_client(&inner).await {
                    ask_room_offers(client, inner.sink.clone()).await;
                }
            });
        }
        Command::SubmitCheckCode { flow, code } => qr::submit_check_code(inner, flow, code),
        Command::LinkDevice { flow } => {
            let client = active_client(&inner).await;
            qr::start_link(inner, flow, None, client);
        }
        Command::LinkDeviceScanned { flow, data } => {
            let client = active_client(&inner).await;
            qr::start_link(inner, flow, Some(data), client);
        }
        Command::CancelLinkDevice => qr::cancel_link(&inner),
        Command::Join { address } => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    join::join(&client, &address).await
                }
                .await;
                finish_op(&inner, PendingOp::Join, r);
            });
        }
        Command::CreateDm { user } => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    let user = matrix_sdk::ruma::UserId::parse(user.as_str())
                        .map_err(Error::external)?;
                    let room = client.create_dm(&user).await?;
                    open_created(&inner, room.room_id(), false).await
                }
                .await;
                finish_op(&inner, PendingOp::CreateDm, r);
            });
        }
        Command::CreateRoom(new) => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    let (room, link) = create::create(&client, &new).await?;
                    // The room exists, so open it even when the space link
                    // failed; the failure is the op error. A new space opens too.
                    open_created(&inner, &room, new.kind == RoomKind::Space).await?;
                    link
                }
                .await;
                finish_op(&inner, PendingOp::CreateRoom, r);
            });
        }
        // Awaited inline: both only touch the local send queue (no network),
        // and a task per message would reorder messages sent back to back.
        Command::SendText { room, body } => {
            if let Err(e) = send_text(&inner, &room, &body, Format::Markdown).await {
                tracing::warn!("send failed: {e}");
            }
        }
        Command::SendPlainText { room, body } => {
            if let Err(e) = send_text(&inner, &room, &body, Format::Plain).await {
                tracing::warn!("send failed: {e}");
            }
        }
        Command::RetrySend { room, item } => {
            if let Err(e) = retry_send(&inner, &room, &item).await {
                tracing::warn!("retry failed: {e}");
            }
        }
        Command::DiscardSend { room, item } => {
            if let Err(e) = discard_send(&inner, &room, &item).await {
                tracing::warn!("discard failed: {e}");
            }
        }
        // Like a send: it only touches the local send queue, and order matters.
        Command::SendReply { room, to, body } => {
            if let Err(e) = crate::chat::reply(&inner, &room, &to, &body).await {
                tracing::warn!("reply failed: {e}");
            }
        }
        Command::SendMentions {
            room,
            body,
            mentions,
            reply_to,
            spoiler,
        } => {
            if let Err(e) =
                crate::mention::send(&inner, &room, &body, &mentions, reply_to.as_ref(), spoiler)
                    .await
            {
                tracing::warn!("send failed: {e}");
            }
        }
        Command::OpenThread { room, root } => {
            // Decided under one lock with the install of a finished build, so a reopen either
            // finds the thread installed, finds its build running, or starts the one build.
            match want_thread(&inner, &room, &root).await {
                Want::Open(local) => {
                    // Core started the thread over empty: send its items again.
                    let _ = local.send(timeline::Local::Resend);
                }
                Want::Building | Want::RoomClosed => {}
                Want::Build => {
                    spawn_boxed(async move {
                        if let Err(e) = crate::threads::open(&inner, room.clone(), root.clone()).await
                        {
                            tracing::warn!("opening a thread failed: {e}");
                            build_failed(&inner, &room, &root).await;
                        }
                    });
                }
            }
        }
        Command::OpenThreads { room } => open_thread_list(&inner, room).await,
        Command::LoadMoreThreads { room } => more_threads(&inner, &room).await,
        // Like a send: it only touches the local send queue, and order matters.
        Command::SendThreadReply {
            room,
            root,
            body,
            mentions,
            spoiler,
        } => {
            if let Err(e) =
                crate::threads::send(&inner, &room, &root, &body, &mentions, spoiler).await
            {
                tracing::warn!("thread send failed: {e}");
            }
        }
        Command::MarkThreadRead {
            room,
            root,
            up_to: Some(up_to),
            private,
        } => {
            spawn_boxed(async move {
                crate::threads::mark_read(&inner, &room, &root, &up_to, private).await;
            });
        }
        Command::ListMembers { room } => {
            spawn_boxed(async move {
                let Ok(client) = active_client(&inner).await else {
                    return;
                };
                let Ok(rid) = matrix_sdk::ruma::RoomId::parse(room.as_str()) else {
                    return;
                };
                if let Some(sdk_room) = client.get_room(&rid)
                    && let Ok(list) = identities::members(&sdk_room).await
                {
                    inner.sink.send(Event::MembersChanged {
                        room,
                        members: list,
                    });
                }
            });
        }
        Command::ComposerTyping { room, empty } => crate::typing::input(&inner, room, empty),
        Command::StopTyping | Command::SetSendTyping(false) => crate::typing::stop(&inner),
        Command::SetSendTyping(true) => {}
        Command::SetPresence(kind) => crate::presence::set(&inner, kind),
        Command::AutoAway(away) => crate::presence::auto_away(&inner, away),
        Command::WatchPresence(users) => crate::presence::watch_users(&inner, users),
        Command::ToggleReaction { room, item, key } => {
            crate::chat::toggle_reaction(&inner, room, item, key).await;
        }
        Command::MarkRead {
            room,
            up_to: Some(up_to),
            private,
        } => {
            spawn_boxed(async move {
                crate::receipts::mark_read(&inner, &room, &up_to, private).await;
            });
        }
        Command::MarkSpaceRead { rooms, private, .. } => {
            spawn_boxed(async move {
                crate::receipts::mark_rooms_read(&inner, &rooms, private).await;
            });
        }
        Command::SetMarkedUnread { room, unread } => {
            spawn_boxed(async move {
                crate::receipts::set_marked_unread(&inner, &room, unread).await;
            });
        }
        Command::SetRoomTag { room, tag } => {
            spawn_boxed(async move { crate::tags::set_tag(&inner, &room, tag).await });
        }
        Command::JoinSuccessor { room } => {
            spawn_boxed(async move { crate::tags::join_successor(&inner, room).await });
        }
        Command::SetRoomNotificationMode { room, mode } => {
            spawn_boxed(async move { crate::push_rules::set_room_mode(&inner, &room, mode).await });
        }
        Command::SetDefaultNotificationMode { dm, mode } => {
            spawn_boxed(async move { crate::push_rules::set_default_mode(&inner, dm, mode).await });
        }
        Command::AddKeyword(keyword) => {
            spawn_boxed(async move { crate::push_rules::add_keyword(&inner, keyword).await });
        }
        Command::RemoveKeyword(keyword) => {
            spawn_boxed(async move { crate::push_rules::remove_keyword(&inner, keyword).await });
        }
        Command::SetRoomMentionNotify(on) => {
            spawn_boxed(async move { crate::push_rules::set_room_mention(&inner, on).await });
        }
        Command::EditMessage { room, item, body } => {
            crate::chat::edit(&inner, room, item, body).await;
        }
        Command::OpenEditHistory { room, item, event } => {
            spawn_boxed(async move { crate::edits::load(&inner, room, item, event).await });
        }
        Command::CloseEditHistory => {}
        Command::OpenPollDialog { .. } | Command::ClosePollDialog => {}
        Command::OpenPowerLevels { room, .. } => {
            spawn_boxed(async move { crate::power_levels::load(&inner, room).await });
        }
        Command::ClosePowerLevels
        | Command::SavePowerLevels { .. }
        | Command::DismissPowerWarning => {}
        Command::SetPowerLevels { room, change } => {
            spawn_boxed(async move { crate::power_levels::save(&inner, room, change).await });
        }
        Command::CreatePoll { room, poll } => {
            spawn_boxed(async move { crate::polls::create(&inner, room, poll).await });
        }
        Command::VotePoll { room, item, answer } => {
            spawn_boxed(async move { crate::polls::vote(&inner, room, item, answer).await });
        }
        Command::EndPoll { room, item } => {
            spawn_boxed(async move { crate::polls::end(&inner, room, item).await });
        }
        Command::OpenForward { .. } | Command::CloseForward => {}
        Command::OpenLocation { .. } | Command::CloseLocation => {}
        // Core keeps the Ask to join preview.
        Command::OpenKnock { .. } | Command::CloseKnock => {}
        Command::Knock {
            room,
            address,
            reason,
        } => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    crate::knock::knock(&client, &address, reason).await
                }
                .await;
                inner.sink.send(Event::Knocked {
                    room,
                    result: r.map_err(|e| {
                        tracing::info!("knock failed: {e}");
                        e.user_message()
                    }),
                });
            });
        }
        Command::ApproveKnock { room, user } => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    crate::knock::approve(&client, &room, &user).await
                }
                .await;
                finish_op(&inner, PendingOp::AnswerKnock, r);
            });
        }
        Command::DenyKnock { room, user, reason } => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    crate::knock::deny(&client, &room, &user, reason.as_deref()).await
                }
                .await;
                finish_op(&inner, PendingOp::AnswerKnock, r);
            });
        }
        Command::SendLocation {
            room,
            description,
            geo_uri,
        } => {
            spawn_boxed(async move {
                crate::location::send(&inner, room, description, geo_uri).await;
            });
        }
        Command::ForwardMessage { room, item, to } => {
            spawn_boxed(async move { crate::forward::forward(&inner, room, item, to).await });
        }
        Command::PinMessage { room, event } => {
            spawn_boxed(async move { crate::pins::set_pinned(&inner, room, event, true).await });
        }
        Command::UnpinMessage { room, event } => {
            spawn_boxed(async move { crate::pins::set_pinned(&inner, room, event, false).await });
        }
        // Core holds the space picker and the remove confirm.
        Command::OpenAddToSpace { .. }
        | Command::SetAddToSpaceFilter(_)
        | Command::ToggleAddToSpace { .. }
        | Command::OpenRemoveFromSpace { .. }
        | Command::CloseSpaceChildren => {}
        Command::MoveSpace { order, .. } => {
            spawn_boxed(async move { crate::spaces::reorder(&inner, order).await });
        }
        Command::AddToSpace { space, rooms } => {
            spawn_boxed(async move { crate::space_children::add(&inner, space, rooms).await });
        }
        Command::RemoveFromSpace { space, room } => {
            spawn_boxed(
                async move { crate::space_children::remove(&inner, space, room).await },
            );
        }
        // Core holds the moderation and report dialogs.
        Command::OpenModeration { .. }
        | Command::CloseModeration
        | Command::OpenReport { .. }
        | Command::CloseReport => {}
        Command::Moderate {
            room,
            user,
            action,
            reason,
        } => {
            spawn_boxed(async move {
                crate::moderation::moderate(&inner, room, user, action, reason).await;
            });
        }
        Command::Report {
            room,
            target,
            reason,
        } => {
            spawn_boxed(async move { crate::moderation::report(&inner, room, target, reason).await });
        }
        // Core keeps the dialog, and the open room's watcher reports its settings. Core sends
        // Open on for a room nothing reports: a space, mostly.
        Command::OpenRoomSettings { room } => crate::room_settings::watch_dialog(&inner, room),
        Command::CloseRoomSettings => crate::room_settings::stop_dialog(&inner),
        Command::AskRoomEncryption { .. }
        // The app opens the file dialog and sends `ChangeRoomSetting` with the choice.
        | Command::PickRoomAvatar { .. } => {}
        Command::ChangeRoomSetting { room, change } => {
            spawn_boxed(async move { crate::room_settings::change(&inner, room, change).await });
        }
        // Core holds the Ignore dialog.
        Command::OpenIgnore { .. } | Command::CloseIgnore => {}
        Command::SetIgnored { user, ignore } => {
            spawn_boxed(async move { crate::ignore::set(&inner, user, ignore).await });
        }
        // Core keeps the search panel and fills in the next page itself.
        Command::OpenRoomSearch { .. } | Command::SearchRoomMore { .. } => {}
        // Core turns these into pages of the hierarchy.
        Command::BrowseSpace { .. }
        | Command::HierarchyBack
        | Command::HierarchyMore
        | Command::HierarchyRetry => {}
        Command::HierarchyPage { space, from } => {
            spawn_boxed(async move { crate::hierarchy::page(&inner, space, from).await });
        }
        Command::JoinSpaceChild { room, via } => {
            spawn_boxed(async move { crate::hierarchy::join(&inner, room, via).await });
        }
        Command::SearchRoom { room, term, from } => {
            spawn_boxed(async move { crate::search::run(&inner, room, term, from).await });
        }
        Command::JumpToEvent { room, event } => {
            spawn_boxed(async move { crate::jump::jump(&inner, room, event).await });
        }
        Command::LoadOlder { room } => {
            spawn_boxed(async move { crate::jump::load_older(&inner, room).await });
        }
        Command::DeleteMessage { room, item } => {
            crate::chat::delete(&inner, room, item).await;
        }
        Command::SendFile {
            room,
            path,
            thread,
            spoiler,
        } => {
            spawn_boxed(async move {
                crate::chat::send_file(&inner, room, path, thread, spoiler).await;
            });
        }
        Command::SendPicture {
            room,
            name,
            width,
            height,
            rgba,
            thread,
            spoiler,
        } => {
            spawn_boxed(async move {
                let picture = crate::chat::Pasted {
                    name,
                    width,
                    height,
                    rgba,
                };
                crate::chat::send_picture(&inner, room, picture, thread, spoiler).await;
            });
        }
        Command::LoadAvatar { mxc } => {
            spawn_boxed(async move { crate::avatar::load(&inner, mxc).await });
        }
        Command::LoadMedia { room, media } => {
            spawn_boxed(async move { crate::chat::load_media(&inner, room, media).await });
        }
        Command::LoadAudio { room, media } => {
            spawn_boxed(async move { crate::chat::load_audio(&inner, room, media).await });
        }
        Command::LoadVideo { room, media } => {
            spawn_boxed(async move { crate::chat::load_video(&inner, room, media).await });
        }
        Command::SendVoice {
            room,
            ogg,
            duration_ms,
            waveform,
            thread,
        } => {
            spawn_boxed(async move {
                crate::chat::send_voice(&inner, room, ogg, duration_ms, waveform, thread).await;
            });
        }
        Command::LoadPreview { room, url } => {
            spawn_boxed(async move { crate::preview::load_preview(&inner, room, url).await });
        }
        Command::SaveAttachment { room, item } => {
            spawn_boxed(async move { crate::chat::save_attachment(&inner, room, item).await });
        }
        Command::SearchExplore { term, server } => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    explore::search(&client, &term, server.as_deref()).await
                }
                .await;
                let (rooms, r) = match r {
                    Ok(rooms) => (rooms, Ok(())),
                    Err(e) => (Vec::new(), Err(e)),
                };
                // The list first, so the error shows over an empty list and not over "loading".
                inner.sink.send(Event::ExploreResults {
                    term,
                    server,
                    rooms,
                });
                finish_op(&inner, PendingOp::SearchExplore, r);
            });
        }
        // Core keeps the Leave question and the Invite dialog.
        Command::AskLeaveRoom { .. }
        | Command::CloseLeaveRoom
        | Command::OpenInvite { .. }
        | Command::CloseInvite
        | Command::PickInvitee { .. }
        | Command::ClearInvitee => {}
        Command::LoadRoomRights { room } => {
            spawn_boxed(async move { crate::membership::load_rights(&inner, room).await });
        }
        Command::LeaveRoom { room } => {
            spawn_boxed(async move { crate::membership::leave(&inner, room).await });
        }
        Command::SearchUsers { room, term } => {
            let ticket = crate::membership::search_ticket(&inner);
            spawn_boxed(crate::membership::search_debounced(inner, room, term, ticket));
        }
        Command::SendInvite { room, user } => {
            spawn_boxed(async move { crate::membership::invite(&inner, room, user).await });
        }
        Command::AcceptInvite { room } => {
            spawn_boxed(async move {
                let r = answer_invite(&inner, &room, true).await;
                let error = r.err().map(|e| {
                    tracing::warn!("accept invite failed: {e}");
                    e.user_message()
                });
                inner.sink.send(Event::InviteAnswered { room, error });
            });
        }
        Command::DeclineInvite { room } => {
            spawn_boxed(async move {
                let r = answer_invite(&inner, &room, false).await;
                let error = r.err().map(|e| {
                    tracing::warn!("decline invite failed: {e}");
                    e.user_message()
                });
                inner.sink.send(Event::InviteAnswered { room, error });
            });
        }
        Command::OpenExplore => {
            spawn_boxed(async move {
                let rooms = async {
                    let client = active_client(&inner).await?;
                    explore::public_rooms(&client).await
                }
                .await;
                let rooms = rooms.unwrap_or_else(|e| {
                    tracing::warn!("explore failed: {e}");
                    Vec::new()
                });
                inner.sink.send(Event::PublicRooms(rooms));
            });
        }
        Command::SignOut => {
            spawn_boxed(async move { sign_out(&inner).await });
        }
        Command::SelectRoom(id) => {
            // Typing in the room the user leaves stops.
            crate::typing::stop(&inner);
            // What the user may do there: the Invite button and the Leave warnings.
            let (rights_inner, rights_room) = (inner.clone(), id.clone());
            spawn_boxed(async move {
                crate::membership::load_rights(&rights_inner, rights_room).await;
            });
            if let Err(e) = Box::pin(select_room(&inner, id)).await {
                tracing::warn!("select room failed: {e}");
            }
        }
        Command::SwitchAccount(id) => {
            if let Err(e) = Box::pin(switch_account(&inner, id)).await {
                tracing::warn!("switch account failed: {e}");
                inner
                    .sink
                    .send(Event::SyncStateChanged(SyncState::Error(e.user_message())));
            }
        }
        Command::RequestSelfVerification
        | Command::RequestUserVerification { .. }
        | Command::RequestDeviceVerification { .. } => {
            let task = inner.clone();
            #[cfg(feature = "testing")]
            let cancel = Arc::new(trust::RequestCancel::holding(inner.config.dm_hold.clone()));
            #[cfg(not(feature = "testing"))]
            let cancel = Arc::new(trust::RequestCancel::default());
            let task_cancel = cancel.clone();
            let handle = spawn_boxed(async move {
                let r = async {
                    let (client, flows) = active_parts(&inner).await?;
                    let target = match cmd {
                        Command::RequestUserVerification { user } => trust::Target::User(user),
                        Command::RequestDeviceVerification { device } => {
                            trust::Target::Device(device)
                        }
                        _ => trust::Target::OwnSessions,
                    };
                    trust::request_verification(&client, &flows, target, &task_cancel).await
                }
                .await;
                finish_op(&inner, PendingOp::RequestVerification, r);
            });
            if let Ok(mut slot) = task.request_task.lock() {
                *slot = Some((handle.abort_handle(), cancel));
            }
        }
        Command::ScanVerificationQr(data) => {
            spawn_boxed(async move {
                let r = async {
                    let (_, flows) = active_parts(&inner).await?;
                    flows.scan_qr(&data).await
                }
                .await;
                finish_op(&inner, PendingOp::ScanVerificationQr, r);
            });
        }
        Command::AcceptVerification
        | Command::StartSas
        | Command::ConfirmSas
        | Command::MismatchSas
        | Command::ConfirmQrScanned
        | Command::DenyQrScanned
        | Command::CancelVerification
        | Command::DismissVerification => {
            if matches!(cmd, Command::CancelVerification) {
                // A request that still waits for the other user stops waiting and ends with
                // no flow. One that is being sent finishes, and the core cancels its flow.
                let slot = inner.request_task.lock().ok().and_then(|slot| slot.clone());
                if let Some((h, cancel)) = slot
                    && !h.is_finished()
                {
                    cancel.cancel();
                }
            }
            spawn_boxed(async move {
                let r = async {
                    let (_, flows) = active_parts(&inner).await?;
                    match cmd {
                        Command::AcceptVerification => flows.accept().await,
                        Command::StartSas => flows.start_sas().await,
                        Command::ConfirmSas => flows.confirm().await,
                        Command::MismatchSas => flows.mismatch().await,
                        Command::ConfirmQrScanned => flows.confirm_qr_scanned().await,
                        Command::DenyQrScanned => flows.deny_qr_scanned().await,
                        Command::CancelVerification => flows.cancel().await,
                        _ => {
                            flows.dismiss();
                            Ok(())
                        }
                    }
                }
                .await;
                // The flow reports its own state; a failed step is only logged.
                if let Err(e) = r {
                    tracing::warn!("verification step failed: {e}");
                }
            });
        }
        Command::ChangePassword { current, new } => {
            let jobs = inner.clone();
            let task = spawn_boxed(async move {
                let r = async {
                    let session = active_session(&inner).await?;
                    if session.issuer.is_some() {
                        return Err(Error::other("err.password_at_server"));
                    }
                    account::change_password(
                        &session.client,
                        &*inner.sink,
                        current.as_ref(),
                        &new,
                    )
                    .await
                }
                .await;
                finish_op(&inner, PendingOp::ChangePassword, r);
            });
            jobs.account_jobs.set_password(task.abort_handle());
        }
        Command::ManagePassword => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    account::manage_password(&client, &*inner.sink).await
                }
                .await;
                finish_op(&inner, PendingOp::ChangePassword, r);
            });
        }
        Command::SetDisplayName(name) => {
            spawn_boxed(async move {
                let r = async {
                    let session = active_session(&inner).await?;
                    crate::profile::set_display_name(
                        &session.client,
                        &*inner.sink,
                        session.id.clone(),
                        &name,
                    )
                    .await
                }
                .await;
                finish_op(&inner, PendingOp::SetDisplayName, r);
            });
        }
        Command::SetAvatar { path } => {
            spawn_boxed(async move {
                let r = async {
                    let session = active_session(&inner).await?;
                    crate::profile::set_avatar(
                        &session.client,
                        &*inner.sink,
                        session.id.clone(),
                        path,
                    )
                    .await
                }
                .await;
                finish_op(&inner, PendingOp::SetAvatar, r);
            });
        }
        Command::RemoveAvatar => {
            spawn_boxed(async move {
                let r = async {
                    let session = active_session(&inner).await?;
                    crate::profile::remove_avatar(&session.client, &*inner.sink, session.id.clone())
                        .await
                }
                .await;
                finish_op(&inner, PendingOp::SetAvatar, r);
            });
        }
        Command::CancelPasswordChange => inner.account_jobs.stop_password(),
        // Core keeps the Deactivate account dialog.
        Command::AskDeactivate | Command::CloseDeactivate => {}
        Command::DeactivateAccount { password, erase } => {
            spawn_boxed(async move {
                let mut id = None;
                let r = async {
                    let session = active_session(&inner).await?;
                    if session.issuer.is_some() {
                        return Err(Error::other("err.no_account_page"));
                    }
                    if let Ok(mut d) = inner.deactivating.lock() {
                        d.insert(session.id.clone());
                    }
                    id = Some(session.id.clone());
                    deactivate::deactivate_account(&session.client, &password, erase).await
                }
                .await;
                let ok = r.is_ok();
                finish_op(&inner, PendingOp::DeactivateAccount, r);
                // The server ended the account and its sessions: only the local part is left.
                if ok {
                    end_account(&inner, id.as_ref(), false).await;
                }
                if let (Some(id), Ok(mut d)) = (id, inner.deactivating.lock()) {
                    d.remove(&id);
                }
            });
        }
        Command::ManageDeactivate => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    deactivate::manage_deactivate(&client, &*inner.sink).await
                }
                .await;
                finish_op(&inner, PendingOp::DeactivateAccount, r);
            });
        }
        Command::LoadThreePids | Command::ManageThreePids => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    if matches!(cmd, Command::ManageThreePids) {
                        threepid::manage(&client, &*inner.sink).await
                    } else {
                        threepid::load(&client, &*inner.sink).await
                    }
                }
                .await;
                finish_op(&inner, PendingOp::LoadThreePids, r);
            });
        }
        Command::RemoveThreePid(id) => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    threepid::remove(&client, &*inner.sink, &id).await
                }
                .await;
                finish_op(&inner, PendingOp::RemoveThreePid, r);
            });
        }
        Command::RequestEmailToken { email } => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    threepid::request_token(&client, &*inner.sink, &inner.pending_email, &email)
                        .await
                }
                .await;
                finish_op(&inner, PendingOp::AddEmail, r);
            });
        }
        Command::AddEmail { password } => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    threepid::add_email(&client, &*inner.sink, &inner.pending_email, &password)
                        .await
                }
                .await;
                finish_op(&inner, PendingOp::AddEmail, r);
            });
        }
        Command::CancelAddEmail => inner.pending_email.clear(),
        Command::CancelExport => inner.account_jobs.stop_export(),
        // The app makes the file and calls `MatrixHandle::export_data` with its path.
        Command::ExportData => finish_op(
            &inner,
            PendingOp::ExportData,
            Err(Error::other("err.export_no_file")),
        ),
        Command::SignOutSession { device, password } => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    trust::sign_out_session(&client, &device, &password).await?;
                    poke(&inner).await;
                    Ok(())
                }
                .await;
                finish_op(&inner, PendingOp::SignOutSession, r);
            });
        }
        // The app made the file, readable by the user alone, before it sent the command.
        Command::ExportRoomKeys { path, passphrase } => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    crate::key_export::export(&client, &path, &passphrase).await
                }
                .await;
                // No half-written or empty export stays behind, whichever step failed.
                if r.is_err() {
                    let _ = tokio::fs::remove_file(&path).await;
                }
                finish_op(&inner, PendingOp::ExportRoomKeys, r);
            });
        }
        Command::ImportRoomKeys { path, passphrase } => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    let (imported, total) =
                        crate::key_export::import(&client, &path, &passphrase).await?;
                    inner
                        .sink
                        .send(Event::RoomKeysImported { imported, total });
                    Ok(())
                }
                .await;
                finish_op(&inner, PendingOp::ImportRoomKeys, r);
            });
        }
        Command::SetupRecovery | Command::ResetRecoveryKey => {
            spawn_boxed(async move {
                let setup = matches!(cmd, Command::SetupRecovery);
                let r = async {
                    let client = active_client(&inner).await?;
                    if setup {
                        trust::setup_recovery(&client, &inner.sink).await
                    } else {
                        trust::reset_recovery_key(&client, &inner.sink).await
                    }
                }
                .await;
                let op = if setup {
                    PendingOp::SetupRecovery
                } else {
                    PendingOp::ResetRecoveryKey
                };
                finish_op(&inner, op, r);
            });
        }
        Command::EnterRecoveryKey { key } => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    trust::enter_recovery_key(&client, &key).await?;
                    poke(&inner).await;
                    dehydration::rehydrate_after_recovery(&client, &key, &inner.sink).await;
                    Ok(())
                }
                .await;
                finish_op(&inner, PendingOp::RecoverKey, r);
            });
        }
        Command::SetDehydration { enabled, key } => {
            spawn_boxed(async move {
                let r = async {
                    let client = active_client(&inner).await?;
                    if enabled {
                        dehydration::enable(&client, &key, &inner.sink).await
                    } else {
                        dehydration::disable(&client, &inner.sink).await
                    }
                }
                .await;
                finish_op(&inner, PendingOp::SetDehydration, r);
            });
        }
        Command::OpenUserPanel(user) => {
            spawn_boxed(async move {
                let found = {
                    let guard = inner.active.lock().await;
                    guard
                        .as_ref()
                        .map(|a| (a.session.client.clone(), a.identities.clone()))
                };
                if let Some((client, tracker)) = found {
                    identities::open_user(&client, &tracker, user).await;
                }
            });
        }
        Command::CloseSidePanel => {
            spawn_boxed(async move {
                let tracker = inner
                    .active
                    .lock()
                    .await
                    .as_ref()
                    .map(|a| a.identities.clone());
                if let Some(tracker) = tracker {
                    tracker.close_panel();
                }
            });
        }
        Command::OpenMembers => {
            spawn_boxed(async move {
                let found = {
                    let guard = inner.active.lock().await;
                    guard.as_ref().and_then(|a| {
                        a.timeline
                            .as_ref()
                            .map(|t| (t.room.clone(), a.session.client.clone()))
                    })
                };
                let Some((room, client)) = found else {
                    return;
                };
                let Ok(rid) = matrix_sdk::ruma::RoomId::parse(room.as_str()) else {
                    return;
                };
                if let Some(sdk_room) = client.get_room(&rid)
                    && let Ok(list) = identities::members(&sdk_room).await
                {
                    inner.sink.send(Event::MembersChanged {
                        room,
                        members: list,
                    });
                }
            });
        }
        Command::PinIdentity { user } => {
            spawn_boxed(change_identity(inner, user, false));
        }
        Command::WithdrawVerification { user } => {
            spawn_boxed(change_identity(inner, user, true));
        }
        // Local to core.
        Command::SelectSpace(_)
        // The app saves the pins.
        | Command::SetSpacePinned { .. }
        | Command::SelectDms
        | Command::SelectHomeserver
        | Command::OpenProfile
        | Command::DismissRecoveryKey
        | Command::OpenNotices
        | Command::DismissNotice(_)
        | Command::AddAccount
        // The app runs extensions; the adapter never sees these.
        | Command::AddExtension { .. }
        | Command::RemoveExtension { .. }
        | Command::EnableExtension { .. }
        | Command::DisableExtension { .. }
        | Command::GrantCapability { .. }
        | Command::RevokeCapability { .. }
        | Command::RestartExtension { .. }
        | Command::PanelButton { .. }
        // The app runs calls: it asks this adapter for what it needs through `Rtc`.
        | Command::JoinCall { .. }
        | Command::LeaveCall
        | Command::SetMuted(_)
        | Command::SetDeafened(_)
        | Command::SetCallVolume { .. }
        | Command::SelectAudioInput(_)
        | Command::SelectAudioOutput(_)
        // The app's player runs audio clips; it asks for them with `LoadAudio`.
        | Command::PlayAudio { .. }
        | Command::PauseAudio
        | Command::SeekAudio { .. }
        | Command::StopAudio
        | Command::SetVideoMuted(_)
        | Command::StartAudio { .. }
        | Command::StartVideo { .. }
        // The app's recorder records voice messages; it sends them with `SendVoice`.
        | Command::StartRecording { .. }
        | Command::CancelRecording
        | Command::SendRecording
        | Command::SetNoiseSuppression(_)
        | Command::SetEchoCancellation(_)
        | Command::SetGainControl(_)
        | Command::SetVoiceGate(_)
        | Command::SetInputLevel(_)
        | Command::SetOutputLevel(_)
        | Command::SetDenoiseDevice(_)
        | Command::SetCamera(_)
        | Command::StartScreenShare(_)
        | Command::StopScreenShare
        | Command::SelectCamera(_)
        | Command::PreviewCamera(_)
        | Command::TestMicrophone(_)
        | Command::StartEchoSetup
        | Command::RunEchoSetup { .. }
        | Command::CancelEchoSetup
        | Command::RemoveEchoProfile { .. }
        | Command::SetCallServer(_)
        // The app saves the setting; core puts it into each `MarkRead`.
        | Command::SetSendReadReceipts(_)
        // The app saves the setting; core keeps `LoadPreview` back while it is off.
        | Command::SetLinkPreviews(_)
        // The app saves it; the room list is the UI's.
        | Command::SetRoomGroups(_)
        // The app saves these; core and the UI apply them.
        | Command::SetRailSettings(_)
        | Command::SetPeerVerification(_)
        | Command::SetRoomChanges(_)
        // The app saves these settings and decides about OS notifications itself.
        | Command::SetNotifications(_)
        | Command::SetNotificationContent(_)
        | Command::SetCallNotifications(_)
        // Core always names the event; without one there is nothing to read.
        | Command::MarkRead { up_to: None, .. }
        | Command::MarkThreadRead { up_to: None, .. }
        // The app lock is the app's: the adapter never sees these.
        | Command::Lock
        | Command::Unlock
        | Command::UnlockWithPassphrase(_)
        | Command::SetLock { .. }
        | Command::SetLockPassphrase(_)
        | Command::SetStoragePassphrase(_)
        | Command::ChangeStoragePassphrase { .. }
        | Command::RemoveStoragePassphrase { .. }
        // The setup wizard is a matter of this device: the app stores its step and marker.
        | Command::StartSetup { .. }
        | Command::SetupNext
        | Command::SetupBack
        | Command::SetupSignInLater
        | Command::FinishSetup
        | Command::CloseSetup
        | Command::SaveSetupStep(_)
        // The language is a setting of this device: the app stores it.
        | Command::SetLanguage(_)
        // The layout is a setting of this device too.
        | Command::SetLayout(_)
        | Command::SetLayouts(_)
        | Command::ExportLayout { .. }
        | Command::ExportLogs { .. }
        | Command::LoadLogs { .. }
        | Command::ImportLayout { .. }
        // Updates of gacast itself are the app's: it checks, installs and stores the switches.
        | Command::CheckForUpdates
        | Command::InstallUpdate
        | Command::SetUpdateCheck(_)
        | Command::SetAutoUpdate(_)
        // The room key dialog lives in core, and the app opens the file dialogs.
        | Command::OpenKeyDialog(_)
        | Command::CloseKeyDialog
        | Command::PickKeyFile { .. }
        // The app opens the file dialog and sends `SendFile` with the choice.
        | Command::AttachFile { .. }
        // The app opens the file dialog and sends `SetAvatar` with the choice.
        | Command::PickAvatar { .. }
        // Core drops the error itself.
        | Command::DismissItemError { .. }
        // The app runs the camera behind the scanner and sends the code as bytes.
        | Command::StartQrScan(_)
        | Command::StopQrScan
        // Only moves the sign-in screen to the registration form.
        | Command::OpenSignup => {}
    }
}

fn handle_sign_in(inner: Arc<Inner>, cmd: Command, secrets: SdkSecrets) {
    let (op, homeserver, username, password) = match cmd {
        Command::Login {
            homeserver,
            username,
            password,
        } => (PendingOp::Login, homeserver, username, password),
        Command::Register { flow, .. } => {
            let (id, rx) = login::register_cancel(&inner);
            spawn_boxed(async move {
                let r = crate::signup::run(&inner, cmd, secrets, rx).await;
                login::clear_cancel(&inner, id);
                finish_signup(&inner, flow, r);
            });
            return;
        }
        flow @ (Command::LoginOAuth { .. }
        | Command::LoginSso { .. }
        | Command::LoginDeviceGrant { .. }
        | Command::LoginQr { .. }
        | Command::LoginQrScanned { .. }) => {
            let (Command::LoginOAuth { flow: flow_id, .. }
            | Command::LoginSso { flow: flow_id, .. }
            | Command::LoginDeviceGrant { flow: flow_id, .. }
            | Command::LoginQr { flow: flow_id, .. }
            | Command::LoginQrScanned { flow: flow_id, .. }) = &flow
            else {
                unreachable!("matched above")
            };
            let flow_id = *flow_id;
            // Registered before the task starts, so a cancel that follows
            // this call always finds the flow.
            let (id, rx) = login::register_cancel(&inner);
            spawn_boxed(async move {
                let r = login::run(&inner, flow, secrets, rx).await;
                login::clear_cancel(&inner, id);
                finish_flow(&inner, flow_id, r);
            });
            return;
        }
        other => {
            spawn_boxed(async move { handle_command(inner, other).await });
            return;
        }
    };
    spawn_boxed(async move {
        let r = sign_in(&inner, &homeserver, &username, &password, secrets).await;
        finish_auth(&inner, op, r);
    });
}

fn finish_auth(inner: &Inner, op: PendingOp, r: Result<()>) {
    match r {
        Ok(()) => inner.sink.send(Event::OpFinished { op, error: None }),
        // The user cancelled: core already went back to the choice.
        Err(Error::Cancelled) => tracing::info!("sign-in cancelled"),
        Err(e) => {
            tracing::info!("auth failed: {e}");
            inner.sink.send(Event::AuthFailed(e.auth_message()));
        }
    }
}

/// Like [`finish_flow`] for a registration.
fn finish_signup(inner: &Inner, flow: u64, r: Result<()>) {
    match r {
        Ok(()) => inner.sink.send(Event::OpFinished {
            op: PendingOp::Register,
            error: None,
        }),
        Err(Error::Cancelled) => tracing::info!("registration cancelled"),
        Err(e) => {
            tracing::info!("registration failed: {e}");
            inner.sink.send(Event::LoginFailed {
                flow,
                message: e.auth_message(),
            });
        }
    }
}

/// Like [`finish_auth`] for a browser or device flow: a failure names the flow,
/// so core drops it if the flow is not the current one any more.
fn finish_flow(inner: &Inner, flow: u64, r: Result<()>) {
    match r {
        Ok(()) => inner.sink.send(Event::OpFinished {
            op: PendingOp::Login,
            error: None,
        }),
        Err(Error::Cancelled) => tracing::info!("sign-in cancelled"),
        Err(e) => {
            tracing::info!("sign-in failed: {e}");
            inner.sink.send(Event::LoginFailed {
                flow,
                message: e.auth_message(),
            });
        }
    }
}

/// Runs the data download on its own task and keeps its handle, so it can be stopped.
fn start_export(inner: Arc<Inner>, path: PathBuf) {
    let jobs = inner.clone();
    let file = path.clone();
    let task = spawn_boxed(async move {
        let r = async {
            let client = active_client(&inner).await?;
            account::export(&client, &*inner.sink, &file).await?;
            inner.sink.send(Event::DataExported {
                path: file.to_string_lossy().into_owned(),
            });
            Ok(())
        }
        .await;
        if r.is_err() {
            // Also when nobody is signed in and the download never opened the file.
            let _ = tokio::fs::remove_file(&file).await;
        }
        finish_op(&inner, PendingOp::ExportData, r);
    });
    jobs.account_jobs.set_export(task, path);
}

fn finish_op(inner: &Inner, op: PendingOp, r: Result<()>) {
    let error = r.err().map(|e| {
        tracing::info!("{op:?} failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::OpFinished { op, error });
}

pub(crate) async fn active_client(inner: &Inner) -> Result<Client> {
    inner
        .active
        .lock()
        .await
        .as_ref()
        .map(|a| a.session.client.clone())
        .ok_or_else(|| Error::other("err.not_signed_in"))
}

async fn active_session(inner: &Inner) -> Result<Arc<AccountSession>> {
    inner
        .active
        .lock()
        .await
        .as_ref()
        .map(|a| a.session.clone())
        .ok_or_else(|| Error::other("err.not_signed_in"))
}

async fn active_account_id(inner: &Inner) -> Result<AccountId> {
    inner
        .active
        .lock()
        .await
        .as_ref()
        .map(|a| a.session.id.clone())
        .ok_or_else(|| Error::other("err.not_signed_in"))
}

/// The client and the verification flow of the active account.
async fn active_parts(inner: &Inner) -> Result<(Client, Arc<Flows>)> {
    inner
        .active
        .lock()
        .await
        .as_ref()
        .map(|a| (a.session.client.clone(), a.flows.clone()))
        .ok_or_else(|| Error::other("err.not_signed_in"))
}

/// Makes the trust watcher look again now.
async fn poke(inner: &Inner) {
    if let Some(a) = inner.active.lock().await.as_ref() {
        a.flows.poke();
    }
}

/// Pins a user's identity, or withdraws their verification.
async fn change_identity(inner: Arc<Inner>, user: UserId, withdraw: bool) {
    let r = async {
        let client = active_client(&inner).await?;
        trust::change_identity(&client, &user, withdraw).await?;
        if let Some(a) = inner.active.lock().await.as_ref() {
            a.identities.refresh();
        }
        Ok(())
    }
    .await;
    let op = if withdraw {
        PendingOp::WithdrawVerification
    } else {
        PendingOp::PinIdentity
    };
    finish_op(&inner, op, r);
}

/// Asks the server what room versions it offers and tells core. A failed request says nothing.
async fn ask_room_offers(client: Client, sink: Arc<dyn EventSink>) {
    if let Some(offers) = create::ask_offers(&client).await {
        sink.send(Event::KnockOffered(offers.knock));
        sink.send(Event::RestrictedOffered(offers.restricted));
    }
}

/// Tells core about a room this user just made. The adapter does not open
/// its timeline: core selects the room through `SelectRoom` unless the user
/// chose another room in the meantime. `space` is the kind that was asked for.
async fn open_created(
    inner: &Arc<Inner>,
    id: &matrix_sdk::ruma::RoomId,
    space: bool,
) -> Result<()> {
    let id = RoomId::new(id.to_string()).map_err(Error::external)?;
    inner.sink.send(Event::RoomCreated { room: id, space });
    Ok(())
}

/// Joins an invited room, or turns the invite down.
async fn answer_invite(inner: &Inner, room: &RoomId, accept: bool) -> Result<()> {
    let client = active_client(inner).await?;
    let rid = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
    let room = client
        .get_room(&rid)
        .ok_or_else(|| Error::other("err.unknown_room"))?;
    if accept {
        // The SDK marks a joined invite as a DM when the invite said so.
        room.join().await?;
    } else {
        room.leave().await?;
        // The SDK marks the room left at once, and a server on classic sync
        // may never send a response that says so.
        inner.rooms_changed.notify_one();
    }
    Ok(())
}

/// The timeline handle of `room`, if that room is the open one.
pub(crate) async fn open_timeline(
    inner: &Inner,
    room: &RoomId,
) -> Result<(Arc<Timeline>, mpsc::UnboundedSender<timeline::Local>)> {
    inner
        .active
        .lock()
        .await
        .as_ref()
        .and_then(|a| a.timeline.as_ref())
        .filter(|t| t.room == *room)
        .map(|t| (t.timeline.clone(), t.local.clone()))
        .ok_or_else(|| Error::other("err.room_not_open"))
}

/// The client and identity tracker of the active account, while `room` is the open room.
pub(crate) async fn thread_context(
    inner: &Inner,
    room: &RoomId,
) -> Result<(Client, Arc<identities::Tracker>)> {
    inner
        .active
        .lock()
        .await
        .as_ref()
        .filter(|a| a.timeline.as_ref().is_some_and(|t| t.room == *room))
        .map(|a| (a.session.client.clone(), a.identities.clone()))
        .ok_or_else(|| Error::other("err.room_not_open"))
}

/// Makes `thread` the open thread of `room` and lets its task feed core, if that room is
/// still the open one and `thread` is the one core asked for last. Otherwise dropping it
/// aborts its task before it sent anything, so core never shows a thread that is not open.
pub(crate) async fn install_thread(
    inner: &Inner,
    room: &RoomId,
    thread: crate::threads::ThreadTimeline,
    go: tokio::sync::oneshot::Sender<()>,
) {
    if let Some(open) = inner
        .active
        .lock()
        .await
        .as_mut()
        .and_then(|a| a.timeline.as_mut())
        .filter(|t| t.room == *room)
    {
        open.building_threads.remove(&thread.root);
        if open.wanted_thread.as_ref() == Some(&thread.root) {
            open.thread = Some(thread);
            // Under the lock, so a reopen that finds it installed asks for a resend after
            // the task's first send.
            let _ = go.send(());
        }
    }
}

/// A build of `root` failed: a later open may start another.
async fn build_failed(inner: &Inner, room: &RoomId, root: &EventId) {
    if let Some(open) = inner
        .active
        .lock()
        .await
        .as_mut()
        .and_then(|a| a.timeline.as_mut())
        .filter(|t| t.room == *room)
    {
        open.building_threads.remove(root);
    }
}

/// What opening a thread needs.
#[derive(Debug)]
enum Want {
    /// It is the open thread: its task sends its items again.
    Open(mpsc::UnboundedSender<timeline::Local>),
    /// Its timeline is being built; the build installs it, since it is wanted again.
    Building,
    /// Nothing has it: build it.
    Build,
    /// The room is not open any more.
    RoomClosed,
}

/// The step of [`Want`] opening `root` needs, given the thread that is open and the one
/// whose timeline is being built.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    Resend,
    Wait,
    Build,
}

fn step_of(
    open: Option<&EventId>,
    building: &std::collections::HashSet<EventId>,
    root: &EventId,
) -> Step {
    if open == Some(root) {
        Step::Resend
    } else if building.contains(root) {
        Step::Wait
    } else {
        Step::Build
    }
}

/// Records `root` as the thread core wants open in the open `room`, and says what opening
/// it needs. A `Build` answer marks `root` as being built.
async fn want_thread(inner: &Inner, room: &RoomId, root: &EventId) -> Want {
    let mut guard = inner.active.lock().await;
    let Some(open) = guard
        .as_mut()
        .and_then(|a| a.timeline.as_mut())
        .filter(|t| t.room == *room)
    else {
        return Want::RoomClosed;
    };
    open.wanted_thread = Some(root.clone());
    let installed = open.thread.as_ref().filter(|t| t.root == *root);
    match step_of(
        open.thread.as_ref().map(|t| &t.root),
        &open.building_threads,
        root,
    ) {
        Step::Resend => installed.map_or(Want::Build, |t| Want::Open(t.local.clone())),
        Step::Wait => Want::Building,
        Step::Build => {
            open.building_threads.insert(root.clone());
            Want::Build
        }
    }
}

/// The thread timeline of `root`, if it is the open thread of the open `room`.
pub(crate) async fn open_thread(
    inner: &Inner,
    room: &RoomId,
    root: &EventId,
) -> Result<(Arc<Timeline>, mpsc::UnboundedSender<timeline::Local>)> {
    inner
        .active
        .lock()
        .await
        .as_ref()
        .and_then(|a| a.timeline.as_ref())
        .filter(|t| t.room == *room)
        .and_then(|t| t.thread.as_ref())
        .filter(|t| t.root == *root)
        .map(|t| (t.timeline.clone(), t.local.clone()))
        .ok_or_else(|| Error::other("err.room_not_open"))
}

/// The timeline that holds the item `id` of the open `room`: the open thread's for a thread
/// item id ([`timeline::is_thread_id`]), the room's otherwise.
pub(crate) async fn item_timeline(
    inner: &Inner,
    room: &RoomId,
    id: &TimelineId,
) -> Result<Arc<Timeline>> {
    if crate::timeline::is_thread_id(id) {
        open_thread_timeline(inner, room)
            .await
            .ok_or_else(|| Error::other("err.unknown_message"))
    } else {
        open_timeline(inner, room).await.map(|(tl, _)| tl)
    }
}

/// The timeline of whatever thread is open in the side panel of the open `room`.
pub(crate) async fn open_thread_timeline(inner: &Inner, room: &RoomId) -> Option<Arc<Timeline>> {
    inner
        .active
        .lock()
        .await
        .as_ref()
        .and_then(|a| a.timeline.as_ref())
        .filter(|t| t.room == *room)
        .and_then(|t| t.thread.as_ref())
        .map(|t| t.timeline.clone())
}

/// Starts feeding the thread list of the open `room` to core, once per opened room.
async fn open_thread_list(inner: &Arc<Inner>, room: RoomId) {
    let mut guard = inner.active.lock().await;
    let Some(open) = guard
        .as_mut()
        .and_then(|a| a.timeline.as_mut())
        .filter(|t| t.room == room)
    else {
        return;
    };
    if open.threads.is_none() {
        let (more, more_rx) = mpsc::unbounded_channel();
        open.threads = Some(spawn_boxed(crate::threads::run_list(
            inner.clone(),
            room,
            more_rx,
        )));
        open.threads_more = Some(more);
    }
}

/// Asks the thread list of the open `room` for its next page. If its task is gone, the panel
/// hears the page failed, so it offers to try again instead of loading forever.
async fn more_threads(inner: &Inner, room: &RoomId) {
    let sent = inner
        .active
        .lock()
        .await
        .as_ref()
        .and_then(|a| a.timeline.as_ref())
        .filter(|t| t.room == *room)
        .and_then(|t| t.threads_more.as_ref())
        .is_some_and(|more| more.send(()).is_ok());
    if !sent {
        inner.sink.send(Event::ThreadsPaging {
            room: room.clone(),
            paging: gacast_core::ThreadsPaging::Failed,
        });
    }
}

/// Keeps a refused send for the room's next timeline, unless a timeline for
/// the room opened since `send_text` looked. The check runs with the room's
/// refused list locked, which is also what a new timeline takes to read its
/// seed, so the item is either in that seed or sent to the open timeline.
async fn refuse(
    inner: &Inner,
    room: &RoomId,
    slot: &timeline::Refused,
    item: gacast_core::TimelineItem,
) -> Result<()> {
    loop {
        let mut list = slot.lock().map_err(|_| Error::other("err.refused_sends"))?;
        // `try_lock`: a std guard cannot be held across an await. A busy
        // lock means a select is installing a timeline, so look again.
        let open = match inner.active.try_lock() {
            Ok(active) => Some(
                active
                    .as_ref()
                    .and_then(|a| a.timeline.as_ref())
                    .filter(|t| t.room == *room)
                    .map(|t| t.local.clone()),
            ),
            Err(_) => None,
        };
        match open {
            Some(Some(local)) => {
                let (gacast_core::SendState::Failed(error), gacast_core::TimelineBody::Text(body)) =
                    (&item.send_state, &item.body)
                else {
                    list.push(item);
                    return Ok(());
                };
                if local
                    .send(timeline::Local::Fail {
                        body: body.clone(),
                        error: error.clone(),
                    })
                    .is_err()
                {
                    list.push(item);
                }
                return Ok(());
            }
            Some(None) => {
                list.push(item);
                return Ok(());
            }
            None => {
                drop(list);
                tokio::task::yield_now().await;
            }
        }
    }
}

/// How a text body becomes message content.
#[derive(Clone, Copy, Debug)]
enum Format {
    /// The composer: Markdown becomes a formatted HTML body.
    Markdown,
    /// Extensions: the body as is, never a formatted body.
    Plain,
}

fn text_content(body: &str, format: Format) -> RoomMessageEventContent {
    match format {
        Format::Markdown => RoomMessageEventContent::text_markdown(body),
        Format::Plain => RoomMessageEventContent::text_plain(body),
    }
}

async fn send_text(inner: &Inner, room: &RoomId, body: &str, format: Format) -> Result<()> {
    let Ok((tl, local)) = open_timeline(inner, room).await else {
        // The timeline is not installed yet (just created room, or a select
        // in flight). The send queue keeps the request, and the local echo
        // shows once the timeline subscribes.
        let client = active_client(inner).await?;
        let rid = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
        let sdk_room = client
            .get_room(&rid)
            .ok_or_else(|| Error::other("err.unknown_room"))?;
        let content = text_content(body, format);
        if let Err(e) = sdk_room.send_queue().send(content.into()).await {
            if let Format::Plain = format {
                // Retry resends as Markdown, so extension sends never become failed items.
                return Err(Error::external(e));
            }
            // Keep it as a failed item; the timeline shows it once it opens.
            tracing::warn!("send failed before the timeline opened: {e}");
            let me = client
                .user_id()
                .and_then(|u| UserId::new(u.to_string()).ok())
                .ok_or_else(|| Error::other("err.not_signed_in"))?;
            let item = timeline::failed_item(
                body.to_owned(),
                Message::with_error("err.external", e),
                me,
                sdk_room.encryption_state().is_encrypted(),
            );
            let account = active_account_id(inner).await?;
            let slot = inner
                .refused
                .lock()
                .map_err(|_| Error::other("err.refused_sends"))?
                .entry((account, room.clone()))
                .or_default()
                .clone();
            refuse(inner, room, &slot, item).await?;
        }
        return Ok(());
    };
    let content = text_content(body, format);
    if let Err(e) = tl.send(content.into()).await {
        if let Format::Plain = format {
            return Err(Error::external(e));
        }
        // The send queue refused it (left room, no queue). There is no local
        // echo, so the timeline shows the message as failed itself.
        let _ = local.send(timeline::Local::Fail {
            body: body.to_owned(),
            error: Message::with_error("err.external", e),
        });
    }
    Ok(())
}

async fn retry_send(inner: &Inner, room: &RoomId, id: &TimelineId) -> Result<()> {
    let (tl, local) = open_timeline(inner, room).await?;
    // A message the queue never took: send its text again.
    if let Some(body) = take_failed(&local, id).await {
        // Only composer sends become failed items, so this is Markdown.
        return send_text(inner, room, &body, Format::Markdown).await;
    }
    // The failed message may be in the open thread, which keeps its own failed items and
    // local echoes: the main timeline hides threaded events.
    if let Some((root, thread, thread_local)) = current_thread(inner, room).await {
        if let Some(body) = take_failed(&thread_local, id).await {
            return crate::threads::send(inner, room, &root, &body, &[], false).await;
        }
        if let Some(handle) = send_handle(&thread, id).await {
            return unwedge(&thread, handle).await;
        }
    }
    // A message the queue holds but could not send. A thread item is never in the main
    // timeline.
    if crate::timeline::is_thread_id(id) {
        return Err(Error::other("err.nothing_to_retry"));
    }
    let handle = send_handle(&tl, id)
        .await
        .ok_or_else(|| Error::other("err.nothing_to_retry"))?;
    unwedge(&tl, handle).await
}

/// Asks the timeline task behind `local` to drop its failed item `id` and hand back its text.
async fn take_failed(
    local: &mpsc::UnboundedSender<timeline::Local>,
    id: &TimelineId,
) -> Option<String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    local.send(timeline::Local::Take(id.clone(), tx)).ok()?;
    rx.await.ok().flatten()
}

/// The send handle of the local echo `id` in `tl`.
async fn send_handle(tl: &Timeline, id: &TimelineId) -> Option<matrix_sdk::send_queue::SendHandle> {
    tl.items()
        .await
        .iter()
        .find(|i| i.unique_id().0 == crate::timeline::sdk_unique(id))
        .and_then(|i| match i.kind() {
            TimelineItemKind::Event(ev) => ev.local_echo_send_handle(),
            _ => None,
        })
}

/// Sends a held message again.
async fn unwedge(tl: &Timeline, handle: matrix_sdk::send_queue::SendHandle) -> Result<()> {
    // A recoverable failure (network) turns the room's queue off.
    if let Some(room) = tl.room().client().get_room(tl.room().room_id()) {
        room.send_queue().set_enabled(true);
    }
    handle.unwedge().await.map_err(Error::external)
}

/// The open thread of the open `room`, whichever it is.
pub(crate) async fn current_thread(
    inner: &Inner,
    room: &RoomId,
) -> Option<(
    EventId,
    Arc<Timeline>,
    mpsc::UnboundedSender<timeline::Local>,
)> {
    inner
        .active
        .lock()
        .await
        .as_ref()
        .and_then(|a| a.timeline.as_ref())
        .filter(|t| t.room == *room)
        .and_then(|t| t.thread.as_ref())
        .map(|t| (t.root.clone(), t.timeline.clone(), t.local.clone()))
}

async fn discard_send(inner: &Inner, room: &RoomId, id: &TimelineId) -> Result<()> {
    let (tl, local) = open_timeline(inner, room).await?;
    // A message the queue never took: taking it out of the failed ones is all.
    let (tx, rx) = tokio::sync::oneshot::channel();
    if local.send(timeline::Local::Take(id.clone(), tx)).is_ok()
        && let Ok(Some(_)) = rx.await
    {
        return Ok(());
    }
    // A message the queue holds but could not send: the queue drops it and its local echo.
    let items = tl.items().await;
    let handle = items
        .iter()
        .find(|i| i.unique_id().0 == id.as_str())
        .and_then(|i| match i.kind() {
            TimelineItemKind::Event(ev) => ev.local_echo_send_handle(),
            _ => None,
        })
        .ok_or_else(|| Error::other("err.nothing_to_retry"))?;
    handle.abort().await.map_err(Error::external)?;
    Ok(())
}

/// How long a room's send queue stays off after a recoverable error.
const SEND_RETRY_DELAY: std::time::Duration = std::time::Duration::from_secs(3);

/// The SDK turns a room's send queue off after any send error and leaves
/// turning it back on to us. Recoverable errors (network) turn it on again
/// after a short delay, which retries the held messages in order. An
/// unrecoverable error wedges one message and blocks the ones behind it, so
/// those are pulled out of the queue and shown as failed with a retry button.
async fn watch_send_errors(client: Client, inner: Arc<Inner>) {
    let mut errors = client.send_queue().subscribe_errors();
    loop {
        let err = match errors.recv().await {
            Ok(e) => e,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(_) => return,
        };
        let Some(room) = client.get_room(&err.room_id) else {
            continue;
        };
        if err.is_recoverable {
            tokio::spawn(async move {
                tokio::time::sleep(SEND_RETRY_DELAY).await;
                room.send_queue().set_enabled(true);
            });
        } else {
            // The queue is disabled too, so later messages cannot go out
            // until the wedged one is dealt with.
            room.send_queue().set_enabled(true);
            fail_blocked(
                &inner,
                &err.room_id,
                Message::with_error("err.external", &err.error),
            )
            .await;
        }
    }
}

/// Moves local echoes queued behind a wedged message out of the queue and
/// into the timeline's failed items.
async fn fail_blocked(inner: &Inner, room: &matrix_sdk::ruma::RoomId, error: Message) {
    let Ok(room) = RoomId::new(room.to_string()) else {
        return;
    };
    let Ok((tl, local)) = open_timeline(inner, &room).await else {
        return;
    };
    let wedged = fail_blocked_in(&tl, &local, &error, false).await;
    // The open thread's sends share the room's queue but show only in the thread. A message
    // wedged in either blocks the queued ones of both: the queue sends in order, so every
    // queued one is behind it.
    if let Some((_, thread, thread_local)) = current_thread(inner, &room).await
        && fail_blocked_in(&thread, &thread_local, &error, wedged).await
        && !wedged
    {
        fail_blocked_in(&tl, &local, &error, true).await;
    }
}

/// [`fail_blocked`] for the local echoes of one timeline. With `wedged` set, a wedged message
/// elsewhere blocks all of them. Returns whether a wedged message was seen.
async fn fail_blocked_in(
    tl: &Timeline,
    local: &mpsc::UnboundedSender<timeline::Local>,
    error: &Message,
    mut wedged: bool,
) -> bool {
    let items = tl.items().await;
    for item in items.iter() {
        let TimelineItemKind::Event(ev) = item.kind() else {
            continue;
        };
        match ev.send_state() {
            Some(EventSendState::SendingFailed {
                is_recoverable: false,
                ..
            }) => wedged = true,
            Some(EventSendState::NotSentYet { .. }) if wedged => {
                let (Some(handle), Some(msg)) =
                    (ev.local_echo_send_handle(), ev.content().as_message())
                else {
                    continue;
                };
                let body = msg.body().to_owned();
                if handle.abort().await.unwrap_or(false) {
                    let _ = local.send(timeline::Local::Fail {
                        body,
                        error: error.clone(),
                    });
                }
            }
            _ => {}
        }
    }
    wedged
}

/// A directory name for one account's SDK store.
pub(crate) fn store_name(homeserver: &str, username: &str) -> String {
    let raw = format!("{username}@{homeserver}");
    let slug: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    // Every sign-in creates a new device, so it gets a fresh store. An old
    // store would reject the new device's keys.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let n = STORE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("sdk-{slug}-{nanos:x}{n:x}")
}

static STORE_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) async fn build_client(
    data_dir: &Path,
    store: &str,
    homeserver: &str,
    passphrase: &str,
    // `None` discovers the server (login). `Some` trusts a stored answer, so
    // building makes no request.
    known_native: Option<bool>,
    force_v2: bool,
) -> Result<Client> {
    use matrix_sdk::sliding_sync::VersionBuilder;
    let dir = data_dir.join(store);
    tokio::fs::create_dir_all(&dir).await?;
    let b = Client::builder()
        .sqlite_store(&dir, Some(passphrase))
        // OAuth access tokens expire. The client refreshes them and reports it
        // through `subscribe_to_session_changes`, which `AccountSession` hands on.
        .handle_refresh_tokens()
        .with_encryption_settings(EncryptionSettings {
            auto_enable_cross_signing: true,
            backup_download_strategy: BackupDownloadStrategy::AfterDecryptionFailure,
            auto_enable_backups: true,
        });
    let b = match known_native {
        // The testing switch skips the discovery, so the client runs v2.
        None if force_v2 => b
            .server_name_or_homeserver_url(homeserver.trim())
            .sliding_sync_version_builder(VersionBuilder::None),
        None => b
            .server_name_or_homeserver_url(homeserver.trim())
            .sliding_sync_version_builder(VersionBuilder::DiscoverNative),
        Some(native) => b
            .homeserver_url(homeserver.trim())
            .sliding_sync_version_builder(if native && !force_v2 {
                VersionBuilder::Native
            } else {
                VersionBuilder::None
            }),
    };
    let client = b.build().await?;
    if known_native.is_none()
        && sync_mode_of(&client) == SyncMode::Sliding
        && is_conduit(&client).await
    {
        // Conduit advertises sliding sync, but v0.10 leaves invites out of its
        // room list and keeps rooms the user left or joined by id. Classic
        // sync gets those right, so a Conduit account runs on it.
        tracing::info!("Conduit's sliding sync is incomplete: using /sync v2");
        client.set_sliding_sync_version(matrix_sdk::sliding_sync::Version::None);
    }
    Ok(client)
}

/// Whether the server looks like Conduit, from `/versions` alone (the client
/// API, since a server may keep the federation API off or route it
/// elsewhere). Conduit lists `org.matrix.msc3916.stable` and none of
/// Synapse's `org.matrix.label_based_filtering`. Forks that answer the same
/// way (Conduwuit) are treated alike, which is safe: classic sync works on
/// every server. A server that does not answer is not treated as Conduit and
/// keeps sliding sync.
async fn is_conduit(client: &Client) -> bool {
    let Ok(url) = client.homeserver().join("_matrix/client/versions") else {
        return false;
    };
    let answer = async {
        client
            .http_client()
            .get(url)
            .timeout(std::time::Duration::from_secs(5))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await
    };
    let Ok(body) = answer.await else {
        return false;
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) else {
        return false;
    };
    let features = &json["unstable_features"];
    features.get("org.matrix.msc3916.stable").is_some()
        && features.get("org.matrix.label_based_filtering").is_none()
}

async fn sign_in(
    inner: &Arc<Inner>,
    homeserver: &str,
    username: &str,
    password: &str,
    secrets: SdkSecrets,
) -> Result<()> {
    let store = store_name(homeserver, username);
    let r = sign_in_inner(inner, homeserver, username, password, &store, secrets).await;
    if r.is_err() {
        // Do not leave an SDK store behind whose passphrase the app may drop. The client may
        // still be closing its files, which Windows will not delete while they are open.
        remove_store(&inner.data_dir, &store).await;
    }
    r
}

async fn sign_in_inner(
    inner: &Arc<Inner>,
    homeserver: &str,
    username: &str,
    password: &str,
    store: &str,
    secrets: SdkSecrets,
) -> Result<()> {
    let client = build_client(
        &inner.data_dir,
        store,
        homeserver,
        &secrets.passphrase,
        None,
        inner.config.force_v2,
    )
    .await?;
    client
        .matrix_auth()
        .login_username(username, password)
        .initial_device_display_name("gacast")
        .send()
        .await?;
    signed_in(inner, client, secrets, store, password).await
}

/// Announces the session `client` just got from a password sign-in or a registration, and
/// starts it.
pub(crate) async fn signed_in(
    inner: &Arc<Inner>,
    client: Client,
    secrets: SdkSecrets,
    store: &str,
    password: &str,
) -> Result<()> {
    let account = AccountSession::new(
        inner,
        client,
        secrets.protection,
        store.to_owned(),
        None,
        false,
        0,
    )?;
    let blob = account.blob()?;
    enter(inner, account.clone(), true, Some(blob)).await?;
    // The SDK bootstraps cross-signing after login without a password. A
    // server that asks for one is handled here, off the sign-in path.
    account.start_bootstrap(Zeroizing::new(password.to_owned()));
    Ok(())
}

/// Whether `store` is a single normal directory name inside `data_dir` (no path traversal or
/// separators).
pub(crate) fn is_safe_store_name(store: &str) -> bool {
    if store.is_empty() || store.contains(['/', '\\', ':', '\0']) || store == "." || store == ".." {
        return false;
    }
    let mut comps = std::path::Path::new(store).components();
    matches!(comps.next(), Some(std::path::Component::Normal(_))) && comps.next().is_none()
}

async fn restore(inner: &Arc<Inner>, blob: &SessionBlob, secrets: SdkSecrets) -> Result<()> {
    let stored = StoredSession::from_blob(blob)?;
    if !is_safe_store_name(&stored.store) {
        return Err(Error::external("invalid session store name"));
    }
    let client = build_client(
        &inner.data_dir,
        &stored.store,
        &stored.homeserver,
        &secrets.passphrase,
        Some(stored.native_sliding_sync),
        inner.config.force_v2,
    )
    .await?;
    let issuer = match stored.auth {
        StoredAuth::Matrix { session } => {
            client
                .matrix_auth()
                .restore_session(session, RoomLoadSettings::default())
                .await?;
            None
        }
        StoredAuth::OAuth { oauth } => {
            let issuer = oauth.issuer.clone();
            client
                .oauth()
                .restore_session(oauth.into_session(), RoomLoadSettings::default())
                .await?;
            Some(issuer)
        }
    };
    let account = AccountSession::new(
        inner,
        client,
        secrets.protection,
        stored.store,
        issuer,
        stored.sso,
        stored.generation,
    )?;
    enter(inner, account, false, None).await
}

/// Registers the session, announces it and starts syncing it.
///
/// A `blob` from a new sign-in goes to the sink only once the last fallible
/// step has passed, right before `SignedIn`. A failed sign-in leaves none.
pub(crate) async fn enter(
    inner: &Arc<Inner>,
    account: Arc<AccountSession>,
    wait_name: bool,
    blob: Option<SessionBlob>,
) -> Result<()> {
    // A fresh login waits briefly for the name, so core sees one `SignedIn`.
    // A restore never waits on the network: it announces at once and sends an
    // `AccountNamed` event when the name arrives.
    let display_name = if wait_name {
        fetch_name(&account.client, 3).await
    } else {
        None
    };
    let announce = Account {
        id: account.id.clone(),
        homeserver: account.client.homeserver().to_string(),
        display_name,
        protection: account.protection.clone(),
        sign_in: account.sign_in(),
    };
    let old = inner
        .accounts
        .lock()
        .await
        .insert(account.id.clone(), account.clone());
    let r = activate(inner, account.clone(), Some((announce.clone(), blob))).await;
    if r.is_err() {
        let mut accounts = inner.accounts.lock().await;
        // Put the earlier session back, so a failed re-login does not lose it.
        match old {
            Some(old) => {
                accounts.insert(account.id.clone(), old);
            }
            None => {
                accounts.remove(&account.id);
            }
        }
    } else {
        // The new login replaced an older session of this account. Its SDK
        // store belongs to a device that is no longer used. Where the SDK still holds the
        // old client and open files cannot be removed, the next start takes it.
        if let Some(old) = old
            && old.store != account.store
        {
            let data_dir = inner.data_dir.clone();
            let store = old.store.clone();
            drop(old);
            spawn_boxed(async move { remove_store(&data_dir, &store).await });
        }
    }
    if r.is_ok() {
        let inner = inner.clone();
        let client = account.client.clone();
        let id = account.id.clone();
        spawn_boxed(async move {
            match crate::profile::fetch_own_avatar(&client).await {
                Ok(avatar) => inner.sink.send(Event::AccountAvatar {
                    account: id,
                    avatar,
                }),
                Err(e) => tracing::warn!("own avatar not fetched: {e}"),
            }
        });
    }
    if r.is_ok() && !wait_name {
        let inner = inner.clone();
        spawn_boxed(async move {
            if let Some(name) = fetch_name(&account.client, 30).await {
                // Not a second `SignedIn`: core switches accounts before this adapter
                // does, so a `SignedIn` for the account it left would switch it back.
                inner.sink.send(Event::AccountNamed {
                    account: announce.id,
                    name,
                });
            }
        });
    }
    r
}

async fn fetch_name(client: &Client, secs: u64) -> Option<String> {
    tokio::time::timeout(
        std::time::Duration::from_secs(secs),
        client.account().get_display_name(),
    )
    .await
    .ok()
    .and_then(|r| r.ok().flatten())
}

/// Ends the sync and the tasks of the active account, for good: the process is going.
async fn shutdown(inner: &Arc<Inner>) {
    let _lifecycle = inner.lifecycle.lock().await;
    if let Some(active) = inner.active.lock().await.as_ref() {
        active.session.stop_background();
        active.session.stop_tokens();
    }
    deactivate(inner).await;
}

async fn deactivate(inner: &Inner) {
    if let Some((h, _)) = inner.request_task.lock().ok().and_then(|mut s| s.take()) {
        h.abort();
    }
    // Both belong to the account that goes away.
    inner.account_jobs.stop_all();
    inner.pending_email.clear();
    let old = inner.active.lock().await.take();
    if let Some(old) = old {
        old.sync.stop().await;
    }
}

/// Makes `account` the synced one. With `announce`, `SignedIn` goes out once
/// the account is stored as active, so commands that follow it find a client.
/// The list tasks start after that, so their first `Reset` cannot reach core
/// before the `SignedIn` that selects the account.
async fn activate(
    inner: &Arc<Inner>,
    account: Arc<AccountSession>,
    announce: Option<(Account, Option<SessionBlob>)>,
) -> Result<()> {
    let _lifecycle = inner.lifecycle.lock().await;
    let client = account.client.clone();
    // Everything fallible happens before the old account is touched.
    let sync = Arc::new(if sync_mode_of(&client) == SyncMode::Sliding {
        Syncer::Sliding(crate::sliding::Sliding::new(
            SyncService::builder(client.clone()).build().await?,
        ))
    } else {
        // The timeline reads the event cache, which only fills after this.
        client.event_cache().subscribe().map_err(Error::external)?;
        Syncer::V2(sync_v2::V2Sync::new(client.clone(), inner.sink.clone()))
    });
    let spaces_svc = Arc::new(SpaceService::new(client.clone()).await);
    deactivate(inner).await;
    let pulse = Arc::new(tokio::sync::Notify::new());
    // The flow asks for the SDK's queued requests to go out after each step.
    let send_queued = Arc::new(tokio::sync::Notify::new());
    let flows = Flows::new(
        inner.sink.clone(),
        pulse.clone(),
        Some(client.clone()),
        send_queued.clone(),
    );
    let mut guards = verification::watch_incoming(&client, &flows);
    // Registered before sync starts, so no message slips by.
    let (message_guards, message_tasks) =
        messages::watch_messages(&client, inner.sink.clone()).await;
    guards.extend(message_guards);
    let (rtc, rtc_guards, rtc_tasks) = crate::rtc::watch(&client, inner.sink.clone()).await;
    guards.extend(rtc_guards);
    let mut message_tasks = message_tasks;
    message_tasks.extend(rtc_tasks);
    let (presence_guards, presence_tasks) =
        crate::presence::watch(inner, &client, sync.mode() == SyncMode::Sliding);
    guards.extend(presence_guards);
    message_tasks.extend(presence_tasks);
    let (removed_guard, removed_task) = crate::removed::watch(&client, inner.sink.clone());
    guards.push(removed_guard);
    message_tasks.push(removed_task);
    let tracker = identities::Tracker::new();
    *inner.active.lock().await = Some(Active {
        session: account,
        sync: sync.clone(),
        tasks: message_tasks,
        rtc,
        identities: tracker.clone(),
        timeline: None,
        flows,
        _guards: guards,
    });
    if let Some((a, blob)) = announce {
        if let Some(blob) = blob {
            inner.sink.session(&a.id, blob);
        }
        inner.sink.send(Event::SignedIn(a));
    }
    inner.sink.send(Event::SyncModeChanged(sync.mode()));
    let mut tasks = Vec::new();
    // The Profile offers to link a device only where the server takes QR
    // logins. The answer needs a request, so it comes from its own task.
    tasks.push(spawn_boxed({
        let (client, sink) = (client.clone(), inner.sink.clone());
        async move {
            sink.send(Event::QrLoginOffered(login::supports_qr(&client).await));
        }
    }));
    // Ask to join needs a room version with the knock join rule (7 or newer), Space members
    // one with the restricted rule (8 or newer). One request at connect. A failed one is logged
    // and asked again when the New room dialog opens (`Command::AskRoomOffers`).
    tasks.push(spawn_boxed(ask_room_offers(
        client.clone(),
        inner.sink.clone(),
    )));

    if let Syncer::Sliding(sliding) = &*sync {
        tasks.push(spawn_boxed(watch_sliding_state(
            sliding.service().state(),
            sync.clone(),
            inner.sink.clone(),
        )));
        tasks.push(spawn_boxed(kick_on_request(sync.clone(), send_queued)));
    }
    tasks.push(spawn_boxed(watch_send_errors(
        client.clone(),
        inner.clone(),
    )));
    tasks.push(spawn_boxed(trust::run_status(
        client.clone(),
        inner.sink.clone(),
        pulse,
    )));
    tasks.push(spawn_boxed(identities::run(
        client.clone(),
        inner.sink.clone(),
        tracker.clone(),
    )));
    tasks.push(spawn_boxed(crate::ignore::run(
        client.clone(),
        inner.sink.clone(),
    )));
    tasks.push(spawn_boxed(identities::run_violations(
        client.clone(),
        inner.sink.clone(),
        tracker,
    )));
    tasks.push(spawn_boxed(crate::knock::watch(
        client.clone(),
        inner.sink.clone(),
    )));
    tasks.push(spawn_boxed(crate::tags::run(
        client.clone(),
        inner.sink.clone(),
    )));
    tasks.push(spawn_boxed(crate::push_rules::run(
        client.clone(),
        inner.sink.clone(),
    )));
    tasks.push(spawn_boxed(spaces::run(
        client.clone(),
        spaces_svc.clone(),
        inner.sink.clone(),
    )));
    tasks.push(spawn_boxed(spaces::run_server_space(
        client.clone(),
        inner.sink.clone(),
    )));
    match &*sync {
        Syncer::Sliding(sliding) => {
            tasks.push(spawn_boxed(rooms::run(
                client.clone(),
                sliding.service().room_list_service(),
                Arc::new(rooms::Parents::new(spaces_svc)),
                inner.sink.clone(),
            )));
            sliding.start().await;
        }
        Syncer::V2(v2) => {
            tasks.push(spawn_boxed(rooms::run_v2(
                client,
                Arc::new(rooms::Parents::new(spaces_svc)),
                inner.sink.clone(),
                inner.rooms_changed.clone(),
            )));
            v2.start();
        }
    }
    if let Some(active) = inner.active.lock().await.as_mut()
        && Arc::ptr_eq(&active.sync, &sync)
    {
        // Keep the message tasks that `Active` was created with.
        active.tasks.extend(tasks);
    } else {
        // Replaced while starting: stop our tasks.
        for t in tasks {
            t.abort();
        }
    }
    Ok(())
}

/// Reports the sliding sync service's state and restarts it after an error.
async fn watch_sliding_state(
    mut state: impl futures_util::Stream<Item = SyncSvcState> + Unpin + Send,
    sync: Arc<Syncer>,
    sink: Arc<dyn EventSink>,
) {
    let Syncer::Sliding(restart) = &*sync else {
        return;
    };
    let mut retries = 0u32;
    while let Some(s) = futures_util::StreamExt::next(&mut state).await {
        if restart.hides(&s) {
            continue;
        }
        let is_error = matches!(s, SyncSvcState::Error(_));
        if matches!(s, SyncSvcState::Running) {
            retries = 0;
        }
        sink.send(Event::SyncStateChanged(match s {
            SyncSvcState::Running => SyncState::Syncing,
            SyncSvcState::Idle | SyncSvcState::Terminated => SyncState::Idle,
            SyncSvcState::Offline => SyncState::Error("sync.offline".into()),
            SyncSvcState::Error(e) => SyncState::Error(Message::with_error("err.external", e)),
        }));
        // A stale sliding sync position (M_UNKNOWN_POS) after a restore
        // stops the service. Starting it again begins a fresh connection.
        if is_error && retries < 5 {
            retries += 1;
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            restart.start().await;
        }
    }
}

/// Restarts the sliding sync each time the verification flow asks, so the requests the SDK
/// queued go out now and not when the encryption connection's long poll ends. See
/// [`crate::sliding`].
async fn kick_on_request(sync: Arc<Syncer>, asked: Arc<tokio::sync::Notify>) {
    let Syncer::Sliding(sliding) = &*sync else {
        return;
    };
    loop {
        asked.notified().await;
        // The SDK queues its answer right after the state change the flow saw. Steps that come
        // together share one restart.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        sliding.kick().await;
    }
}

fn next_select(inner: &Inner) -> u64 {
    inner
        .select_gen
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        + 1
}

async fn select_room(inner: &Arc<Inner>, id: RoomId) -> Result<()> {
    let gen_ = next_select(inner);
    select_room_gen(inner, id, gen_).await
}

async fn select_room_gen(inner: &Arc<Inner>, id: RoomId, gen_: u64) -> Result<()> {
    // Take what the work needs and let go of the lock: building a timeline
    // awaits the SDK and the network.
    let (client, sync, tracker) = {
        let guard = inner.active.lock().await;
        let active = guard
            .as_ref()
            .ok_or_else(|| Error::other("err.not_signed_in"))?;
        (
            (active.session.client.clone(), active.session.id.clone()),
            active.sync.clone(),
            active.identities.clone(),
        )
    };
    let (client, account) = client;
    let room_id = matrix_sdk::ruma::RoomId::parse(id.as_str()).map_err(Error::external)?;
    let room = client
        .get_room(&room_id)
        .ok_or_else(|| Error::other("err.unknown_room"))?;
    // Threaded replies show in their thread, not here; the root carries their summary.
    let tl = Arc::new(
        Box::pin(
            room.timeline_builder()
                .with_focus(TimelineFocus::Live {
                    hide_threaded_events: true,
                })
                .build(),
        )
        .await?,
    );
    // Read before the timeline can send a receipt, so the line marks what was unread.
    let fully_read = crate::receipts::fully_read(&room).await;
    if let Syncer::Sliding(sliding) = &*sync {
        Box::pin(
            sliding
                .service()
                .room_list_service()
                .reset_and_add_room_subscriptions(&[&room_id]),
        )
        .await;
    }
    let me = UserId::new(
        client
            .user_id()
            .ok_or_else(|| Error::other("err.not_signed_in"))?
            .to_string(),
    )
    .map_err(Error::external)?;
    let (local, local_rx) = mpsc::unbounded_channel();
    let refused = inner
        .refused
        .lock()
        .map_err(|_| Error::other("err.refused_sends"))?
        .entry((account, id.clone()))
        .or_default()
        .clone();
    let mut guard = inner.active.lock().await;
    match guard.as_mut() {
        Some(active)
            if Arc::ptr_eq(&active.sync, &sync)
                && inner.select_gen.load(std::sync::atomic::Ordering::SeqCst) == gen_ =>
        {
            // Read the refused sends and install the timeline under the
            // slot's lock. `refuse` holds that lock while it looks for an
            // open timeline, so each refused send is either in this seed or
            // goes to the timeline's channel, never in between.
            let slot = refused
                .lock()
                .map_err(|_| Error::other("err.refused_sends"))?;
            let seed = slot.clone();
            inner.sink.send(Event::FullyRead {
                room: id.clone(),
                event: fully_read,
            });
            let open = OpenTimeline {
                room: id.clone(),
                timeline: tl.clone(),
                local,
                tasks: [
                    spawn_boxed(timeline::run(
                        id.clone(),
                        None,
                        room.clone(),
                        me,
                        tl,
                        timeline::Sends {
                            local: local_rx,
                            seed,
                            refused: refused.clone(),
                        },
                        inner.sink.clone(),
                        tracker.clone(),
                    )),
                    spawn_boxed(timeline::run_header(
                        id.clone(),
                        room.clone(),
                        inner.sink.clone(),
                    )),
                    spawn_boxed(crate::typing::run_typing(
                        id.clone(),
                        room.clone(),
                        inner.sink.clone(),
                    )),
                    spawn_boxed(crate::pins::run(
                        id.clone(),
                        room.clone(),
                        inner.sink.clone(),
                    )),
                    spawn_boxed(crate::knock::run(
                        id.clone(),
                        room.clone(),
                        inner.sink.clone(),
                    )),
                    spawn_boxed(crate::room_settings::run(
                        id.clone(),
                        room.clone(),
                        inner.sink.clone(),
                    )),
                    spawn_boxed(identities::run_members(
                        id,
                        room,
                        inner.sink.clone(),
                        tracker.clone(),
                    )),
                ],
                thread: None,
                wanted_thread: None,
                building_threads: std::collections::HashSet::new(),
                threads_more: None,
                threads: None,
            };
            // The room's own warnings come from the watcher of every joined encrypted room.
            tracker.rooms_changed();
            // Dropping the old one aborts its tasks.
            active.timeline = Some(open);
            drop(slot);
        }
        // The account changed, or a newer select began: nothing to install.
        _ => {}
    }
    Ok(())
}

async fn switch_account(inner: &Arc<Inner>, id: AccountId) -> Result<()> {
    if matches!(&*inner.active.lock().await, Some(a) if a.session.id == id) {
        return Ok(());
    }
    let account = inner
        .accounts
        .lock()
        .await
        .get(&id)
        .cloned()
        .ok_or_else(|| Error::other("err.no_session_for_account"))?;
    activate(inner, account, None).await
}

async fn sign_out(inner: &Arc<Inner>) {
    end_account(inner, None, true).await;
}

/// Signs `account` out, or the active account for `None`. Without `logout` the server is not
/// asked to end the session, for an account it already deactivated. An account that is not
/// active (the user switched away while it was deactivated) has no sync or tasks to stop.
async fn end_account(inner: &Arc<Inner>, account: Option<&AccountId>, logout: bool) {
    let mut clock = SignOutClock::start();
    let _lifecycle = inner.lifecycle.lock().await;
    clock.mark("lifecycle");
    let active = {
        let mut active = inner.active.lock().await;
        match (account, active.as_ref()) {
            (Some(id), Some(a)) if a.session.id != *id => None,
            _ => active.take(),
        }
    };
    clock.mark("active");
    let Some(mut active) = active else {
        let other = match account {
            Some(id) => inner.accounts.lock().await.get(id).cloned(),
            None => None,
        };
        let Some(session) = other else {
            // Nothing to end, and no `SignedOut` follows: say so, since a caller waits for it.
            tracing::warn!("sign-out asked with no such account");
            clock.report();
            return;
        };
        session.stop_background();
        session.stop_tokens();
        finish_end(inner, session, logout, true, clock).await;
        return;
    };
    let session = active.session.clone();
    session.stop_background();
    session.stop_tokens();
    // Every wait on the SDK or the server has a bound: a sign-out that waits for ever on a slow
    // or gone server never ends, and the account stays in the window.
    // A sync or task that did not stop may still write to the store, so the store is not
    // removed under it: it goes on the removal list for the next start.
    let mut idle = true;
    if !bounded(SIGN_OUT_STEP_WAIT, active.sync.stop()).await {
        tracing::warn!("the sync took longer than {SIGN_OUT_STEP_WAIT:?} to stop");
        idle = false;
    }
    clock.mark("sync stopped");
    if !bounded(SIGN_OUT_STEP_WAIT, active.stop_tasks()).await {
        tracing::warn!("the account's tasks took longer than {SIGN_OUT_STEP_WAIT:?} to stop");
        idle = false;
    }
    clock.mark("tasks stopped");
    // A verification request that is still being made holds the client too.
    if let Some((h, _)) = inner.request_task.lock().ok().and_then(|mut s| s.take()) {
        h.abort();
    }
    // So do a password change that waits for the browser and a running download.
    inner.account_jobs.stop_all();
    inner.pending_email.clear();
    drop(active);
    finish_end(inner, session, logout, idle, clock).await;
}

/// The part of a sign-out that is the same for the active account and another one: the
/// server logout, the records, the client and the store.
async fn finish_end(
    inner: &Arc<Inner>,
    session: Arc<AccountSession>,
    logout: bool,
    idle: bool,
    mut clock: SignOutClock,
) {
    // An OAuth session is ended by revoking its token at the authorization
    // server. The homeserver's own logout endpoint does not know it.
    let r = async {
        if !logout {
            Ok(())
        } else if session.issuer.is_some() {
            login::revoke(&session.client).await
        } else {
            session.client.logout().await.map_err(Error::from)
        }
    };
    match tokio::time::timeout(SIGN_OUT_STEP_WAIT, r).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::warn!("server logout failed: {e}"),
        Err(_) => tracing::warn!("server logout took longer than {SIGN_OUT_STEP_WAIT:?}"),
    }
    clock.mark("logout");
    inner.accounts.lock().await.remove(&session.id);
    if let Ok(mut refused) = inner.refused.lock() {
        refused.retain(|(account, _), _| *account != session.id);
    }
    let (id, store) = (session.id.clone(), session.store.clone());
    let gone = session.take_gone();
    // The client must be dropped, with nothing left running on it, before its store goes:
    // an open store writes files (journal, WAL) into a directory that is being removed.
    drop(session);
    if let Some(gone) = gone
        && tokio::time::timeout(CLIENT_DROP_WAIT, gone).await.is_err()
    {
        tracing::warn!("the client of {id} is still in use after sign-out");
    }
    clock.mark("client dropped");
    // The store belongs to this session. A later login for the same user
    // creates a new device and must not meet the old one's crypto state.
    dispose_store(&inner.data_dir, &store, idle).await;
    clock.mark("store removed");
    clock.report();
    inner.sink.send(Event::SignedOut(id));
}

/// Removes the store of a signed-out account. If `idle` is false, something that may write to the
/// store did not stop in time: the store stays, and the removal list takes it at the next start.
async fn dispose_store(data_dir: &std::path::Path, store: &str, idle: bool) {
    if idle {
        remove_store(data_dir, store).await;
    } else {
        add_to_removal_list(data_dir, store).await;
    }
}

/// A sign-out slower than this logs every step at warn, so a run that hangs shows where.
const SIGN_OUT_SLOW: std::time::Duration = std::time::Duration::from_secs(2);

/// The time each sign-out step ended at, from the start of the sign-out. Every step goes to the
/// debug log. A sign-out slower than [`SIGN_OUT_SLOW`] logs the whole list at warn.
struct SignOutClock {
    started: std::time::Instant,
    steps: Vec<(&'static str, std::time::Duration)>,
}

impl SignOutClock {
    fn start() -> Self {
        Self {
            started: std::time::Instant::now(),
            steps: Vec::new(),
        }
    }

    fn mark(&mut self, step: &'static str) {
        let at = self.started.elapsed();
        tracing::debug!("sign-out: {step} at {at:?}");
        self.steps.push((step, at));
    }

    /// `true` if the sign-out took longer than [`SIGN_OUT_SLOW`].
    fn report(&self) -> bool {
        let slow = self.started.elapsed() > SIGN_OUT_SLOW;
        if slow {
            tracing::warn!("slow sign-out, steps: {:?}", self.steps);
        }
        slow
    }
}

/// The longest sign-out waits for one step that depends on the SDK's tasks or the server.
const SIGN_OUT_STEP_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Waits for `step` for at most `wait`. `false` if it ran out.
async fn bounded(wait: std::time::Duration, step: impl std::future::Future<Output = ()>) -> bool {
    tokio::time::timeout(wait, step).await.is_ok()
}

/// How long sign-out waits for the last handle on the client to go. Once a sync has run with
/// the event cache subscribed, matrix-sdk 0.19.1 never lets go of the client: its latest-events
/// task owns a `SendQueue`, which owns a `Client`, and the task lives in a `OnceCell` of that
/// same client. The task only ends when one of its three broadcast channels reports an error,
/// and nothing outside the SDK can cause that. Found by counting the client's handles after
/// sign-out (one stays, with or without rooms, until the process ends) and by reading the SDK.
/// Without a sync the client does drop at once, so the wait stays for that case and is short.
/// A client that is still held is not a reason to keep the store: see `remove_store`.
const CLIENT_DROP_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// The stores that sign-out could not remove, one name per line, in the data directory.
const REMOVAL_LIST: &str = "remove-at-start.txt";

/// Removes the store directory and checks it is gone. A file that shows up while the removal
/// runs (a closing connection) makes it fail, so it is tried again a few times. Platforms that
/// do not unlink open files (Windows) cannot remove the store of a client that the SDK still
/// holds. Its name goes on the removal list, and the next start removes it before any client
/// opens it.
pub(crate) async fn remove_store(data_dir: &std::path::Path, store: &str) {
    if !is_safe_store_name(store) {
        tracing::warn!("refusing to remove unsafe store path {store:?}");
        return;
    }
    let dir = data_dir.join(store);
    let mut last = None;
    for attempt in 0..8 {
        match tokio::fs::remove_dir_all(&dir).await {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => last = Some(e),
        }
        if !dir.exists() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50 * (attempt + 1))).await;
    }
    tracing::warn!(
        "could not remove {}: {}, it goes on the removal list",
        dir.display(),
        last.map_or_else(|| "it came back".to_owned(), |e| e.to_string())
    );
    add_to_removal_list(data_dir, store).await;
}

/// Puts `store` on the list that the next start removes.
async fn add_to_removal_list(data_dir: &std::path::Path, store: &str) {
    let list = data_dir.join(REMOVAL_LIST);
    let mut names = tokio::fs::read_to_string(&list).await.unwrap_or_default();
    names.push_str(store);
    names.push('\n');
    if let Err(e) = tokio::fs::write(&list, names).await {
        tracing::warn!("could not write {}: {e}", list.display());
    }
}

/// Removes the stores on the removal list. Runs before any client opens a store, so nothing
/// holds them. A name that still cannot go stays on the list.
async fn remove_listed_stores(data_dir: &std::path::Path) {
    let list = data_dir.join(REMOVAL_LIST);
    let Ok(names) = tokio::fs::read_to_string(&list).await else {
        return;
    };
    let mut left = String::new();
    for name in names.lines().filter(|n| !n.is_empty()) {
        // A name is a directory in the data directory, never a path.
        if name.contains(['/', '\\']) || name == ".." || name == "." {
            continue;
        }
        let dir = data_dir.join(name);
        match tokio::fs::remove_dir_all(&dir).await {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!("could not remove {}: {e}", dir.display());
                left.push_str(name);
                left.push('\n');
            }
        }
    }
    let r = if left.is_empty() {
        tokio::fs::remove_file(&list).await
    } else {
        tokio::fs::write(&list, left).await
    };
    if let Err(e) = r {
        tracing::warn!("could not update {}: {e}", list.display());
    }
}

/// The server no longer accepts the account's token. Signs the account out
/// here without a server logout (the server already ended it) and keeps the
/// SDK store, so the app shows the sign-in screen with the reason.
async fn end_session(inner: &Arc<Inner>, id: &AccountId) {
    let active = {
        let mut guard = inner.active.lock().await;
        match guard.as_ref() {
            Some(a) if a.session.id == *id => guard.take(),
            _ => None,
        }
    };
    if let Some(active) = active {
        active.sync.stop().await;
    }
    let removed = inner.accounts.lock().await.remove(id);
    if let Some(session) = removed {
        session.stop_background();
    }
    if let Ok(mut refused) = inner.refused.lock() {
        refused.retain(|(account, _), _| account != id);
    }
    inner.sink.send(Event::SessionEnded {
        account: id.clone(),
        message: Message::new(SESSION_ENDED),
    });
}

/// Spawns `fut` boxed. The SDK futures nest deeply, and a boxed future keeps
/// their layout from leaking into crates that call `MatrixService::spawn`.
pub(crate) fn spawn_boxed(
    fut: impl std::future::Future<Output = ()> + Send + 'static,
) -> JoinHandle<()> {
    tokio::spawn(Box::pin(fut))
}

#[cfg(test)]
mod tests {
    use super::{Format, SIGN_OUT_SLOW, SignOutClock, bounded, text_content};

    #[test]
    fn a_reopen_reuses_the_open_thread_or_its_running_build() {
        use super::{Step, step_of};
        let a = gacast_core::EventId::new("$a:x").unwrap();
        let b = gacast_core::EventId::new("$b:x").unwrap();
        let mut building = std::collections::HashSet::new();
        // A is open: B needs a build, A again only a resend.
        assert_eq!(step_of(Some(&a), &building, &b), Step::Build);
        building.insert(b.clone());
        assert_eq!(step_of(Some(&a), &building, &a), Step::Resend);
        // A, B, A with nothing open while A's first build still runs: opening A starts its
        // build, B starts its own, and A again waits for its first build.
        building.clear();
        assert_eq!(step_of(None, &building, &a), Step::Build);
        building.insert(a.clone());
        assert_eq!(step_of(None, &building, &b), Step::Build);
        building.insert(b.clone());
        assert_eq!(step_of(None, &building, &a), Step::Wait);
        // A's build failed: the next open of A builds again, B still waits.
        building.remove(&a);
        assert_eq!(step_of(None, &building, &a), Step::Build);
        assert_eq!(step_of(None, &building, &b), Step::Wait);
    }
    use matrix_sdk::ruma::events::room::message::MessageType;

    #[tokio::test]
    async fn a_step_that_never_ends_is_given_up_after_its_wait() {
        let wait = std::time::Duration::from_millis(50);
        let started = std::time::Instant::now();
        assert!(!bounded(wait, std::future::pending()).await);
        assert!(started.elapsed() >= wait);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn the_sign_out_clock_keeps_its_steps_in_order_and_reports_only_a_slow_sign_out() {
        let mut clock = SignOutClock::start();
        clock.mark("lifecycle");
        clock.mark("active");
        let names: Vec<_> = clock.steps.iter().map(|(step, _)| *step).collect();
        assert_eq!(names, ["lifecycle", "active"]);
        assert!(clock.steps[0].1 <= clock.steps[1].1);
        assert!(!clock.report(), "a fast sign-out is not reported");

        let long_ago = std::time::Instant::now()
            .checked_sub(SIGN_OUT_SLOW * 2)
            .expect("the clock reaches back far enough");
        let slow = SignOutClock {
            started: long_ago,
            steps: Vec::new(),
        };
        assert!(slow.report(), "a slow sign-out is reported");
    }

    fn formatted(body: &str, format: Format) -> Option<String> {
        match text_content(body, format).msgtype {
            MessageType::Text(t) => t.formatted.map(|f| f.body),
            other => panic!("not a text message: {other:?}"),
        }
    }

    #[test]
    fn plain_text_never_gets_a_formatted_body() {
        for body in ["**x**", "[a](https://example.org)", "<b>raw</b>", "# h"] {
            assert_eq!(formatted(body, Format::Plain), None, "{body}");
        }
        assert!(formatted("**x**", Format::Markdown).is_some());
    }

    #[tokio::test]
    async fn the_next_start_removes_the_stores_on_the_list_and_only_those() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["old", "kept"] {
            std::fs::create_dir(dir.path().join(n)).unwrap();
            std::fs::write(dir.path().join(n).join("db"), "x").unwrap();
        }
        std::fs::write(
            dir.path().join(super::REMOVAL_LIST),
            "old\n../kept\n\nmissing\n",
        )
        .unwrap();
        super::remove_listed_stores(dir.path()).await;
        assert!(!dir.path().join("old").exists());
        assert!(dir.path().join("kept").join("db").exists());
        assert!(!dir.path().join(super::REMOVAL_LIST).exists());
    }

    #[tokio::test]
    async fn a_sign_out_whose_sync_did_not_stop_leaves_the_store_to_the_removal_list() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["busy", "idle"] {
            std::fs::create_dir(dir.path().join(n)).unwrap();
            std::fs::write(dir.path().join(n).join("db"), "x").unwrap();
        }
        super::dispose_store(dir.path(), "idle", true).await;
        assert!(!dir.path().join("idle").exists());
        assert!(!dir.path().join(super::REMOVAL_LIST).exists());
        super::dispose_store(dir.path(), "busy", false).await;
        assert!(
            dir.path().join("busy").join("db").exists(),
            "not removed under a live task"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join(super::REMOVAL_LIST)).unwrap(),
            "busy\n"
        );
        // The next start removes it.
        super::remove_listed_stores(dir.path()).await;
        assert!(!dir.path().join("busy").exists());
    }
}
