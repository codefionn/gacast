//! Which homeserver a test runs against, what it can do, and the handle
//! that registers users on it.

use serde::Deserialize;
use url::Url;

use crate::{Error, Result, UserCredentials, conduit, synapse};

/// The homeserver implementations the tests cover.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ServerKind {
    Synapse,
    Conduit,
}

impl ServerKind {
    pub const ALL: [ServerKind; 2] = [ServerKind::Synapse, ServerKind::Conduit];

    /// Whether this server implements `cap`.
    ///
    /// Synapse supports every capability, OAuth, SSO and QR login only on
    /// the stacks that add them. Conduit has no OAuth, no OIDC provider, no
    /// QR login, and no sliding sync gacast can use.
    pub const fn supports(self, cap: Capability) -> bool {
        match (self, cap) {
            (ServerKind::Synapse, _) => true,
            (ServerKind::Conduit, Capability::OAuth) => false,
            (ServerKind::Conduit, Capability::SynapseSso) => false,
            (ServerKind::Conduit, Capability::QrLogin) => false,
            // The pinned image (v0.10.15) advertises
            // `"org.matrix.simplified_msc3575": true` in
            // `/_matrix/client/versions`, and `tests/conduit.rs` asserts that
            // on every run. Its sliding sync room list has no invites and
            // keeps rooms the user left, so gacast runs Conduit on `/sync`
            // v2 and the capability is false.
            (ServerKind::Conduit, Capability::SlidingSync) => false,
            // Conduit has no delayed events (MSC4140).
            (ServerKind::Conduit, Capability::DelayedEvents) => false,
            // Conduit takes the read receipt (other users see it) but keeps sending the old
            // notification count on `/sync`, so the room stays unread.
            (ServerKind::Conduit, Capability::ReadClearsCounts) => false,
            // Conduit answers `/threads` with an empty list for a room whose threads it
            // serves everywhere else (relations, bundled summaries).
            (ServerKind::Conduit, Capability::ThreadList) => false,
            // Conduit takes a threaded receipt but drops its `thread_id`: other members see
            // it as the room's unthreaded receipt, and the thread stays unread for them.
            (ServerKind::Conduit, Capability::ThreadedReceipts) => false,
            // Conduit has no URL previews (`preview_url`).
            (ServerKind::Conduit, Capability::UrlPreview) => false,
            // The pinned Conduit answers `/rooms/{roomId}/report` with M_UNRECOGNIZED.
            (ServerKind::Conduit, Capability::RoomReport) => false,
            (ServerKind::Conduit, Capability::HierarchyPaging) => false,
            // The pinned Conduit runs without presence: it takes `PUT /presence` but answers
            // every status as plain offline and sends no `m.presence` on `/sync`.
            (ServerKind::Conduit, Capability::Presence) => false,
            // Conduit has no dehydrated devices (MSC3814): `/dehydrated_device` is unknown.
            (ServerKind::Conduit, Capability::DehydratedDevices) => false,
            // Conduit has no admin API that links a third-party identifier.
            (ServerKind::Conduit, Capability::LinkThreePid) => false,
            // Conduit's registration has the dummy and token stages only.
            (ServerKind::Conduit, Capability::SignupTerms) => false,
            (ServerKind::Conduit, Capability::SignupEmail) => false,
        }
    }

    /// The server name, which is also the host name on the federation
    /// network.
    pub const fn server_name(self) -> &'static str {
        match self {
            ServerKind::Synapse => synapse::SERVER_NAME,
            ServerKind::Conduit => conduit::SERVER_NAME,
        }
    }
}

/// A feature some servers lack. Tests that need one declare it with
/// `#[needs(Capability::X)]` in [`server_matrix!`](crate::server_matrix).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Capability {
    /// Matrix Authentication Service and the OAuth login flows.
    OAuth,
    /// An OIDC provider behind `m.login.sso`.
    SynapseSso,
    /// QR login (MSC4108).
    QrLogin,
    /// Simplified sliding sync (MSC4186) that gacast can run on: the room
    /// list covers invites and left rooms, so the adapter does not fall back
    /// to `/sync` v2.
    SlidingSync,
    /// Delayed events (MSC4140), which the delayed leave of a call uses.
    DelayedEvents,
    /// A read receipt resets the room's notification and highlight counts on `/sync`.
    ReadClearsCounts,
    /// `GET /rooms/{roomId}/threads` lists the room's threads.
    ThreadList,
    /// A read receipt with a `thread_id` stays a threaded receipt (MSC3771): other members
    /// see it in that thread, and the room's unthreaded receipt does not move.
    ThreadedReceipts,
    /// `GET /_matrix/client/v1/media/preview_url` fetches a page and describes it.
    UrlPreview,
    /// `POST /rooms/{roomId}/report` (Matrix 1.13) reports a whole room.
    RoomReport,
    /// `/hierarchy` pages with `limit` and `next_batch` until every child is listed.
    HierarchyPaging,
    /// The server tracks presence (`m.presence`, `GET /presence/{userId}/status`).
    Presence,
    /// Dehydrated devices (MSC3814): `/dehydrated_device` keeps a device that receives
    /// to-device messages while every session is signed out.
    DehydratedDevices,
    /// The testbed can link an email or phone number to a user (Synapse's admin API), so a
    /// test has addresses to list and remove.
    LinkThreePid,
    /// Terms the user accepts at registration (`m.login.terms`), with the fallback page.
    SignupTerms,
    /// Registration that confirms an email address (`m.login.email.identity`).
    SignupEmail,
}

impl Capability {
    pub const ALL: [Capability; 16] = [
        Capability::OAuth,
        Capability::SynapseSso,
        Capability::QrLogin,
        Capability::SlidingSync,
        Capability::DelayedEvents,
        Capability::ReadClearsCounts,
        Capability::ThreadList,
        Capability::ThreadedReceipts,
        Capability::UrlPreview,
        Capability::RoomReport,
        Capability::HierarchyPaging,
        Capability::Presence,
        Capability::DehydratedDevices,
        Capability::LinkThreePid,
        Capability::SignupTerms,
        Capability::SignupEmail,
    ];
}

/// Generates one `synapse` and one `conduit` test from a test function
/// defined next to the macro call, so rustfmt formats the test and doc
/// comments and attributes work on it.
///
/// ```text
/// /// Alice registers and signs in.
/// async fn login(server: ServerKind) {
///     let tb = Testbed::start(Testbed::server(server)).await.unwrap();
/// }
/// gacast_testbed::server_matrix!(login);
///
/// async fn oauth_login(server: ServerKind) { /* only oauth_login_matrix::synapse */ }
/// gacast_testbed::server_matrix!(oauth_login, needs = [Capability::OAuth]);
/// ```
///
/// The call adds a module `name_matrix` with `synapse` and `conduit`, so
/// the tests print as `name_matrix::synapse` and `name_matrix::conduit`.
/// The function is `async fn name(server: ServerKind)` or the plain
/// `fn name(server: ServerKind)`. Async tests run on a multi-thread runtime,
/// plain ones on the test thread with no runtime.
///
/// `needs = [Capability::A, Capability::B]` leaves out every server that
/// lacks one of the capabilities. The choice is made while the macro
/// expands, so the excluded test does not exist: it is neither skipped nor
/// ignored at run time. A test body never asks which server it runs on to
/// decide what to assert. It declares the capability here instead. Each
/// module also has `VARIANTS`, the kinds it was generated for. The table
/// below must agree with [`ServerKind::supports`]; `tests/matrix_macro.rs`
/// checks that for every capability. Conduit lacks:
///
/// - `OAuth`, `SynapseSso`, `QrLogin`: no MAS, no OIDC provider, no MSC4108.
/// - `SlidingSync`: its sliding sync room list lacks invites and left rooms.
/// - `DelayedEvents`: no MSC4140.
/// - `ReadClearsCounts`: a read receipt does not reset the counts it sends.
/// - `ThreadList`: `/threads` answers with no threads.
/// - `ThreadedReceipts`: it drops a receipt's `thread_id` and stores it unthreaded.
/// - `UrlPreview`: no `preview_url`.
/// - `RoomReport`: no `/rooms/{roomId}/report`.
/// - `HierarchyPaging`: `/hierarchy` with a small `limit` ends after the first page, so
///   the other children never arrive.
/// - `DehydratedDevices`: no MSC3814.
/// - `LinkThreePid`: no admin API that links an email or phone number to a user.
/// - `SignupTerms`, `SignupEmail`: registration has no terms or email stage.
///
/// Every capability not named in the `@fold` arms below is supported by
/// both servers.
#[macro_export]
macro_rules! server_matrix {
    ($name:ident) => {
        $crate::server_matrix!($name, needs = []);
    };
    ($name:ident, needs = [$(Capability::$cap:ident),* $(,)?]) => {
        $( const _: $crate::Capability = $crate::Capability::$cap; )*
        $crate::server_matrix!(@fold $name [both] $($cap)*);
    };
    // Synapse supports every capability, so only Conduit's side is tracked.
    (@fold $name:ident [$state:ident]) => {
        $crate::server_matrix!(@emit $name $state);
    };
    (@fold $name:ident [$state:ident] OAuth $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@fold $name:ident [$state:ident] SynapseSso $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@fold $name:ident [$state:ident] QrLogin $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@fold $name:ident [$state:ident] SlidingSync $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@fold $name:ident [$state:ident] DelayedEvents $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@fold $name:ident [$state:ident] ReadClearsCounts $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@fold $name:ident [$state:ident] ThreadList $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@fold $name:ident [$state:ident] ThreadedReceipts $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@fold $name:ident [$state:ident] UrlPreview $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@fold $name:ident [$state:ident] HierarchyPaging $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@fold $name:ident [$state:ident] DehydratedDevices $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@fold $name:ident [$state:ident] LinkThreePid $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@fold $name:ident [$state:ident] RoomReport $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@fold $name:ident [$state:ident] Presence $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@fold $name:ident [$state:ident] SignupTerms $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@fold $name:ident [$state:ident] SignupEmail $($rest:ident)*) => {
        $crate::server_matrix!(@fold $name [synapse_only] $($rest)*);
    };
    (@emit $name:ident both) => {
        $crate::server_matrix!(@module $name [synapse Synapse, conduit Conduit]);
    };
    (@emit $name:ident synapse_only) => {
        $crate::server_matrix!(@module $name [synapse Synapse]);
    };
    (@module $name:ident [$($variant:ident $kind:ident),*]) => {
        $crate::__private::paste! {
            mod [<$name _matrix>] {
                #[allow(unused_imports)]
                use super::*;

                /// The servers this test was generated for.
                #[allow(dead_code)]
                pub const VARIANTS: &[$crate::ServerKind] =
                    &[$($crate::ServerKind::$kind),*];

                $(
                    #[test]
                    pub fn $variant() {
                        $crate::__run_output!($name($crate::ServerKind::$kind))
                    }
                )*
            }
        }
    };
}

/// What the generated tests call. Not part of the API.
#[doc(hidden)]
pub mod __private {
    pub use pastey::paste;

    /// Wraps the value a test function returned: a future for `async fn`,
    /// `()` for a plain one. The wrapper lets method lookup pick between
    /// the two traits below: `Async` applies to the future by reference,
    /// `Plain` only after one more auto-reference.
    pub struct Output<T>(pub std::cell::Cell<Option<T>>);

    /// What a test may return: nothing, or a `Result` whose error fails it.
    /// Any other output type has no impl, so it fails to compile instead of
    /// passing without being checked.
    pub trait Finish {
        fn finish(self);
    }

    impl Finish for () {
        fn finish(self) {}
    }

    impl<E: std::fmt::Debug> Finish for Result<(), E> {
        fn finish(self) {
            if let Err(error) = self {
                panic!("the test returned an error: {error:?}");
            }
        }
    }

    pub trait Async {
        fn run(&self);
    }

    impl<F: std::future::Future> Async for Output<F>
    where
        F::Output: Finish,
    {
        fn run(&self) {
            let future = self.0.take().expect("a test runs once");
            let _watchdog = Watchdog::start();
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("build the test runtime")
                .block_on(future)
                .finish()
        }
    }

    /// Ends the whole test process when an async test runs past its limit. A test's own waits
    /// time out, but only while the runtime's timers run: a test whose runtime stopped (all
    /// workers blocked) hung a CI job for half an hour. Ten minutes, or
    /// `GACAST_TEST_LIMIT_SECS`.
    pub struct Watchdog(Option<std::sync::mpsc::Sender<()>>);

    impl Watchdog {
        pub fn start() -> Self {
            let limit = std::env::var("GACAST_TEST_LIMIT_SECS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(600);
            let name = std::thread::current().name().unwrap_or("a test").to_owned();
            let (done, wait) = std::sync::mpsc::channel::<()>();
            std::thread::spawn(move || {
                if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                    wait.recv_timeout(std::time::Duration::from_secs(limit))
                {
                    // Straight to stderr: the thread inherits the test's output capture,
                    // and the abort drops what was captured.
                    use std::io::Write as _;
                    let _ = writeln!(
                        std::io::stderr().lock(),
                        "{name} still runs after {limit} s: stopping the test process"
                    );
                    std::process::abort();
                }
            });
            Self(Some(done))
        }
    }

    impl Drop for Watchdog {
        fn drop(&mut self) {
            // Dropping the sender ends the watch, also when the test panicked.
            self.0.take();
        }
    }

    pub trait Plain {
        fn run(&self);
    }

    impl<T: Finish> Plain for &Output<T> {
        fn run(&self) {
            self.0.take().expect("a test runs once").finish()
        }
    }

    /// Runs an async test to completion on a multi-thread runtime. A plain
    /// test already ran when its function was called; only its result is
    /// checked.
    #[macro_export]
    #[doc(hidden)]
    macro_rules! __run_output {
        ($value:expr) => {{
            #[allow(unused_imports)]
            use $crate::__private::{Async, Plain};
            (&$crate::__private::Output(::std::cell::Cell::new(Some($value)))).run()
        }};
    }
}

/// One homeserver of a running stack.
#[derive(Clone, Debug)]
pub struct Homeserver {
    kind: ServerKind,
    url: Url,
    http: reqwest::Client,
    /// Synapse's shared registration secret. `None` when MAS owns accounts.
    shared_secret: Option<String>,
    /// The token Conduit's registration asks for, on `ConduitInvite`.
    registration_token: Option<String>,
}

#[derive(Deserialize)]
struct Nonce {
    nonce: String,
}

#[derive(Deserialize)]
struct Uia {
    session: Option<String>,
}

impl Homeserver {
    pub(crate) fn new(
        kind: ServerKind,
        url: Url,
        http: reqwest::Client,
        shared_secret: Option<String>,
    ) -> Homeserver {
        Homeserver {
            kind,
            url,
            http,
            shared_secret,
            registration_token: None,
        }
    }

    /// Conduit's registration takes this token instead of the dummy stage.
    pub(crate) fn with_registration_token(mut self, token: String) -> Homeserver {
        self.registration_token = Some(token);
        self
    }

    pub fn kind(&self) -> ServerKind {
        self.kind
    }

    /// Client API base on 127.0.0.1.
    pub fn homeserver_url(&self) -> Url {
        self.url.clone()
    }

    pub fn server_name(&self) -> &'static str {
        self.kind.server_name()
    }

    /// Create a user. Synapse uses the shared-secret API, Conduit the client
    /// registration API with the dummy stage, or with the registration token on
    /// `ConduitInvite`. Neither user is an admin on
    /// Synapse. Conduit makes its first registered user an admin, which
    /// tests must not rely on.
    pub async fn register_user(&self, username: &str, password: &str) -> Result<UserCredentials> {
        match self.kind {
            ServerKind::Synapse => self.synapse_register(username, password, false).await,
            ServerKind::Conduit => self.conduit_register(username, password).await,
        }
    }

    /// Create a Synapse admin. Conduit has no such call, so a test that
    /// needs one cannot silently run on it.
    pub async fn register_admin(&self, username: &str, password: &str) -> Result<UserCredentials> {
        match self.kind {
            ServerKind::Synapse => self.synapse_register(username, password, true).await,
            ServerKind::Conduit => Err(Error::Other(
                "register_admin is a Synapse-only call".to_string(),
            )),
        }
    }

    /// An OpenID token for `user`, which proves their identity to a service such as the jwt
    /// service of a call.
    pub async fn openid_token(&self, user: &UserCredentials) -> Result<crate::rtc::OpenIdToken> {
        let path = format!(
            "_matrix/client/v3/user/{}/openid/request_token",
            user.user_id
        );
        let resp = self
            .http
            .post(self.url.join(&path)?)
            .bearer_auth(&user.access_token)
            .json(&serde_json::json!({}))
            .send()
            .await?;
        let status = resp.status();
        let body = resp.text().await?;
        if !status.is_success() {
            return Err(Error::Other(format!(
                "openid request_token answered {status}: {body}"
            )));
        }
        serde_json::from_str(&body)
            .map_err(|e| Error::Other(format!("openid request_token body {body:?}: {e}")))
    }

    /// The body of `rtc/transports` (MSC4143) as `user` sees it, or the status and body of the
    /// error.
    pub async fn rtc_transports(&self, user: &UserCredentials) -> Result<serde_json::Value> {
        let url = self
            .url
            .join("_matrix/client/unstable/org.matrix.msc4143/rtc/transports")?;
        let resp = self
            .http
            .get(url)
            .bearer_auth(&user.access_token)
            .send()
            .await?;
        let status = resp.status();
        let body = resp.text().await?;
        if !status.is_success() {
            return Err(Error::Other(format!(
                "rtc/transports answered {status}: {body}"
            )));
        }
        serde_json::from_str(&body)
            .map_err(|e| Error::Other(format!("rtc/transports body {body:?}: {e}")))
    }

    pub(crate) async fn synapse_register(
        &self,
        username: &str,
        password: &str,
        admin: bool,
    ) -> Result<UserCredentials> {
        let secret = self.shared_secret.as_deref().ok_or_else(|| {
            Error::Other(
                "Synapse delegates accounts to MAS; use mas_register_user or the browser".into(),
            )
        })?;
        let endpoint = self.url.join("_synapse/admin/v1/register")?;
        let nonce: Nonce = self
            .http
            .get(endpoint.clone())
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let mac = crate::register_mac(secret, &nonce.nonce, username, password, admin);
        let resp = self
            .http
            .post(endpoint)
            .json(&serde_json::json!({
                "nonce": nonce.nonce,
                "username": username,
                "password": password,
                "admin": admin,
                "mac": mac,
            }))
            .send()
            .await?;
        finish_registration(resp, username, password).await
    }

    async fn conduit_register(&self, username: &str, password: &str) -> Result<UserCredentials> {
        let endpoint = self.url.join("_matrix/client/v3/register")?;
        let mut session: Option<String> = None;
        // Conduit accepts the dummy stage in the first request. If a server
        // answers 401 with a session instead, repeat with that session.
        for _ in 0..2 {
            let mut auth = match &self.registration_token {
                Some(token) => serde_json::json!({
                    "type": "m.login.registration_token",
                    "token": token,
                }),
                None => serde_json::json!({"type": "m.login.dummy"}),
            };
            if let Some(s) = &session {
                auth["session"] = serde_json::Value::String(s.clone());
            }
            let resp = self
                .http
                .post(endpoint.clone())
                .json(&serde_json::json!({
                    "username": username,
                    "password": password,
                    "auth": auth,
                }))
                .send()
                .await?;
            if resp.status() == reqwest::StatusCode::UNAUTHORIZED && session.is_none() {
                let uia: Uia = resp.json().await?;
                session = uia.session;
                if session.is_some() {
                    continue;
                }
                return Err(Error::Other(format!(
                    "register {username}: 401 without a UIA session"
                )));
            }
            return finish_registration(resp, username, password).await;
        }
        Err(Error::Other(format!(
            "register {username}: UIA did not finish"
        )))
    }
}

async fn finish_registration(
    resp: reqwest::Response,
    username: &str,
    password: &str,
) -> Result<UserCredentials> {
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(Error::Other(format!(
            "register {username}: {status} {body}"
        )));
    }
    let mut creds: UserCredentials = resp.json().await?;
    creds.username = username.to_string();
    creds.password = password.to_string();
    Ok(creds)
}
