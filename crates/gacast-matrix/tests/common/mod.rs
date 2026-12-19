//! Shared helpers: a recording event sink that feeds a real `Core`, and a
//! plain matrix-sdk client for the "other user" in each test.

#![allow(dead_code)]

use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use futures_util::future::BoxFuture;
use gacast_core::{
    AccountId, Command, Core, CrossSigning, Event, Protection, RoomId, Selection, TimelineItem,
    UserId, Verification, VerificationPhase,
};
use gacast_matrix::{
    EventSink, MatrixConfig, MatrixHandle, MatrixService, SdkSecrets, SessionBlob,
};
use gacast_testbed::{ServerKind, Testbed};
use matrix_sdk::Client;
use zeroize::Zeroizing;

pub const PASSPHRASE: &str = "test-sdk-passphrase";

#[derive(Default)]
pub struct Log {
    pub core: Core,
    pub events: Vec<Event>,
    pub blobs: Vec<(AccountId, SessionBlob)>,
}

#[derive(Default)]
pub struct Sink {
    log: Mutex<Log>,
    /// Where the app's UI sends commands: used to select a created room.
    handle: Mutex<Option<MatrixHandle>>,
    /// Registered OAuth client ids by issuer, as the app's store keeps them.
    pub clients: Mutex<std::collections::HashMap<String, String>>,
    /// How many times the adapter registered a new client.
    pub registrations: std::sync::atomic::AtomicUsize,
    /// The users whose presence the adapter was last told to watch, as the app tells it.
    watched: Mutex<Vec<UserId>>,
}

impl Sink {
    pub fn lock(&self) -> MutexGuard<'_, Log> {
        self.log.lock().unwrap()
    }
}

impl EventSink for Sink {
    fn send(&self, event: Event) {
        let mut g = self.lock();
        g.events.push(event.clone());
        let created = match &event {
            Event::RoomCreated { room, .. } => Some(room.clone()),
            _ => None,
        };
        g.core.apply(event);
        // Like the UI: core leaves selecting a created room to the caller.
        if let Some(room) = created
            && g.core.state().created_unopened.contains(&room)
            && let cmd = if g.core.state().created_spaces.contains(&room) {
                Command::SelectSpace(room)
            } else {
                Command::SelectRoom(room)
            }
            && let Some(cmd) = g.core.dispatch(cmd)
            && let Some(handle) = &*self.handle.lock().unwrap()
        {
            handle.send(cmd);
        }
        // Like the app: tell the adapter whose presence the user can see when that changed.
        let now = gacast_core::watched(g.core.state());
        let mut watched = self.watched.lock().unwrap();
        if *watched != now
            && let Some(handle) = &*self.handle.lock().unwrap()
        {
            handle.send(Command::WatchPresence(now.clone()));
            *watched = now;
        }
    }

    fn session(&self, account: &AccountId, blob: SessionBlob) {
        self.lock().blobs.push((account.clone(), blob));
    }

    fn oauth_client_id<'a>(&'a self, issuer: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async move { self.clients.lock().unwrap().get(issuer).cloned() })
    }

    fn oauth_client_registered<'a>(
        &'a self,
        issuer: &'a str,
        client_id: &'a str,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            self.registrations
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.clients
                .lock()
                .unwrap()
                .insert(issuer.to_owned(), client_id.to_owned());
        })
    }

    fn oauth_client_forgotten<'a>(&'a self, issuer: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            self.clients.lock().unwrap().remove(issuer);
        })
    }
}

pub fn secrets(passphrase: &str) -> SdkSecrets {
    SdkSecrets {
        passphrase: Zeroizing::new(passphrase.to_owned()),
        protection: Protection::Passphrase,
        browser_done: String::new(),
    }
}

pub struct App {
    pub sink: Arc<Sink>,
    pub handle: MatrixHandle,
    passphrase: String,
}

impl Drop for App {
    fn drop(&mut self) {
        // The sink holds a handle clone; release it so the service channel closes.
        self.sink.handle.lock().unwrap().take();
    }
}

/// Sends the adapter's log to the test's captured output, so a failing test shows the adapter's
/// warnings (a slow sign-out lists its steps there). `RUST_LOG` overrides the default level.
fn log_to_test_output() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        // The message worker says at debug why it passed over a message: a missing
        // RoomMessage then shows which check dropped it.
        .unwrap_or_else(|_| {
            tracing_subscriber::EnvFilter::new("gacast_matrix=warn,gacast_matrix::messages=debug")
        });
    let _ = tracing_subscriber::fmt()
        .with_test_writer()
        .with_env_filter(filter)
        .try_init();
}

impl App {
    pub fn start(dir: &Path) -> Self {
        Self::start_with(dir, PASSPHRASE)
    }

    pub fn start_with(dir: &Path, passphrase: &str) -> Self {
        Self::start_config(dir, passphrase, MatrixConfig::default())
    }

    /// Like `start`, with `/sync` v2 forced even on a server with sliding sync.
    pub fn start_v2(dir: &Path) -> Self {
        Self::start_config(dir, PASSPHRASE, MatrixConfig::default().force_sync_v2())
    }

    pub fn start_config(dir: &Path, passphrase: &str, config: MatrixConfig) -> Self {
        log_to_test_output();
        let sink = Arc::new(Sink::default());
        let handle =
            MatrixService::spawn_with(tokio::runtime::Handle::current(), dir, sink.clone(), config);
        *sink.handle.lock().unwrap() = Some(handle.clone());
        Self {
            sink,
            handle,
            passphrase: passphrase.to_owned(),
        }
    }

    /// Like the app: core first, then forward what core returns.
    pub fn dispatch(&self, cmd: Command) {
        let fwd = self.sink.lock().core.dispatch(cmd);
        match fwd {
            Some(
                cmd @ (Command::Login { .. }
                | Command::Register { .. }
                | Command::LoginOAuth { .. }
                | Command::LoginSso { .. }
                | Command::LoginDeviceGrant { .. }
                | Command::LoginQr { .. }
                | Command::LoginQrScanned { .. }),
            ) => {
                self.handle.sign_in(cmd, secrets(&self.passphrase));
            }
            Some(cmd) => self.handle.send(cmd),
            None => {}
        }
    }

    pub async fn login(&self, tb: &Testbed, user: &str, pw: &str) {
        self.login_at(tb.homeserver_url().as_str(), user, pw).await;
    }

    /// Logs in at a specific client URL, for stacks with two servers.
    pub async fn login_at(&self, homeserver: &str, user: &str, pw: &str) {
        self.login_presence_at(homeserver, user, pw, gacast_core::PresenceKind::Online)
            .await;
    }

    /// Like `login`, with `presence` as the account's stored presence choice.
    pub async fn login_with_presence(
        &self,
        tb: &Testbed,
        user: &str,
        pw: &str,
        presence: gacast_core::PresenceKind,
    ) {
        self.login_presence_at(tb.homeserver_url().as_str(), user, pw, presence)
            .await;
    }

    async fn login_presence_at(
        &self,
        homeserver: &str,
        user: &str,
        pw: &str,
        presence: gacast_core::PresenceKind,
    ) {
        self.dispatch(Command::Login {
            homeserver: homeserver.to_owned(),
            username: user.to_owned(),
            password: pw.to_owned(),
        });
        self.wait_for("login", |l| {
            l.core.state().auth == gacast_core::AuthState::Ready
        })
        .await;
        // The app sends this once it has read the account's settings; core holds read
        // receipts back until then.
        self.sink
            .lock()
            .core
            .apply(gacast_core::Event::SendReadReceipts(true));
        // These tests verify with other people, which is off unless the stored setting says
        // otherwise. Without it core holds back requests to and from other people.
        self.sink
            .lock()
            .core
            .apply(gacast_core::Event::PeerVerificationLoaded(true));
        // So does the stored presence choice.
        self.load_presence(presence);
    }

    /// Like the app after it read the account's stored presence choice.
    pub fn load_presence(&self, kind: gacast_core::PresenceKind) {
        self.sink
            .lock()
            .core
            .apply(gacast_core::Event::OwnPresenceLoaded(kind));
        self.handle.send(Command::SetPresence(kind));
    }

    pub async fn wait_for(&self, what: &str, pred: impl Fn(&Log) -> bool) {
        self.wait_for_within(what, 90, pred).await;
    }

    pub async fn wait_for_within(&self, what: &str, secs: u64, pred: impl Fn(&Log) -> bool) {
        let start = Instant::now();
        loop {
            {
                let g = self.sink.lock();
                if pred(&g) {
                    return;
                }
                if start.elapsed() > Duration::from_secs(secs) {
                    panic!("timeout waiting for {what}; events: {:#?}", g.events);
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

/// Starts the homeserver `kind` alone.
pub async fn testbed(kind: ServerKind) -> Testbed {
    Testbed::start(Testbed::server(kind))
        .await
        .unwrap_or_else(|e| panic!("start {kind:?}: {e}"))
}

/// Which server a single-server testbed runs.
pub fn kind_of(tb: &Testbed) -> ServerKind {
    ServerKind::ALL
        .into_iter()
        .find(|k| k.server_name() == tb.server_name())
        .expect("a known server")
}

/// A second user with a bare matrix-sdk client (in-memory store).
pub async fn other_client(tb: &Testbed, user: &str, pw: &str) -> Client {
    client_for(tb, user, pw).await
}

async fn client_for(tb: &Testbed, user: &str, pw: &str) -> Client {
    tb.homeserver(kind_of(tb))
        .expect("homeserver")
        .register_user(user, pw)
        .await
        .expect("register");
    let c = Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .expect("client");
    c.matrix_auth()
        .login_username(user, pw)
        .send()
        .await
        .expect("login");
    c
}

pub fn verification(l: &Log) -> Option<Verification> {
    l.core.state().trust.verification.clone()
}

pub fn phase_is(l: &Log, f: impl Fn(&VerificationPhase) -> bool) -> bool {
    verification(l).is_some_and(|v| f(&v.phase))
}

pub fn open_items(l: &Log) -> Vec<TimelineItem> {
    l.core
        .state()
        .timeline
        .as_ref()
        .map(|(_, i)| i.clone())
        .unwrap_or_default()
}

pub fn text_item(l: &Log, text: &str) -> Option<TimelineItem> {
    open_items(l)
        .into_iter()
        .find(|i| i.body.text().is_some_and(|t| t == text))
}

pub fn emoji_of(l: &Log) -> Option<Vec<(String, String)>> {
    match verification(l)?.phase {
        VerificationPhase::Sas { emoji } => Some(emoji),
        _ => None,
    }
}

pub fn selected_room(app: &App) -> RoomId {
    match &app.sink.lock().core.state().selection {
        Selection::Room(r) => r.clone(),
        other => panic!("no room selected: {other:?}"),
    }
}

/// Runs a SAS flow that `asker` starts against `other` (a user or a session).
pub async fn run_sas(asker: &App, other: &App, request: Command) {
    asker.dispatch(request);
    finish_sas(asker, other).await;
}

/// How long one step of an emoji verification may take, start to emoji and confirm to done.
/// An in-room start on Conduit took more than 20 s on a slow runner (CI, 2026-12-02); a step
/// that waits for a long poll to end still takes 30 s or more and fails here.
const STEP_SECS: u64 = 30;

/// Waits until both sides show the emoji. On a timeout it names where each side's flow stands,
/// since the stuck side is often not the one being waited for.
async fn both_show_emoji(asker: &App, other: &App) {
    let end = Instant::now() + Duration::from_secs(STEP_SECS);
    loop {
        let (a, o) = (
            verification(&asker.sink.lock()),
            verification(&other.sink.lock()),
        );
        let shows = |v: &Option<Verification>| {
            v.as_ref()
                .is_some_and(|v| matches!(v.phase, VerificationPhase::Sas { .. }))
        };
        if shows(&a) && shows(&o) {
            return;
        }
        assert!(
            Instant::now() < end,
            "timeout waiting for emoji after {STEP_SECS} s; asker: {a:#?}; other: {o:#?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The rest of `run_sas`, once `asker` has sent the request. The asker starts the emoji.
pub async fn finish_sas(asker: &App, other: &App) {
    finish_sas_started_by(asker, other, false).await;
}

/// The rest of `run_sas`. With `other_starts` the side that accepted the request starts the
/// emoji, and the asker has to take a SAS it did not start.
pub async fn finish_sas_started_by(asker: &App, other: &App, other_starts: bool) {
    other
        .wait_for("incoming request", |l| {
            verification(l).is_some_and(|v| v.incoming && v.phase == VerificationPhase::Requested)
        })
        .await;
    other.dispatch(Command::AcceptVerification);
    for app in [asker, other] {
        app.wait_for("ready", |l| phase_is(l, VerificationPhase::choosing))
            .await;
    }
    let starter = if other_starts { other } else { asker };
    starter.dispatch(Command::StartSas);
    // Each step is a round trip, not a wait for a long poll to end: with sliding sync, the
    // answers the SDK queues for an in-room flow would otherwise wait up to 30 s each.
    both_show_emoji(asker, other).await;
    let (a, b) = (
        emoji_of(&asker.sink.lock()).unwrap(),
        emoji_of(&other.sink.lock()).unwrap(),
    );
    assert_eq!(a.len(), 7);
    assert_eq!(a, b, "the two sides show different emoji");
    asker.dispatch(Command::ConfirmSas);
    other.dispatch(Command::ConfirmSas);
    asker
        .wait_for_within("asker done", STEP_SECS, |l| {
            phase_is(l, |p| *p == VerificationPhase::Done)
        })
        .await;
    other
        .wait_for("other done", |l| {
            phase_is(l, |p| *p == VerificationPhase::Done)
        })
        .await;
}

/// Logs in at `homeserver` and waits until the account has cross-signing.
pub async fn login_ready_at(app: &App, homeserver: &str, user: &str, pw: &str) {
    app.login_at(homeserver, user, pw).await;
    app.wait_for("cross-signing", |l| {
        l.core.state().trust.cross_signing == CrossSigning::Ready
    })
    .await;
}

/// `alice` creates an encrypted DM with `bob_id`, `bob` accepts, and both
/// have it open.
pub async fn dm_between(alice: &App, bob: &App, bob_id: &str) -> RoomId {
    alice.dispatch(Command::CreateDm {
        user: UserId::new(bob_id.to_owned()).unwrap(),
    });
    bob.wait_for("invite", |l| {
        l.core.state().rooms.iter().any(|r| r.is_invited())
    })
    .await;
    let room = bob
        .sink
        .lock()
        .core
        .state()
        .rooms
        .iter()
        .find(|r| r.is_invited())
        .unwrap()
        .id
        .clone();
    bob.dispatch(Command::AcceptInvite { room: room.clone() });
    bob.wait_for("joined", |l| {
        l.core
            .state()
            .rooms
            .iter()
            .any(|r| r.id == room && !r.is_invited())
    })
    .await;
    bob.dispatch(Command::SelectRoom(room.clone()));
    alice
        .wait_for(
            "alice has the dm open",
            |l| matches!(&l.core.state().selection, Selection::Room(r) if *r == room),
        )
        .await;
    room
}

/// The id of the listed room called `name`. Conduit also lists its admin
/// room, so a test never takes the first room.
pub fn room_named(app: &App, name: &str) -> RoomId {
    app.sink
        .lock()
        .core
        .state()
        .rooms
        .iter()
        .find(|r| r.name == name)
        .unwrap_or_else(|| panic!("no room named {name}"))
        .id
        .clone()
}
