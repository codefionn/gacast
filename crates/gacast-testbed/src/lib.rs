//! Container stacks for gacast tests, driven through the Docker Engine API
//! (bollard). Podman's compatible socket works the same way.
//!
//! Each [`Testbed`] run gets its own network and labelled containers. They
//! are removed by [`Testbed::shutdown`], by `Drop`, and, after a crash, by
//! the next [`Testbed::start`] on the same host.

use bollard::Docker;
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use sha1::Sha1;
use url::Url;

pub mod browser;
pub mod conduit;
pub mod container;
pub mod engine;
pub mod mail;
pub mod pki;
pub mod rtc;
pub mod server;
pub mod stacks;
pub mod synapse;
pub mod web;

pub use browser::FormBrowser;

/// Makes every process that links this crate (the test binaries that reach a testbed) connect
/// directly. livekit's signal client reads `HTTP_PROXY` and `HTTPS_PROXY`, ignores `NO_PROXY`,
/// and so would send `ws://127.0.0.1` through a configured proxy. matrix-sdk and reqwest read
/// the same variables. The variables are removed before `main` and before any thread exists,
/// which is the only point where changing the environment is sound. The app never links this
/// crate, so its proxy use is untouched.
#[ctor::ctor(unsafe)]
#[allow(unsafe_code)]
fn connect_directly() {
    for name in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        // SAFETY: runs before main, single-threaded.
        unsafe { std::env::remove_var(name) };
    }
}
pub use engine::Engine;
#[doc(hidden)]
pub use server::__private;
pub use server::{Capability, Homeserver, ServerKind};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    NoEngine(String),
    #[error("container engine: {0}")]
    Docker(#[from] bollard::errors::Error),
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
    #[error("url: {0}")]
    Url(#[from] url::ParseError),
    #[error("timeout: {0}")]
    Timeout(String),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// True if starting a container failed because a published host port was
    /// already in use. The ports of a stack are picked before it starts, so
    /// another process can take one in between. On Windows a port that Hyper-V
    /// or WSL reserved in the meantime is refused with WSAEACCES instead.
    pub fn is_port_taken(&self) -> bool {
        let text = self.to_string().to_lowercase();
        [
            "address already in use",
            "port is already allocated",
            "forbidden by its access permissions",
        ]
        .iter()
        .any(|m| text.contains(m))
    }

    /// True if the engine's socket broke off in the middle of an answer, as in
    /// "bytes remaining on stream". The request may well work a second time.
    pub fn is_engine_hiccup(&self) -> bool {
        matches!(self, Error::Docker(bollard::errors::Error::IOError { .. }))
    }

    /// Whether starting the stack again may work: a taken port or an engine hiccup.
    fn is_worth_a_retry(&self) -> bool {
        self.is_port_taken() || self.is_engine_hiccup()
    }
}

/// Runs `start`. If it fails because a published port was taken or the engine
/// broke off an answer, runs `cleanup` and `start` once more; `start` picks
/// new ports each time.
async fn start_with_retry<T, S, SF, C, CF>(mut start: S, mut cleanup: C) -> Result<T>
where
    S: FnMut() -> SF,
    SF: std::future::Future<Output = Result<T>>,
    C: FnMut() -> CF,
    CF: std::future::Future<Output = Result<()>>,
{
    match start().await {
        Err(e) if e.is_worth_a_retry() => {
            tracing_note(&e);
            cleanup().await?;
            start().await
        }
        other => other,
    }
}

fn tracing_note(e: &Error) {
    eprintln!("gacast-testbed: starting the stack again with new ports after: {e}");
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stack {
    /// Synapse with password login and shared-secret registration.
    Synapse,
    /// Synapse plus Dex as its OIDC provider (`m.login.sso`).
    SynapseSso,
    /// Postgres, Matrix Authentication Service, Synapse delegating to it,
    /// and Dex as an upstream provider of MAS.
    Mas,
    /// Conduit alone, with open registration.
    Conduit,
    /// Synapse and Conduit on one network, federating over TLS with a
    /// per-run test CA and certificate checks on.
    Federation,
    /// Like [`Stack::Federation`], plus one LiveKit and jwt service shared by
    /// both servers, so calls work for users of either. The jwt service accepts
    /// OpenID tokens of `synapse.test` and `conduit.test`.
    FederationRtc,
    /// Like [`Stack::FederationRtc`], but each server has a LiveKit and jwt service of its
    /// own, so the members of a call publish on two SFUs and each listens on the other's.
    /// Synapse advertises its own call server, Conduit none. [`Testbed::rtc_of`] names them.
    FederationSplitRtc,
    /// Synapse with LiveKit and lk-jwt-service. Synapse lists the jwt service in
    /// `rtc/transports` and has delayed events.
    SynapseRtc,
    /// Conduit with LiveKit and lk-jwt-service. Conduit has no focus discovery.
    ConduitRtc,
    /// Synapse whose registration asks for a registration token
    /// (`m.login.registration_token`) and for accepting the terms (`m.login.terms`).
    /// [`Testbed::registration_token`] makes tokens; shared-secret registration still works.
    SynapseInvite,
    /// Synapse whose registration asks for a validated email address
    /// (`m.login.email.identity`), with Mailpit catching the mail.
    /// [`Testbed::confirm_email`] opens the link in it.
    SynapseEmail,
    /// Conduit whose registration asks for a per-run registration token, which
    /// [`Testbed::registration_token`] returns.
    ConduitInvite,
    /// Synapse with registration through the client API off (403 `M_FORBIDDEN`).
    /// Shared-secret registration still works.
    SynapseClosed,
    /// Conduit with registration off. Conduit has no shared-secret registration, so no
    /// user can be made on it.
    ConduitClosed,
}

impl Stack {
    /// True when Conduit is the stack's primary (and only) homeserver.
    fn conduit_primary(self) -> bool {
        matches!(
            self,
            Stack::Conduit | Stack::ConduitRtc | Stack::ConduitInvite | Stack::ConduitClosed
        )
    }
}

/// A user created through the shared-secret registration API.
#[derive(Clone, Debug, Deserialize)]
pub struct UserCredentials {
    pub user_id: String,
    pub access_token: String,
    pub device_id: Option<String>,
    #[serde(skip)]
    pub username: String,
    #[serde(skip)]
    pub password: String,
}

/// HMAC-SHA1 over `nonce NUL user NUL password NUL admin|notadmin`, hex.
pub fn register_mac(secret: &str, nonce: &str, user: &str, password: &str, admin: bool) -> String {
    let mut mac =
        <Hmac<Sha1> as KeyInit>::new_from_slice(secret.as_bytes()).expect("hmac takes any key");
    for part in [nonce, user, password] {
        mac.update(part.as_bytes());
        mac.update(&[0]);
    }
    mac.update(if admin { b"admin" } else { b"notadmin" });
    hex::encode(mac.finalize().into_bytes())
}

/// A running stack. Dropping it without [`Testbed::shutdown`] still removes
/// its containers and network.
pub struct Testbed {
    run_id: String,
    engine: Engine,
    docker: Docker,
    http: reqwest::Client,
    url: Url,
    shared_secret: String,
    stack: Stack,
    endpoints: stacks::Endpoints,
    /// The registration token of `ConduitInvite`.
    conduit_token: Option<String>,
    /// A Synapse admin made on first use, for the admin API.
    admin: std::sync::Mutex<Option<UserCredentials>>,
    finished: bool,
}

/// How long [`Testbed::confirm_email`] waits for the mail.
const MAIL_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

impl Testbed {
    pub async fn start(stack: Stack) -> Result<Testbed> {
        let engine = Engine::discover().await?;
        let docker = engine.connect()?;
        // Tests start in parallel and all clean up the runs of a test process that died, so a
        // stale run may be half gone under this one. What is left goes at the next start.
        if let Err(e) = engine::cleanup_stale(&docker).await {
            eprintln!("testbed: cleaning up stale runs: {e}");
        }

        let run_id = format!("gacast-tb-{}", uuid::Uuid::new_v4().simple());
        let labels = engine::run_labels(&run_id, std::process::id(), &engine::local_hostname());
        let net = bollard::models::NetworkCreateRequest {
            name: run_id.clone(),
            driver: Some("bridge".to_string()),
            labels: Some(labels.clone()),
            ..Default::default()
        };
        docker.create_network(net).await?;

        // From here on `tb` cleans up after itself on error or drop.
        let shared_secret = synapse::random_token(48);
        let mut tb = Testbed {
            run_id: run_id.clone(),
            engine,
            docker: docker.clone(),
            http: reqwest::Client::builder().no_proxy().build()?,
            url: Url::parse("http://127.0.0.1/")?,
            shared_secret: shared_secret.clone(),
            stack,
            endpoints: stacks::Endpoints::default(),
            conduit_token: None,
            admin: std::sync::Mutex::new(None),
            finished: false,
        };
        match stack {
            Stack::Synapse => {
                let started =
                    synapse::launch(&docker, &run_id, &run_id, labels, &shared_secret).await?;
                tb.url = Url::parse(&format!("http://127.0.0.1:{}/", started.host_port))?;
                synapse::wait_ready(&docker, &tb.http, &started.container, &tb.url).await?;
            }
            Stack::Conduit | Stack::ConduitInvite | Stack::ConduitClosed => {
                let token = (stack == Stack::ConduitInvite).then(|| synapse::random_token(24));
                let closed = stack == Stack::ConduitClosed;
                let url = start_with_retry(
                    || {
                        stacks::start_conduit(
                            &docker,
                            &tb.http,
                            &run_id,
                            &labels,
                            token.as_deref(),
                            closed,
                        )
                    },
                    || engine::remove_containers(&docker, &run_id),
                )
                .await?;
                tb.url = url.clone();
                tb.endpoints.conduit = Some(url);
                tb.conduit_token = token;
            }
            Stack::SynapseInvite | Stack::SynapseEmail | Stack::SynapseClosed => {
                let kind = match stack {
                    Stack::SynapseInvite => stacks::SignUpKind::Invite,
                    Stack::SynapseEmail => stacks::SignUpKind::Email,
                    _ => stacks::SignUpKind::Closed,
                };
                let started = start_with_retry(
                    || stacks::start_sign_up(&docker, &tb.http, &run_id, &labels, kind),
                    || engine::remove_containers(&docker, &run_id),
                )
                .await?;
                tb.url = started.synapse_url;
                tb.shared_secret = started.shared_secret;
                tb.endpoints = started.endpoints;
            }
            Stack::Federation => {
                let started = start_with_retry(
                    || stacks::start_federation(&docker, &tb.http, &run_id, &labels),
                    || engine::remove_containers(&docker, &run_id),
                )
                .await?;
                tb.url = started.synapse_url;
                tb.shared_secret = started.shared_secret;
                tb.endpoints.conduit = Some(started.conduit_url);
            }
            Stack::FederationRtc | Stack::FederationSplitRtc => {
                let split = stack == Stack::FederationSplitRtc;
                let started = start_with_retry(
                    || stacks::start_federation_rtc(&docker, &tb.http, &run_id, &labels, split),
                    || engine::remove_containers(&docker, &run_id),
                )
                .await?;
                tb.url = started.synapse_url;
                tb.shared_secret = started.shared_secret;
                tb.endpoints.conduit = Some(started.conduit_url);
                tb.endpoints.rtc = Some(started.rtc);
                tb.endpoints.conduit_rtc = started.conduit_rtc;
            }
            Stack::SynapseRtc | Stack::ConduitRtc => {
                let kind = if stack == Stack::SynapseRtc {
                    ServerKind::Synapse
                } else {
                    ServerKind::Conduit
                };
                let started = start_with_retry(
                    || stacks::start_rtc(&docker, &tb.http, &run_id, &labels, kind),
                    || engine::remove_containers(&docker, &run_id),
                )
                .await?;
                tb.url = started.server_url.clone();
                tb.shared_secret = started.shared_secret;
                if kind == ServerKind::Conduit {
                    tb.endpoints.conduit = Some(started.server_url);
                }
                tb.endpoints.rtc = Some(started.rtc);
            }
            Stack::SynapseSso | Stack::Mas => {
                let started = start_with_retry(
                    || async {
                        if stack == Stack::Mas {
                            stacks::start_mas(&docker, &tb.http, &run_id, &labels).await
                        } else {
                            stacks::start_sso(&docker, &tb.http, &run_id, &labels).await
                        }
                    },
                    || engine::remove_containers(&docker, &run_id),
                )
                .await?;
                tb.url = started.synapse_url;
                tb.shared_secret = started.shared_secret;
                tb.endpoints = started.endpoints;
            }
        }
        Ok(tb)
    }

    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn homeserver_url(&self) -> Url {
        self.url.clone()
    }

    /// Server name of the primary server: Conduit's on `Stack::Conduit`,
    /// Synapse's on every other stack. Use [`Testbed::homeserver`] on the
    /// federation stack to name a server.
    pub fn server_name(&self) -> &str {
        if self.stack.conduit_primary() {
            conduit::SERVER_NAME
        } else {
            synapse::SERVER_NAME
        }
    }

    /// The stack that runs `kind` with LiveKit and lk-jwt-service next to it.
    pub fn rtc_server(kind: ServerKind) -> Stack {
        match kind {
            ServerKind::Synapse => Stack::SynapseRtc,
            ServerKind::Conduit => Stack::ConduitRtc,
        }
    }

    /// The stack that runs `kind` alone.
    pub fn server(kind: ServerKind) -> Stack {
        match kind {
            ServerKind::Synapse => Stack::Synapse,
            ServerKind::Conduit => Stack::Conduit,
        }
    }

    /// The stack that runs `kind` with registration behind a registration token:
    /// `SynapseInvite` (token and terms) or `ConduitInvite` (token only).
    pub fn invite_server(kind: ServerKind) -> Stack {
        match kind {
            ServerKind::Synapse => Stack::SynapseInvite,
            ServerKind::Conduit => Stack::ConduitInvite,
        }
    }

    /// The stack that runs `kind` with registration through the client API off.
    pub fn closed_server(kind: ServerKind) -> Stack {
        match kind {
            ServerKind::Synapse => Stack::SynapseClosed,
            ServerKind::Conduit => Stack::ConduitClosed,
        }
    }

    /// The handle for the `kind` server of this stack. Errors when the stack
    /// has no such server.
    pub fn homeserver(&self, kind: ServerKind) -> Result<Homeserver> {
        let url = match kind {
            ServerKind::Synapse => (!self.stack.conduit_primary()).then(|| self.url.clone()),
            ServerKind::Conduit => self.endpoints.conduit.clone(),
        };
        let url =
            url.ok_or_else(|| Error::Other(format!("{:?} has no {kind:?} server", self.stack)))?;
        // MAS owns accounts, so Synapse's shared-secret API is off there.
        let secret = (self.stack != Stack::Mas).then(|| self.shared_secret.clone());
        let server = Homeserver::new(kind, url, self.http.clone(), secret);
        Ok(match (kind, &self.conduit_token) {
            (ServerKind::Conduit, Some(token)) => server.with_registration_token(token.clone()),
            _ => server,
        })
    }

    /// Conduit's client API URL. Set for the Conduit stacks and `Federation`.
    pub fn conduit_url(&self) -> Option<Url> {
        self.endpoints.conduit.clone()
    }

    pub fn stack(&self) -> Stack {
        self.stack
    }

    /// Dex issuer URL, reachable from the host. Set for `SynapseSso` and `Mas`.
    pub fn dex_url(&self) -> Option<Url> {
        self.endpoints.dex.clone()
    }

    /// LiveKit and the jwt service of an RTC stack, reachable from the host.
    pub fn rtc(&self) -> Option<&rtc::Rtc> {
        self.endpoints.rtc.as_ref()
    }

    /// The LiveKit and jwt service the users of the `kind` server call through: their own on
    /// `FederationSplitRtc`, the stack's one elsewhere.
    pub fn rtc_of(&self, kind: ServerKind) -> Option<&rtc::Rtc> {
        match kind {
            ServerKind::Conduit if self.endpoints.conduit_rtc.is_some() => {
                self.endpoints.conduit_rtc.as_ref()
            }
            _ => self.endpoints.rtc.as_ref(),
        }
    }

    /// Asks the jwt service for the LiveKit room of `room`, with an OpenID token of `user` on
    /// the `kind` server. Returns the URL and token `/sfu/get` hands out.
    pub async fn sfu_get(
        &self,
        kind: ServerKind,
        user: &UserCredentials,
        room: &str,
    ) -> Result<rtc::SfuGrant> {
        let rtc = self
            .rtc()
            .ok_or_else(|| Error::Other(format!("{:?} has no LiveKit", self.stack)))?;
        let token = self.homeserver(kind)?.openid_token(user).await?;
        let device = user.device_id.as_deref().unwrap_or("DEVICE");
        rtc::sfu_get(&self.http, &rtc.jwt_url, room, &token, device).await
    }

    /// MAS public base URL, reachable from the host. Set for `Mas`.
    pub fn mas_url(&self) -> Option<Url> {
        self.endpoints.mas.clone()
    }

    /// A [`FormBrowser`] that knows which loopback ports belong to this
    /// stack, so it can tell the app's redirect from the stack's pages.
    pub fn browser(&self) -> Result<FormBrowser> {
        let browser = FormBrowser::new(self.endpoints.service_ports.clone())?;
        // MAS makes the Synapse account from a background job after the
        // sign-in. The browser waits for it before it hands the redirect to
        // the app.
        Ok(if self.stack == Stack::Mas {
            browser.with_user_check(self.url.clone(), synapse::SERVER_NAME)
        } else {
            browser
        })
    }

    /// Create a MAS user with a password through `mas-cli`. The shared-secret
    /// API of Synapse is off when MAS owns accounts.
    pub async fn mas_register_user(&self, username: &str, password: &str) -> Result<()> {
        if self.stack != Stack::Mas {
            return Err(Error::Other("mas_register_user needs Stack::Mas".into()));
        }
        let (code, out) = container::exec(
            &self.docker,
            &stacks::mas_name(&self.run_id),
            &[
                "mas-cli",
                "manage",
                "register-user",
                "--yes",
                "--ignore-password-complexity",
                "--password",
                password,
                username,
            ],
        )
        .await?;
        if code != 0 {
            return Err(Error::Other(format!(
                "mas-cli register-user {username} exited {code}: {out}"
            )));
        }
        Ok(())
    }

    pub async fn register_user(
        &self,
        username: &str,
        password: &str,
        admin: bool,
    ) -> Result<UserCredentials> {
        if self.stack.conduit_primary() {
            return Err(Error::Other(
                "register_user with an admin flag is Synapse-only; use homeserver(kind)".into(),
            ));
        }
        self.homeserver(ServerKind::Synapse)?
            .synapse_register(username, password, admin)
            .await
    }

    /// Starts a static web server on this run's network with `files` (path, bytes) and
    /// returns its base URL as the homeservers see it. The host cannot reach it.
    pub async fn start_web(&self, files: &[(&str, &[u8])]) -> Result<Url> {
        let labels =
            engine::run_labels(&self.run_id, std::process::id(), &engine::local_hostname());
        web::launch(&self.docker, &self.run_id, labels, files).await
    }

    /// The log of the web server [`Testbed::start_web`] started: one access line per request.
    pub async fn web_log(&self) -> String {
        container::tail_logs(&self.docker, &web::container_name(&self.run_id)).await
    }

    /// A registration token that the stack's homeserver accepts. On `SynapseInvite` it is a
    /// fresh token without a use limit, made through the admin API
    /// (`POST /_synapse/admin/v1/registration_tokens/new`). On `ConduitInvite` it is the one
    /// token in the config. Other stacks have none.
    pub async fn registration_token(&self) -> Result<String> {
        match self.stack {
            Stack::ConduitInvite => self
                .conduit_token
                .clone()
                .ok_or_else(|| Error::Other("ConduitInvite started without a token".into())),
            Stack::SynapseInvite => {
                let admin = self.admin().await?;
                let resp = self
                    .http
                    .post(self.url.join("_synapse/admin/v1/registration_tokens/new")?)
                    .bearer_auth(&admin.access_token)
                    .json(&serde_json::json!({}))
                    .send()
                    .await?;
                let status = resp.status();
                let body: serde_json::Value = resp.json().await?;
                body["token"]
                    .as_str()
                    .filter(|_| status.is_success())
                    .map(str::to_string)
                    .ok_or_else(|| {
                        Error::Other(format!("registration_tokens/new answered {status}: {body}"))
                    })
            }
            other => Err(Error::Other(format!(
                "{other:?} has no registration tokens; use SynapseInvite or ConduitInvite"
            ))),
        }
    }

    /// The Synapse admin of this run, made through the shared secret on first use.
    async fn admin(&self) -> Result<UserCredentials> {
        if let Some(admin) = self.lock_admin().clone() {
            return Ok(admin);
        }
        let name = format!(
            "testbed-admin-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );
        let admin = self
            .homeserver(ServerKind::Synapse)?
            .synapse_register(&name, &synapse::random_token(24), true)
            .await?;
        *self.lock_admin() = Some(admin.clone());
        Ok(admin)
    }

    fn lock_admin(&self) -> std::sync::MutexGuard<'_, Option<UserCredentials>> {
        self.admin.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Mailpit's HTTP API (and web UI), reachable from the host. Set for `SynapseEmail`.
    pub fn mailpit_url(&self) -> Option<Url> {
        self.endpoints.mailpit.clone()
    }

    fn mailpit(&self) -> Result<Url> {
        self.mailpit_url().ok_or_else(|| {
            Error::Other(format!("{:?} has no Mailpit; use SynapseEmail", self.stack))
        })
    }

    /// How many mails Mailpit caught for `address`.
    pub async fn mail_count(&self, address: &str) -> Result<usize> {
        mail::count_to(&self.http, &self.mailpit()?, address).await
    }

    /// The newest mail to `address`, waiting up to 30 seconds for one.
    pub async fn newest_mail(&self, address: &str) -> Result<mail::Message> {
        mail::newest_to(&self.http, &self.mailpit()?, address, MAIL_WAIT).await
    }

    /// Validates `address` the way its owner would: waits (up to 30 seconds) for the newest
    /// mail to it, takes the validation link Synapse put in it, and opens that link on
    /// [`Testbed::homeserver_url`]. After this the client's `m.login.email.identity` stage
    /// with the same `sid` and `client_secret` passes.
    pub async fn confirm_email(&self, address: &str) -> Result<()> {
        let message = self.newest_mail(address).await?;
        let link = mail::validation_link(&message).ok_or_else(|| {
            Error::Other(format!(
                "the mail to {address} has no validation link: {}",
                message.text
            ))
        })?;
        let link = mail::on_homeserver(&link, &self.url);
        // A `next_link` from requestToken turns the answer into a redirect towards the app.
        // The validation is done by then, so the redirect is not followed.
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let resp = http.get(link.clone()).send().await?;
        let status = resp.status();
        if status.is_success() || status.is_redirection() {
            return Ok(());
        }
        let body = resp.text().await.unwrap_or_default();
        Err(Error::Other(format!(
            "validation link {link} answered {status}: {}",
            browser::page_text(&body)
        )))
    }

    /// Completes a user-interactive auth stage through the homeserver's fallback page, as
    /// a user would in the browser the client opened: `url` is
    /// `{homeserver}/_matrix/client/v3/auth/{stage}/fallback/web?session=...`. Made for
    /// `m.login.terms` on `SynapseInvite`, whose page is one "Agree" form. Afterwards the
    /// client retries its request with `auth: {"session": ...}` alone.
    pub async fn complete_fallback(&self, url: &Url) -> Result<()> {
        let outcome = self.browser()?.complete_page(url.clone(), "", "").await?;
        let submitted = outcome.steps.iter().any(|s| s.starts_with("POST "));
        // Synapse's `auth_success.html`: "Thank you. You may now close this window and
        // return to the application". A refused form comes back as the form again.
        let done = outcome
            .steps
            .last()
            .is_some_and(|s| s.to_lowercase().contains("close this window"));
        if !submitted || !done {
            return Err(Error::Other(format!(
                "the fallback page did not end on the success page:\n  {}",
                outcome.steps.join("\n  ")
            )));
        }
        Ok(())
    }

    /// Remove this run's containers and network.
    pub async fn shutdown(mut self) -> Result<()> {
        self.finished = true;
        engine::remove_run(&self.docker, &self.run_id).await
    }
}

impl Drop for Testbed {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let engine = self.engine.clone();
        let run_id = self.run_id.clone();
        let cleanup = std::thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            rt.block_on(async {
                if let Ok(docker) = engine.connect() {
                    let _ = engine::remove_run(&docker, &run_id).await;
                }
            });
        });
        let _ = cleanup.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taken_ports_are_told_from_other_errors() {
        let taken = Error::Other(
            "rootlessport listen tcp 127.0.0.1:4000: bind: address already in use".into(),
        );
        assert!(taken.is_port_taken());
        assert!(
            Error::Other("Bind for 127.0.0.1:1 failed: port is already allocated".into())
                .is_port_taken()
        );
        assert!(
            Error::Other(
                "listen udp4 127.0.0.1:61518: bind: An attempt was made to access a socket in \
                 a way forbidden by its access permissions."
                    .into()
            )
            .is_port_taken()
        );
        assert!(!Error::Other("no such image".into()).is_port_taken());
    }

    #[tokio::test]
    async fn a_taken_port_or_an_engine_hiccup_starts_the_stack_once_more() {
        use std::cell::Cell;
        let (starts, cleanups) = (Cell::new(0), Cell::new(0));
        let r = start_with_retry(
            || async {
                starts.set(starts.get() + 1);
                if starts.get() == 1 {
                    Err(Error::Other("bind: address already in use".into()))
                } else {
                    Ok(starts.get())
                }
            },
            || async {
                cleanups.set(cleanups.get() + 1);
                Ok(())
            },
        )
        .await;
        assert_eq!(r.unwrap(), 2);
        assert_eq!((starts.get(), cleanups.get()), (2, 1));

        // An engine that broke off an answer gets the same second try.
        let starts = Cell::new(0);
        let r = start_with_retry(
            || async {
                starts.set(starts.get() + 1);
                if starts.get() == 1 {
                    Err(Error::Docker(bollard::errors::Error::IOError {
                        err: std::io::Error::other("bytes remaining on stream"),
                    }))
                } else {
                    Ok(starts.get())
                }
            },
            || async { Ok(()) },
        )
        .await;
        assert_eq!(r.unwrap(), 2);

        // Only once, and only for a taken port or a hiccup.
        let (starts, cleanups) = (Cell::new(0), Cell::new(0));
        let r: Result<()> = start_with_retry(
            || async {
                starts.set(starts.get() + 1);
                Err(Error::Other("port is already allocated".into()))
            },
            || async {
                cleanups.set(cleanups.get() + 1);
                Ok(())
            },
        )
        .await;
        assert!(r.is_err());
        assert_eq!((starts.get(), cleanups.get()), (2, 1));
        let starts = Cell::new(0);
        let r: Result<()> = start_with_retry(
            || async {
                starts.set(starts.get() + 1);
                Err(Error::Other("image not found".into()))
            },
            || async { Ok(()) },
        )
        .await;
        assert!(r.is_err());
        assert_eq!(starts.get(), 1);
    }

    #[test]
    fn mac_matches_reference() {
        // Reference values computed with Python's hmac/hashlib.
        assert_eq!(
            register_mac("secret", "nonce", "alice", "pw", false),
            "f9b5e1dbfecb7b1d1b89cbd7a2fd60853cf609f4"
        );
        assert_eq!(
            register_mac("secret", "nonce", "alice", "pw", true),
            "d7b3ebc9fec30d9bed19eb81e3902aa4ad214333"
        );
    }
}
